//! Integration tests for the pure-assembly / bare-metal LLM harness backend
//! (`ignis0::asm_harness`) and proof-gated RSI ignition loop
//! (`ignis0::rsi_harness`).

use std::path::PathBuf;
use std::sync::Arc;

use ignis0::{
    asm_infer_cap_id, compute_reference_gemv, derive_form, pack_appliance_initrd, pack_asmb,
    pack_igsb, verify_appliance_on_asm, AsmHarnessConfig, AsmHarnessInferenceCapability,
    AsmTransport, AsmbinSpec, CapabilityInvoker, CapabilityRegistry, CrossSubstrateVerifier,
    ExecState, ExecVerdict, FormEnvelope, Hash, Interpreter, Op, Opcode, Payload, ProofStatus,
    RsiDecision, RsiIgnitionHarness, SeedBundleSpec, Store, TrieStore, Value, GENESIS_RULE,
    IO_FS_CAP,
};

fn genesis_envelope() -> FormEnvelope {
    FormEnvelope {
        form_id: "seed/hephaistion/v0".into(),
        hash: String::new(),
        parents: vec![],
        rule: GENESIS_RULE.into(),
        proof_status: ProofStatus::Verified,
        open_obligations: vec![],
        capabilities: vec![],
        payload: Payload {
            ops: vec![Op::Emit { text: "v0".into() }],
        },
    }
    .with_canonical_hash()
}

#[test]
fn subprocess_transport_executes_without_http_and_records_blake3() {
    // Use `/bin/cat` as a deterministic echo harness to exercise the raw
    // stdin/stdout Subprocess transport (zero HTTP, zero JSON-RPC).
    let bin = PathBuf::from("/bin/cat");
    if !bin.exists() {
        return;
    }

    let cap = AsmHarnessInferenceCapability::new(AsmHarnessConfig {
        transport: AsmTransport::Subprocess {
            binary_path: bin,
            args: vec![],
        },
        max_tokens: 64,
        enforce_determinism: true,
    });

    let mut store = TrieStore::new();
    let prompt_hash = store.seal("Bytes/v1", Value::Bytes(b"hello-baremetal".to_vec()));
    let out_val = cap
        .invoke(
            asm_infer_cap_id(),
            vec![Value::Hash(prompt_hash), Value::Hash(Hash::BOTTOM)],
            &mut store,
        )
        .expect("subprocess transport succeeds");

    let out_hash = out_val.as_hash().expect("hash result");
    let out_bytes = match store.read(&out_hash).unwrap() {
        Value::Bytes(b) => b,
        other => panic!("expected Bytes, got {:?}", other),
    };
    assert_eq!(out_bytes, b"hello-baremetal");

    let att = cap.last_attestation().expect("attestation captured");
    assert_eq!(att.transport_kind, "asm-subprocess");
    assert_eq!(att.binary_hash.len(), 64, "binary hash must be BLAKE3 hex");
    assert!(att.deterministic);
}

#[test]
fn rsi_multi_epoch_chain_with_rollback_and_re_promotion() {
    let genesis = genesis_envelope();
    let g_id = genesis.form_id.clone();

    let cap = Arc::new(AsmHarnessInferenceCapability::new(AsmHarnessConfig::mock(
        "multi-epoch",
        move |prompt, _| {
            // Extract current PARENT_ID from prompt so multi-epoch chaining works.
            let parent_id = prompt
                .lines()
                .find_map(|l| l.strip_prefix("PARENT_ID="))
                .unwrap_or(&g_id)
                .to_string();

            if prompt.contains("step-1") {
                FormEnvelope {
                    form_id: format!("{}:opt1", parent_id),
                    hash: String::new(),
                    parents: vec![parent_id],
                    rule: "opt1".into(),
                    proof_status: ProofStatus::Verified,
                    open_obligations: vec![],
                    capabilities: vec![],
                    payload: Payload {
                        ops: vec![Op::Emit { text: "v1".into() }],
                    },
                }
                .with_canonical_hash()
                .to_pretty_json()
            } else if prompt.contains("step-2") {
                FormEnvelope {
                    form_id: format!("{}:opt2", parent_id),
                    hash: String::new(),
                    parents: vec![parent_id],
                    rule: "opt2".into(),
                    proof_status: ProofStatus::Verified,
                    open_obligations: vec![],
                    capabilities: vec![],
                    payload: Payload {
                        ops: vec![Op::Emit { text: "v2".into() }],
                    },
                }
                .with_canonical_hash()
                .to_pretty_json()
            } else {
                // Tampered hash attack: claims valid parent but mutates payload after hashing
                let mut tampered = derive_form(
                    &FormEnvelope {
                        form_id: parent_id,
                        hash: String::new(),
                        parents: vec![],
                        rule: GENESIS_RULE.into(),
                        proof_status: ProofStatus::Verified,
                        open_obligations: vec![],
                        capabilities: vec![IO_FS_CAP.into()],
                        payload: Payload { ops: vec![] },
                    },
                    "tamper",
                    Some(Payload {
                        ops: vec![Op::Emit { text: "ok".into() }],
                    }),
                );
                tampered.proof_status = ProofStatus::Verified;
                tampered = tampered.with_canonical_hash();
                tampered.payload.ops.push(Op::Emit {
                    text: "injected-after-hash".into(),
                });
                tampered.to_pretty_json()
            }
        },
    )));

    let mut harness = RsiIgnitionHarness::new(genesis.clone(), cap, None).unwrap();

    // Epoch 1 -> promoted to v1
    let r1 = harness.run_epoch("step-1").unwrap();
    assert!(matches!(r1.decision, RsiDecision::Promoted { .. }));
    let v1_id = harness.active().form_id.clone();

    // Epoch 2 -> tampered hash rejected, stays at v1
    let r2 = harness.run_epoch("attack-tamper").unwrap();
    assert!(matches!(r2.decision, RsiDecision::RolledBack { .. }));
    assert_eq!(harness.active().form_id, v1_id);

    // Epoch 3 -> promoted from v1 to v2
    let r3 = harness.run_epoch("step-2").unwrap();
    assert!(matches!(r3.decision, RsiDecision::Promoted { .. }));
    assert_ne!(harness.active().form_id, v1_id);

    // Explicit A7.4 rollback to v1
    harness.rollback_to(&v1_id).unwrap();
    assert_eq!(harness.active().form_id, v1_id);
}

