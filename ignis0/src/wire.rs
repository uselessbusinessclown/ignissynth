//! Byte-exact wire codec for Forms.
//!
//! Implements the grammar in `../../kernel/IL.md` §
//! "Byte-exact wire grammar (v1)". This module is a pure
//! codec: `decode_form` turns bytes into an in-memory `Form`,
//! `encode_form` turns a `Form` into bytes, and round-tripping
//! is the identity on well-formed inputs.
//!
//! Scope (v0.2.2-ignis0-wire):
//!
//! - Full coverage of all 35 opcodes, all 7 PUSH Value variants,
//!   and all 11 TrapKind variants from IL.md.
//! - Trailing BLAKE3 hash is written by the encoder and verified
//!   by the decoder.
//! - No semantic validation. Arity consistency, jump-target
//!   validity, declared-traps conservativity — these are all
//!   the proof checker's (S-08) responsibility, per A9.4
//!   (stage-0 does not adjudicate habitat-level correctness).
//! - No files under `kernel/forms/` are touched or consulted.
//!   Those files are IgnisSynth prose specifications; the wire
//!   format is how a **built** Form looks, after v0.5.0's
//!   external build process has resolved placeholders and
//!   sealed the canonical bytes.
//!
//! A9.4 reminder: this codec runs in the stage-0 substrate and
//! has no authority inside the habitat. Its only promises are
//! "bytes in, bytes out, round-trip" and "hash matches". It
//! does not decide what a Form **means**, only what it **is**.
//!
//! Nom is used for the decoder; the encoder is hand-written
//! because nom does not offer an encoder abstraction. The two
//! agree by construction: every `decode_*` in this file has a
//! matching `encode_*` and the round-trip tests in
//! `ignis0/tests/wire.rs` pin the correspondence.

use crate::opcode::Opcode;
use crate::value::{Hash, SubstanceHash, TrapKind, Value};
use thiserror::Error;

// ---------- public types ----------

/// The canonical magic bytes at the head of every Form. "ISF1"
/// — IgnisSynth Form, wire version 1.
pub const MAGIC: &[u8; 4] = b"ISF1";

/// The wire version the codec emits. Decoder accepts only this
/// value; a mismatch is `WireError::BadVersion`.
pub const VERSION: u8 = 1;

/// The in-memory Form representation the codec produces.
///
/// This is **not** the same thing as an `ExecState`. An
/// `ExecState` is what the interpreter creates when it starts
/// running a Form; a `Form` is the loaded-but-not-yet-executing
/// artifact. The A9.3 fixed-point check's indirect cases (when
/// they land in v0.2.1/v0.2.3) will build `ExecState`s from
/// `Form`s that were decoded here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    /// The substance type tag. For v1 Forms this is "Form/v1".
    /// Kept explicit on the struct so a future wire version can
    /// be distinguished without reloading bytes.
    pub type_tag: String,
    /// Expected stack depth at entry.
    pub arity: u32,
    /// Size of the locals array.
    pub locals_n: u32,
    /// Capabilities the Form expects in `cap_view` at entry.
    pub declared_caps: Vec<Hash>,
    /// Trap kinds the Form may produce. `NotImplemented` is
    /// **not** permitted here — see `WireError::ScaffoldTrapInWireForm`.
    pub declared_traps: Vec<TrapKind>,
    /// The Form's code as a vec of opcodes.
    pub code: Vec<Opcode>,
}

/// Error produced by the wire codec. Every variant corresponds
/// to a specific bullet in IL.md's wire grammar section.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WireError {
    #[error("wire: bad magic (expected ISF1)")]
    BadMagic,
    #[error("wire: bad version (expected {expected}, got {got})")]
    BadVersion { expected: u8, got: u8 },
    #[error("wire: LEB128 overflow or non-canonical encoding")]
    LebOverflow,
    #[error("wire: truncated input")]
    Truncated,
    #[error("wire: bad opcode tag 0x{0:02X}")]
    BadOpcodeTag(u8),
    #[error("wire: bad value tag 0x{0:02X}")]
    BadValueTag(u8),
    #[error("wire: bad trap tag 0x{0:02X}")]
    BadTrapTag(u8),
    #[error("wire: bad bool byte 0x{0:02X}")]
    BadBool(u8),
    #[error("wire: non-utf8 string in payload")]
    BadUtf8,
    #[error("wire: scaffold-only TrapKind::NotImplemented cannot appear in wire form")]
    ScaffoldTrapInWireForm,
    #[error("wire: trailing form_hash does not match canonical prefix")]
    BadFormHash,
    #[error("wire: trailing bytes after Form")]
    TrailingGarbage,
}

