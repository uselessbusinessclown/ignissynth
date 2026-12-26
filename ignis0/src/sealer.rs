//! S-expression `.form` compiler and deterministic seed sealer.
//!
//! Compiles the textual s-expression `.form` specifications under
//! `kernel/forms/` (and `kernel/forms/helpers/`) into canonical `ISF1`
//! wire-form bytes ([`crate::wire::Form`]), resolving:
//!
//! - Symbolic labels (`:label` / `+label` / `-label`) to exact signed
//!   PC-relative `i32` jump offsets (`target_pc - (jmp_pc + 1)`).
//! - `CALL h=$ /n=N` stack-top indirect calls to `Opcode::CallI { n }`.
//! - `PUSH CURRENT_TIP` to `PUSH "S-04/tip"; SEAL "Hash"; READSLOT` per
//!   `kernel/manifest.json`.
//! - All `kernel/manifest.json` immediates in two-phase topological order
//!   (sealing `breakdown/S-01..S-11.md`, `kernel/lemma-library.md`,
//!   empty-container singletons, `PREDICATE_TRUE`, `IGNITED_FORM_HASH`,
//!   and `PROOF_CHECKER_HASH` into a persistent `TrieStore`).
//! - Round-trip verification (`decode_form(encode_form(f)) == f`) and
//!   trailing 32-byte canonical BLAKE3 hash verification on every sealed Form.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::opcode::Opcode;
use crate::pretty::pretty_print_with_header;
use crate::store::{Store, TrieStore};
use crate::value::{Hash, SubstanceHash, TrapKind, Value};
use crate::wire::{decode_form, encode_form, Form as WireForm, WireError};

/// Configuration knobs for sealing the seed bundle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SealerConfig {
    /// Value bound to the boot-time `SUBSTRATE_BUDGET` immediate.
    pub substrate_budget: u128,
}

impl Default for SealerConfig {
    fn default() -> Self {
        Self {
            substrate_budget: 1_000_000,
        }
    }
}

/// Errors produced while parsing, lowering, or sealing `.form` files.
#[derive(Debug, Error)]
pub enum SealerError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("JSON parse error at {path}: {message}")]
    Json { path: PathBuf, message: String },
    #[error("s-expression syntax error at byte {offset}: {message}")]
    Syntax { offset: usize, message: String },
    #[error("malformed form {form_name:?}: {message}")]
    MalformedForm { form_name: String, message: String },
    #[error("form {form_name:?} references unknown opcode {opcode:?}")]
    UnknownOpcode { form_name: String, opcode: String },
    #[error("form {form_name:?} has out-of-bounds local index {index} (locals_n = {locals_n})")]
    LocalOutOfBounds {
        form_name: String,
        index: u32,
        locals_n: u32,
    },
    #[error("form {form_name:?} references unknown jump label {label:?}")]
    UnknownLabel { form_name: String, label: String },
    #[error("form {form_name:?} references unresolved immediate {symbol:?}")]
    UnresolvedImmediate { form_name: String, symbol: String },
    #[error("wire codec error on form {form_name:?}: {source}")]
    Wire {
        form_name: String,
        #[source]
        source: WireError,
    },
    #[error("round-trip mismatch on form {form_name:?}")]
    RoundTripMismatch { form_name: String },
}

/// Lightweight s-expression AST node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sexp {
    Atom(String),
    String(String),
    List(Vec<Sexp>),
}

impl Sexp {
    fn as_atom(&self) -> Option<&str> {
        match self {
            Sexp::Atom(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_atom_or_string(&self) -> Option<&str> {
        match self {
            Sexp::Atom(s) | Sexp::String(s) => Some(s.as_str()),
            Sexp::List(_) => None,
        }
    }

    fn as_list(&self) -> Option<&[Sexp]> {
        match self {
            Sexp::List(v) => Some(v.as_slice()),
            _ => None,
        }
    }
}

/// Parsed representation of a single `(form ...)` block before immediate
/// substitution and label lowering.
#[derive(Debug, Clone)]
pub struct ParsedSexpForm {
    pub type_tag: String,
    pub name: String,
    pub declared_caps: Vec<String>,
    pub declared_traps: Vec<String>,
    pub arity: u32,
    pub locals_n: u32,
    pub code_tokens: Vec<Sexp>,
    pub rationale_hash: Option<String>,
}

/// One compiled, canonicalized, round-trip-verified Form artifact.
#[derive(Debug, Clone)]
pub struct SealedFormArtifact {
    pub source_rel_path: String,
    pub name: String,
    pub wire_form: WireForm,
    pub wire_bytes: Vec<u8>,
    pub form_hash: Hash,
    pub opcode_count: usize,
    pub wire_len: usize,
}

/// JSON-serializable summary of one sealed Form.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SealedFormSummary {
    pub source_rel_path: String,
    pub name: String,
    pub type_tag: String,
    pub arity: u32,
    pub locals_n: u32,
    pub opcode_count: usize,
    pub wire_bytes_len: usize,
    pub form_hash: String,
}

/// Complete deterministic report produced by [`seal_kernel_seed`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SealedSeedReport {
    pub schema: String,
    pub kernel_files: usize,
    pub total_forms: usize,
    pub total_opcodes: usize,
    pub total_wire_bytes: usize,
    pub substrate_budget: String,
    pub ignited_form_hash: String,
    pub proof_checker_hash: String,
    pub trie_store_digest: String,
    pub seed_merkle_root: String,
    pub resolved_immediates: BTreeMap<String, String>,
    pub forms: Vec<SealedFormSummary>,
}

/// Full result of [`seal_kernel_seed`]: summary report + all `ISF1` wire blobs.
#[derive(Debug, Clone)]
pub struct SealedSeedBundle {
    pub report: SealedSeedReport,
    pub artifacts: Vec<SealedFormArtifact>,
}

// ── Tokenizer & S-expression parser ─────────────────────────────────────────

#[derive(Debug, Clone)]
enum Token {
    LParen(usize),
    RParen(usize),
    Str(String),
    Atom(String),
}

fn tokenize_sexp(input: &str) -> Result<Vec<Token>, SealerError> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut tokens = Vec::new();

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if b == b';' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
        } else if b == b'(' {
            tokens.push(Token::LParen(i));
            i += 1;
        } else if b == b')' {
            tokens.push(Token::RParen(i));
            i += 1;
        } else if b == b'"' {
            let start = i;
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < len {
                let ch = input[i..].chars().next().unwrap();
                if ch == '"' {
                    i += 1;
                    closed = true;
                    break;
                } else if ch == '\\' {
                    i += 1;
                    if i >= len {
                        return Err(SealerError::Syntax {
                            offset: start,
                            message: "unterminated string escape".into(),
                        });
                    }
                    let esc = input[i..].chars().next().unwrap();
                    i += esc.len_utf8();
                    match esc {
                        'n' => s.push('\n'),
                        'r' => s.push('\r'),
                        't' => s.push('\t'),
                        '"' => s.push('"'),
                        '\\' => s.push('\\'),
                        other => {
                            s.push('\\');
                            s.push(other);
                        }
                    }
                } else {
                    s.push(ch);
                    i += ch.len_utf8();
                }
            }
            if !closed {
                return Err(SealerError::Syntax {
                    offset: start,
                    message: "unterminated string literal".into(),
                });
            }
            tokens.push(Token::Str(s));
        } else {
            let start = i;
            while i < len {
                let c = bytes[i];
                if c.is_ascii_whitespace() || c == b'(' || c == b')' || c == b';' || c == b'"' {
                    break;
                }
                i += 1;
            }
            tokens.push(Token::Atom(input[start..i].to_string()));
        }
    }

    Ok(tokens)
}

