//! Proof-gated Recursive Self-Improvement (RSI) Ignition Harness.
//!
//! Connects the zero-HTTP pure-assembly LLM harness (`asm_harness`) to
//! IgnisSynth's derivation-gating control plane (`envelope` + `verify` +
//! `runner`) and optional A9.4 cross-substrate fixed-point verification
//! (`ignis0-asm`), realizing a concrete, auditable stage-0 prototype of
//! Hephaistion's self-improvement cycle (`synthesis/SELF-IMPROVEMENT.md`):
//!
//!   1. **Observe** — start from the active verified `FormEnvelope` and a
//!      provocation describing an inadequacy.
//!   2. **Synthesize** — execute an IL synthesis Form inside `ignis0` that
//!      dispatches `Opcode::Invoke` to `Synthesis/infer-asm/v1` (backed by
//!      `llm.asm` or a bare-metal serial appliance), sealing both the prompt
//!      and candidate response in the persistent `TrieStore`.
//!   3. **Gate (A7.1–A7.3)** — parse the candidate `FormEnvelope`, verify
//!      its canonical BLAKE3 hash, parent linkage, declared capabilities,
//!      and proof status (`ProofStatus::Verified` required for promotion;
//!      `Deferred` runs in restricted shadow mode only and is NOT promoted).
//!   4. **Cross-substrate check (A9.3 / A9.4)** — if an `ignis0-asm` binary
//!      is attached, verify Rust ↔ x86-64 assembly fixed-point agreement
//!      before committing the promotion.
//!   5. **Promote or Rollback (A7.4)** — promote only when every gate passes;
//!      otherwise keep the active parent Form intact and record the refusal
//!      with full causal provenance (`HarnessAttestation`).
//!
//! This directly addresses the core hazard of bare-metal LLMs (e.g. a small
//! 0.6B quantized model emitting broken code): the model never touches raw
//! hardware or live machine code — every output is a content-addressed
//! candidate gated by proof and reversible via `rollback_to`.

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::asm_harness::{
    asm_infer_cap_id, AsmHarnessInferenceCapability, CrossSubstrateVerifier, HarnessAttestation,
};
use crate::capability::{CapabilityInvoker, CapabilityRegistry};
use crate::envelope::{FormEnvelope, ProofStatus};
use crate::exec::{ExecState, ExecVerdict, Interpreter};
use crate::opcode::Opcode;
use crate::runner::{run_envelope, EnvelopeMode};
use crate::store::{Store, TrieStore};
use crate::value::{Hash, TrapKind, Value};
use crate::verify::{verify, Ledger};

/// Outcome of a single proof-gated RSI epoch.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum RsiDecision {
    Promoted {
        new_active_id: String,
        new_active_hash: String,
    },
    RolledBack {
        active_id: String,
        reason: String,
    },
}

/// Complete, causally sufficient audit record of one RSI epoch (`A0.4`, `A7.5`).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct RsiEpochRecord {
    pub epoch: u64,
    pub parent_form_id: String,
    pub parent_hash: String,
    pub provocation: String,
    pub provocation_hash: String,
    pub attestation: HarnessAttestation,
    pub candidate_form_id: Option<String>,
    pub candidate_hash: Option<String>,
    pub verify_admitted: bool,
    pub asm_fixed_point_passed: Option<bool>,
    pub decision: RsiDecision,
}

/// Thin forwarding wrapper so `RsiIgnitionHarness` can both register the
/// capability in `CapabilityRegistry` and read its causal attestations.
struct SharedAsmCap(Arc<AsmHarnessInferenceCapability>);

impl CapabilityInvoker for SharedAsmCap {
    fn name(&self) -> &str {
        self.0.name()
    }
    fn invoke(
        &self,
        cap_id: Hash,
        args: Vec<Value>,
        store: &mut dyn Store,
    ) -> Result<Value, TrapKind> {
        self.0.invoke(cap_id, args, store)
    }
}

/// Proof-gated RSI ignition harness backed by an assembler LLM capability.
pub struct RsiIgnitionHarness {
    active: FormEnvelope,
    ledger: Ledger,
    store: TrieStore,
    cap_registry: Arc<CapabilityRegistry>,
    asm_cap: Arc<AsmHarnessInferenceCapability>,
    asm_binary: Option<PathBuf>,
    epoch_counter: u64,
    history: Vec<RsiEpochRecord>,
}