// ---------- top-level encode ----------

/// Encode a `Form` into its canonical wire bytes, including the
/// trailing BLAKE3 hash.
///
/// Fails only if the Form contains `TrapKind::NotImplemented`,
/// which is a scaffold-only marker that has no wire encoding.
pub fn encode_form(form: &Form) -> Result<Vec<u8>, WireError> {
    let mut out = Vec::with_capacity(128);
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    write_string(&mut out, &form.type_tag);
    write_uleb128_u32(&mut out, form.arity);
    write_uleb128_u32(&mut out, form.locals_n);
    write_uleb128_u32(&mut out, form.declared_caps.len() as u32);
    for h in &form.declared_caps {
        out.extend_from_slice(&h.0);
    }
    write_uleb128_u32(&mut out, form.declared_traps.len() as u32);
    for k in &form.declared_traps {
        encode_trapkind(&mut out, k)?;
    }
    write_uleb128_u32(&mut out, form.code.len() as u32);
    for op in &form.code {
        encode_opcode(&mut out, op)?;
    }
    let h = blake3::hash(&out);
    out.extend_from_slice(h.as_bytes());
    Ok(out)
}

// ---------- top-level decode ----------

/// Decode a `Form` from canonical wire bytes. The trailing
/// BLAKE3 hash is verified against the prefix, and any trailing
/// bytes beyond the Form record are a `TrailingGarbage` error.
pub fn decode_form(input: &[u8]) -> Result<Form, WireError> {
    if input.len() < 4 + 1 + 32 {
        return Err(WireError::Truncated);
    }
    let body_end = input.len().checked_sub(32).ok_or(WireError::Truncated)?;
    let body = &input[..body_end];
    let trailing = &input[body_end..];

    let expected = blake3::hash(body);
    if expected.as_bytes() != trailing {
        return Err(WireError::BadFormHash);
    }

    let mut cur = Cursor::new(body);
    let form = parse_form_body(&mut cur)?;
    if cur.remaining() != 0 {
        return Err(WireError::TrailingGarbage);
    }
    Ok(form)
}

// ---------- bounded zero-panic cursor decoder ----------

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn take_u8(&mut self) -> Result<u8, WireError> {
        let b = *self.bytes.get(self.pos).ok_or(WireError::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    fn take_slice(&mut self, len: usize) -> Result<&'a [u8], WireError> {
        let end = self.pos.checked_add(len).ok_or(WireError::Truncated)?;
        if end > self.bytes.len() {
            return Err(WireError::Truncated);
        }
        let s = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(s)
    }
}

fn parse_form_body(cur: &mut Cursor<'_>) -> Result<Form, WireError> {
    let magic = cur.take_slice(4)?;
    if magic != MAGIC {
        return Err(WireError::BadMagic);
    }
    let ver = cur.take_u8()?;
    if ver != VERSION {
        return Err(WireError::BadVersion {
            expected: VERSION,
            got: ver,
        });
    }

    let type_tag = read_string(cur)?;
    let arity = read_uleb128_u32(cur)?;
    let locals_n = read_uleb128_u32(cur)?;

    let caps_n = read_uleb128_u32(cur)?;
    // Cap pre-allocation to what remaining input can actually hold (32B/hash)
    // so crafted inputs cannot trigger OOM panics before bounds checks run.
    let mut declared_caps = Vec::with_capacity((caps_n as usize).min(cur.remaining() / 32));
    for _ in 0..caps_n {
        declared_caps.push(read_hash(cur)?);
    }

    let traps_n = read_uleb128_u32(cur)?;
    let mut declared_traps = Vec::with_capacity((traps_n as usize).min(cur.remaining()));
    for _ in 0..traps_n {
        declared_traps.push(read_trapkind(cur)?);
    }

    let code_len = read_uleb128_u32(cur)?;
    let mut code = Vec::with_capacity((code_len as usize).min(cur.remaining()));
    for _ in 0..code_len {
        code.push(read_opcode(cur)?);
    }

    Ok(Form {
        type_tag,
        arity,
        locals_n,
        declared_caps,
        declared_traps,
        code,
    })
}

fn read_string(cur: &mut Cursor<'_>) -> Result<String, WireError> {
    let len = read_uleb128_u32(cur)? as usize;
    let bytes = cur.take_slice(len)?;
    std::str::from_utf8(bytes)
        .map(str::to_string)
        .map_err(|_| WireError::BadUtf8)
}

