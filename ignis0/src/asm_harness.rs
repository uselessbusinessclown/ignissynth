//! Pure-assembly / bare-metal LLM harness backend and A9.4 cross-substrate
//! verification for `ignis0`.
//!
//! This module connects IgnisSynth's stage-0 IL substrate to zero-OS /
//! zero-HTTP pure-assembly inference harnesses (such as `alesha-pro/llm.asm`
//! or `ignis0-asm`'s bare-metal Multiboot 1 kernel) without requiring a
//! POSIX HTTP server, TCP stack, or external Rust crates.
//!
//! Two components live here:
//!
//! 1. [`AsmHarnessInferenceCapability`] (`ignis0/capability/Synthesis/infer-asm/v1`):
//!    A `CapabilityInvoker` that uses the exact same IL stack protocol as
//!    `Synthesis/infer/v1` (`PUSH prompt_hash; PUSH params_hash; PUSH cap_id;
//!    INVOKE 2`) but dispatches to a deterministic local static-ELF assembly
//!    binary (`llm.asm` `asm-llm`), a raw stdin/stdout assembly harness, a
//!    COM1 / QEMU serial bare-metal appliance, or a deterministic mock.
//!    Every invocation emits a [`HarnessAttestation`] capturing the BLAKE3
//!    hashes of the harness binary, weights (if local), prompt, and output
//!    to uphold `A0.4` (causal sufficiency) and `I7` (determinism).
//!
//! 2. [`CrossSubstrateVerifier`]:
//!    Operationalizes **Axiom A9.4** (stage-0 substrate replaceability) by
//!    encoding canonical `ISF1` wire Forms in Rust (`wire::encode_form`),
//!    streaming the exact wire bytes to an external `ignis0-asm` binary
//!    (`ignis0/asm-x86_64`), and asserting bit-exact agreement on outputs
//!    and call-frame depths across both independent stage-0 substrates.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::capability::{builtin_cap_id, CapabilityInvoker};
use crate::exec::{ExecState, ExecVerdict, Interpreter};
use crate::fixed_point::{FixedPointCheck, FixedPointVerdict};
use crate::opcode::Opcode;
use crate::registry::FormRegistry;
use crate::store::{Store, SubstanceStore};
use crate::value::{Hash, TrapKind, Value};
use crate::wire::{encode_form, Form as WireForm};

/// Canonical descriptor for the zero-HTTP assembler harness inference
/// capability. Distinct from `INFER_CAP_DESCRIPTOR` (`Synthesis/infer/v1`)
/// so existing Forms and CapIds remain ABI-stable.
pub const ASM_INFER_CAP_DESCRIPTOR: &[u8] = b"ignis0/capability/Synthesis/infer-asm/v1";

/// Return the canonical BLAKE3 CapId for `Synthesis/infer-asm/v1`.
pub fn asm_infer_cap_id() -> Hash {
    builtin_cap_id(ASM_INFER_CAP_DESCRIPTOR)
}

/// Deterministic in-process callback type for `AsmTransport::DeterministicMock`.
pub type MockResponder = Arc<dyn Fn(&str, u32) -> String + Send + Sync>;

/// Transport layer used by [`AsmHarnessInferenceCapability`].
pub enum AsmTransport {
    /// Directly invoke `alesha-pro/llm.asm`'s zero-dependency static x86-64
    /// assembly binary (`build/asm-llm -m <model.asmbin> -p <prompt> -n <n> -t <t>`).
    LlmAsmCli {
        binary_path: PathBuf,
        model_path: PathBuf,
        threads: u32,
        extra_args: Vec<String>,
    },
    /// Pipe prompt bytes directly into a static assembly harness over raw
    /// `stdin`/`stdout` (zero HTTP, zero JSON-RPC framing).
    Subprocess {
        binary_path: PathBuf,
        args: Vec<String>,
    },
    /// Talk to a bootable bare-metal assembly appliance (such as
    /// `llm.asm/02-baremetal-os` or `ignis0-baremetal.elf`) over a raw
    /// character device / COM1 UART / QEMU serial FIFO.
    SerialDevice {
        device_path: PathBuf,
        /// Line prefix or sentinel marking the end of a response turn.
        stop_sentinel: String,
    },
    /// Deterministic in-process responder for reproducible testing and CI.
    DeterministicMock {
        label: String,
        responder: MockResponder,
    },
}

impl std::fmt::Debug for AsmTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AsmTransport::LlmAsmCli {
                binary_path,
                model_path,
                threads,
                ..
            } => f
                .debug_struct("LlmAsmCli")
                .field("binary_path", binary_path)
                .field("model_path", model_path)
                .field("threads", threads)
                .finish(),
            AsmTransport::Subprocess { binary_path, args } => f
                .debug_struct("Subprocess")
                .field("binary_path", binary_path)
                .field("args", args)
                .finish(),
            AsmTransport::SerialDevice {
                device_path,
                stop_sentinel,
            } => f
                .debug_struct("SerialDevice")
                .field("device_path", device_path)
                .field("stop_sentinel", stop_sentinel)
                .finish(),
            AsmTransport::DeterministicMock { label, .. } => f
                .debug_struct("DeterministicMock")
                .field("label", label)
                .finish(),
        }
    }
}

