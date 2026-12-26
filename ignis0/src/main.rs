//! ignis0 CLI — a thin wrapper around the library.
//!
//! Usage:
//!   ignis0 fixed-point          Run the A9.3 fixed-point check.
//!   ignis0 pretty-print <file>  Parse a .form source file and
//!                               pretty-print the opcode sequence.
//!   ignis0 caps                 Print canonical CapIds for built-in capabilities.
//!   ignis0 verify <file>        Run the envelope verifier; exit 0 if admitted.
//!   ignis0 run <file>           Verify, then execute under the gated mode.
//!   ignis0 explain <file>       Print a structured explanation of verify/run.
//!   ignis0 derive <file> --rule <id> [--out <path>]
//!                               Derive a child envelope from an existing one.
//!   ignis0 version              Print the scaffold version.
//!   ignis0 help                 Print this message.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use ignis0::appliance::{
    compute_reference_gemv, pack_appliance_initrd, pack_asmb, pack_igsb, parse_appliance_initrd,
    AsmbinSpec, SeedBundleSpec,
};
use ignis0::asm_harness::{
    asm_infer_cap_id, AsmHarnessConfig, AsmHarnessInferenceCapability, CrossSubstrateVerifier,
    ASM_INFER_CAP_DESCRIPTOR,
};
use ignis0::attention_experiment::{
    run_allocator_experiment_with_policy, AllocatorPolicy, IndependentCheckVerdict, WorkloadMetrics,
};
use ignis0::capability::{builtin_cap_id, GPU_COMPUTE_CAP_DESCRIPTOR, INFER_CAP_DESCRIPTOR};
use ignis0::derive::derive_form;
use ignis0::envelope::{FormEnvelope, Op, Payload, ProofStatus, GENESIS_RULE};
use ignis0::fixed_point::{FixedPointCheck, FixedPointVerdict};
use ignis0::parser::parse_form_lines;
use ignis0::pretty::pretty_print;
use ignis0::rsi_harness::{RsiDecision, RsiIgnitionHarness};
use ignis0::runner::{run_envelope, EnvelopeMode, OpDecision};
use ignis0::sealer::{
    is_sexp_form_source, pretty_print_sexp_source, seal_kernel_seed, SealerConfig,
};
use ignis0::verify::{verify, Ledger, VerifyError};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("help");

    match cmd {
        "fixed-point" => {
            run_fixed_point();
            ExitCode::SUCCESS
        }
        "pretty-print" => run_pretty_print(&args),
        "seal-seed" => run_seal_seed_cmd(&args),
        "caps" => {
            run_caps();
            ExitCode::SUCCESS
        }
        "asm-verify" => run_asm_verify_cmd(&args),
        "rsi-demo" => run_rsi_demo_cmd(&args),
        "pack-appliance" => run_pack_appliance_cmd(&args),
        "bench-allocator" => run_bench_allocator_cmd(&args),
        "verify" => run_verify_cmd(&args),
        "run" => run_run_cmd(&args),
        "explain" => run_explain_cmd(&args),
        "derive" => run_derive_cmd(&args),
        "version" => {
            println!("ignis0 v{}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            print_help();
            ExitCode::SUCCESS
        }
    }
}

fn print_help() {
    println!(
        "ignis0 — stage-0 IL interpreter scaffold\n\
         \n\
         Usage:\n\
         \n\
             ignis0 fixed-point          Run the A9.3 fixed-point check\n\
             ignis0 pretty-print <file>  Parse and pretty-print a .form file (line or s-exp)\n\
             ignis0 seal-seed [--kernel <dir>] [--budget <n>] [--out-manifest <json>] [--out-igsb <file>]\n\
                                         Compile & round-trip verify all kernel/forms/**/*.form to ISF1\n\
             ignis0 caps                 Print canonical CapIds for built-in capabilities\n\
             ignis0 asm-verify [--asm <bin>]\n\
                                         Run A9.4 cross-substrate check (Rust <-> ignis0-asm)\n\
             ignis0 rsi-demo [--asm <bin>]\n\
                                         Run S-05 budget-bounded gating/rollback RSI demo\n\
             ignis0 pack-appliance --out <initrd> [--weights <file.asmbin>]\n\
                                         Pack sealed ISF1 seed + .asmbin into Multiboot initrd\n\
             ignis0 bench-allocator [--policy-json <file>]\n\
                                         Run S-05 vs FIFO held-out deadline & I6 checker benchmark\n\
         \n\
         Envelope (derivation-gated execution) commands:\n\
         \n\
             ignis0 verify  <file> [--ledger <dir>]\n\
                                         Run verifier; exit 0 if admitted, 1 if refused\n\
             ignis0 run     <file> [--ledger <dir>]\n\
                                         Verify, then execute under the gated mode\n\
             ignis0 explain <file> [--ledger <dir>]\n\
                                         Print a structured reason for verify/run\n\
             ignis0 derive  <file> --rule <id> [--out <path>]\n\
                                         Derive a child envelope from an existing one\n\
         \n\
         Other:\n\
             ignis0 version              Print the scaffold version\n\
             ignis0 help                 Print this message\n\
         \n\
         Capability features (rebuild with --features to enable):\n\
             --features infer   HTTP inference backend (ollama / llama.cpp / vllm)\n\
             --features gpu     wgpu GPU compute shader dispatch\n\
             --features compute both infer + gpu\n\
             (zero-HTTP assembler harness Synthesis/infer-asm/v1 is always available)\n\
         \n\
         See ../kernel/IGNITION-BOOTSTRAP.md and ../docs/BARE-METAL-ASM-HARNESS.md."
    );
}