fn read_hash(cur: &mut Cursor<'_>) -> Result<Hash, WireError> {
    let bytes = cur.take_slice(32)?;
    let mut arr = [0u8; 32];
    arr.copy_from_slice(bytes);
    Ok(SubstanceHash(arr))
}

fn read_opcode(cur: &mut Cursor<'_>) -> Result<Opcode, WireError> {
    let t = cur.take_u8()?;
    match t {
        0x00 => Ok(Opcode::Push(read_value(cur)?)),
        0x01 => Ok(Opcode::Pop),
        0x02 => Ok(Opcode::Load(read_uleb128_u32(cur)?)),
        0x03 => Ok(Opcode::Store(read_uleb128_u32(cur)?)),
        0x04 => Ok(Opcode::Add),
        0x05 => Ok(Opcode::Sub),
        0x06 => Ok(Opcode::Eq),
        0x07 => Ok(Opcode::Lt),
        0x08 => Ok(Opcode::Jmp(read_zigzag_i32(cur)?)),
        0x09 => Ok(Opcode::Jmpz(read_zigzag_i32(cur)?)),
        0x0A => {
            let form = read_hash(cur)?;
            let n = read_uleb128_u32(cur)?;
            Ok(Opcode::Call { form, n })
        }
        0x0B => Ok(Opcode::Ret),
        0x0C => Ok(Opcode::MakePair),
        0x0D => Ok(Opcode::Fst),
        0x0E => Ok(Opcode::Snd),
        0x0F => Ok(Opcode::MakeVec(read_uleb128_u32(cur)?)),
        0x10 => Ok(Opcode::Seal(read_string(cur)?)),
        0x11 => Ok(Opcode::Read),
        0x12 => Ok(Opcode::Pin),
        0x13 => Ok(Opcode::Unpin),
        0x14 => Ok(Opcode::CapHeld),
        0x15 => Ok(Opcode::Attenuate),
        0x16 => Ok(Opcode::Invoke {
            n: read_uleb128_u32(cur)?,
        }),
        0x17 => Ok(Opcode::Revoke),
        0x18 => Ok(Opcode::Append),
        0x19 => Ok(Opcode::Why),
        0x1A => Ok(Opcode::Yield),
        0x1B => Ok(Opcode::Split),
        0x1C => Ok(Opcode::Trap(read_trapkind(cur)?)),
        0x1D => Ok(Opcode::Assert),
        0x1E => Ok(Opcode::SelfHash),
        0x1F => Ok(Opcode::ParseForm),
        0x20 => Ok(Opcode::BindSlot),
        0x21 => Ok(Opcode::ReadSlot),
        0x22 => Ok(Opcode::CallI {
            n: read_uleb128_u32(cur)?,
        }),
        other => Err(WireError::BadOpcodeTag(other)),
    }
}

fn read_value(cur: &mut Cursor<'_>) -> Result<Value, WireError> {
    let tag = cur.take_u8()?;
    match tag {
        0x00 => Ok(Value::Unit),
        0x01 => match cur.take_u8()? {
            0 => Ok(Value::Bool(false)),
            1 => Ok(Value::Bool(true)),
            other => Err(WireError::BadBool(other)),
        },
        0x02 => Ok(Value::Nat(read_uleb128_u128(cur)?)),
        0x03 => Ok(Value::Hash(read_hash(cur)?)),
        0x04 => {
            let len = read_uleb128_u32(cur)? as usize;
            let bytes = cur.take_slice(len)?;
            Ok(Value::Bytes(bytes.to_vec()))
        }
        0x05 => Ok(Value::Cell(read_hash(cur)?)),
        0x06 => Ok(Value::Cont(read_hash(cur)?)),
        other => Err(WireError::BadValueTag(other)),
    }
}

fn read_trapkind(cur: &mut Cursor<'_>) -> Result<TrapKind, WireError> {
    let tag = cur.take_u8()?;
    match tag {
        0x00 => Ok(TrapKind::EBadLocal(read_string(cur)?)),
        0x01 => Ok(TrapKind::EType(read_string(cur)?)),
        0x02 => Ok(TrapKind::EUnderflow),
        0x03 => Ok(TrapKind::EUnheld(read_string(cur)?)),
        0x04 => Ok(TrapKind::ENotHeld),
        0x05 => Ok(TrapKind::EStale),
        0x06 => Ok(TrapKind::EOverBudget),
        0x07 => Ok(TrapKind::EAssert),
        0x08 => Ok(TrapKind::EUnauthorised),
        0x09 => Ok(TrapKind::EIgnited),
        0x0A => Ok(TrapKind::EReplayDiverged),
        other => Err(WireError::BadTrapTag(other)),
    }
}