/// Parse an s-expression source string into top-level [`Sexp`] items.
pub fn parse_sexp(input: &str) -> Result<Vec<Sexp>, SealerError> {
    let tokens = tokenize_sexp(input)?;
    let mut pos = 0usize;

    fn parse_one(tokens: &[Token], pos: &mut usize) -> Result<Sexp, SealerError> {
        match tokens.get(*pos) {
            Some(Token::LParen(open_off)) => {
                let open_off = *open_off;
                *pos += 1;
                let mut items = Vec::new();
                loop {
                    match tokens.get(*pos) {
                        Some(Token::RParen(_)) => {
                            *pos += 1;
                            return Ok(Sexp::List(items));
                        }
                        Some(_) => items.push(parse_one(tokens, pos)?),
                        None => {
                            return Err(SealerError::Syntax {
                                offset: open_off,
                                message: "unclosed '('".into(),
                            });
                        }
                    }
                }
            }
            Some(Token::RParen(off)) => Err(SealerError::Syntax {
                offset: *off,
                message: "unexpected ')'".into(),
            }),
            Some(Token::Str(s)) => {
                *pos += 1;
                Ok(Sexp::String(s.clone()))
            }
            Some(Token::Atom(a)) => {
                *pos += 1;
                Ok(Sexp::Atom(a.clone()))
            }
            None => Err(SealerError::Syntax {
                offset: 0,
                message: "unexpected end of input".into(),
            }),
        }
    }

    let mut out = Vec::new();
    while pos < tokens.len() {
        out.push(parse_one(&tokens, &mut pos)?);
    }
    Ok(out)
}

/// Returns `true` if `source` looks like an s-expression `.form` file rather
/// than a line-oriented scaffold `.form` file.
pub fn is_sexp_form_source(source: &str) -> bool {
    for raw_line in source.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') {
            continue;
        }
        return trimmed.starts_with('(');
    }
    false
}

/// Parse every `(form ...)` block in a `.form` file (skipping `(exports ...)`).
pub fn parse_sexp_forms(source: &str) -> Result<Vec<ParsedSexpForm>, SealerError> {
    let exprs = parse_sexp(source)?;
    let mut forms = Vec::new();

    for expr in exprs {
        let Some(items) = expr.as_list() else {
            return Err(SealerError::Syntax {
                offset: 0,
                message: "top-level expression must be a list".into(),
            });
        };
        if items.is_empty() {
            continue;
        }
        match items[0].as_atom() {
            Some("exports") => continue,
            Some("form") => {}
            other => {
                return Err(SealerError::Syntax {
                    offset: 0,
                    message: format!("unexpected top-level head {:?}", other),
                });
            }
        }

        let mut type_tag: Option<String> = None;
        let mut name: Option<String> = None;
        let mut declared_caps: Vec<String> = Vec::new();
        let mut declared_traps: Vec<String> = Vec::new();
        let mut arity: Option<u32> = None;
        let mut locals_n: Option<u32> = None;
        let mut code_tokens: Option<Vec<Sexp>> = None;
        let mut rationale_hash: Option<String> = None;

        let mut idx = 1usize;
        while idx < items.len() {
            let key = items[idx].as_atom().ok_or_else(|| SealerError::Syntax {
                offset: 0,
                message: format!("expected keyword field in (form ...), got {:?}", items[idx]),
            })?;
            let val = items.get(idx + 1).ok_or_else(|| SealerError::Syntax {
                offset: 0,
                message: format!("missing value for field {}", key),
            })?;
            idx += 2;

            match key {
                ":type-tag" => {
                    type_tag = Some(
                        val.as_atom_or_string()
                            .ok_or_else(|| SealerError::MalformedForm {
                                form_name: name.clone().unwrap_or_default(),
                                message: ":type-tag must be a string or atom".into(),
                            })?
                            .to_string(),
                    );
                }
                ":name" => {
                    name = Some(
                        val.as_atom_or_string()
                            .ok_or_else(|| SealerError::MalformedForm {
                                form_name: String::new(),
                                message: ":name must be a string or atom".into(),
                            })?
                            .to_string(),
                    );
                }
                ":declared-caps" => {
                    let list = val.as_list().ok_or_else(|| SealerError::MalformedForm {
                        form_name: name.clone().unwrap_or_default(),
                        message: ":declared-caps must be a list".into(),
                    })?;
                    for item in list {
                        let cap =
                            item.as_atom_or_string()
                                .ok_or_else(|| SealerError::MalformedForm {
                                    form_name: name.clone().unwrap_or_default(),
                                    message: ":declared-caps entry must be a symbol or string"
                                        .into(),
                                })?;
                        declared_caps.push(cap.to_string());
                    }
                }
                ":declared-traps" => {
                    let list = val.as_list().ok_or_else(|| SealerError::MalformedForm {
                        form_name: name.clone().unwrap_or_default(),
                        message: ":declared-traps must be a list".into(),
                    })?;
                    for item in list {
                        let trap =
                            item.as_atom_or_string()
                                .ok_or_else(|| SealerError::MalformedForm {
                                    form_name: name.clone().unwrap_or_default(),
                                    message: ":declared-traps entry must be a symbol or string"
                                        .into(),
                                })?;
                        declared_traps.push(trap.to_string());
                    }
                }
                ":arity" => {
                    let raw = val.as_atom().ok_or_else(|| SealerError::MalformedForm {
                        form_name: name.clone().unwrap_or_default(),
                        message: ":arity must be an integer".into(),
                    })?;
                    arity = Some(
                        parse_u32_lit(raw).ok_or_else(|| SealerError::MalformedForm {
                            form_name: name.clone().unwrap_or_default(),
                            message: format!("invalid :arity integer {:?}", raw),
                        })?,
                    );
                }
                ":locals-n" => {
                    let raw = val.as_atom().ok_or_else(|| SealerError::MalformedForm {
                        form_name: name.clone().unwrap_or_default(),
                        message: ":locals-n must be an integer".into(),
                    })?;
                    locals_n =
                        Some(
                            parse_u32_lit(raw).ok_or_else(|| SealerError::MalformedForm {
                                form_name: name.clone().unwrap_or_default(),
                                message: format!("invalid :locals-n integer {:?}", raw),
                            })?,
                        );
                }
                ":code" => {
                    let list = val.as_list().ok_or_else(|| SealerError::MalformedForm {
                        form_name: name.clone().unwrap_or_default(),
                        message: ":code must be a list".into(),
                    })?;
                    code_tokens = Some(list.to_vec());
                }
                ":rationale-hash" => {
                    rationale_hash = val.as_atom_or_string().map(str::to_string);
                }
                other => {
                    return Err(SealerError::MalformedForm {
                        form_name: name.clone().unwrap_or_default(),
                        message: format!("unknown form header keyword {:?}", other),
                    });
                }
            }
        }

        let form_name = name.ok_or_else(|| SealerError::MalformedForm {
            form_name: "<unnamed>".into(),
            message: "missing :name field".into(),
        })?;
        let type_tag = type_tag.ok_or_else(|| SealerError::MalformedForm {
            form_name: form_name.clone(),
            message: "missing :type-tag field".into(),
        })?;
        let arity = arity.ok_or_else(|| SealerError::MalformedForm {
            form_name: form_name.clone(),
            message: "missing :arity field".into(),
        })?;
        let locals_n = locals_n.ok_or_else(|| SealerError::MalformedForm {
            form_name: form_name.clone(),
            message: "missing :locals-n field".into(),
        })?;
        let code_tokens = code_tokens.ok_or_else(|| SealerError::MalformedForm {
            form_name: form_name.clone(),
            message: "missing :code field".into(),
        })?;

        forms.push(ParsedSexpForm {
            type_tag,
            name: form_name,
            declared_caps,
            declared_traps,
            arity,
            locals_n,
            code_tokens,
            rationale_hash,
        });
    }

    Ok(forms)
}