/// Print the canonical CapIds for built-in capabilities.
///
/// These hashes are stable; they are the values that IL code must push
/// before INVOKE n to reach a built-in capability backend. The hash is
/// derived from the descriptor string, so it cannot change without
/// bumping the descriptor and all Forms that reference the old hash.
fn run_caps() {
    let infer_id = builtin_cap_id(INFER_CAP_DESCRIPTOR);
    let asm_infer_id = asm_infer_cap_id();
    let gpu_id = builtin_cap_id(GPU_COMPUTE_CAP_DESCRIPTOR);

    println!("ignis0 built-in capability IDs");
    println!();
    println!(
        "  Synthesis/infer/v1      descriptor = {:?}",
        std::str::from_utf8(INFER_CAP_DESCRIPTOR).unwrap_or("(non-utf8)")
    );
    println!(
        "                          cap_id     = {}",
        infer_id.short()
    );
    println!();
    println!(
        "  Synthesis/infer-asm/v1  descriptor = {:?}",
        std::str::from_utf8(ASM_INFER_CAP_DESCRIPTOR).unwrap_or("(non-utf8)")
    );
    println!(
        "                          cap_id     = {}",
        asm_infer_id.short()
    );
    println!();
    println!(
        "  Compute/gpu/v1          descriptor = {:?}",
        std::str::from_utf8(GPU_COMPUTE_CAP_DESCRIPTOR).unwrap_or("(non-utf8)")
    );
    println!("                          cap_id     = {}", gpu_id.short());
    println!();
    println!("IL usage (inference — HTTP or zero-HTTP assembler harness, INVOKE 2):");
    println!("  PUSH <prompt_hash>   ; Hash of a Bytes/v1 substance");
    println!("  PUSH <params_hash>   ; Hash of InferParams/v1 or BOTTOM");
    println!(
        "  PUSH {}  ; infer_cap_id (or {} for infer-asm)",
        infer_id.short(),
        asm_infer_id.short()
    );
    println!("  INVOKE 2");
    println!();
    println!("IL usage (GPU compute, INVOKE 3):");
    println!("  PUSH <shader_hash>   ; Hash of a Bytes/v1 substance (WGSL source)");
    println!("  PUSH <input_hash>    ; Hash of a Bytes/v1 substance (input bytes)");
    println!("  PUSH <output_size>   ; Nat — output buffer size in bytes");
    println!("  PUSH {}  ; gpu_cap_id (above)", gpu_id.short());
    println!("  INVOKE 3");
}

fn run_pretty_print(args: &[String]) -> ExitCode {
    let path = match args.get(2) {
        Some(p) => p,
        None => {
            eprintln!("Usage: ignis0 pretty-print <file>");
            eprintln!("       Supports both line-oriented and s-expression .form files.");
            return ExitCode::from(2);
        }
    };

    let source = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error reading {}: {}", path, e);
            return ExitCode::from(1);
        }
    };

    if is_sexp_form_source(&source) {
        match pretty_print_sexp_source(&source) {
            Ok(rendered) => {
                println!("; pretty-printed (s-exp) from: {}", path);
                println!();
                print!("{}", rendered);
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("s-exp parse/compile error in {}: {}", path, e);
                ExitCode::from(1)
            }
        }
    } else {
        match parse_form_lines(&source) {
            Ok(code) => {
                println!("; pretty-printed from: {}", path);
                println!("; {} opcode(s)", code.len());
                println!();
                print!("{}", pretty_print(&code));
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("parse error in {}: {}", path, e);
                ExitCode::from(1)
            }
        }
    }
}

fn default_kernel_dir() -> PathBuf {
    let candidate = PathBuf::from("../kernel");
    if candidate.join("manifest.json").exists() {
        candidate
    } else {
        PathBuf::from("kernel")
    }
}