// ---------- canonical LEB128 decoders ----------

fn read_uleb128_u32(cur: &mut Cursor<'_>) -> Result<u32, WireError> {
    let mut result: u64 = 0;
    let mut shift: u32 = 0;
    for _ in 0..5 {
        let b = cur.take_u8()?;
        let low = (b & 0x7F) as u64;
        if b & 0x80 == 0 {
            // Reject non-canonical trailing zero bytes (e.g., 0x80 0x00)
            if shift > 0 && low == 0 {
                return Err(WireError::LebOverflow);
            }
            result |= low << shift;
            if result > u32::MAX as u64 {
                return Err(WireError::LebOverflow);
            }
            return Ok(result as u32);
        }
        result |= low << shift;
        shift += 7;
    }
    Err(WireError::LebOverflow)
}

fn read_uleb128_u128(cur: &mut Cursor<'_>) -> Result<u128, WireError> {
    let mut result: u128 = 0;
    let mut shift: u32 = 0;
    for _ in 0..19 {
        let b = cur.take_u8()?;
        let low = b & 0x7F;
        // 19th byte (shift == 126) can carry at most 2 payload bits (bits 126..127)
        // and must not set the continuation bit.
        if shift == 126 && (b & 0x80 != 0 || low > 0x03) {
            return Err(WireError::LebOverflow);
        }
        if b & 0x80 == 0 {
            if shift > 0 && low == 0 {
                return Err(WireError::LebOverflow);
            }
            result |= (low as u128) << shift;
            return Ok(result);
        }
        result |= (low as u128) << shift;
        shift += 7;
    }
    Err(WireError::LebOverflow)
}

fn read_zigzag_i32(cur: &mut Cursor<'_>) -> Result<i32, WireError> {
    let u = read_uleb128_u32(cur)?;
    Ok(((u >> 1) as i32) ^ -((u & 1) as i32))
}

// ---------- encoders ----------

fn write_uleb128_u32(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let mut b = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
            out.push(b);
        } else {
            out.push(b);
            return;
        }
    }
}

fn write_uleb128_u128(out: &mut Vec<u8>, mut v: u128) {
    loop {
        let mut b = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
            out.push(b);
        } else {
            out.push(b);
            return;
        }
    }
}