// ── Lowering & compilation ──────────────────────────────────────────────────

fn parse_u32_lit(s: &str) -> Option<u32> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        s.parse::<u32>().ok()
    }
}

fn parse_u128_lit(s: &str) -> Option<u128> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u128::from_str_radix(hex, 16).ok()
    } else {
        s.parse::<u128>().ok()
    }
}

fn parse_hex_hash(s: &str) -> Option<Hash> {
    let hex = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(SubstanceHash(out))
}

fn map_trap_name(name: &str) -> TrapKind {
    match name {
        "EBADLOCAL" => TrapKind::EBadLocal(String::new()),
        "ETYPE" => TrapKind::EType(String::new()),
        "EUNDERFLOW" => TrapKind::EUnderflow,
        "EUNHELD" => TrapKind::EUnheld(String::new()),
        "ENOTHELD" => TrapKind::ENotHeld,
        "ESTALE" => TrapKind::EStale,
        "EOVERBUDGET" => TrapKind::EOverBudget,
        "EASSERT" => TrapKind::EAssert,
        "EUNAUTHORISED" => TrapKind::EUnauthorised,
        "EIGNITED" => TrapKind::EIgnited,
        "EREPLAYDIVERGED" => TrapKind::EReplayDiverged,
        // Domain-specific traps declared by seed Forms (e.g. EALREADYRECOGNISED,
        // EILLFORMED, EANONYMOUS, EUNGROUNDED, ENOCANDIDATES, EALLFAILED,
        // ENOPOLICY, EBOOTSTRAPSHORT, EINTERP) encode canonically as EType(name)
        // in the 11-tag IL wire codec.
        domain => TrapKind::EType(domain.to_string()),
    }
}

enum LoweredOp {
    Ready(Opcode),
    PendingJmp { is_jmpz: bool, target: String },
}