fn run_seal_seed_cmd(args: &[String]) -> ExitCode {
    let mut kernel_dir: Option<PathBuf> = None;
    let mut out_manifest: Option<PathBuf> = None;
    let mut out_igsb: Option<PathBuf> = None;
    let mut cfg = SealerConfig::default();

    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--kernel" => {
                let Some(p) = args.get(i + 1) else {
                    eprintln!("seal-seed: --kernel requires a directory path");
                    return ExitCode::from(2);
                };
                kernel_dir = Some(PathBuf::from(p));
                i += 2;
            }
            "--budget" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("seal-seed: --budget requires a u128 integer");
                    return ExitCode::from(2);
                };
                match v.parse::<u128>() {
                    Ok(n) => cfg.substrate_budget = n,
                    Err(_) => {
                        eprintln!("seal-seed: invalid --budget integer {:?}", v);
                        return ExitCode::from(2);
                    }
                }
                i += 2;
            }
            "--out-manifest" => {
                let Some(p) = args.get(i + 1) else {
                    eprintln!("seal-seed: --out-manifest requires a file path");
                    return ExitCode::from(2);
                };
                out_manifest = Some(PathBuf::from(p));
                i += 2;
            }
            "--out-igsb" => {
                let Some(p) = args.get(i + 1) else {
                    eprintln!("seal-seed: --out-igsb requires a file path");
                    return ExitCode::from(2);
                };
                out_igsb = Some(PathBuf::from(p));
                i += 2;
            }
            other => {
                eprintln!("seal-seed: unrecognised argument {:?}", other);
                eprintln!(
                    "Usage: ignis0 seal-seed [--kernel <dir>] [--budget <n>] [--out-manifest <json>] [--out-igsb <file>]"
                );
                return ExitCode::from(2);
            }
        }
    }

    let kdir = kernel_dir.unwrap_or_else(default_kernel_dir);
    let bundle = match seal_kernel_seed(&kdir, &cfg) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("seal-seed: FAIL — {}", e);
            return ExitCode::from(1);
        }
    };

    if let Some(ref path) = out_manifest {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    eprintln!("seal-seed: cannot create {}: {}", parent.display(), e);
                    return ExitCode::from(2);
                }
            }
        }
        let json = match serde_json::to_string_pretty(&bundle.report) {
            Ok(j) => j,
            Err(e) => {
                eprintln!("seal-seed: JSON encode error: {}", e);
                return ExitCode::from(1);
            }
        };
        if let Err(e) = std::fs::write(path, json.as_bytes()) {
            eprintln!("seal-seed: cannot write {}: {}", path.display(), e);
            return ExitCode::from(2);
        }
    }

    if let Some(ref path) = out_igsb {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    eprintln!("seal-seed: cannot create {}: {}", parent.display(), e);
                    return ExitCode::from(2);
                }
            }
        }
        let entry_index = bundle
            .artifacts
            .iter()
            .position(|a| a.source_rel_path == "forms/S-01-ignite.form" && a.name == "ignite")
            .unwrap_or(0) as u32;
        let spec = SeedBundleSpec {
            forms: bundle
                .artifacts
                .iter()
                .map(|a| a.wire_bytes.clone())
                .collect(),
            entry_index,
            canonical_input: 0,
            expected_output: None,
        };
        let igsb = match pack_igsb(&spec) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("seal-seed: IGSB pack error: {}", e);
                return ExitCode::from(1);
            }
        };
        if let Err(e) = std::fs::write(path, &igsb) {
            eprintln!("seal-seed: cannot write {}: {}", path.display(), e);
            return ExitCode::from(2);
        }
    }

    let r = &bundle.report;
    println!("seal-seed: PASS (all kernel Forms compiled & round-trip verified to ISF1)");
    println!("  kernel_dir         = {}", kdir.display());
    println!("  form_files         = {}", r.kernel_files);
    println!("  forms_sealed       = {}", r.total_forms);
    println!("  opcodes_lowered    = {}", r.total_opcodes);
    println!("  wire_bytes_total   = {}", r.total_wire_bytes);
    println!("  immediates_resolved = {}", r.resolved_immediates.len());
    println!(
        "  IGNITED_FORM_HASH  = {}",
        short_hash(&r.ignited_form_hash)
    );
    println!(
        "  PROOF_CHECKER_HASH = {}",
        short_hash(&r.proof_checker_hash)
    );
    println!(
        "  trie_store_digest  = {}",
        short_hash(&r.trie_store_digest)
    );
    println!("  seed_merkle_root   = {}", short_hash(&r.seed_merkle_root));
    if let Some(ref p) = out_manifest {
        println!("  wrote_manifest     = {}", p.display());
    }
    if let Some(ref p) = out_igsb {
        println!("  wrote_igsb         = {}", p.display());
    }
    ExitCode::SUCCESS
}

fn run_fixed_point() {
    let mut check = FixedPointCheck::new();
    let verdict = check.run();

    match verdict {
        FixedPointVerdict::Pass {
            direct,
            indirect_1,
            indirect_2,
            indirect_1_max_depth,
            indirect_2_max_depth,
        } => {
            println!("fixed-point: PASS");
            println!("  direct     = {:?}", direct);
            println!(
                "  indirect_1 = {:?} (max frame depth {})",
                indirect_1, indirect_1_max_depth
            );
            println!(
                "  indirect_2 = {:?} (max frame depth {})",
                indirect_2, indirect_2_max_depth
            );
            println!("\nA9.3 necessary condition holds. ignis0 is faithful to");
            println!("the IL on the canonical case across all three levels.");
        }
        FixedPointVerdict::Incomplete {
            direct,
            indirect_1_status,
            indirect_2_status,
        } => {
            println!("fixed-point: INCOMPLETE (scaffold)");
            println!("  direct            = {:?}", direct);
            println!("  indirect_1 status = {}", indirect_1_status);
            println!("  indirect_2 status = {}", indirect_2_status);
            println!("\nThe direct case passed but one or both indirect levels did not");
            println!("produce a comparable result. Post-v0.2.3 this path should not fire;");
            println!("if it does, treat it as an ignis0 bug. A9.3 requires all three");
            println!("levels to agree before ignition may proceed.");
            std::process::exit(2);
        }
        FixedPointVerdict::DirectFailed(msg) => {
            eprintln!("fixed-point: FAIL (direct case)");
            eprintln!("  {}", msg);
            eprintln!("\nThis is an ignis0 bug. A correct stage-0 must pass the direct case.");
            std::process::exit(1);
        }
        FixedPointVerdict::Disagreed {
            direct,
            indirect,
            level,
        } => {
            eprintln!("fixed-point: FAIL (level {} disagrees with direct)", level);
            eprintln!("  direct   = {:?}", direct);
            eprintln!("  indirect = {:?}", indirect);
            eprintln!("\nignis0 is not faithful to the IL on the canonical case.");
            eprintln!("Ignition must halt per A9.3.");
            std::process::exit(1);
        }
    }
}

// ── Assembler harness & proof-gated RSI commands ─────────────────────