impl RsiIgnitionHarness {
    /// Construct a new RSI ignition harness starting from a verified genesis
    /// `FormEnvelope`. Returns an error if `genesis` does not itself pass
    /// `verify::verify`.
    pub fn new(
        genesis: FormEnvelope,
        asm_cap: Arc<AsmHarnessInferenceCapability>,
        asm_binary: Option<PathBuf>,
    ) -> Result<Self, String> {
        let mut ledger = Ledger::new();
        let outcome = verify(&genesis, &ledger)
            .map_err(|e| format!("genesis envelope failed verification: {}", e))?;
        if outcome.proof_status != ProofStatus::Verified {
            return Err(format!(
                "genesis envelope must be Verified, got {:?}",
                outcome.proof_status
            ));
        }
        ledger.insert(genesis.clone());

        let mut reg = CapabilityRegistry::new();
        reg.register(
            asm_infer_cap_id(),
            Box::new(SharedAsmCap(Arc::clone(&asm_cap))),
        );

        Ok(Self {
            active: genesis,
            ledger,
            store: TrieStore::new(),
            cap_registry: reg.into_arc(),
            asm_cap,
            asm_binary,
            epoch_counter: 0,
            history: Vec::new(),
        })
    }

    pub fn active(&self) -> &FormEnvelope {
        &self.active
    }

    pub fn history(&self) -> &[RsiEpochRecord] {
        &self.history
    }

    pub fn store_digest(&self) -> Hash {
        self.store.digest()
    }