/// Inspect whether a parsed form references a specific symbolic immediate in `PUSH`.
fn form_references_immediate(form: &ParsedSexpForm, symbol: &str) -> bool {
    let mut i = 0;
    while i < form.code_tokens.len() {
        if form.code_tokens[i].as_atom() == Some("PUSH") {
            if let Some(arg) = form.code_tokens.get(i + 1) {
                if arg.as_atom() == Some(symbol) {
                    return true;
                }
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    false
}

/// Compile a single [`ParsedSexpForm`] into a canonical [`WireForm`] using the
/// provided immediate binding table.
pub fn compile_sexp_form(
    parsed: &ParsedSexpForm,
    immediates: &BTreeMap<String, Value>,
) -> Result<WireForm, SealerError> {
    let form_name = &parsed.name;
    let mut lowered: Vec<LoweredOp> = Vec::with_capacity(parsed.code_tokens.len());
    let mut labels: BTreeMap<String, usize> = BTreeMap::new();

    let toks = &parsed.code_tokens;
    let mut i = 0usize;

    while i < toks.len() {
        let tok = &toks[i];
        let Some(head) = tok.as_atom() else {
            return Err(SealerError::MalformedForm {
                form_name: form_name.clone(),
                message: format!("expected opcode or :label at token {}, got {:?}", i, tok),
            });
        };

        // Label definition (`:label_name`) records the exact lowered PC.
        if let Some(label_name) = head.strip_prefix(':') {
            labels.insert(label_name.to_string(), lowered.len());
            i += 1;
            continue;
        }

        match head {
            // ── Zero-operand opcodes ───────────────────────────────
            "POP" => {
                lowered.push(LoweredOp::Ready(Opcode::Pop));
                i += 1;
            }
            "ADD" => {
                lowered.push(LoweredOp::Ready(Opcode::Add));
                i += 1;
            }
            "SUB" => {
                lowered.push(LoweredOp::Ready(Opcode::Sub));
                i += 1;
            }
            "EQ" => {
                lowered.push(LoweredOp::Ready(Opcode::Eq));
                i += 1;
            }
            "LT" => {
                lowered.push(LoweredOp::Ready(Opcode::Lt));
                i += 1;
            }
            "RET" => {
                lowered.push(LoweredOp::Ready(Opcode::Ret));
                i += 1;
            }
            "MAKEPAIR" => {
                lowered.push(LoweredOp::Ready(Opcode::MakePair));
                i += 1;
            }
            "FST" => {
                lowered.push(LoweredOp::Ready(Opcode::Fst));
                i += 1;
            }
            "SND" => {
                lowered.push(LoweredOp::Ready(Opcode::Snd));
                i += 1;
            }
            "READ" => {
                lowered.push(LoweredOp::Ready(Opcode::Read));
                i += 1;
            }
            "PIN" => {
                lowered.push(LoweredOp::Ready(Opcode::Pin));
                i += 1;
            }
            "UNPIN" => {
                lowered.push(LoweredOp::Ready(Opcode::Unpin));
                i += 1;
            }
            "CAPHELD" => {
                lowered.push(LoweredOp::Ready(Opcode::CapHeld));
                i += 1;
            }
            "ATTENUATE" => {
                lowered.push(LoweredOp::Ready(Opcode::Attenuate));
                i += 1;
            }
            "REVOKE" => {
                lowered.push(LoweredOp::Ready(Opcode::Revoke));
                i += 1;
            }
            "APPEND" => {
                lowered.push(LoweredOp::Ready(Opcode::Append));
                i += 1;
            }
            "WHY" => {
                lowered.push(LoweredOp::Ready(Opcode::Why));
                i += 1;
            }
            "YIELD" => {
                lowered.push(LoweredOp::Ready(Opcode::Yield));
                i += 1;
            }
            "SPLIT" => {
                lowered.push(LoweredOp::Ready(Opcode::Split));
                i += 1;
            }
            "ASSERT" => {
                lowered.push(LoweredOp::Ready(Opcode::Assert));
                i += 1;
            }
            "SELFHASH" => {
                lowered.push(LoweredOp::Ready(Opcode::SelfHash));
                i += 1;
            }
            "PARSEFORM" => {
                lowered.push(LoweredOp::Ready(Opcode::ParseForm));
                i += 1;
            }
            "BINDSLOT" => {
                lowered.push(LoweredOp::Ready(Opcode::BindSlot));
                i += 1;
            }
            "READSLOT" => {
                lowered.push(LoweredOp::Ready(Opcode::ReadSlot));
                i += 1;
            }

            // ── One-operand opcodes ────────────────────────────────
            "PUSH" => {
                let arg = toks.get(i + 1).ok_or_else(|| SealerError::MalformedForm {
                    form_name: form_name.clone(),
                    message: "PUSH missing operand".into(),
                })?;
                i += 2;
                match arg {
                    Sexp::List(v) if v.is_empty() => {
                        lowered.push(LoweredOp::Ready(Opcode::Push(Value::Unit)));
                    }
                    Sexp::String(s) => {
                        lowered.push(LoweredOp::Ready(Opcode::Push(Value::Bytes(
                            s.as_bytes().to_vec(),
                        ))));
                    }
                    Sexp::Atom(a) if a == "CURRENT_TIP" => {
                        // Per kernel/manifest.json: CURRENT_TIP lowers to READSLOT("S-04/tip").
                        lowered.push(LoweredOp::Ready(Opcode::Push(Value::Bytes(
                            b"S-04/tip".to_vec(),
                        ))));
                        lowered.push(LoweredOp::Ready(Opcode::Seal("Hash".into())));
                        lowered.push(LoweredOp::Ready(Opcode::ReadSlot));
                    }
                    Sexp::Atom(a) if a == "true" => {
                        lowered.push(LoweredOp::Ready(Opcode::Push(Value::Bool(true))));
                    }
                    Sexp::Atom(a) if a == "false" => {
                        lowered.push(LoweredOp::Ready(Opcode::Push(Value::Bool(false))));
                    }
                    Sexp::Atom(a) if a == "nil" => {
                        lowered.push(LoweredOp::Ready(Opcode::Push(Value::Unit)));
                    }
                    Sexp::Atom(a) => {
                        if let Some(n) = parse_u128_lit(a) {
                            lowered.push(LoweredOp::Ready(Opcode::Push(Value::Nat(n))));
                        } else if let Some(val) = immediates.get(a) {
                            lowered.push(LoweredOp::Ready(Opcode::Push(val.clone())));
                        } else {
                            return Err(SealerError::UnresolvedImmediate {
                                form_name: form_name.clone(),
                                symbol: a.clone(),
                            });
                        }
                    }
                    other => {
                        return Err(SealerError::MalformedForm {
                            form_name: form_name.clone(),
                            message: format!("unsupported PUSH operand {:?}", other),
                        });
                    }
                }
            }
            "LOAD" => {
                let raw = toks.get(i + 1).and_then(Sexp::as_atom).ok_or_else(|| {
                    SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: "LOAD missing local index".into(),
                    }
                })?;
                let idx = parse_u32_lit(raw).ok_or_else(|| SealerError::MalformedForm {
                    form_name: form_name.clone(),
                    message: format!("invalid LOAD index {:?}", raw),
                })?;
                if idx >= parsed.locals_n {
                    return Err(SealerError::LocalOutOfBounds {
                        form_name: form_name.clone(),
                        index: idx,
                        locals_n: parsed.locals_n,
                    });
                }
                lowered.push(LoweredOp::Ready(Opcode::Load(idx)));
                i += 2;
            }
            "STORE" => {
                let raw = toks.get(i + 1).and_then(Sexp::as_atom).ok_or_else(|| {
                    SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: "STORE missing local index".into(),
                    }
                })?;
                let idx = parse_u32_lit(raw).ok_or_else(|| SealerError::MalformedForm {
                    form_name: form_name.clone(),
                    message: format!("invalid STORE index {:?}", raw),
                })?;
                if idx >= parsed.locals_n {
                    return Err(SealerError::LocalOutOfBounds {
                        form_name: form_name.clone(),
                        index: idx,
                        locals_n: parsed.locals_n,
                    });
                }
                lowered.push(LoweredOp::Ready(Opcode::Store(idx)));
                i += 2;
            }
            "JMP" | "JMPZ" => {
                let target = toks.get(i + 1).and_then(Sexp::as_atom).ok_or_else(|| {
                    SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: format!("{} missing target label/offset", head),
                    }
                })?;
                lowered.push(LoweredOp::PendingJmp {
                    is_jmpz: head == "JMPZ",
                    target: target.to_string(),
                });
                i += 2;
            }
            "MAKEVEC" => {
                let raw = toks.get(i + 1).and_then(Sexp::as_atom).ok_or_else(|| {
                    SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: "MAKEVEC missing arity".into(),
                    }
                })?;
                let n = parse_u32_lit(raw).ok_or_else(|| SealerError::MalformedForm {
                    form_name: form_name.clone(),
                    message: format!("invalid MAKEVEC count {:?}", raw),
                })?;
                lowered.push(LoweredOp::Ready(Opcode::MakeVec(n)));
                i += 2;
            }
            "SEAL" => {
                let tag = toks
                    .get(i + 1)
                    .and_then(Sexp::as_atom_or_string)
                    .ok_or_else(|| SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: "SEAL missing type tag".into(),
                    })?;
                lowered.push(LoweredOp::Ready(Opcode::Seal(tag.to_string())));
                i += 2;
            }
            "INVOKE" => {
                let raw = toks.get(i + 1).and_then(Sexp::as_atom).ok_or_else(|| {
                    SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: "INVOKE missing arity".into(),
                    }
                })?;
                let n = parse_u32_lit(raw).ok_or_else(|| SealerError::MalformedForm {
                    form_name: form_name.clone(),
                    message: format!("invalid INVOKE arity {:?}", raw),
                })?;
                lowered.push(LoweredOp::Ready(Opcode::Invoke { n }));
                i += 2;
            }
            "CALLI" => {
                let raw = toks.get(i + 1).and_then(Sexp::as_atom).ok_or_else(|| {
                    SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: "CALLI missing arity".into(),
                    }
                })?;
                let n_str = raw.strip_prefix("/n=").unwrap_or(raw);
                let n = parse_u32_lit(n_str).ok_or_else(|| SealerError::MalformedForm {
                    form_name: form_name.clone(),
                    message: format!("invalid CALLI arity {:?}", raw),
                })?;
                lowered.push(LoweredOp::Ready(Opcode::CallI { n }));
                i += 2;
            }
            "TRAP" => {
                let kind = toks
                    .get(i + 1)
                    .and_then(Sexp::as_atom_or_string)
                    .ok_or_else(|| SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: "TRAP missing trap kind".into(),
                    })?;
                lowered.push(LoweredOp::Ready(Opcode::Trap(map_trap_name(kind))));
                i += 2;
            }
            "CALL" => {
                let target = toks.get(i + 1).and_then(Sexp::as_atom).ok_or_else(|| {
                    SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: "CALL missing target".into(),
                    }
                })?;
                let arity_tok = toks.get(i + 2).and_then(Sexp::as_atom).ok_or_else(|| {
                    SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: "CALL missing arity".into(),
                    }
                })?;
                let n_str = arity_tok.strip_prefix("/n=").unwrap_or(arity_tok);
                let n = parse_u32_lit(n_str).ok_or_else(|| SealerError::MalformedForm {
                    form_name: form_name.clone(),
                    message: format!("invalid CALL arity {:?}", arity_tok),
                })?;
                i += 3;

                if target == "h=$" {
                    lowered.push(LoweredOp::Ready(Opcode::CallI { n }));
                } else {
                    let h_str = target.strip_prefix("h=").unwrap_or(target);
                    let form_hash = if let Some(h) = parse_hex_hash(h_str) {
                        h
                    } else if let Some(Value::Hash(h)) = immediates.get(h_str) {
                        *h
                    } else {
                        return Err(SealerError::UnresolvedImmediate {
                            form_name: form_name.clone(),
                            symbol: h_str.to_string(),
                        });
                    };
                    lowered.push(LoweredOp::Ready(Opcode::Call { form: form_hash, n }));
                }
            }
            other => {
                return Err(SealerError::UnknownOpcode {
                    form_name: form_name.clone(),
                    opcode: other.to_string(),
                });
            }
        }
    }

    // Pass 2: resolve every symbolic jump target to an exact i32 relative PC offset.
    let mut code = Vec::with_capacity(lowered.len());
    for (pc, item) in lowered.into_iter().enumerate() {
        match item {
            LoweredOp::Ready(op) => code.push(op),
            LoweredOp::PendingJmp { is_jmpz, target } => {
                let offset: i32 = if let Ok(imm) = target.parse::<i32>() {
                    imm
                } else {
                    let lbl = target
                        .strip_prefix('+')
                        .or_else(|| target.strip_prefix('-'))
                        .unwrap_or(&target);
                    let &target_pc = labels.get(lbl).ok_or_else(|| SealerError::UnknownLabel {
                        form_name: form_name.clone(),
                        label: target.clone(),
                    })?;
                    let delta = (target_pc as isize) - ((pc + 1) as isize);
                    i32::try_from(delta).map_err(|_| SealerError::MalformedForm {
                        form_name: form_name.clone(),
                        message: format!("jump offset {} out of i32 range", delta),
                    })?
                };
                code.push(if is_jmpz {
                    Opcode::Jmpz(offset)
                } else {
                    Opcode::Jmp(offset)
                });
            }
        }
    }

    let declared_caps = parsed
        .declared_caps
        .iter()
        .map(|cap| Hash::of(cap.as_bytes()))
        .collect();
    let declared_traps = parsed
        .declared_traps
        .iter()
        .map(|t| map_trap_name(t))
        .collect();

    Ok(WireForm {
        type_tag: parsed.type_tag.clone(),
        arity: parsed.arity,
        locals_n: parsed.locals_n,
        declared_caps,
        declared_traps,
        code,
    })
}