fn parse_optional_asm_flag(args: &[String], subcommand: &str) -> Result<Option<PathBuf>, ExitCode> {
    let mut asm_path: Option<PathBuf> = None;
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--asm" => {
                let Some(p) = args.get(i + 1) else {
                    eprintln!("ignis0 {}: --asm requires a path", subcommand);
                    return Err(ExitCode::from(2));
                };
                asm_path = Some(PathBuf::from(p));
                i += 2;
            }
            other => {
                eprintln!("ignis0 {}: unrecognised argument {:?}", subcommand, other);
                return Err(ExitCode::from(2));
            }
        }
    }
    Ok(asm_path)
}

fn default_asm_binary_path() -> PathBuf {
    let candidate = PathBuf::from("../ignis0-asm/build/ignis0-asm");
    if candidate.exists() {
        candidate
    } else {
        PathBuf::from("ignis0-asm/build/ignis0-asm")
    }
}

fn run_asm_verify_cmd(args: &[String]) -> ExitCode {
    let asm_path = match parse_optional_asm_flag(args, "asm-verify") {
        Ok(Some(p)) => p,
        Ok(None) => default_asm_binary_path(),
        Err(code) => return code,
    };

    let verifier = CrossSubstrateVerifier::new(&asm_path);
    match verifier.verify_all() {
        Ok(report) => {
            println!("asm-verify: PASS (A9.4 cross-substrate agreement)");
            println!("  asm_binary     = {}", report.asm_binary);
            println!(
                "  asm_blake3     = {}",
                short_hash(&report.asm_binary_blake3)
            );
            println!("  asm_info       = {}", report.asm_info_line);
            println!("  blake3_test    = {}", report.blake3_selftest_line);
            println!("  simd_selftest  = {}", report.simd_selftest_line);
            println!(
                "  A9.3 parity    = Nat({}) (depths 1, {}, {})",
                report.a9_3_direct_nat, report.a9_3_indirect_1_depth, report.a9_3_indirect_2_depth
            );
            println!(
                "  wire diff tests = {} passed (Rust ignis0 == x86-64 ignis0-asm)",
                report.differential_cases_passed
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("asm-verify: FAIL — {}", e);
            eprintln!(
                "hint: build the pure x86-64 substrate first via `make -C ../ignis0-asm all`"
            );
            ExitCode::from(1)
        }
    }
}

fn run_rsi_demo_cmd(args: &[String]) -> ExitCode {
    let asm_opt = match parse_optional_asm_flag(args, "rsi-demo") {
        Ok(p) => p.or_else(|| {
            let def = default_asm_binary_path();
            if def.exists() {
                Some(def)
            } else {
                None
            }
        }),
        Err(code) => return code,
    };

    let genesis = FormEnvelope {
        form_id: "seed/hephaistion/v0".into(),
        hash: String::new(),
        parents: vec![],
        rule: GENESIS_RULE.into(),
        proof_status: ProofStatus::Verified,
        open_obligations: vec![],
        capabilities: vec![],
        payload: Payload {
            ops: vec![Op::Emit {
                text: "hephaistion v0 active".into(),
            }],
        },
    }
    .with_canonical_hash();

    let (mode_label, asm_cfg, budget_override) = if let Some(cfg) = AsmHarnessConfig::from_env() {
        ("live-llm (from env)", cfg, None)
    } else {
        let genesis_for_mock = genesis.clone();
        let cfg = AsmHarnessConfig::mock("scripted-mock", move |prompt, _| {
            if prompt.contains("unsafe-cap-escalation") {
                let mut bad = derive_form(
                    &genesis_for_mock,
                    "hallucinated-write",
                    Some(Payload {
                        ops: vec![Op::Write {
                            path: "/dev/mem".into(),
                            content: "unsafe".into(),
                        }],
                    }),
                );
                bad.proof_status = ProofStatus::Verified;
                bad.with_canonical_hash().to_pretty_json()
            } else if prompt.contains("open-obligations") {
                let mut unproved = derive_form(
                    &genesis_for_mock,
                    "premature-verified",
                    Some(Payload {
                        ops: vec![Op::Emit {
                            text: "claims verified while obligations remain open".into(),
                        }],
                    }),
                );
                unproved.proof_status = ProofStatus::Verified;
                unproved.open_obligations = vec!["I6: budget conservation".into()];
                unproved.with_canonical_hash().to_pretty_json()
            } else {
                let mut good = derive_form(
                    &genesis_for_mock,
                    "opt-attention-v1",
                    Some(Payload {
                        ops: vec![Op::Emit {
                            text: "hephaistion v1: verified gating + S-05 budget active".into(),
                        }],
                    }),
                );
                good.proof_status = ProofStatus::Verified;
                good.with_canonical_hash().to_pretty_json()
            }
        });
        (
            "scripted-mock (gating & budget mechanics; see `ignis0 bench-allocator` for held-out workload metrics)",
            cfg,
            Some((70u64, 30u64)),
        )
    };

    let asm_cap = Arc::new(AsmHarnessInferenceCapability::new(asm_cfg));

    let mut harness = match RsiIgnitionHarness::new(genesis, asm_cap, asm_opt) {
        Ok(h) => match budget_override {
            Some((total, per_epoch)) => h.with_budget(total, per_epoch),
            None => h,
        },
        Err(e) => {
            eprintln!("rsi-demo: init failed: {}", e);
            return ExitCode::from(1);
        }
    };

    println!(
        "rsi-demo: starting from {} (mode={}, root_budget={})",
        harness.active().form_id,
        mode_label,
        harness.attention_pool().initial_budget()
    );

    for prov in [
        "unsafe-cap-escalation: attempt raw write without cap",
        "open-obligations: claim Verified while I6 obligation remains open",
        "verified-opt: promote clean candidate under strict verifier + A9.4 check",
        "over-budget-epoch: exceed fixed S-05 root budget",
    ] {
        match harness.run_epoch(prov) {
            Ok(rec) => {
                let transport = rec
                    .attestation
                    .as_ref()
                    .map(|a| a.transport_kind.as_str())
                    .unwrap_or("none (trapped before invoke)");
                println!(
                    "  epoch {}: transport={} verified={} asm_fp={:?} budget=split:{} spent:{} rem:{} i6_ok={}",
                    rec.epoch,
                    transport,
                    rec.verify_admitted,
                    rec.asm_fixed_point_passed,
                    rec.epoch_budget_split,
                    rec.epoch_budget_spent,
                    rec.root_budget_remaining,
                    rec.i6_conserved
                );
                match &rec.decision {
                    RsiDecision::Promoted {
                        new_active_id,
                        new_active_hash,
                    } => {
                        println!(
                            "    -> PROMOTED  {} ({})",
                            new_active_id,
                            short_hash(new_active_hash)
                        );
                    }
                    RsiDecision::RolledBack { active_id, reason } => {
                        println!("    -> ROLLED BACK (active={}) — {}", active_id, reason);
                    }
                }
            }
            Err(e) => {
                eprintln!("rsi-demo: epoch failed: {}", e);
                return ExitCode::from(1);
            }
        }
    }

    println!(
        "rsi-demo: PASS (active={}, spent={}/{}, i6_conserved={}, store_digest={})",
        harness.active().form_id,
        harness.attention_pool().spent(),
        harness.attention_pool().initial_budget(),
        harness.attention_pool().is_i6_conserved(),
        harness.store_digest().short()
    );
    ExitCode::SUCCESS
}

fn run_pack_appliance_cmd(args: &[String]) -> ExitCode {
    let mut out_path: Option<PathBuf> = None;
    let mut weights_path: Option<PathBuf> = None;
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                let Some(p) = args.get(i + 1) else {
                    eprintln!("pack-appliance: --out requires a file path");
                    return ExitCode::from(2);
                };
                out_path = Some(PathBuf::from(p));
                i += 2;
            }
            "--weights" => {
                let Some(p) = args.get(i + 1) else {
                    eprintln!("pack-appliance: --weights requires an .asmbin file path");
                    return ExitCode::from(2);
                };
                weights_path = Some(PathBuf::from(p));
                i += 2;
            }
            other => {
                eprintln!("pack-appliance: unrecognised argument {:?}", other);
                return ExitCode::from(2);
            }
        }
    }

    let Some(out_path) = out_path else {
        eprintln!("Usage: ignis0 pack-appliance --out <initrd> [--weights <file.asmbin>]");
        return ExitCode::from(2);
    };

    let seed_spec = SeedBundleSpec::canonical_a9_3();
    let seed_bytes = match pack_igsb(&seed_spec) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("pack-appliance: seed pack error: {}", e);
            return ExitCode::from(1);
        }
    };

    let (weights_bytes, ref_gemv) = match weights_path {
        Some(ref wp) => match std::fs::read(wp) {
            Ok(b) => (b, None),
            Err(e) => {
                eprintln!("pack-appliance: cannot read {}: {}", wp.display(), e);
                return ExitCode::from(2);
            }
        },
        None => {
            let micro = AsmbinSpec::micro_q8_v2();
            let gemv = compute_reference_gemv(&micro, 43);
            match pack_asmb(&micro) {
                Ok(b) => (b, Some(gemv)),
                Err(e) => {
                    eprintln!("pack-appliance: micro weights pack error: {}", e);
                    return ExitCode::from(1);
                }
            }
        }
    };

    let initrd = match pack_appliance_initrd(Some(&seed_bytes), Some(&weights_bytes)) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("pack-appliance: {}", e);
            return ExitCode::from(1);
        }
    };

    let parsed = match parse_appliance_initrd(&initrd) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("pack-appliance: self-verify failed: {}", e);
            return ExitCode::from(1);
        }
    };

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                eprintln!("pack-appliance: cannot create parent dir: {}", e);
                return ExitCode::from(2);
            }
        }
    }
    if let Err(e) = std::fs::write(&out_path, &initrd) {
        eprintln!("pack-appliance: cannot write {}: {}", out_path.display(), e);
        return ExitCode::from(2);
    }

    println!("pack-appliance: wrote {}", out_path.display());
    println!("  total_bytes    = {}", parsed.total_bytes);
    println!("  initrd_blake3  = {}", short_hash(&parsed.initrd_blake3));
    if let (Some(n), Some(ref h)) = (parsed.seed_forms, &parsed.seed_blake3) {
        println!(
            "  seed (IGSB v1) = {} ISF1 Forms (blake3={})",
            n,
            short_hash(h)
        );
    }
    if let (Some(ref m), Some(v), Some(d), Some(voc), Some(ref h)) = (
        &parsed.weights_model,
        parsed.weights_version,
        parsed.weights_dim,
        parsed.weights_vocab,
        &parsed.weights_blake3,
    ) {
        println!(
            "  weights (ASMB) = {} v{} dim={} vocab={} (blake3={})",
            m,
            v,
            d,
            voc,
            short_hash(h)
        );
    }
    if let Some((tok, score)) = ref_gemv {
        println!(
            "  ref Q8 GEMV    = seed_tok=43 -> argmax_tok={} score={}",
            tok, score
        );
    }
    ExitCode::SUCCESS
}