    /// Execute one Hephaistion-style RSI epoch driven by `provocation`.
    ///
    /// The synthesis prompt is dispatched through the IL `INVOKE 2` opcode
    /// to `Synthesis/infer-asm/v1`. The returned candidate is strictly gated
    /// before any promotion occurs.
    pub fn run_epoch(&mut self, provocation: &str) -> Result<RsiEpochRecord, String> {
        self.epoch_counter += 1;
        let epoch = self.epoch_counter;
        let parent_id = self.active.form_id.clone();
        let parent_hash = self.active.hash.clone();

        let prompt = format!(
            "IGNISSYNTH-RSI-EPOCH={}\nPARENT_ID={}\nPARENT_HASH={}\nCAPS={:?}\nPROVOCATION={}\n",
            epoch, parent_id, parent_hash, self.active.capabilities, provocation
        );
        let prov_hash = blake3::hash(provocation.as_bytes()).to_hex().to_string();

        // Seal prompt into persistent HAMT TrieStore and dispatch via IL INVOKE.
        let prompt_hash = self
            .store
            .seal("Bytes/v1", Value::Bytes(prompt.into_bytes()));
        let cap_id = asm_infer_cap_id();
        let synth_code = vec![
            Opcode::Push(Value::Hash(prompt_hash)),
            Opcode::Push(Value::Hash(Hash::BOTTOM)),
            Opcode::Push(Value::Hash(cap_id)),
            Opcode::Invoke { n: 2 },
            Opcode::Ret,
        ];
        let mut state = ExecState::new(Hash::of(b"hephaistion/rsi_epoch"), synth_code, 0, vec![]);
        let mut interp =
            Interpreter::new(&mut self.store).with_cap_registry(Arc::clone(&self.cap_registry));

        let output_hash = match interp.run(&mut state, 128) {
            ExecVerdict::Returned(Value::Hash(h)) => h,
            ExecVerdict::Trapped(k) => {
                return Err(format!("IL synthesis invocation trapped: {}", k));
            }
            other => {
                return Err(format!(
                    "unexpected IL verdict during synthesis: {:?}",
                    other
                ));
            }
        };

        let attestation = self
            .asm_cap
            .last_attestation()
            .ok_or_else(|| "missing HarnessAttestation after INVOKE".to_string())?;

        let raw_candidate = match self.store.read(&output_hash) {
            Ok(Value::Bytes(b)) => b,
            other => return Err(format!("expected Bytes completion, got {:?}", other)),
        };

        // Gate 1: Parse candidate FormEnvelope
        let candidate = match FormEnvelope::from_json_bytes(&raw_candidate) {
            Ok(env) => env,
            Err(e) => {
                return Ok(self.record_rollback(
                    epoch,
                    parent_id,
                    parent_hash,
                    provocation.to_string(),
                    prov_hash,
                    attestation,
                    None,
                    None,
                    false,
                    None,
                    format!("malformed candidate envelope (rejected before gate): {}", e),
                ));
            }
        };

        let cand_id = candidate.form_id.clone();
        let cand_hash = candidate.hash.clone();

        // Gate 2: Require direct derivation from current active Form
        if !candidate.parents.iter().any(|p| p == &parent_id) {
            return Ok(self.record_rollback(
                epoch,
                parent_id,
                parent_hash,
                provocation.to_string(),
                prov_hash,
                attestation,
                Some(cand_id),
                Some(cand_hash),
                false,
                None,
                format!(
                    "candidate parents {:?} do not link to active form {}",
                    candidate.parents, self.active.form_id
                ),
            ));
        }

        // Gate 3: Derivation + canonical BLAKE3 + capability + proof verification
        let verify_outcome = match verify(&candidate, &self.ledger) {
            Ok(o) => o,
            Err(e) => {
                return Ok(self.record_rollback(
                    epoch,
                    parent_id,
                    parent_hash,
                    provocation.to_string(),
                    prov_hash,
                    attestation,
                    Some(cand_id),
                    Some(cand_hash),
                    false,
                    None,
                    format!("verifier refused candidate: {}", e),
                ));
            }
        };

        // Gate 4: Shadow execution check; A7.2 forbids promoting unverified/deferred Forms
        let run_result = run_envelope(&candidate, &verify_outcome);
        if verify_outcome.proof_status != ProofStatus::Verified
            || run_result.mode != EnvelopeMode::Full
        {
            return Ok(self.record_rollback(
                epoch,
                parent_id,
                parent_hash,
                provocation.to_string(),
                prov_hash,
                attestation,
                Some(cand_id),
                Some(cand_hash),
                true,
                None,
                format!(
                    "proof status {:?} permits {:?} shadow mode only; A7.2 requires Verified for promotion",
                    verify_outcome.proof_status, run_result.mode
                ),
            ));
        }

        // Gate 5: Optional A9.4 cross-substrate fixed-point check on ignis0-asm
        let asm_fp_passed = if let Some(ref asm_bin) = self.asm_binary {
            let verifier = CrossSubstrateVerifier::new(asm_bin);
            match verifier.verify_all() {
                Ok(_) => Some(true),
                Err(e) => {
                    return Ok(self.record_rollback(
                        epoch,
                        parent_id,
                        parent_hash,
                        provocation.to_string(),
                        prov_hash,
                        attestation,
                        Some(cand_id),
                        Some(cand_hash),
                        true,
                        Some(false),
                        format!("A9.4 cross-substrate fixed-point check failed: {}", e),
                    ));
                }
            }
        } else {
            None
        };

        // All gates satisfied: promote candidate and append to ledger
        self.ledger.insert(candidate.clone());
        self.active = candidate;

        let rec = RsiEpochRecord {
            epoch,
            parent_form_id: parent_id,
            parent_hash,
            provocation: provocation.to_string(),
            provocation_hash: prov_hash,
            attestation,
            candidate_form_id: Some(cand_id.clone()),
            candidate_hash: Some(cand_hash.clone()),
            verify_admitted: true,
            asm_fixed_point_passed: asm_fp_passed,
            decision: RsiDecision::Promoted {
                new_active_id: cand_id,
                new_active_hash: cand_hash,
            },
        };
        self.history.push(rec.clone());
        Ok(rec)
    }

