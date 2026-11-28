//! Zero-OS Multiboot 1 ignition appliance packager (`IGRD` v1).
//!
//! Packs both a sealed IgnisSynth seed wire bundle (`IGSB` v1 containing
//! canonical `ISF1` wire Forms) and an `.asmbin` quantized Q8_0 weights blob
//! (`ASMB` v1/v2) into a single 64-byte-aligned Multiboot initrd image ready
//! to boot directly on `ignis0-asm/build/ignis0-baremetal.elf` with zero OS.
//!
//! Binary layout matches `ignis0-asm/core/constants.inc` and
//! `ignis0-asm/core/initrd.S` byte for byte.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::fixed_point::FixedPointCheck;
use crate::opcode::Opcode;
use crate::value::{Hash, TrapKind};
use crate::wire::{encode_form, Form as WireForm};

pub const MAGIC_IGRD: &[u8; 4] = b"IGRD";
pub const MAGIC_IGSB: &[u8; 4] = b"IGSB";
pub const MAGIC_ASMB: &[u8; 4] = b"ASMB";

pub const IGRD_HDR_SIZE: usize = 64;
pub const IGSB_HDR_SIZE: usize = 32;
pub const ASMB_HDR_SIZE: usize = 64;

#[derive(Debug, Error)]
pub enum ApplianceError {
    #[error("appliance: at least one of seed or weights payload is required")]
    EmptyAppliance,
    #[error("appliance: invalid or truncated IGRD container: {0}")]
    InvalidIgrd(String),
    #[error("appliance: invalid IGSB seed bundle: {0}")]
    InvalidIgsb(String),
    #[error("appliance: invalid ASMB (.asmbin) weights header: {0}")]
    InvalidAsmb(String),
    #[error("appliance: asm execution error: {0}")]
    AsmExec(String),
}

/// Sealed IgnisSynth seed wire bundle specification (`IGSB` v1).
#[derive(Debug, Clone)]
pub struct SeedBundleSpec {
    /// Canonical `ISF1` wire-encoded Forms (in registration order).
    pub forms: Vec<Vec<u8>>,
    /// Index of the entry Form executed at bare-metal boot.
    pub entry_index: u32,
    /// Canonical input `Nat` passed to the entry Form.
    pub canonical_input: u64,
    /// Optional expected output `Nat` verified at boot (`None` = unconstrained).
    pub expected_output: Option<u64>,
}

impl SeedBundleSpec {
    /// Build the canonical A9.3 3-Form ignition seed chain:
    /// `[F, micro-S07(F), micro-S07(micro-S07(F))]`, entry = 2, input = 42,
    /// expected = 43 (observed call-frame depth = 3).
    pub fn canonical_a9_3() -> Self {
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

        Self {
            forms: vec![f_bytes, s07_l1_bytes, s07_l2_bytes],
            entry_index: 2,
            canonical_input: 42,
            expected_output: Some(43),
        }
    }
}

/// `.asmbin` v1/v2 Q8_0 quantized weights specification (`ASMB`).
#[derive(Debug, Clone)]
pub struct AsmbinSpec {
    pub version: u32,
    pub n_layers: u32,
    pub dim: u32,
    pub vocab_size: u32,
    pub group_size: u32,
    pub flags: u32,
    pub model_name: String,
    pub q8_rows: Vec<Vec<i8>>,
}

impl AsmbinSpec {
    /// Build a compact deterministic `.asmbin` v2 (`FP16` scale flag) micro
    /// weights blob (1 layer, dim = 64, vocab = 8) suitable for zero-OS
    /// QEMU boot testing and CI verification without a 614 MiB download.
    ///
    /// Row 5 is aligned with the deterministic activation vector for
    /// `seed_token = 43` so both Rust and bare-metal x86-64 AVX2 GEMV
    /// deterministically select `argmax_tok = 5`.
    pub fn micro_q8_v2() -> Self {
        let dim = 64usize;
        let vocab_size = 8usize;
        let mut q8_rows = Vec::with_capacity(vocab_size);

        for r in 0..vocab_size {
            let mut row = Vec::with_capacity(dim);
            for i in 0..dim {
                let w: i8 = if r == 5 {
                    // Positively correlated with act(43)[i] = ((43 + i) & 7) - 3
                    let a = (((43 + i) & 7) as i32) - 3;
                    (a * 4) as i8
                } else {
                    // Deterministic low-correlation background rows
                    let v = (((r * 13 + i * 5) % 9) as i32) - 4;
                    v as i8
                };
                row.push(w);
            }
            q8_rows.push(row);
        }

        Self {
            version: 2,
            n_layers: 1,
            dim: dim as u32,
            vocab_size: vocab_size as u32,
            group_size: 32,
            flags: 3, // bit 0 = FP16 scales, bit 1 = Q8_0 rows directly at header_size
            model_name: "ignis-q8-micro-v2".into(),
            q8_rows,
        }
    }
}