fn write_zigzag_i32(out: &mut Vec<u8>, v: i32) {
    let zz = ((v << 1) ^ (v >> 31)) as u32;
    write_uleb128_u32(out, zz);
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    write_uleb128_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

fn encode_opcode(out: &mut Vec<u8>, op: &Opcode) -> Result<(), WireError> {
    match op {
        Opcode::Push(v) => {
            out.push(0x00);
            encode_value(out, v)?;
        }
        Opcode::Pop => out.push(0x01),
        Opcode::Load(n) => {
            out.push(0x02);
            write_uleb128_u32(out, *n);
        }
        Opcode::Store(n) => {
            out.push(0x03);
            write_uleb128_u32(out, *n);
        }
        Opcode::Add => out.push(0x04),
        Opcode::Sub => out.push(0x05),
        Opcode::Eq => out.push(0x06),
        Opcode::Lt => out.push(0x07),
        Opcode::Jmp(off) => {
            out.push(0x08);
            write_zigzag_i32(out, *off);
        }
        Opcode::Jmpz(off) => {
            out.push(0x09);
            write_zigzag_i32(out, *off);
        }
        Opcode::Call { form, n } => {
            out.push(0x0A);
            out.extend_from_slice(&form.0);
            write_uleb128_u32(out, *n);
        }
        Opcode::Ret => out.push(0x0B),
        Opcode::MakePair => out.push(0x0C),
        Opcode::Fst => out.push(0x0D),
        Opcode::Snd => out.push(0x0E),
        Opcode::MakeVec(n) => {
            out.push(0x0F);
            write_uleb128_u32(out, *n);
        }
        Opcode::Seal(s) => {
            out.push(0x10);
            write_string(out, s);
        }
        Opcode::Read => out.push(0x11),
        Opcode::Pin => out.push(0x12),
        Opcode::Unpin => out.push(0x13),
        Opcode::CapHeld => out.push(0x14),
        Opcode::Attenuate => out.push(0x15),
        Opcode::Invoke { n } => {
            out.push(0x16);
            write_uleb128_u32(out, *n);
        }
        Opcode::Revoke => out.push(0x17),
        Opcode::Append => out.push(0x18),
        Opcode::Why => out.push(0x19),
        Opcode::Yield => out.push(0x1A),
        Opcode::Split => out.push(0x1B),
        Opcode::Trap(k) => {
            out.push(0x1C);
            encode_trapkind(out, k)?;
        }
        Opcode::Assert => out.push(0x1D),
        Opcode::SelfHash => out.push(0x1E),
        Opcode::ParseForm => out.push(0x1F),
        Opcode::BindSlot => out.push(0x20),
        Opcode::ReadSlot => out.push(0x21),
        Opcode::CallI { n } => {
            out.push(0x22);
            write_uleb128_u32(out, *n);
        }
    }
    Ok(())
}

fn encode_value(out: &mut Vec<u8>, v: &Value) -> Result<(), WireError> {
    match v {
        Value::Unit => out.push(0x00),
        Value::Bool(b) => {
            out.push(0x01);
            out.push(if *b { 1 } else { 0 });
        }
        Value::Nat(n) => {
            out.push(0x02);
            write_uleb128_u128(out, *n);
        }
        Value::Hash(h) => {
            out.push(0x03);
            out.extend_from_slice(&h.0);
        }
        Value::Bytes(b) => {
            out.push(0x04);
            write_uleb128_u32(out, b.len() as u32);
            out.extend_from_slice(b);
        }
        Value::Cell(h) => {
            out.push(0x05);
            out.extend_from_slice(&h.0);
        }
        Value::Cont(h) => {
            out.push(0x06);
            out.extend_from_slice(&h.0);
        }
        // Pair and Vec are not representable in PUSH immediates.
        // The wire format deliberately has no tag for them; a
        // Form that tries to push one is ill-formed.
        Value::Pair(_, _) | Value::Vec(_) => {
            return Err(WireError::BadValueTag(0xFF));
        }
    }
    Ok(())
}

fn encode_trapkind(out: &mut Vec<u8>, k: &TrapKind) -> Result<(), WireError> {
    match k {
        TrapKind::EBadLocal(s) => {
            out.push(0x00);
            write_string(out, s);
        }
        TrapKind::EType(s) => {
            out.push(0x01);
            write_string(out, s);
        }
        TrapKind::EUnderflow => out.push(0x02),
        TrapKind::EUnheld(s) => {
            out.push(0x03);
            write_string(out, s);
        }
        TrapKind::ENotHeld => out.push(0x04),
        TrapKind::EStale => out.push(0x05),
        TrapKind::EOverBudget => out.push(0x06),
        TrapKind::EAssert => out.push(0x07),
        TrapKind::EUnauthorised => out.push(0x08),
        TrapKind::EIgnited => out.push(0x09),
        TrapKind::EReplayDiverged => out.push(0x0A),
        TrapKind::NotImplemented(_) => {
            // Scaffold-only marker; A9.4 says stage-0 has no
            // authority in the habitat, but it is also not
            // allowed to pollute the wire form with marker
            // variants that IL.md does not admit.
            return Err(WireError::ScaffoldTrapInWireForm);
        }
    }
    Ok(())
}

// ---------- small internal tests ----------

#[cfg(test)]
mod tests {
    use super::*;

    fn reseal_body(body: &[u8]) -> Vec<u8> {
        let mut out = body.to_vec();
        out.extend_from_slice(blake3::hash(body).as_bytes());
        out
    }

    #[test]
    fn uleb128_u32_roundtrip() {
        for v in [0u32, 1, 127, 128, 16383, 16384, u32::MAX] {
            let mut buf = Vec::new();
            write_uleb128_u32(&mut buf, v);
            let mut cur = Cursor::new(&buf);
            let got = read_uleb128_u32(&mut cur).unwrap();
            assert_eq!(cur.remaining(), 0);
            assert_eq!(got, v);
        }
    }

    #[test]
    fn zigzag_i32_roundtrip() {
        for v in [0i32, 1, -1, 63, -64, i32::MAX, i32::MIN] {
            let mut buf = Vec::new();
            write_zigzag_i32(&mut buf, v);
            let mut cur = Cursor::new(&buf);
            let got = read_zigzag_i32(&mut cur).unwrap();
            assert_eq!(cur.remaining(), 0);
            assert_eq!(got, v);
        }
    }

    #[test]
    fn uleb128_u128_roundtrip() {
        for v in [0u128, 1, 127, 128, u64::MAX as u128, u128::MAX] {
            let mut buf = Vec::new();
            write_uleb128_u128(&mut buf, v);
            let mut cur = Cursor::new(&buf);
            let got = read_uleb128_u128(&mut cur).unwrap();
            assert_eq!(cur.remaining(), 0);
            assert_eq!(got, v);
        }
    }

    #[test]
    fn uleb128_rejects_overlong_and_u128_overflow_bits() {
        // Non-canonical overlong encoding of 0: 0x80 0x00
        let mut cur = Cursor::new(&[0x80, 0x00]);
        assert_eq!(read_uleb128_u32(&mut cur), Err(WireError::LebOverflow));
        let mut cur2 = Cursor::new(&[0x80, 0x00]);
        assert_eq!(read_uleb128_u128(&mut cur2), Err(WireError::LebOverflow));

        // 19th byte of u128 with bit 2 set (0x04 -> overflows 128 bits)
        let mut bad_u128 = [0xFFu8; 19];
        bad_u128[18] = 0x04;
        let mut cur3 = Cursor::new(&bad_u128);
        assert_eq!(read_uleb128_u128(&mut cur3), Err(WireError::LebOverflow));
    }

    #[test]
    fn crafted_huge_counts_return_truncated_without_oom() {
        // Valid magic + version + tag + arity + locals_n + caps_n=u32::MAX + no hashes
        let mut body = Vec::new();
        body.extend_from_slice(MAGIC);
        body.push(VERSION);
        write_string(&mut body, "Form/v1");
        write_uleb128_u32(&mut body, 0);
        write_uleb128_u32(&mut body, 0);
        write_uleb128_u32(&mut body, u32::MAX);
        let wire = reseal_body(&body);
        assert_eq!(decode_form(&wire), Err(WireError::Truncated));
    }

    #[test]
    fn tiny_form_roundtrip() {
        // The A9.3 canonical F: STORE 0, LOAD 0, PUSH 1, ADD, RET.
        let form = Form {
            type_tag: "Form/v1".to_string(),
            arity: 1,
            locals_n: 1,
            declared_caps: vec![],
            declared_traps: vec![TrapKind::EType("Nat".into())],
            code: vec![
                Opcode::Store(0),
                Opcode::Load(0),
                Opcode::Push(Value::Nat(1)),
                Opcode::Add,
                Opcode::Ret,
            ],
        };
        let bytes = encode_form(&form).unwrap();
        let decoded = decode_form(&bytes).unwrap();
        assert_eq!(decoded, form);
    }

    #[test]
    fn bad_magic_and_version_report_exact_errors() {
        let form = Form {
            type_tag: "Form/v1".into(),
            arity: 0,
            locals_n: 0,
            declared_caps: vec![],
            declared_traps: vec![],
            code: vec![Opcode::Ret],
        };
        let bytes = encode_form(&form).unwrap();
        let body_end = bytes.len() - 32;

        let mut bad_magic = bytes[..body_end].to_vec();
        bad_magic[0] = b'X';
        assert_eq!(
            decode_form(&reseal_body(&bad_magic)),
            Err(WireError::BadMagic)
        );

        let mut bad_ver = bytes[..body_end].to_vec();
        bad_ver[4] = 9;
        assert_eq!(
            decode_form(&reseal_body(&bad_ver)),
            Err(WireError::BadVersion {
                expected: VERSION,
                got: 9
            })
        );
    }

    #[test]
    fn bad_hash_rejected() {
        let form = Form {
            type_tag: "Form/v1".into(),
            arity: 0,
            locals_n: 0,
            declared_caps: vec![],
            declared_traps: vec![],
            code: vec![Opcode::Ret],
        };
        let mut bytes = encode_form(&form).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        assert_eq!(decode_form(&bytes).unwrap_err(), WireError::BadFormHash);
    }

    #[test]
    fn not_implemented_refused_by_encoder() {
        let form = Form {
            type_tag: "Form/v1".into(),
            arity: 0,
            locals_n: 0,
            declared_caps: vec![],
            declared_traps: vec![TrapKind::NotImplemented("stub".into())],
            code: vec![Opcode::Ret],
        };
        assert_eq!(
            encode_form(&form).unwrap_err(),
            WireError::ScaffoldTrapInWireForm
        );
    }
}