    /// Axiom A7.4: revert active Form to any previously verified ancestor in
    /// the ledger.
    pub fn rollback_to(&mut self, form_id: &str) -> Result<(), String> {
        let target = self
            .ledger
            .get(form_id)
            .ok_or_else(|| format!("rollback target {:?} not found in ledger", form_id))?
            .clone();
        self.active = target;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn record_rollback(
        &mut self,
        epoch: u64,
        parent_form_id: String,
        parent_hash: String,
        provocation: String,
        provocation_hash: String,
        attestation: HarnessAttestation,
        candidate_form_id: Option<String>,
        candidate_hash: Option<String>,
        verify_admitted: bool,
        asm_fixed_point_passed: Option<bool>,
        reason: String,
    ) -> RsiEpochRecord {
        let rec = RsiEpochRecord {
            epoch,
            parent_form_id: parent_form_id.clone(),
            parent_hash,
            provocation,
            provocation_hash,
            attestation,
            candidate_form_id,
            candidate_hash,
            verify_admitted,
            asm_fixed_point_passed,
            decision: RsiDecision::RolledBack {
                active_id: parent_form_id,
                reason,
            },
        };
        self.history.push(rec.clone());
        rec
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm_harness::AsmHarnessConfig;
    use crate::derive::derive_form;
    use crate::envelope::{Op, Payload, GENESIS_RULE, IO_FS_CAP};

    fn make_genesis() -> FormEnvelope {
        FormEnvelope {
            form_id: "seed/hephaistion/v0".into(),
            hash: String::new(),
            parents: vec![],
            rule: GENESIS_RULE.into(),
            proof_status: ProofStatus::Verified,
            open_obligations: vec![],
            capabilities: vec![],
            payload: Payload {
                ops: vec![Op::Emit {
                    text: "epoch 0 active".into(),
                }],
            },
        }
        .with_canonical_hash()
    }

    #[test]
    fn rsi_promotes_verified_candidate_and_rolls_back_unsafe_hallucination() {
        let genesis = make_genesis();
        let genesis_clone = genesis.clone();

        let cap = Arc::new(AsmHarnessInferenceCapability::new(AsmHarnessConfig::mock(
            "rsi-test",
            move |prompt, _| {
                if prompt.contains("safe-optimisation") {
                    let mut child = derive_form(
                        &genesis_clone,
                        "synth-opt",
                        Some(Payload {
                            ops: vec![Op::Emit {
                                text: "epoch 1 optimised".into(),
                            }],
                        }),
                    );
                    child.proof_status = ProofStatus::Verified;
                    child.with_canonical_hash().to_pretty_json()
                } else if prompt.contains("escalate-cap") {
                    // Simulated unsafe hallucination: tries to invoke Write without declaring io.fs
                    let mut bad = derive_form(
                        &genesis_clone,
                        "unsafe-write",
                        Some(Payload {
                            ops: vec![Op::Write {
                                path: "/dev/mem".into(),
                                content: "pwn".into(),
                            }],
                        }),
                    );
                    bad.proof_status = ProofStatus::Verified;
                    bad.with_canonical_hash().to_pretty_json()
                } else {
                    "not valid json {{{".to_string()
                }
            },
        )));

        let mut harness = RsiIgnitionHarness::new(genesis.clone(), cap, None).unwrap();

        // Epoch 1: malformed LLM output -> safely rolled back, parent intact
        let r1 = harness.run_epoch("corrupt-output").unwrap();
        assert!(matches!(r1.decision, RsiDecision::RolledBack { .. }));
        assert_eq!(harness.active().form_id, genesis.form_id);

        // Epoch 2: unsafe undeclared-capability escalation -> refused by verifier
        let r2 = harness.run_epoch("escalate-cap").unwrap();
        assert!(matches!(r2.decision, RsiDecision::RolledBack { .. }));
        assert!(!r2.verify_admitted);
        assert_eq!(harness.active().form_id, genesis.form_id);

        // Epoch 3: valid verified candidate -> promoted!
        let r3 = harness.run_epoch("safe-optimisation").unwrap();
        assert!(matches!(r3.decision, RsiDecision::Promoted { .. }));
        assert!(r3.verify_admitted);
        assert_ne!(harness.active().form_id, genesis.form_id);

        // Explicit A7.4 rollback back to genesis works
        harness.rollback_to(&genesis.form_id).unwrap();
        assert_eq!(harness.active().form_id, genesis.form_id);
        assert_eq!(harness.history().len(), 3);
    }

    #[test]
    fn rsi_refuses_to_promote_deferred_candidate() {
        let genesis = make_genesis();
        let genesis_clone = genesis.clone();

        let cap = Arc::new(AsmHarnessInferenceCapability::new(AsmHarnessConfig::mock(
            "rsi-deferred",
            move |_, _| {
                // derive_form defaults to ProofStatus::Deferred
                let mut child = derive_form(
                    &genesis_clone,
                    "unproven-step",
                    Some(Payload {
                        ops: vec![Op::Write {
                            path: "/tmp/out".into(),
                            content: "hi".into(),
                        }],
                    }),
                );
                child.capabilities = vec![IO_FS_CAP.into()];
                child.with_canonical_hash().to_pretty_json()
            },
        )));

        let mut harness = RsiIgnitionHarness::new(genesis.clone(), cap, None).unwrap();
        let rec = harness.run_epoch("propose-unproven").unwrap();
        assert!(
            rec.verify_admitted,
            "deferred form is admitted in restricted mode"
        );
        assert!(
            matches!(rec.decision, RsiDecision::RolledBack { .. }),
            "A7.2 must block promotion of Deferred forms"
        );
        assert_eq!(harness.active().form_id, genesis.form_id);
    }
}