/// Exact Rust reference for `ignis0-asm/core/initrd.S`'s
/// `initrd_run_weights_gemv(seed_token)`:
/// `act[i] = ((seed_token + i) & 7) - 3`, returning `(argmax_row, max_score)`.
pub fn compute_reference_gemv(spec: &AsmbinSpec, seed_token: u64) -> (usize, i64) {
    let dim = spec.dim as usize;
    let act: Vec<i8> = (0..dim)
        .map(|i| (((seed_token.wrapping_add(i as u64) & 7) as i32) - 3) as i8)
        .collect();

    let mut best_row = 0usize;
    let mut best_score = i64::MIN;
    for (r, row) in spec.q8_rows.iter().enumerate() {
        let score: i64 = row
            .iter()
            .zip(act.iter())
            .map(|(&w, &a)| (w as i64) * (a as i64))
            .sum();
        if r == 0 || score > best_score {
            best_score = score;
            best_row = r;
        }
    }
    (best_row, best_score)
}

/// Encode a [`SeedBundleSpec`] into `IGSB` v1 wire bytes.
pub fn pack_igsb(spec: &SeedBundleSpec) -> Result<Vec<u8>, ApplianceError> {
    if spec.forms.is_empty() || spec.entry_index as usize >= spec.forms.len() {
        return Err(ApplianceError::InvalidIgsb(
            "forms must be non-empty and entry_index < forms.len()".into(),
        ));
    }
    let mut out = Vec::with_capacity(IGSB_HDR_SIZE + 256);
    out.extend_from_slice(MAGIC_IGSB);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(spec.forms.len() as u32).to_le_bytes());
    out.extend_from_slice(&spec.entry_index.to_le_bytes());
    out.extend_from_slice(&spec.canonical_input.to_le_bytes());
    out.extend_from_slice(&spec.expected_output.unwrap_or(u64::MAX).to_le_bytes());
    debug_assert_eq!(out.len(), IGSB_HDR_SIZE);

    for f in &spec.forms {
        out.extend_from_slice(&(f.len() as u32).to_le_bytes());
        out.extend_from_slice(f);
    }
    Ok(out)
}

/// Encode an [`AsmbinSpec`] into `ASMB` (`.asmbin`) binary bytes.
pub fn pack_asmb(spec: &AsmbinSpec) -> Result<Vec<u8>, ApplianceError> {
    if spec.dim == 0 || spec.vocab_size == 0 || spec.q8_rows.len() != spec.vocab_size as usize {
        return Err(ApplianceError::InvalidAsmb(
            "dim/vocab_size must be > 0 and match q8_rows.len()".into(),
        ));
    }
    let mut out = Vec::with_capacity(ASMB_HDR_SIZE + (spec.dim * spec.vocab_size) as usize);
    out.extend_from_slice(MAGIC_ASMB);
    out.extend_from_slice(&spec.version.to_le_bytes());
    out.extend_from_slice(&spec.n_layers.to_le_bytes());
    out.extend_from_slice(&spec.dim.to_le_bytes());
    out.extend_from_slice(&spec.vocab_size.to_le_bytes());
    out.extend_from_slice(&spec.group_size.to_le_bytes());
    out.extend_from_slice(&spec.flags.to_le_bytes());
    out.extend_from_slice(&(ASMB_HDR_SIZE as u32).to_le_bytes());

    let mut name_buf = [0u8; 32];
    let name_bytes = spec.model_name.as_bytes();
    let copy_len = name_bytes.len().min(31);
    name_buf[..copy_len].copy_from_slice(&name_bytes[..copy_len]);
    out.extend_from_slice(&name_buf);
    debug_assert_eq!(out.len(), ASMB_HDR_SIZE);

    for row in &spec.q8_rows {
        if row.len() != spec.dim as usize {
            return Err(ApplianceError::InvalidAsmb(
                "each Q8 row must have length == dim".into(),
            ));
        }
        for &w in row {
            out.push(w as u8);
        }
    }
    Ok(out)
}

fn pad_to_64(buf: &mut Vec<u8>) {
    let rem = buf.len() % 64;
    if rem != 0 {
        buf.resize(buf.len() + (64 - rem), 0);
    }
}