/// Pretty-print all `(form ...)` blocks in an s-expression `.form` source file.
///
/// Uses deterministic symbolic placeholders for manifest immediates so any
/// standalone `.form` file can be inspected directly via `ignis0 pretty-print`.
pub fn pretty_print_sexp_source(source: &str) -> Result<String, SealerError> {
    let forms = parse_sexp_forms(source)?;
    let mut imms = default_placeholder_immediates();
    // Collect any remaining unknown PUSH symbols deterministically so single-file
    // pretty-print works even without passing a manifest path.
    for f in &forms {
        let mut i = 0;
        while i < f.code_tokens.len() {
            if f.code_tokens[i].as_atom() == Some("PUSH") {
                if let Some(Sexp::Atom(sym)) = f.code_tokens.get(i + 1) {
                    if sym != "CURRENT_TIP"
                        && sym != "true"
                        && sym != "false"
                        && sym != "nil"
                        && parse_u128_lit(sym).is_none()
                        && !imms.contains_key(sym)
                    {
                        imms.insert(
                            sym.clone(),
                            Value::Hash(Hash::of(format!("ignissynth/imm/{}", sym).as_bytes())),
                        );
                    }
                }
                i += 2;
            } else {
                i += 1;
            }
        }
    }

    let mut out = String::new();
    for (idx, parsed) in forms.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let compiled = compile_sexp_form(parsed, &imms)?;
        out.push_str(&pretty_print_with_header(
            &parsed.name,
            compiled.locals_n as usize,
            &compiled.code,
        ));
    }
    Ok(out)
}