fn print_metrics_row(label: &str, m: &WorkloadMetrics, max_mem: u64) {
    let pct = (m.completed_on_time as f64 / m.total_tasks.max(1) as f64) * 100.0;
    println!(
        "  {:<26} on_time={:>2}/{:<2} ({:>5.1}%)  late={:<2}  dissolved={:<2}  wasted={:<3}  mem={}/{}  i6_err={}  trace={}",
        label,
        m.completed_on_time,
        m.total_tasks,
        pct,
        m.completed_late,
        m.dissolved_infeasible,
        m.wasted_compute,
        m.peak_memory,
        max_mem,
        m.i6_violations,
        short_hash(&m.trace_blake3),
    );
}

fn run_bench_allocator_cmd(args: &[String]) -> ExitCode {
    let mut policy_override: Option<(String, AllocatorPolicy)> = None;
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--policy-json" => {
                let Some(path) = args.get(i + 1) else {
                    eprintln!("bench-allocator: --policy-json requires a file path");
                    return ExitCode::from(2);
                };
                let bytes = match std::fs::read(path) {
                    Ok(b) => b,
                    Err(e) => {
                        eprintln!("bench-allocator: cannot read {}: {}", path, e);
                        return ExitCode::from(2);
                    }
                };
                let policy: AllocatorPolicy = match serde_json::from_slice(&bytes) {
                    Ok(p) => p,
                    Err(e) => {
                        eprintln!("bench-allocator: invalid policy JSON in {}: {}", path, e);
                        return ExitCode::from(2);
                    }
                };
                policy_override = Some((format!("external-json ({})", path), policy));
                i += 2;
            }
            other => {
                eprintln!("bench-allocator: unrecognised argument {:?}", other);
                eprintln!("Usage: ignis0 bench-allocator [--policy-json <file>]");
                return ExitCode::from(2);
            }
        }
    }

    let report = run_allocator_experiment_with_policy(policy_override);
    let max_mem = report.limits.max_memory;

    println!("bench-allocator: S-05 vs Fixed FIFO controlled experiment");
    println!(
        "  limits         = compute_budget={} ticks, max_memory={} slots, max_quantum={}",
        report.limits.total_compute_budget, report.limits.max_memory, report.limits.max_quantum
    );
    println!("  proposer       = {}", report.proposer_mode);
    println!();
    println!(
        "[1] Train queue ({} tasks, seed 0x16155EED0001):",
        report.train_queue_len
    );
    print_metrics_row("fixed-fifo (baseline)", &report.fixed_fifo_train, max_mem);
    print_metrics_row("ignissynth-s05 (EDF)", &report.s05_default_train, max_mem);
    println!();
    println!("[2] Independent I6/I7 conservation checker (no self-certified labels trusted):");
    match &report.cheat_verdict {
        IndependentCheckVerdict::Rejected { reason } => {
            println!("  negative-control (cheat-mint) -> REJECTED: {}", reason);
        }
        IndependentCheckVerdict::Verified { .. } => {
            eprintln!("  ERROR: negative-control unexpectedly verified!");
            return ExitCode::from(1);
        }
    }
    match &report.candidate_verdict {
        IndependentCheckVerdict::Verified {
            fuzz_trials,
            total_steps_checked,
            i6_violations,
            memory_violations,
            i7_replay_exact,
        } => {
            println!(
                "  candidate ({}) -> VERIFIED (fuzz_trials={}, steps={}, i6_err={}, mem_err={}, i7_replay_exact={})",
                report.candidate_policy.name,
                fuzz_trials,
                total_steps_checked,
                i6_violations,
                memory_violations,
                i7_replay_exact
            );
        }
        IndependentCheckVerdict::Rejected { reason } => {
            println!(
                "  candidate ({}) -> REJECTED: {}",
                report.candidate_policy.name, reason
            );
        }
    }
    println!();
    println!(
        "[3] Held-out queue ({} unseen tasks, seed 0x16155EED0002, identical limits):",
        report.heldout_queue_len
    );
    print_metrics_row("fixed-fifo (baseline)", &report.fixed_fifo_heldout, max_mem);
    print_metrics_row("ignissynth-s05 (EDF)", &report.s05_default_heldout, max_mem);
    if let Some(ref cand) = report.candidate_heldout {
        print_metrics_row(&report.candidate_policy.name, cand, max_mem);
        let delta_vs_fifo =
            cand.completed_on_time as isize - report.fixed_fifo_heldout.completed_on_time as isize;
        let delta_vs_s05 =
            cand.completed_on_time as isize - report.s05_default_heldout.completed_on_time as isize;
        println!();
        println!(
            "  held-out delta: {:+} on-time tasks vs fixed-fifo, {:+} vs s05-default (I6 violations = {})",
            delta_vs_fifo, delta_vs_s05, cand.i6_violations
        );
    } else {
        println!("  candidate was NOT promoted to held-out evaluation (rejected by checker).");
    }

    ExitCode::SUCCESS
}