/// Pack an optional `IGSB` sealed seed bundle and an optional `ASMB`
/// `.asmbin` weights blob into a 64-byte-aligned `IGRD` v1 Multiboot initrd.
pub fn pack_appliance_initrd(
    seed_bytes: Option<&[u8]>,
    weights_bytes: Option<&[u8]>,
) -> Result<Vec<u8>, ApplianceError> {
    if seed_bytes.is_none() && weights_bytes.is_none() {
        return Err(ApplianceError::EmptyAppliance);
    }
    if let Some(s) = seed_bytes {
        if s.len() < IGSB_HDR_SIZE || &s[..4] != MAGIC_IGSB {
            return Err(ApplianceError::InvalidIgsb(
                "seed blob missing IGSB magic".into(),
            ));
        }
    }
    if let Some(w) = weights_bytes {
        if w.len() < ASMB_HDR_SIZE || &w[..4] != MAGIC_ASMB {
            return Err(ApplianceError::InvalidAsmb(
                "weights blob missing ASMB magic".into(),
            ));
        }
    }

    let mut out = vec![0u8; IGRD_HDR_SIZE];
    let mut flags = 0u32;
    let mut seed_off = 0u64;
    let mut seed_len = 0u64;
    let mut w_off = 0u64;
    let mut w_len = 0u64;

    if let Some(s) = seed_bytes {
        pad_to_64(&mut out);
        flags |= 1;
        seed_off = out.len() as u64;
        seed_len = s.len() as u64;
        out.extend_from_slice(s);
    }

    if let Some(w) = weights_bytes {
        pad_to_64(&mut out);
        flags |= 2;
        w_off = out.len() as u64;
        w_len = w.len() as u64;
        out.extend_from_slice(w);
    }

    // Write 64-byte IGRD header
    out[0..4].copy_from_slice(MAGIC_IGRD);
    out[4..8].copy_from_slice(&1u32.to_le_bytes());
    out[8..12].copy_from_slice(&flags.to_le_bytes());
    out[12..16].copy_from_slice(&0u32.to_le_bytes());
    out[16..24].copy_from_slice(&seed_off.to_le_bytes());
    out[24..32].copy_from_slice(&seed_len.to_le_bytes());
    out[32..40].copy_from_slice(&w_off.to_le_bytes());
    out[40..48].copy_from_slice(&w_len.to_le_bytes());
    Ok(out)
}

/// Parsed summary of an `IGRD` v1 Multiboot initrd appliance image.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ParsedAppliance {
    pub total_bytes: usize,
    pub initrd_blake3: String,
    pub seed_forms: Option<u32>,
    pub seed_blake3: Option<String>,
    pub weights_model: Option<String>,
    pub weights_version: Option<u32>,
    pub weights_dim: Option<u32>,
    pub weights_vocab: Option<u32>,
    pub weights_blake3: Option<String>,
}

/// Parse and validate an `IGRD` v1 initrd image in Rust.
pub fn parse_appliance_initrd(bytes: &[u8]) -> Result<ParsedAppliance, ApplianceError> {
    if bytes.len() < IGRD_HDR_SIZE {
        return Err(ApplianceError::InvalidIgrd(
            "shorter than 64B header".into(),
        ));
    }
    if &bytes[0..4] != MAGIC_IGRD {
        return Err(ApplianceError::InvalidIgrd("bad IGRD magic".into()));
    }
    let ver = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if ver != 1 {
        return Err(ApplianceError::InvalidIgrd(format!(
            "unsupported version {}",
            ver
        )));
    }
    let flags = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    let seed_off = u64::from_le_bytes(bytes[16..24].try_into().unwrap()) as usize;
    let seed_len = u64::from_le_bytes(bytes[24..32].try_into().unwrap()) as usize;
    let w_off = u64::from_le_bytes(bytes[32..40].try_into().unwrap()) as usize;
    let w_len = u64::from_le_bytes(bytes[40..48].try_into().unwrap()) as usize;

    let (seed_forms, seed_blake3) = if flags & 1 != 0 {
        let end = seed_off
            .checked_add(seed_len)
            .ok_or_else(|| ApplianceError::InvalidIgrd("seed offset overflow".into()))?;
        if end > bytes.len() || seed_len < IGSB_HDR_SIZE {
            return Err(ApplianceError::InvalidIgsb(
                "seed slice out of bounds".into(),
            ));
        }
        let s = &bytes[seed_off..end];
        if &s[0..4] != MAGIC_IGSB {
            return Err(ApplianceError::InvalidIgsb("bad IGSB magic".into()));
        }
        let count = u32::from_le_bytes(s[8..12].try_into().unwrap());
        (Some(count), Some(blake3::hash(s).to_hex().to_string()))
    } else {
        (None, None)
    };

    let (weights_model, weights_version, weights_dim, weights_vocab, weights_blake3) =
        if flags & 2 != 0 {
            let end = w_off
                .checked_add(w_len)
                .ok_or_else(|| ApplianceError::InvalidIgrd("weights offset overflow".into()))?;
            if end > bytes.len() || w_len < ASMB_HDR_SIZE {
                return Err(ApplianceError::InvalidAsmb(
                    "weights slice out of bounds".into(),
                ));
            }
            let w = &bytes[w_off..end];
            if &w[0..4] != MAGIC_ASMB {
                return Err(ApplianceError::InvalidAsmb("bad ASMB magic".into()));
            }
            let wv = u32::from_le_bytes(w[4..8].try_into().unwrap());
            let dim = u32::from_le_bytes(w[12..16].try_into().unwrap());
            let vocab = u32::from_le_bytes(w[16..20].try_into().unwrap());
            let name_raw = &w[32..64];
            let nul = name_raw.iter().position(|&b| b == 0).unwrap_or(32);
            let name = String::from_utf8_lossy(&name_raw[..nul]).to_string();
            (
                Some(name),
                Some(wv),
                Some(dim),
                Some(vocab),
                Some(blake3::hash(w).to_hex().to_string()),
            )
        } else {
            (None, None, None, None, None)
        };

    Ok(ParsedAppliance {
        total_bytes: bytes.len(),
        initrd_blake3: blake3::hash(bytes).to_hex().to_string(),
        seed_forms,
        seed_blake3,
        weights_model,
        weights_version,
        weights_dim,
        weights_vocab,
        weights_blake3,
    })
}