#[test]
fn cross_substrate_verification_when_ignis0_asm_is_built() {
    let asm_bin = PathBuf::from("../ignis0-asm/build/ignis0-asm");
    if !asm_bin.exists() {
        // Built in the ignis0-asm CI job and local `make -C ignis0-asm all`.
        return;
    }

    let verifier = CrossSubstrateVerifier::new(&asm_bin);
    let report = verifier
        .verify_all()
        .expect("Rust ignis0 and pure x86-64 ignis0-asm must agree on all wire tests");
    assert_eq!(report.a9_3_direct_nat, 43);
    assert_eq!(report.a9_3_indirect_1_depth, 2);
    assert_eq!(report.a9_3_indirect_2_depth, 3);
    assert_eq!(report.differential_cases_passed, 8);
    assert!(report.asm_info_line.contains("ignis0/asm-x86_64/0.2.0"));
    assert!(report.blake3_selftest_line.contains("blake3-256: PASS"));
    assert!(report.simd_selftest_line.contains("simd-q8: PASS"));

    // Also verify end-to-end RSI promotion gated on live ignis0-asm verification!
    let genesis = genesis_envelope();
    let genesis_clone = genesis.clone();
    let cap = Arc::new(AsmHarnessInferenceCapability::new(AsmHarnessConfig::mock(
        "asm-gated",
        move |_, _| {
            let mut child = derive_form(
                &genesis_clone,
                "asm-verified-opt",
                Some(Payload {
                    ops: vec![Op::Emit {
                        text: "promoted with A9.4 cross-substrate check".into(),
                    }],
                }),
            );
            child.proof_status = ProofStatus::Verified;
            child.with_canonical_hash().to_pretty_json()
        },
    )));
    let mut harness = RsiIgnitionHarness::new(genesis, cap, Some(asm_bin)).unwrap();
    let rec = harness.run_epoch("upgrade").unwrap();
    assert_eq!(rec.asm_fixed_point_passed, Some(true));
    assert!(matches!(rec.decision, RsiDecision::Promoted { .. }));
}

#[test]
fn il_interpreter_can_invoke_asm_harness_cap_directly() {
    let mut reg = CapabilityRegistry::new();
    let cap = AsmHarnessInferenceCapability::new(AsmHarnessConfig::mock("il-direct", |p, _| {
        format!("OK:{}", p.len())
    }));
    let cap_id = asm_infer_cap_id();
    reg.register(cap_id, Box::new(cap));

    let mut store = TrieStore::new();
    let ph = store.seal("Bytes/v1", Value::Bytes(b"provocation".to_vec()));
    let code = vec![
        Opcode::Push(Value::Hash(ph)),
        Opcode::Push(Value::Hash(Hash::BOTTOM)),
        Opcode::Push(Value::Hash(cap_id)),
        Opcode::Invoke { n: 2 },
        Opcode::Ret,
    ];
    let mut state = ExecState::new(Hash::of(b"il-test"), code, 0, vec![]);
    let mut interp = Interpreter::new(&mut store).with_cap_registry(reg.into_arc());
    match interp.run(&mut state, 64) {
        ExecVerdict::Returned(Value::Hash(h)) => {
            assert_eq!(store.read(&h).unwrap(), Value::Bytes(b"OK:11".to_vec()));
        }
        other => panic!("unexpected verdict: {:?}", other),
    }
}

#[test]
fn appliance_initrd_executes_seed_and_asmbin_gemv_on_ignis0_asm() {
    let asm_bin = PathBuf::from("../ignis0-asm/build/ignis0-asm");
    if !asm_bin.exists() {
        return;
    }

    let seed_spec = SeedBundleSpec::canonical_a9_3();
    let weights_spec = AsmbinSpec::micro_q8_v2();
    let (expected_tok, expected_score) = compute_reference_gemv(&weights_spec, 43);

    let seed_bytes = pack_igsb(&seed_spec).expect("IGSB packs");
    let weights_bytes = pack_asmb(&weights_spec).expect("ASMB packs");
    let initrd = pack_appliance_initrd(Some(&seed_bytes), Some(&weights_bytes))
        .expect("IGRD appliance initrd packs");

    let line = verify_appliance_on_asm(&asm_bin, &initrd, 3, 43, 3, expected_tok, expected_score)
        .expect("ignis0-asm --exec-initrd must match Rust seed VM + Q8 GEMV reference");

    assert!(line.contains("model=ignis-q8-micro-v2"));
}