fn default_placeholder_immediates() -> BTreeMap<String, Value> {
    let mut imms = BTreeMap::new();
    imms.insert("BOTTOM_HASH".into(), Value::Hash(Hash::BOTTOM));
    imms.insert("EMPTY_HASH".into(), Value::Hash(Hash::BOTTOM));
    imms.insert("EMPTY_TRIE".into(), Value::Hash(Hash::of(b"TrieEmpty/v1")));
    imms.insert(
        "EMPTY_TREAP".into(),
        Value::Hash(Hash::of(b"TreapEmpty/v1")),
    );
    imms.insert(
        "EMPTY_FOREST".into(),
        Value::Hash(Hash::of(b"ForestEmpty/v1")),
    );
    imms.insert("EMPTY_VEC".into(), Value::Hash(Hash::of(b"VecEmpty/v1")));
    imms.insert(
        "EMPTY_BYTES".into(),
        Value::Hash(Hash::of(b"BytesEmpty/v1")),
    );
    imms.insert("UNIVERSAL_RIGHTS".into(), Value::Bytes(b"ALL".to_vec()));
    imms.insert(
        "SYNTHESIZED_KIND".into(),
        Value::Bytes(b"Synthesized".to_vec()),
    );
    imms.insert("HEARTBEAT_QUANTUM".into(), Value::Nat(256));
    imms.insert("SUBSTRATE_BUDGET".into(), Value::Nat(1_000_000));
    imms.insert(
        "SELF_ATTENTION_ID".into(),
        Value::Hash(Hash::of(b"ignissynth/dynamic/SELF_ATTENTION_ID")),
    );
    imms
}

// ── Full kernel seed sealing ────────────────────────────────────────────────

fn collect_form_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), SealerError> {
    let entries = std::fs::read_dir(dir).map_err(|source| SealerError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| SealerError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        paths.push(entry.path());
    }
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_form_files(&path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("form") {
            out.push(path);
        }
    }
    Ok(())
}