/// Pipe a packed `IGRD` v1 appliance initrd into `ignis0-asm --exec-initrd`
/// (which runs the exact same `core/initrd.S` assembly parser + IL VM + AVX2
/// Q8_0 GEMV as the bare-metal Multiboot 1 kernel) and verify exact parity.
pub fn verify_appliance_on_asm(
    asm_binary: &Path,
    initrd_bytes: &[u8],
    expected_forms: usize,
    expected_seed_out: u64,
    expected_depth: usize,
    expected_tok: usize,
    expected_score: i64,
) -> Result<String, ApplianceError> {
    let mut child = Command::new(asm_binary)
        .arg("--exec-initrd")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| ApplianceError::AsmExec(e.to_string()))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(initrd_bytes)
            .map_err(|e| ApplianceError::AsmExec(e.to_string()))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| ApplianceError::AsmExec(e.to_string()))?;
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        return Err(ApplianceError::AsmExec(format!(
            "ignis0-asm --exec-initrd failed: {}",
            line
        )));
    }

    let expected_prefix = format!(
        "INITRD PASS forms={} seed=Nat({}) depth={} ",
        expected_forms, expected_seed_out, expected_depth
    );
    let expected_gemv = format!("argmax_tok={} score={}", expected_tok, expected_score);
    if !line.starts_with(&expected_prefix) || !line.contains(&expected_gemv) {
        return Err(ApplianceError::AsmExec(format!(
            "output mismatch: expected prefix {:?} + {:?}, got {:?}",
            expected_prefix, expected_gemv, line
        )));
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_and_parse_canonical_appliance_round_trips() {
        let seed_spec = SeedBundleSpec::canonical_a9_3();
        let weights_spec = AsmbinSpec::micro_q8_v2();
        let seed_bytes = pack_igsb(&seed_spec).unwrap();
        let weights_bytes = pack_asmb(&weights_spec).unwrap();
        let initrd = pack_appliance_initrd(Some(&seed_bytes), Some(&weights_bytes)).unwrap();

        let parsed = parse_appliance_initrd(&initrd).unwrap();
        assert_eq!(parsed.seed_forms, Some(3));
        assert_eq!(parsed.weights_model.as_deref(), Some("ignis-q8-micro-v2"));
        assert_eq!(parsed.weights_version, Some(2));
        assert_eq!(parsed.weights_dim, Some(64));
        assert_eq!(parsed.weights_vocab, Some(8));

        let (tok, score) = compute_reference_gemv(&weights_spec, 43);
        assert_eq!(tok, 5, "row 5 is aligned with seed_token=43 activation");
        assert!(score > 0);
    }

    #[test]
    fn empty_appliance_is_rejected() {
        assert!(matches!(
            pack_appliance_initrd(None, None),
            Err(ApplianceError::EmptyAppliance)
        ));
    }
}