// ── Envelope commands ────────────────────────────────────────────────

/// Pull the positional file argument and the optional `--ledger <dir>`
/// flag out of an argv slice that looks like:
///     ignis0 <subcommand> <file> [--ledger <dir>]
/// Returns the file path and the resolved ledger directory.
fn parse_file_and_ledger(args: &[String], subcommand: &str) -> Option<(PathBuf, PathBuf)> {
    let path = args.get(2)?.clone();
    let mut ledger_dir: Option<PathBuf> = None;

    let mut i = 3;
    while i < args.len() {
        match args[i].as_str() {
            "--ledger" => {
                let dir = args.get(i + 1).cloned()?;
                ledger_dir = Some(PathBuf::from(dir));
                i += 2;
            }
            other => {
                eprintln!("ignis0 {}: unrecognised argument {:?}", subcommand, other);
                return None;
            }
        }
    }

    let path = PathBuf::from(path);
    // Default ledger: the directory containing the input file. This
    // makes single-directory demos work without explicit flags.
    let resolved_ledger = match ledger_dir {
        Some(d) => d,
        None => path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    Some((path, resolved_ledger))
}

/// Shared preamble for `verify` / `run` / `explain`: parse argv, load
/// envelope + ledger, and return an `ExitCode::from(2)` on usage or
/// I/O failure so the caller can early-return.
///
/// The ledger is read-only here: if the envelope lives inside the
/// ledger dir, `load_from_dir` already picked it up; otherwise it does
/// not need to be present (the verifier's parent-lookup is against
/// predecessors, not the form itself).
fn envelope_preamble(
    args: &[String],
    subcommand: &'static str,
) -> Result<(PathBuf, FormEnvelope, Ledger), ExitCode> {
    let Some((path, ledger_dir)) = parse_file_and_ledger(args, subcommand) else {
        eprintln!("Usage: ignis0 {} <file> [--ledger <dir>]", subcommand);
        return Err(ExitCode::from(2));
    };
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{}: cannot read {}: {}", subcommand, path.display(), e);
            return Err(ExitCode::from(2));
        }
    };
    let env = match FormEnvelope::from_json_bytes(&bytes) {
        Ok(env) => env,
        Err(e) => {
            eprintln!("{}: cannot parse {}: {}", subcommand, path.display(), e);
            return Err(ExitCode::from(2));
        }
    };
    let ledger = match Ledger::load_from_dir(&ledger_dir) {
        Ok(l) => l,
        Err(e) => {
            eprintln!(
                "{}: cannot load ledger from {}: {}",
                subcommand,
                ledger_dir.display(),
                e
            );
            return Err(ExitCode::from(2));
        }
    };
    Ok((path, env, ledger))
}