/// Configuration for [`AsmHarnessInferenceCapability`].
#[derive(Debug)]
pub struct AsmHarnessConfig {
    pub transport: AsmTransport,
    pub max_tokens: u32,
    /// When true (the IgnisSynth I7 default), reject non-zero sampling
    /// temperatures in `InferParams/v1` so every inference call stays
    /// bit-exact deterministic.
    pub enforce_determinism: bool,
}

impl AsmHarnessConfig {
    /// Build a deterministic mock harness config (useful for tests,
    /// offline demos, and CI).
    pub fn mock<F>(label: impl Into<String>, responder: F) -> Self
    where
        F: Fn(&str, u32) -> String + Send + Sync + 'static,
    {
        Self {
            transport: AsmTransport::DeterministicMock {
                label: label.into(),
                responder: Arc::new(responder),
            },
            max_tokens: 512,
            enforce_determinism: true,
        }
    }

    /// Build a config from environment variables if configured:
    ///
    /// - `IGNIS0_ASM_LLM_BIN` + `IGNIS0_ASM_MODEL` → `AsmTransport::LlmAsmCli`
    /// - `IGNIS0_ASM_SERIAL` → `AsmTransport::SerialDevice`
    /// - `IGNIS0_ASM_THREADS` (default 4)
    /// - `IGNIS0_ASM_MAX_TOKENS` (default 512)
    pub fn from_env() -> Option<Self> {
        let max_tokens = std::env::var("IGNIS0_ASM_MAX_TOKENS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(512);
        let threads = std::env::var("IGNIS0_ASM_THREADS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(4);

        if let (Ok(bin), Ok(model)) = (
            std::env::var("IGNIS0_ASM_LLM_BIN"),
            std::env::var("IGNIS0_ASM_MODEL"),
        ) {
            return Some(Self {
                transport: AsmTransport::LlmAsmCli {
                    binary_path: PathBuf::from(bin),
                    model_path: PathBuf::from(model),
                    threads,
                    extra_args: vec![],
                },
                max_tokens,
                enforce_determinism: true,
            });
        }

        if let Ok(serial) = std::env::var("IGNIS0_ASM_SERIAL") {
            let sentinel = std::env::var("IGNIS0_ASM_STOP_SENTINEL")
                .unwrap_or_else(|_| "ignis0-bm>".to_string());
            return Some(Self {
                transport: AsmTransport::SerialDevice {
                    device_path: PathBuf::from(serial),
                    stop_sentinel: sentinel,
                },
                max_tokens,
                enforce_determinism: true,
            });
        }

        None
    }
}

/// Causal provenance receipt recorded for every assembler-harness inference
/// invocation (`A0.4` + `I7`).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct HarnessAttestation {
    pub transport_kind: String,
    /// BLAKE3 hex digest of the assembly harness binary (or transport URI).
    pub binary_hash: String,
    /// BLAKE3 hex digest of the quantized `.asmbin` weights when local.
    pub weights_hash: Option<String>,
    /// Hex digest of the sealed `Bytes/v1` prompt substance.
    pub prompt_hash: String,
    /// Hex digest of the sealed `Bytes/v1` completion substance.
    pub output_hash: String,
    pub max_tokens: u32,
    pub deterministic: bool,
}

/// Zero-HTTP, pure-assembly / bare-metal inference capability.
pub struct AsmHarnessInferenceCapability {
    pub config: AsmHarnessConfig,
    attestations: Mutex<Vec<HarnessAttestation>>,
}

impl AsmHarnessInferenceCapability {
    pub fn new(config: AsmHarnessConfig) -> Self {
        Self {
            config,
            attestations: Mutex::new(Vec::new()),
        }
    }

    /// Return a snapshot of all recorded causal attestations.
    pub fn attestations(&self) -> Vec<HarnessAttestation> {
        self.attestations
            .lock()
            .expect("attestation lock poisoned")
            .clone()
    }

    /// Return the most recent attestation, if any.
    pub fn last_attestation(&self) -> Option<HarnessAttestation> {
        self.attestations
            .lock()
            .expect("attestation lock poisoned")
            .last()
            .cloned()
    }