fn hex_hash(h: &Hash) -> String {
    let mut s = String::with_capacity(64);
    for b in &h.0 {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn format_value_summary(v: &Value) -> String {
    match v {
        Value::Hash(h) => hex_hash(h),
        Value::Nat(n) => format!("Nat({})", n),
        Value::Bytes(b) => match std::str::from_utf8(b) {
            Ok(s) => format!("Bytes({:?})", s),
            Err(_) => format!("Bytes(len={})", b.len()),
        },
        Value::Bool(b) => format!("Bool({})", b),
        Value::Unit => "Unit".into(),
        other => format!("{:?}", other),
    }
}

/// Seal the entire `kernel/` seed tree (`manifest.json` + all `.form` files
/// under `kernel/forms/` and `kernel/forms/helpers/`) into canonical `ISF1`
/// wire bytes, resolving every manifest immediate and verifying round-trip
/// encode/decode fidelity on every Form.
pub fn seal_kernel_seed(
    kernel_dir: &Path,
    config: &SealerConfig,
) -> Result<SealedSeedBundle, SealerError> {
    let manifest_path = kernel_dir.join("manifest.json");
    let manifest_raw =
        std::fs::read_to_string(&manifest_path).map_err(|source| SealerError::Io {
            path: manifest_path.clone(),
            source,
        })?;
    let manifest_json: serde_json::Value =
        serde_json::from_str(&manifest_raw).map_err(|e| SealerError::Json {
            path: manifest_path.clone(),
            message: e.to_string(),
        })?;

    let repo_root = kernel_dir.parent().unwrap_or(kernel_dir);
    let mut store = TrieStore::new();
    let mut immediates: BTreeMap<String, Value> = BTreeMap::new();

    // 1. Seed canonical empty singletons & dynamic tokens.
    let predicate_true_form = WireForm {
        type_tag: "Form/v1".into(),
        arity: 1,
        locals_n: 0,
        declared_caps: vec![],
        declared_traps: vec![],
        code: vec![Opcode::Push(Value::Bool(true)), Opcode::Ret],
    };
    let predicate_true_bytes =
        encode_form(&predicate_true_form).map_err(|source| SealerError::Wire {
            form_name: "PREDICATE_TRUE".into(),
            source,
        })?;
    let predicate_true_hash = Hash::of(&predicate_true_bytes[..predicate_true_bytes.len() - 32]);
    store.seal("Form/v1", Value::Bytes(predicate_true_bytes));

    // Map breakdown immediate names to their canonical repo files.
    let breakdown_files: [(&str, &str); 11] = [
        ("BREAKDOWN_S01_HASH", "breakdown/S-01-ignite.md"),
        ("BREAKDOWN_S02_HASH", "breakdown/S-02-cap-registry.md"),
        ("BREAKDOWN_S03_HASH", "breakdown/S-03-substance-store.md"),
        ("BREAKDOWN_S04_HASH", "breakdown/S-04-weave-log.md"),
        ("BREAKDOWN_S05_HASH", "breakdown/S-05-attention-alloc.md"),
        ("BREAKDOWN_S06_HASH", "breakdown/S-06-intent-match.md"),
        ("BREAKDOWN_S07_HASH", "breakdown/S-07-form-runtime.md"),
        ("BREAKDOWN_S08_HASH", "breakdown/S-08-proof-checker.md"),
        ("BREAKDOWN_S09_HASH", "breakdown/S-09-synth-kernel.md"),
        ("BREAKDOWN_S10_HASH", "breakdown/S-10-hephaistion-seed.md"),
        ("BREAKDOWN_S11_HASH", "breakdown/S-11-bridge-proto.md"),
    ];
    let breakdown_map: BTreeMap<&str, &str> = breakdown_files.into_iter().collect();

    // 2. Populate static immediates from manifest.json (deferring IGNITED_FORM_HASH
    //    and PROOF_CHECKER_HASH until Pass 1 compiles their target Forms).
    if let Some(imm_obj) = manifest_json.get("immediates").and_then(|v| v.as_object()) {
        for (key, entry) in imm_obj {
            if key.starts_with('_') {
                continue;
            }
            if key == "CURRENT_TIP" || key == "IGNITED_FORM_HASH" || key == "PROOF_CHECKER_HASH" {
                continue;
            }
            let ty = entry.get("type").and_then(|v| v.as_str()).unwrap_or("Hash");
            let val = entry.get("value");

            let resolved = match key.as_str() {
                "SUBSTRATE_BUDGET" => Value::Nat(config.substrate_budget),
                "SELF_ATTENTION_ID" => {
                    Value::Hash(Hash::of(b"ignissynth/dynamic/SELF_ATTENTION_ID"))
                }
                "PREDICATE_TRUE" => Value::Hash(predicate_true_hash),
                "EMPTY_TRIE" => Value::Hash(Hash::of(b"TrieEmpty/v1")),
                "EMPTY_TREAP" => Value::Hash(Hash::of(b"TreapEmpty/v1")),
                "EMPTY_FOREST" => Value::Hash(Hash::of(b"ForestEmpty/v1")),
                "EMPTY_VEC" => Value::Hash(Hash::of(b"VecEmpty/v1")),
                "EMPTY_BYTES" => Value::Hash(Hash::of(b"BytesEmpty/v1")),
                "LEMMA_LIBRARY_HASH" => {
                    let lemma_path = kernel_dir.join("lemma-library.md");
                    let bytes = std::fs::read(&lemma_path).map_err(|source| SealerError::Io {
                        path: lemma_path,
                        source,
                    })?;
                    let h = store.seal("LemmaLibrary/v1", Value::Bytes(bytes));
                    Value::Hash(h)
                }
                other if breakdown_map.contains_key(other) => {
                    let rel = breakdown_map[other];
                    let path = repo_root.join(rel);
                    let bytes = if path.exists() {
                        std::fs::read(&path).map_err(|source| SealerError::Io { path, source })?
                    } else {
                        rel.as_bytes().to_vec()
                    };
                    let h = store.seal("Breakdown/v1", Value::Bytes(bytes));
                    Value::Hash(h)
                }
                _ => match val {
                    Some(serde_json::Value::Number(n)) => {
                        Value::Nat(u128::from(n.as_u64().unwrap_or(0)))
                    }
                    Some(serde_json::Value::String(s)) => {
                        if let Some(h) = parse_hex_hash(s) {
                            Value::Hash(h)
                        } else if s.starts_with("$$BLAKE3$$") {
                            let h = store.seal(ty, Value::Bytes(s.as_bytes().to_vec()));
                            Value::Hash(h)
                        } else {
                            Value::Bytes(s.as_bytes().to_vec())
                        }
                    }
                    _ => Value::Hash(Hash::of(key.as_bytes())),
                },
            };
            immediates.insert(key.clone(), resolved);
        }
    }

    // 3. Discover and parse all `.form` files under `kernel/forms/`.
    let forms_dir = kernel_dir.join("forms");
    let mut form_files = Vec::new();
    collect_form_files(&forms_dir, &mut form_files)?;

    struct PendingForm {
        rel_path: String,
        parsed: ParsedSexpForm,
    }
    let mut pending: Vec<PendingForm> = Vec::new();
    for file_path in &form_files {
        let rel = file_path
            .strip_prefix(kernel_dir)
            .unwrap_or(file_path)
            .to_string_lossy()
            .replace('\\', "/");
        let src = std::fs::read_to_string(file_path).map_err(|source| SealerError::Io {
            path: file_path.clone(),
            source,
        })?;
        let parsed_forms = parse_sexp_forms(&src)?;
        for parsed in parsed_forms {
            pending.push(PendingForm {
                rel_path: rel.clone(),
                parsed,
            });
        }
    }

    let seal_one = |rel_path: &str,
                    parsed: &ParsedSexpForm,
                    imms: &BTreeMap<String, Value>|
     -> Result<SealedFormArtifact, SealerError> {
        let wire_form = compile_sexp_form(parsed, imms)?;
        let wire_bytes = encode_form(&wire_form).map_err(|source| SealerError::Wire {
            form_name: parsed.name.clone(),
            source,
        })?;
        // Round-trip verify EVERY compiled Form through the strict wire decoder.
        let decoded = decode_form(&wire_bytes).map_err(|source| SealerError::Wire {
            form_name: parsed.name.clone(),
            source,
        })?;
        if decoded != wire_form {
            return Err(SealerError::RoundTripMismatch {
                form_name: parsed.name.clone(),
            });
        }
        let form_hash = Hash::of(&wire_bytes[..wire_bytes.len() - 32]);
        let opcode_count = wire_form.code.len();
        let wire_len = wire_bytes.len();
        Ok(SealedFormArtifact {
            source_rel_path: rel_path.to_string(),
            name: parsed.name.clone(),
            wire_form,
            wire_bytes,
            form_hash,
            opcode_count,
            wire_len,
        })
    };

    // 4. Two-phase topological sealing:
    //    Phase 1 compiles every Form that does not depend on IGNITED_FORM_HASH
    //    or PROOF_CHECKER_HASH (including IGNITED and S-08-proof-checker/check).
    let mut compiled_slots: Vec<Option<SealedFormArtifact>> = vec![None; pending.len()];
    let mut ignited_hash: Option<Hash> = None;
    let mut proof_checker_hash: Option<Hash> = None;

    for (idx, item) in pending.iter().enumerate() {
        let needs_phase2 = form_references_immediate(&item.parsed, "IGNITED_FORM_HASH")
            || form_references_immediate(&item.parsed, "PROOF_CHECKER_HASH");
        if needs_phase2 {
            continue;
        }
        let artifact = seal_one(&item.rel_path, &item.parsed, &immediates)?;
        if item.rel_path == "forms/S-01-ignite.form" && item.parsed.name == "IGNITED" {
            ignited_hash = Some(artifact.form_hash);
        }
        if item.rel_path == "forms/S-08-proof-checker.form" && item.parsed.name == "check" {
            proof_checker_hash = Some(artifact.form_hash);
        }
        compiled_slots[idx] = Some(artifact);
    }

    let ignited_hash = ignited_hash.ok_or_else(|| SealerError::MalformedForm {
        form_name: "IGNITED".into(),
        message: "S-01-ignite.form did not define IGNITED Form".into(),
    })?;
    let proof_checker_hash = proof_checker_hash.ok_or_else(|| SealerError::MalformedForm {
        form_name: "check".into(),
        message: "S-08-proof-checker.form did not define check Form".into(),
    })?;

    immediates.insert("IGNITED_FORM_HASH".into(), Value::Hash(ignited_hash));
    immediates.insert("PROOF_CHECKER_HASH".into(), Value::Hash(proof_checker_hash));

    //    Phase 2 compiles every remaining Form using the resolved IGNITED and S-08 hashes.
    for (idx, item) in pending.iter().enumerate() {
        if compiled_slots[idx].is_some() {
            continue;
        }
        let artifact = seal_one(&item.rel_path, &item.parsed, &immediates)?;
        compiled_slots[idx] = Some(artifact);
    }

    let artifacts: Vec<SealedFormArtifact> = compiled_slots
        .into_iter()
        .map(|o| o.expect("every form sealed in phase 1 or 2"))
        .collect();

    // 5. Seal all wire bytes into TrieStore and compute deterministic seed Merkle root.
    let mut merkle_hasher = blake3::Hasher::new();
    merkle_hasher.update(b"ignissynth/sealed-seed/v1\0");

    let mut total_opcodes = 0usize;
    let mut total_wire_bytes = 0usize;
    let mut summaries = Vec::with_capacity(artifacts.len());

    for art in &artifacts {
        store.seal("Form/v1", Value::Bytes(art.wire_bytes.clone()));
        total_opcodes += art.opcode_count;
        total_wire_bytes += art.wire_len;

        merkle_hasher.update(art.source_rel_path.as_bytes());
        merkle_hasher.update(b"\0");
        merkle_hasher.update(art.name.as_bytes());
        merkle_hasher.update(b"\0");
        merkle_hasher.update(&art.form_hash.0);

        summaries.push(SealedFormSummary {
            source_rel_path: art.source_rel_path.clone(),
            name: art.name.clone(),
            type_tag: art.wire_form.type_tag.clone(),
            arity: art.wire_form.arity,
            locals_n: art.wire_form.locals_n,
            opcode_count: art.opcode_count,
            wire_bytes_len: art.wire_len,
            form_hash: hex_hash(&art.form_hash),
        });
    }

    let seed_merkle_root = merkle_hasher.finalize().to_hex().to_string();
    let trie_store_digest = hex_hash(&store.digest());
    let resolved_immediates: BTreeMap<String, String> = immediates
        .iter()
        .map(|(k, v)| (k.clone(), format_value_summary(v)))
        .collect();

    let report = SealedSeedReport {
        schema: "ignissynth/sealed-seed-report/v1".into(),
        kernel_files: form_files.len(),
        total_forms: artifacts.len(),
        total_opcodes,
        total_wire_bytes,
        substrate_budget: config.substrate_budget.to_string(),
        ignited_form_hash: hex_hash(&ignited_hash),
        proof_checker_hash: hex_hash(&proof_checker_hash),
        trie_store_digest,
        seed_merkle_root,
        resolved_immediates,
        forms: summaries,
    };

    Ok(SealedSeedBundle { report, artifacts })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_jumps_and_current_tip_with_exact_offsets() {
        let src = r#"
        (form
          :type-tag "Form/v1"
          :name "demo_jump"
          :declared-caps ()
          :declared-traps (ETYPE)
          :arity 1
          :locals-n 1
          :code (
            STORE 0
            LOAD 0
            JMPZ +done
            PUSH CURRENT_TIP
            POP
            :done
            PUSH 42
            RET
          ))
        "#;
        let parsed = parse_sexp_forms(src).unwrap();
        assert_eq!(parsed.len(), 1);
        let wf = compile_sexp_form(&parsed[0], &BTreeMap::new()).unwrap();
        // PC layout after CURRENT_TIP expansion:
        // 0: STORE 0
        // 1: LOAD 0
        // 2: JMPZ +4   (pc+1 = 3, target :done = 7 -> delta = +4)
        // 3: PUSH Bytes("S-04/tip")
        // 4: SEAL "Hash"
        // 5: READSLOT
        // 6: POP
        // 7: PUSH 42
        // 8: RET
        assert_eq!(wf.code.len(), 9);
        assert_eq!(wf.code[2], Opcode::Jmpz(4));
        assert_eq!(wf.code[5], Opcode::ReadSlot);
        let bytes = encode_form(&wf).unwrap();
        assert_eq!(decode_form(&bytes).unwrap(), wf);
    }

    #[test]
    fn rejects_out_of_bounds_local_index() {
        let src = r#"
        (form
          :type-tag "Form/v1"
          :name "oob"
          :declared-caps ()
          :declared-traps ()
          :arity 0
          :locals-n 1
          :code (LOAD 1 RET))
        "#;
        let parsed = parse_sexp_forms(src).unwrap();
        let err = compile_sexp_form(&parsed[0], &BTreeMap::new()).unwrap_err();
        assert!(matches!(
            err,
            SealerError::LocalOutOfBounds {
                index: 1,
                locals_n: 1,
                ..
            }
        ));
    }

    #[test]
    fn rejects_unknown_jump_label() {
        let src = r#"
        (form
          :type-tag "Form/v1"
          :name "bad_lbl"
          :declared-caps ()
          :declared-traps ()
          :arity 0
          :locals-n 0
          :code (JMP +nowhere RET))
        "#;
        let parsed = parse_sexp_forms(src).unwrap();
        let err = compile_sexp_form(&parsed[0], &BTreeMap::new()).unwrap_err();
        assert!(matches!(err, SealerError::UnknownLabel { .. }));
    }
}