fn run_verify_cmd(args: &[String]) -> ExitCode {
    let (_path, env, ledger) = match envelope_preamble(args, "verify") {
        Ok(t) => t,
        Err(code) => return code,
    };
    match verify(&env, &ledger) {
        Ok(out) => {
            println!("verify: ADMIT  ({})", proof_status_label(out.proof_status));
            for w in &out.warnings {
                println!("  warning: {}", w);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("verify: REFUSE — {}", e);
            ExitCode::from(1)
        }
    }
}

fn run_run_cmd(args: &[String]) -> ExitCode {
    let (_path, env, ledger) = match envelope_preamble(args, "run") {
        Ok(t) => t,
        Err(code) => return code,
    };
    let outcome = match verify(&env, &ledger) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("run: REFUSED at gate — {}", e);
            return ExitCode::from(1);
        }
    };
    let result = run_envelope(&env, &outcome);
    println!("run: mode={}", result.mode.label());
    for (i, decision) in result.decisions.iter().enumerate() {
        match decision {
            OpDecision::Executed { effect } => println!("  [{}] EXEC      {}", i, effect),
            OpDecision::SkippedRestricted { op_name } => {
                println!(
                    "  [{}] SKIP-R    {} (restricted mode: side-effect denied)",
                    i, op_name
                )
            }
            OpDecision::Denied => println!("  [{}] DENIED   (mode == denied)", i),
        }
    }
    println!(
        "run: {} executed, {} skipped (restricted), {} denied",
        result.executed_count(),
        result.skipped_count(),
        result.denied_count()
    );
    if matches!(result.mode, EnvelopeMode::Denied) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn run_explain_cmd(args: &[String]) -> ExitCode {
    let (path, env, ledger) = match envelope_preamble(args, "explain") {
        Ok(t) => t,
        Err(code) => return code,
    };
    println!("explain: {}", path.display());
    println!("  form_id        = {}", env.form_id);
    println!("  hash (claim)   = {}", short_hash(&env.hash));
    let canonical = env.compute_canonical_hash();
    println!("  hash (canonical) = {}", short_hash(&canonical));
    println!("  parents        = {:?}", env.parents);
    println!("  rule           = {}", env.rule);
    println!("  proof_status   = {:?}", env.proof_status);
    println!("  open_obligations = {:?}", env.open_obligations);
    println!("  capabilities   = {:?}", env.capabilities);
    println!("  payload ops    = {}", env.payload.ops.len());
    println!();
    match verify(&env, &ledger) {
        Ok(out) => {
            println!("verdict: ADMIT under proof_status={:?}", out.proof_status);
            if !out.warnings.is_empty() {
                println!("warnings:");
                for w in &out.warnings {
                    println!("  - {}", w);
                }
            }
            // Also print what the runner would do.
            let mode = EnvelopeMode::for_status(out.proof_status);
            println!("runner mode (chosen from proof_status): {}", mode.label());
            if matches!(mode, EnvelopeMode::Restricted) {
                let restricted_ops: Vec<_> = env
                    .payload
                    .ops
                    .iter()
                    .filter(|op| !op.is_observable_only())
                    .collect();
                if !restricted_ops.is_empty() {
                    println!(
                        "  note: {} op(s) require side effects and would be skipped in restricted mode",
                        restricted_ops.len()
                    );
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("verdict: REFUSE");
            println!("reason ({}):", classify(&e));
            println!("  {}", e);
            println!();
            println!("structured fields:");
            print_structured(&e);
            ExitCode::from(1)
        }
    }
}

fn run_derive_cmd(args: &[String]) -> ExitCode {
    // Expected: ignis0 derive <input> --rule <rule_id> [--out <path>]
    let input = match args.get(2) {
        Some(p) => PathBuf::from(p),
        None => {
            eprintln!("Usage: ignis0 derive <input> --rule <rule_id> [--out <path>]");
            return ExitCode::from(2);
        }
    };
    let mut rule: Option<String> = None;
    let mut out: Option<PathBuf> = None;
    let mut i = 3;
    while i < args.len() {
        match args[i].as_str() {
            "--rule" => {
                rule = args.get(i + 1).cloned();
                i += 2;
            }
            "--out" => {
                out = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                eprintln!("derive: unrecognised argument {:?}", other);
                return ExitCode::from(2);
            }
        }
    }
    let Some(rule) = rule else {
        eprintln!("derive: --rule <id> is required");
        return ExitCode::from(2);
    };
    if rule == ignis0::envelope::GENESIS_RULE {
        eprintln!(
            "derive: --rule {:?} is reserved for top-level forms with no parents",
            rule
        );
        return ExitCode::from(2);
    }
    let bytes = match std::fs::read(&input) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("derive: cannot read {}: {}", input.display(), e);
            return ExitCode::from(2);
        }
    };
    let parent = match FormEnvelope::from_json_bytes(&bytes) {
        Ok(env) => env,
        Err(e) => {
            eprintln!("derive: cannot parse parent: {}", e);
            return ExitCode::from(2);
        }
    };
    let child = derive_form(&parent, &rule, None);
    let json = child.to_pretty_json();
    match out {
        Some(p) => {
            if let Err(e) = std::fs::write(&p, json.as_bytes()) {
                eprintln!("derive: cannot write {}: {}", p.display(), e);
                return ExitCode::from(2);
            }
            println!("derive: wrote {}", p.display());
            println!("  child form_id = {}", child.form_id);
            println!("  child hash    = {}", short_hash(&child.hash));
            println!("  proof_status  = {:?} (default)", child.proof_status);
        }
        None => {
            // Stream the new envelope to stdout.
            println!("{}", json);
        }
    }
    ExitCode::SUCCESS
}