    fn execute_transport(&self, prompt: &str, max_tokens: u32) -> Result<String, String> {
        match &self.config.transport {
            AsmTransport::LlmAsmCli {
                binary_path,
                model_path,
                threads,
                extra_args,
            } => {
                let mut cmd = Command::new(binary_path);
                cmd.arg("-m")
                    .arg(model_path)
                    .arg("-p")
                    .arg(prompt)
                    .arg("-n")
                    .arg(max_tokens.to_string())
                    .arg("-t")
                    .arg(threads.to_string());
                for a in extra_args {
                    cmd.arg(a);
                }
                let out = cmd
                    .output()
                    .map_err(|e| format!("failed to spawn asm-llm {:?}: {}", binary_path, e))?;
                if !out.status.success() {
                    return Err(format!(
                        "asm-llm exited with {}: {}",
                        out.status,
                        String::from_utf8_lossy(&out.stderr)
                    ));
                }
                String::from_utf8(out.stdout).map_err(|e| format!("asm-llm non-utf8 output: {}", e))
            }
            AsmTransport::Subprocess { binary_path, args } => {
                let mut child = Command::new(binary_path)
                    .args(args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| format!("failed to spawn {:?}: {}", binary_path, e))?;
                if let Some(mut stdin) = child.stdin.take() {
                    stdin
                        .write_all(prompt.as_bytes())
                        .map_err(|e| format!("stdin write error: {}", e))?;
                }
                let out = child
                    .wait_with_output()
                    .map_err(|e| format!("subprocess wait error: {}", e))?;
                if !out.status.success() {
                    return Err(format!(
                        "asm subprocess exited with {}: {}",
                        out.status,
                        String::from_utf8_lossy(&out.stderr)
                    ));
                }
                String::from_utf8(out.stdout)
                    .map_err(|e| format!("subprocess non-utf8 output: {}", e))
            }
            AsmTransport::SerialDevice {
                device_path,
                stop_sentinel,
            } => {
                let mut dev = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(device_path)
                    .map_err(|e| format!("open serial {:?}: {}", device_path, e))?;
                dev.write_all(prompt.as_bytes())
                    .and_then(|_| dev.write_all(b"\n"))
                    .and_then(|_| dev.flush())
                    .map_err(|e| format!("write serial {:?}: {}", device_path, e))?;

                let mut reader = BufReader::new(dev);
                let mut acc = String::new();
                let mut line = String::new();
                loop {
                    line.clear();
                    let n = reader
                        .read_line(&mut line)
                        .map_err(|e| format!("read serial {:?}: {}", device_path, e))?;
                    if n == 0 {
                        break;
                    }
                    if !stop_sentinel.is_empty() && line.trim_end().ends_with(stop_sentinel) {
                        break;
                    }
                    acc.push_str(&line);
                    if acc.len() > 1024 * 1024 {
                        return Err("serial response exceeded 1 MiB safety cap".into());
                    }
                }
                Ok(acc)
            }
            AsmTransport::DeterministicMock { responder, .. } => Ok(responder(prompt, max_tokens)),
        }
    }

    fn build_attestation(
        &self,
        prompt_hash: Hash,
        output_hash: Hash,
        max_tokens: u32,
        deterministic: bool,
    ) -> HarnessAttestation {
        let (transport_kind, binary_hash, weights_hash) = match &self.config.transport {
            AsmTransport::LlmAsmCli {
                binary_path,
                model_path,
                ..
            } => (
                "llm.asm-cli".to_string(),
                hash_file_or_label(binary_path),
                Some(hash_file_or_label(model_path)),
            ),
            AsmTransport::Subprocess { binary_path, .. } => (
                "asm-subprocess".to_string(),
                hash_file_or_label(binary_path),
                None,
            ),
            AsmTransport::SerialDevice { device_path, .. } => (
                "baremetal-serial".to_string(),
                format!("serial:{}", device_path.display()),
                None,
            ),
            AsmTransport::DeterministicMock { label, .. } => (
                "deterministic-mock".to_string(),
                format!("mock:{}", label),
                None,
            ),
        };

        HarnessAttestation {
            transport_kind,
            binary_hash,
            weights_hash,
            prompt_hash: hex_hash(&prompt_hash),
            output_hash: hex_hash(&output_hash),
            max_tokens,
            deterministic,
        }
    }
}

impl CapabilityInvoker for AsmHarnessInferenceCapability {
    fn name(&self) -> &str {
        "Synthesis/infer-asm/v1"
    }

