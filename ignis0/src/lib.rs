//! ignis0 — stage-0 IL interpreter for IgnisSynth.
//!
//! This crate implements the contract in
//! `../../kernel/IGNITION-BOOTSTRAP.md` against the IL specified
//! in `../../kernel/IL.md`.
//!
//! It is the external ignition substrate named by axiom A9. It
//! is not part of IgnisSynth; it is the software IgnisSynth runs
//! on top of, analogous to a CPU for an ordinary program.

pub mod appliance;
pub mod asm_harness;
pub mod attention_experiment;
pub mod capability;
pub mod derive;
pub mod envelope;
pub mod exec;
pub mod fixed_point;
pub mod opcode;
pub mod parser;
pub mod pretty;
pub mod registry;
pub mod rsi_harness;
pub mod runner;
pub mod sealer;
pub mod store;
pub mod value;
pub mod verify;
pub mod wire;

pub use appliance::{
    compute_reference_gemv, pack_appliance_initrd, pack_asmb, pack_igsb, parse_appliance_initrd,
    verify_appliance_on_asm, ApplianceError, AsmbinSpec, ParsedAppliance, SeedBundleSpec,
    MAGIC_ASMB, MAGIC_IGRD, MAGIC_IGSB,
};
pub use asm_harness::{
    asm_infer_cap_id, AsmHarnessConfig, AsmHarnessError, AsmHarnessInferenceCapability,
    AsmTransport, CrossSubstrateReport, CrossSubstrateVerifier, HarnessAttestation,
    ASM_INFER_CAP_DESCRIPTOR,
};
pub use attention_experiment::{
    generate_task_queue, run_allocator_experiment, run_allocator_experiment_with_policy,
    simulate_policy, AllocatorPolicy, AttentionPool, ExperimentReport, IndependentCheckVerdict,
    IndependentConservationChecker, ResourceLimits, TaskSpec, WorkloadMetrics,
};
pub use capability::{
    builtin_cap_id, CapabilityInvoker, CapabilityRegistry, GpuComputeConfig, InferenceConfig,
    GPU_COMPUTE_CAP_DESCRIPTOR, INFER_CAP_DESCRIPTOR,
};
pub use derive::derive_form;
pub use envelope::{
    EnvelopeParseError, FormEnvelope, Op, Payload, ProofStatus, GENESIS_RULE, INFER_REMOTE_CAP,
    IO_FS_CAP,
};
pub use exec::{ExecState, ExecVerdict, Frame, Interpreter};
pub use fixed_point::{FixedPointCheck, FixedPointVerdict};
pub use opcode::Opcode;
pub use parser::{parse_form_lines, ParseError};
pub use pretty::{opcode_to_line, pretty_print, pretty_print_with_header};
pub use registry::{FormRegistry, LoadedForm};
pub use rsi_harness::{RsiDecision, RsiEpochRecord, RsiIgnitionHarness};
pub use runner::{
    run_envelope, run_envelope_with_mode, EnvelopeMode, EnvelopeRunResult, OpDecision,
};
pub use sealer::{
    compile_sexp_form, is_sexp_form_source, parse_sexp, parse_sexp_forms, pretty_print_sexp_source,
    seal_kernel_seed, ParsedSexpForm, SealedFormArtifact, SealedFormSummary, SealedSeedBundle,
    SealedSeedReport, SealerConfig, SealerError, Sexp,
};
pub use store::{Store, SubstanceStore, TrieStore};
pub use value::{Hash, SubstanceHash, TrapKind, Value};
// Note: the `verify` function lives at `ignis0::verify::verify`. We do
// not re-export it at the crate root because the identifier would
// collide with the module name. Other items from the module are safe
// to re-export.
pub use verify::{verify_strict, Ledger, LedgerLoadError, VerifyError, VerifyOutcome};
pub use wire::{decode_form, encode_form, Form, WireError};