// ── Explain helpers ──────────────────────────────────────────────────

fn classify(e: &VerifyError) -> &'static str {
    match e {
        VerifyError::HashMismatch { .. } => "hash mismatch",
        // Distinguished so the `explain` header matches the
        // structured-field `kind` on both the orphan (no parents,
        // non-genesis rule) and missing-parent (ledger lookup
        // failed) paths.
        VerifyError::MissingParent { .. } => "missing parent",
        VerifyError::OrphanForm { .. } => "orphan form",
        VerifyError::GenesisWithParents { .. } => "genesis with parents",
        VerifyError::InvalidProofStatus => "invalid proof state",
        VerifyError::UndeclaredCapability { .. } => "undeclared capability",
        VerifyError::CapabilityEscalation { .. } => "capability escalation",
        VerifyError::UnresolvedObligations { .. } => "unresolved obligations",
    }
}

fn print_structured(e: &VerifyError) {
    match e {
        VerifyError::HashMismatch { expected, actual } => {
            println!("  kind     = hash_mismatch");
            println!("  expected = {}", expected);
            println!("  actual   = {}", actual);
        }
        VerifyError::MissingParent { parent } => {
            println!("  kind     = missing_parent");
            println!("  parent   = {}", parent);
        }
        VerifyError::OrphanForm { rule } => {
            println!("  kind     = orphan_form");
            println!("  rule     = {}", rule);
            println!("  hint     = use rule == \"genesis\" with parents == []");
        }
        VerifyError::GenesisWithParents { parents } => {
            println!("  kind     = genesis_with_parents");
            println!("  parents  = {:?}", parents);
            println!("  hint     = genesis forms must have parents == []");
        }
        VerifyError::InvalidProofStatus => {
            println!("  kind     = invalid_proof_status");
            println!("  hint     = the proof checker refused this form; do not run");
        }
        VerifyError::UndeclaredCapability {
            op_index,
            op_name,
            required,
            declared,
        } => {
            println!("  kind     = undeclared_capability");
            println!("  op_index = {}", op_index);
            println!("  op_name  = {}", op_name);
            println!("  required = {}", required);
            println!("  declared = {:?}", declared);
        }
        VerifyError::CapabilityEscalation {
            capability,
            parent_capabilities,
        } => {
            println!("  kind       = capability_escalation");
            println!("  capability = {}", capability);
            println!("  parents    = {:?}", parent_capabilities);
            println!("  hint       = A2/I2 forbids derived forms from minting new capabilities");
        }
        VerifyError::UnresolvedObligations { obligations } => {
            println!("  kind     = unresolved_obligations");
            println!("  count    = {}", obligations.len());
            for (i, o) in obligations.iter().enumerate() {
                println!("  obligation[{}] = {}", i, o);
            }
        }
    }
}

fn short_hash(h: &str) -> String {
    if h.len() <= 16 {
        h.to_string()
    } else {
        format!("{}…{}", &h[..8], &h[h.len() - 4..])
    }
}

/// Friendly one-line label for the proof-status → execution-mode
/// mapping, used in the `verify` command's admit line.
fn proof_status_label(status: ProofStatus) -> &'static str {
    match status {
        ProofStatus::Verified => "verified → full execution",
        ProofStatus::Deferred => "deferred → restricted execution",
        ProofStatus::Invalid => "invalid → execution denied",
    }
}