    fn invoke(
        &self,
        _cap_id: Hash,
        args: Vec<Value>,
        store: &mut dyn Store,
    ) -> Result<Value, TrapKind> {
        if args.is_empty() {
            return Err(TrapKind::EType(
                "Synthesis/infer-asm: expected at least 1 arg (prompt_hash)".into(),
            ));
        }

        let prompt_hash = args[0].as_hash()?;
        let prompt_bytes = match store.read(&prompt_hash)? {
            Value::Bytes(b) => b,
            other => {
                return Err(TrapKind::EType(format!(
                    "Synthesis/infer-asm: prompt must be Bytes, got {:?}",
                    other
                )))
            }
        };
        let prompt = std::str::from_utf8(&prompt_bytes).map_err(|e| {
            TrapKind::EType(format!(
                "Synthesis/infer-asm: prompt not valid UTF-8: {}",
                e
            ))
        })?;

        // Decode optional InferParams/v1 (same layout as Synthesis/infer/v1).
        let (max_tokens, temp_milli) = if args.len() >= 2 {
            let ph = args[1].as_hash().unwrap_or(Hash::BOTTOM);
            if ph == Hash::BOTTOM {
                (self.config.max_tokens, 0u32)
            } else {
                match store.read(&ph) {
                    Ok(Value::Bytes(b)) if b.len() >= 22 => {
                        let mt = u32::from_be_bytes([b[14], b[15], b[16], b[17]]);
                        let temp_raw = u32::from_be_bytes([b[18], b[19], b[20], b[21]]);
                        (mt, temp_raw)
                    }
                    _ => (self.config.max_tokens, 0u32),
                }
            }
        } else {
            (self.config.max_tokens, 0u32)
        };

        if self.config.enforce_determinism && temp_milli != 0 {
            return Err(TrapKind::EType(format!(
                "Synthesis/infer-asm: non-zero temperature ({}) violates I7 determinism",
                temp_milli as f32 / 1000.0
            )));
        }

        let completion = self
            .execute_transport(prompt, max_tokens)
            .map_err(|e| TrapKind::EType(format!("Synthesis/infer-asm: transport error: {}", e)))?;

        let result_hash = store.seal("Bytes/v1", Value::Bytes(completion.into_bytes()));
        let att = self.build_attestation(prompt_hash, result_hash, max_tokens, temp_milli == 0);
        self.attestations
            .lock()
            .expect("attestation lock poisoned")
            .push(att);

        Ok(Value::Hash(result_hash))
    }
}

// ── A9.4 Cross-Substrate Verification (Rust ignis0 ↔ Pure x86-64 ignis0-asm) ─

/// Errors returned by [`CrossSubstrateVerifier`].
#[derive(Debug, Error)]
pub enum AsmHarnessError {
    #[error("asm binary not found at {0}")]
    BinaryNotFound(PathBuf),
    #[error("failed to execute asm binary: {0}")]
    ExecFailed(String),
    #[error("unexpected asm output: {0}")]
    UnexpectedOutput(String),
    #[error("A9.4 cross-substrate divergence on {case}: rust={rust_out}, asm={asm_out}")]
    SubstrateDivergence {
        case: String,
        rust_out: String,
        asm_out: String,
    },
}

/// Summary report produced by [`CrossSubstrateVerifier::verify_all`].
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct CrossSubstrateReport {
    pub asm_binary: String,
    pub asm_binary_blake3: String,
    pub asm_info_line: String,
    #[serde(default)]
    pub blake3_selftest_line: String,
    pub simd_selftest_line: String,
    pub a9_3_direct_nat: u128,
    pub a9_3_indirect_1_depth: usize,
    pub a9_3_indirect_2_depth: usize,
    pub differential_cases_passed: usize,
}

/// Verifies byte-for-byte behavioral equivalence between Rust `ignis0` and
/// the pure x86-64 assembly substrate `ignis0-asm` over live `ISF1` wire bytes
/// (Axiom A9.4).
pub struct CrossSubstrateVerifier {
    asm_binary: PathBuf,
}

impl CrossSubstrateVerifier {
    pub fn new(asm_binary: impl Into<PathBuf>) -> Self {
        Self {
            asm_binary: asm_binary.into(),
        }
    }

    /// Encode a slice of `ISF1` wire forms into the `--exec-chain` binary
    /// framing: `[u32_le count] [u32_le len_0][bytes_0] ...`.
    pub fn encode_chain_bundle(forms: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(forms.len() as u32).to_le_bytes());
        for f in forms {
            out.extend_from_slice(&(f.len() as u32).to_le_bytes());
            out.extend_from_slice(f);
        }
        out
    }

    /// Run `ignis0-asm --exec-chain <input_nat>` on a Rust-encoded wire bundle
    /// and return its trimmed stdout line (and exit status).
    pub fn run_asm_chain(
        &self,
        forms: &[Vec<u8>],
        input_nat: u64,
    ) -> Result<(bool, String), AsmHarnessError> {
        let bundle = Self::encode_chain_bundle(forms);
        let mut child = Command::new(&self.asm_binary)
            .arg("--exec-chain")
            .arg(input_nat.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| AsmHarnessError::ExecFailed(e.to_string()))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(&bundle)
                .map_err(|e| AsmHarnessError::ExecFailed(e.to_string()))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| AsmHarnessError::ExecFailed(e.to_string()))?;
        let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok((out.status.success(), line))
    }

    /// Run the complete A9.4 cross-substrate verification suite:
    ///
    /// 1. `--info`, `--blake3-selftest`, and `--simd-selftest` on `ignis0-asm`
    /// 2. `--fixed-point` standalone check on `ignis0-asm`
    /// 3. Rust `FixedPointCheck` vs live Rust-encoded `ISF1` chains piped into
    ///    `ignis0-asm --exec-chain 42` for direct, indirect_1, indirect_2
    /// 4. Differential wire tests (looping countdown via `JMPZ`/`SUB`,
    ///    `CALLI` indirect call, `SELFHASH`/`EQ`/`ASSERT`, `EUnderflow` trap
    ///    parity, and cryptographic tampered-wire BLAKE3 rejection)
    pub fn verify_all(&self) -> Result<CrossSubstrateReport, AsmHarnessError> {
        if !self.asm_binary.exists() {
            return Err(AsmHarnessError::BinaryNotFound(self.asm_binary.clone()));
        }

        let asm_binary_blake3 = hash_file_or_label(&self.asm_binary);

        // 1. --info
        let info_out = Command::new(&self.asm_binary)
            .arg("--info")
            .output()
            .map_err(|e| AsmHarnessError::ExecFailed(e.to_string()))?;
        if !info_out.status.success() {
            return Err(AsmHarnessError::ExecFailed("--info exited non-zero".into()));
        }
        let asm_info_line = String::from_utf8_lossy(&info_out.stdout).trim().to_string();

        // 2a. --blake3-selftest
        let b3_out = Command::new(&self.asm_binary)
            .arg("--blake3-selftest")
            .output()
            .map_err(|e| AsmHarnessError::ExecFailed(e.to_string()))?;
        let blake3_selftest_line = String::from_utf8_lossy(&b3_out.stdout).trim().to_string();
        if !b3_out.status.success() || !blake3_selftest_line.contains("PASS") {
            return Err(AsmHarnessError::UnexpectedOutput(format!(
                "--blake3-selftest failed: {}",
                blake3_selftest_line
            )));
        }

        // 2b. --simd-selftest
        let simd_out = Command::new(&self.asm_binary)
            .arg("--simd-selftest")
            .output()
            .map_err(|e| AsmHarnessError::ExecFailed(e.to_string()))?;
        if !simd_out.status.success() {
            return Err(AsmHarnessError::ExecFailed(
                "--simd-selftest exited non-zero".into(),
            ));
        }
        let simd_selftest_line = String::from_utf8_lossy(&simd_out.stdout).trim().to_string();

        // 3. Standalone --fixed-point
        let fp_out = Command::new(&self.asm_binary)
            .arg("--fixed-point")
            .output()
            .map_err(|e| AsmHarnessError::ExecFailed(e.to_string()))?;
        let fp_text = String::from_utf8_lossy(&fp_out.stdout).to_string();
        if !fp_out.status.success() || !fp_text.contains("fixed-point: PASS") {
            return Err(AsmHarnessError::UnexpectedOutput(fp_text));
        }

        // 4. Rust A9.3 fixed-point check
        let mut rust_fp = FixedPointCheck::new();
        let (rust_direct, rust_d1, rust_d2) = match rust_fp.run() {
            FixedPointVerdict::Pass {
                direct: Value::Nat(n),
                indirect_1_max_depth,
                indirect_2_max_depth,
                ..
            } => (n, indirect_1_max_depth, indirect_2_max_depth),
            other => {
                return Err(AsmHarnessError::UnexpectedOutput(format!(
                    "Rust FixedPointCheck did not pass: {:?}",
                    other
                )))
            }
        };

        // 5. Build live ISF1 wire Forms in Rust and verify exact parity in ignis0-asm
        let f_wire = WireForm {
            type_tag: "Form/v1".into(),
            arity: 1,
            locals_n: 1,
            declared_caps: vec![],
            declared_traps: vec![TrapKind::EType("Nat".into())],
            code: FixedPointCheck::build_F(),
        };
        let f_bytes = encode_form(&f_wire).expect("F encodes");
        let f_hash = Hash::of(&f_bytes[..f_bytes.len() - 32]);

        let s07_l1_wire = WireForm {
            type_tag: "Form/v1".into(),
            arity: 1,
            locals_n: 1,
            declared_caps: vec![],
            declared_traps: vec![TrapKind::EType("Nat".into())],
            code: vec![
                Opcode::Store(0),
                Opcode::Load(0),
                Opcode::Call { form: f_hash, n: 1 },
                Opcode::Ret,
            ],
        };
        let s07_l1_bytes = encode_form(&s07_l1_wire).expect("S07_L1 encodes");
        let s07_l1_hash = Hash::of(&s07_l1_bytes[..s07_l1_bytes.len() - 32]);

        let s07_l2_wire = WireForm {
            type_tag: "Form/v1".into(),
            arity: 1,
            locals_n: 1,
            declared_caps: vec![],
            declared_traps: vec![TrapKind::EType("Nat".into())],
            code: vec![
                Opcode::Store(0),
                Opcode::Load(0),
                Opcode::Call {
                    form: s07_l1_hash,
                    n: 1,
                },
                Opcode::Ret,
            ],
        };
        let s07_l2_bytes = encode_form(&s07_l2_wire).expect("S07_L2 encodes");

        let (ok0, out0) = self.run_asm_chain(std::slice::from_ref(&f_bytes), 42)?;
        let exp0 = format!("OK Nat({}) depth=1", rust_direct);
        if !ok0 || out0 != exp0 {
            return Err(AsmHarnessError::SubstrateDivergence {
                case: "A9.3 direct".into(),
                rust_out: exp0,
                asm_out: out0,
            });
        }

        let (ok1, out1) = self.run_asm_chain(&[f_bytes.clone(), s07_l1_bytes.clone()], 42)?;
        let exp1 = format!("OK Nat({}) depth={}", rust_direct, rust_d1);
        if !ok1 || out1 != exp1 {
            return Err(AsmHarnessError::SubstrateDivergence {
                case: "A9.3 indirect_1".into(),
                rust_out: exp1,
                asm_out: out1,
            });
        }

        let (ok2, out2) = self.run_asm_chain(&[f_bytes.clone(), s07_l1_bytes, s07_l2_bytes], 42)?;
        let exp2 = format!("OK Nat({}) depth={}", rust_direct, rust_d2);
        if !ok2 || out2 != exp2 {
            return Err(AsmHarnessError::SubstrateDivergence {
                case: "A9.3 indirect_2".into(),
                rust_out: exp2,
                asm_out: out2,
            });
        }

        // 6. Differential test A: sum(1..=n) loop using STORE, LOAD, LT, JMPZ, ADD, SUB, JMP
        //    locals[0] = n, locals[1] = acc
        //    0: STORE 0         ; n = input
        //    1: PUSH 0
        //    2: STORE 1         ; acc = 0
        //    3: PUSH 0          ; loop header: check 0 < n
        //    4: LOAD 0
        //    5: LT              ; 0 < n
        //    6: JMPZ +9         ; if !(0 < n) -> pc = 7 + 9 = 16 (done)
        //    7: LOAD 1
        //    8: LOAD 0
        //    9: ADD
        //   10: STORE 1         ; acc += n
        //   11: LOAD 0
        //   12: PUSH 1
        //   13: SUB
        //   14: STORE 0         ; n -= 1
        //   15: JMP -13         ; pc = 16 - 13 = 3 (loop header)
        //   16: LOAD 1
        //   17: RET
        let sum_form = WireForm {
            type_tag: "Form/v1".into(),
            arity: 1,
            locals_n: 2,
            declared_caps: vec![],
            declared_traps: vec![],
            code: vec![
                Opcode::Store(0),
                Opcode::Push(Value::Nat(0)),
                Opcode::Store(1),
                Opcode::Push(Value::Nat(0)),
                Opcode::Load(0),
                Opcode::Lt,
                Opcode::Jmpz(9),
                Opcode::Load(1),
                Opcode::Load(0),
                Opcode::Add,
                Opcode::Store(1),
                Opcode::Load(0),
                Opcode::Push(Value::Nat(1)),
                Opcode::Sub,
                Opcode::Store(0),
                Opcode::Jmp(-13),
                Opcode::Load(1),
                Opcode::Ret,
            ],
        };
        self.assert_differential_match("sum_1_to_10", &[sum_form], 10)?;

        // 7. Differential test B: CALLI dynamic dispatch (PUSH f_hash; CALLI 1; RET)
        let calli_form = WireForm {
            type_tag: "Form/v1".into(),
            arity: 1,
            locals_n: 1,
            declared_caps: vec![],
            declared_traps: vec![],
            code: vec![
                Opcode::Store(0),
                Opcode::Load(0),
                Opcode::Push(Value::Hash(f_hash)),
                Opcode::CallI { n: 1 },
                Opcode::Ret,
            ],
        };
        self.assert_differential_match("calli_indirect_f", &[f_wire, calli_form], 99)?;

        // 8. Differential test C: EUnderflow trap parity (0 - 1 traps code 2 in both)
        let underflow_form = WireForm {
            type_tag: "Form/v1".into(),
            arity: 1,
            locals_n: 0,
            declared_caps: vec![],
            declared_traps: vec![TrapKind::EUnderflow],
            code: vec![Opcode::Push(Value::Nat(1)), Opcode::Sub, Opcode::Ret],
        };
        self.assert_differential_trap("sub_underflow_trap", &[underflow_form], 0, 2)?;

        // 9. Differential test D: SELFHASH + EQ + ASSERT parity
        let selfhash_form = WireForm {
            type_tag: "Form/v1".into(),
            arity: 1,
            locals_n: 1,
            declared_caps: vec![],
            declared_traps: vec![TrapKind::EAssert],
            code: vec![
                Opcode::Store(0),
                Opcode::SelfHash,
                Opcode::SelfHash,
                Opcode::Eq,
                Opcode::Assert,
                Opcode::Load(0),
                Opcode::Push(Value::Nat(7)),
                Opcode::Add,
                Opcode::Ret,
            ],
        };
        self.assert_differential_match("selfhash_eq_assert", &[selfhash_form], 35)?;

        // 10. Differential test E: tampered ISF1 BLAKE3 trailing hash must be rejected
        let mut tampered_f = f_bytes.clone();
        let last_idx = tampered_f.len() - 1;
        tampered_f[last_idx] ^= 0x01;
        let (tamper_ok, tamper_out) = self.run_asm_chain(&[tampered_f], 42)?;
        if tamper_ok || !tamper_out.contains("invalid_isf1_wire") {
            return Err(AsmHarnessError::SubstrateDivergence {
                case: "tampered_blake3_wire_rejected".into(),
                rust_out: "Err(WireError::BadFormHash)".into(),
                asm_out: format!("ok={} out={:?}", tamper_ok, tamper_out),
            });
        }

        Ok(CrossSubstrateReport {
            asm_binary: self.asm_binary.display().to_string(),
            asm_binary_blake3,
            asm_info_line,
            blake3_selftest_line,
            simd_selftest_line,
            a9_3_direct_nat: rust_direct,
            a9_3_indirect_1_depth: rust_d1,
            a9_3_indirect_2_depth: rust_d2,
            differential_cases_passed: 8,
        })
    }

    fn assert_differential_match(
        &self,
        case: &str,
        forms: &[WireForm],
        input: u64,
    ) -> Result<(), AsmHarnessError> {
        let mut encoded = Vec::with_capacity(forms.len());
        let mut reg = FormRegistry::new();
        let mut entry_hash = Hash::BOTTOM;
        for (idx, wf) in forms.iter().enumerate() {
            let bytes = encode_form(wf).expect("wire form encodes");
            entry_hash = reg
                .register_wire(&format!("{}_{}", case, idx), &bytes)
                .expect("wire form registers under canonical form_hash");
            encoded.push(bytes);
        }

        // Execute in Rust ignis0
        let loaded = reg.get(&entry_hash).expect("entry registered").clone();
        let mut store = SubstanceStore::new();
        let mut state = ExecState::new(
            entry_hash,
            loaded.code,
            loaded.locals_n,
            vec![Value::Nat(input as u128)],
        );
        let mut interp = Interpreter::new(&mut store).with_registry(&reg);
        let rust_str = match interp.run(&mut state, 65536) {
            ExecVerdict::Returned(Value::Nat(n)) => format!("OK Nat({})", n),
            ExecVerdict::Returned(Value::Bool(b)) => format!("OK Bool({})", b),
            other => format!("RUST_OTHER({:?})", other),
        };

        // Execute in pure x86-64 ignis0-asm
        let (ok, asm_line) = self.run_asm_chain(&encoded, input)?;
        if !ok || !asm_line.starts_with(&rust_str) {
            return Err(AsmHarnessError::SubstrateDivergence {
                case: case.to_string(),
                rust_out: rust_str,
                asm_out: asm_line,
            });
        }
        Ok(())
    }

    fn assert_differential_trap(
        &self,
        case: &str,
        forms: &[WireForm],
        input: u64,
        expected_trap_code: u8,
    ) -> Result<(), AsmHarnessError> {
        let mut encoded = Vec::with_capacity(forms.len());
        let mut reg = FormRegistry::new();
        let mut entry_hash = Hash::BOTTOM;
        for (idx, wf) in forms.iter().enumerate() {
            let bytes = encode_form(wf).expect("wire form encodes");
            entry_hash = reg
                .register_wire(&format!("{}_{}", case, idx), &bytes)
                .expect("wire form registers");
            encoded.push(bytes);
        }

        let loaded = reg.get(&entry_hash).expect("entry registered").clone();
        let mut store = SubstanceStore::new();
        let mut state = ExecState::new(
            entry_hash,
            loaded.code,
            loaded.locals_n,
            vec![Value::Nat(input as u128)],
        );
        let mut interp = Interpreter::new(&mut store).with_registry(&reg);
        let rust_trapped = matches!(
            interp.run(&mut state, 65536),
            ExecVerdict::Trapped(TrapKind::EUnderflow)
        );
        if !rust_trapped {
            return Err(AsmHarnessError::UnexpectedOutput(format!(
                "Rust ignis0 did not trap EUnderflow on {}",
                case
            )));
        }

        let (ok, asm_line) = self.run_asm_chain(&encoded, input)?;
        let expected_prefix = format!("TRAP {}", expected_trap_code);
        if ok || !asm_line.starts_with(&expected_prefix) {
            return Err(AsmHarnessError::SubstrateDivergence {
                case: case.to_string(),
                rust_out: expected_prefix,
                asm_out: asm_line,
            });
        }
        Ok(())
    }
}

fn hash_file_or_label(path: &Path) -> String {
    match File::open(path) {
        Ok(mut f) => {
            let mut hasher = blake3::Hasher::new();
            let mut buf = [0u8; 8192];
            loop {
                match f.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        hasher.update(&buf[..n]);
                    }
                    Err(_) => return format!("unreadable:{}", path.display()),
                }
            }
            hasher.finalize().to_hex().to_string()
        }
        Err(_) => format!("missing:{}", path.display()),
    }
}

fn hex_hash(h: &Hash) -> String {
    let mut s = String::with_capacity(64);
    for b in &h.0 {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capability::CapabilityRegistry;
    use crate::store::TrieStore;

    #[test]
    fn asm_infer_cap_id_is_distinct_and_stable() {
        let id = asm_infer_cap_id();
        assert_ne!(id, Hash::BOTTOM);
        assert_ne!(id, builtin_cap_id(crate::capability::INFER_CAP_DESCRIPTOR));
        assert_ne!(
            id,
            builtin_cap_id(crate::capability::GPU_COMPUTE_CAP_DESCRIPTOR)
        );
    }

    #[test]
    fn mock_asm_harness_invokes_via_il_opcode_and_records_attestation() {
        let cap = Arc::new(AsmHarnessInferenceCapability::new(AsmHarnessConfig::mock(
            "unit-test",
            |prompt, max_tok| format!("SYNTH[{}]:{}", max_tok, prompt),
        )));

        let mut reg = CapabilityRegistry::new();
        let cap_id = asm_infer_cap_id();
        // Wrap Arc in a thin forwarding invoker so we can inspect attestations.
        struct SharedCap(Arc<AsmHarnessInferenceCapability>);
        impl CapabilityInvoker for SharedCap {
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
        reg.register(cap_id, Box::new(SharedCap(Arc::clone(&cap))));

        let mut store = TrieStore::new();
        let prompt_hash = store.seal("Bytes/v1", Value::Bytes(b"improve S-05".to_vec()));

        let code = vec![
            Opcode::Push(Value::Hash(prompt_hash)),
            Opcode::Push(Value::Hash(Hash::BOTTOM)),
            Opcode::Push(Value::Hash(cap_id)),
            Opcode::Invoke { n: 2 },
            Opcode::Ret,
        ];
        let mut state = ExecState::new(Hash::of(b"test-form"), code, 0, vec![]);
        let mut interp = Interpreter::new(&mut store).with_cap_registry(reg.into_arc());
        let verdict = interp.run(&mut state, 128);

        let result_hash = match verdict {
            ExecVerdict::Returned(Value::Hash(h)) => h,
            other => panic!("expected Hash return, got {:?}", other),
        };
        let bytes = match store.read(&result_hash).unwrap() {
            Value::Bytes(b) => b,
            other => panic!("expected Bytes substance, got {:?}", other),
        };
        assert_eq!(
            std::str::from_utf8(&bytes).unwrap(),
            "SYNTH[512]:improve S-05"
        );

        let att = cap.last_attestation().expect("attestation recorded");
        assert_eq!(att.transport_kind, "deterministic-mock");
        assert!(att.deterministic);
        assert_eq!(att.prompt_hash, hex_hash(&prompt_hash));
        assert_eq!(att.output_hash, hex_hash(&result_hash));
    }

    #[test]
    fn enforce_determinism_rejects_nonzero_temperature() {
        let cap =
            AsmHarnessInferenceCapability::new(AsmHarnessConfig::mock("det-check", |p, _| {
                p.to_string()
            }));
        let mut store = SubstanceStore::new();
        let prompt_hash = store.seal("Bytes/v1", Value::Bytes(b"hi".to_vec()));

        // InferParams/v1 with temperature = 0.7 (700)
        let mut params = b"InferParams/v1".to_vec();
        params.extend_from_slice(&128u32.to_be_bytes());
        params.extend_from_slice(&700u32.to_be_bytes());
        let params_hash = store.seal("InferParams/v1", Value::Bytes(params));

        let res = cap.invoke(
            asm_infer_cap_id(),
            vec![Value::Hash(prompt_hash), Value::Hash(params_hash)],
            &mut store,
        );
        assert!(matches!(res, Err(TrapKind::EType(_))));
    }
}
