# Release Notes — `v0.4.0-seed-sealer`

**Full-repository review, cryptographic bare-metal hardening, and deterministic s-expression seed sealer (`ignis0` `0.4.0` + `ignis0-asm` `0.2.0`).**

This release follows a line-by-line audit of all three layers of IgnisSynth — the Rust stage-0 interpreter (`ignis0/`), the pure x86-64 assembly stage-0 substrate & zero-OS Multiboot 1 kernel (`ignis0-asm/`), and the entire encoded kernel specification (`kernel/IL.md`, `kernel/manifest.json`, all 39 `.form` files / 287 Forms, and all 11 primary `.proof` artifacts).

---

## Highlights

### 1. Deterministic S-Expression `.form` Compiler & Seed Sealer (`ignis0/src/sealer.rs`)
- New `ignis0 seal-seed [--kernel <dir>] [--budget <n>] [--out-manifest <json>] [--out-igsb <file>]` CLI subcommand and library API (`seal_kernel_seed`, `parse_sexp_forms`, `compile_sexp_form`).
- Compiles **all 39 kernel `.form` files (287 Forms, 7,625 lowered opcodes, 65,193 canonical `ISF1` wire bytes)** across `S-01..S-11` and all 28 helper files:
  - Expands `CURRENT_TIP` to `PUSH "S-04/tip"; SEAL "Hash"; READSLOT` before label PC resolution.
  - Lowers `CALL h=$ /n=N` to `Opcode::CallI { n }`.
  - Resolves all symbolic jumps (`+label` / `-label`) to exact signed PC-relative `i32` offsets and checks all `LOAD`/`STORE` local indices against `:locals-n`.
  - Resolves all **49 `kernel/manifest.json` immediates** in two-phase topological order (`IGNITED_FORM_HASH`, `PROOF_CHECKER_HASH`, `BREAKDOWN_S01..S11_HASH`, `LEMMA_LIBRARY_HASH`, `PREDICATE_TRUE`, empty container singletons, sentinel constants).
  - Round-trip verifies **every single Form** through `wire::decode_form` and `FormRegistry::register_wire`.
- Upgraded `ignis0 pretty-print <file>` to auto-detect and render both line-oriented scaffold `.form` files and s-expression kernel `.form` files (e.g. `ignis0 pretty-print ../kernel/forms/S-01-ignite.form`).

### 2. Pure x86-64 Assembly BLAKE3-256 & Bare-Metal Hardware Hardening (`ignis0-asm` `0.2.0`)
- **Pure-assembly BLAKE3-256 (`ignis0-asm/core/blake3.S`)**: zero C, zero Rust, zero `libc`, zero heap allocation; supports arbitrary input lengths (empty, single-chunk `<= 1024 B`, and full binary Merkle tree multi-chunk inputs).
- **Cryptographic wire-hash enforcement in `core/il_vm.S`**: `vm_register_wire` now hashes `buf[0..len-32]` with `blake3_hash` and rejects any tampered `ISF1` Form before registration, walks and validates all `code_len` opcodes with zero trailing garbage, fixes 64-bit pointer-wrap overflows in `skip_string` and `declared_caps`, and validates `OP_TRAP` tag bounds (`<= 0x0A`).
- Fixed the all-zero trailing hash placeholder on `fp_form_s07_l2` in `core/fixed_point.S` with its canonical BLAKE3-256 digest (`07073e26…7cb1`).
- **Real-hardware bare-metal driver fixes (`baremetal/drivers.S`, `baremetal/boot.S`, `baremetal/kernel.S`)**:
  - Added `cld` in `_start32` and `_start64` before string instructions.
  - Probed COM1 16550 UART presence via scratch register (`0x3FF`) + LSR sanity in `bm_drivers_init` and bounded TX waits so modern UART-less PCs never flood `0xFF` or starve PS/2 keyboard input.
  - Handled PS/2 `0xE0` extended scancode prefixes cleanly and tracked Left/Right Shift with an independent 2-bit bitmask.
  - Null-checked Multiboot `mb_info` / `mods_addr`, enforced System V AMD64 16-byte stack alignment across all call sites, added boot-time BLAKE3-256 self-test, and added the `blake3` REPL command.
- **Linux ELF improvements (`linux/main.S`, `core/fmt.S`, `core/simd_q8.S`)**:
  - Replaced the fixed 64 KiB `stdin` buffer with a 64 MiB demand-paged `SYS_MMAP` buffer + truncation detection (`ERROR input_too_large`), unblocking real multi-megabyte `.asmbin` initrds via `--exec-initrd`.
  - Added `--blake3-selftest`, overflow-checked `parse_u64_dec`, and cached CPUID feature detection in `q8_dot_dispatch`.

### 3. Rust `ignis0` `0.4.0` Core & Control-Plane Fixes
- **HAMT `TrieStore` deep-collapse bug (`src/store.rs`)**: fixed `TrieStore::unpin_node` so a lone surviving `Leaf` bubbles up through nested single-child `Branch` ancestors via `TrieStore::collapse`, preserving S-03 substitutive digest canonicity across multi-depth 5-bit prefix collisions.
- **Canonical `FormRegistry::register_wire` indexing (`src/registry.rs`)**: indexed decoded wire Forms by their canonical trailing 32-byte `form_hash` (`BLAKE3(bytes[..len-32])`) instead of double-hashing the full slice, matching `IL.md`, `ignis0-asm`, and `golden.rs`.
- **OOM-safe bounded wire decoder (`src/wire.rs`)**: replaced error-collapsing combinators with a bounded zero-panic `Cursor` returning exact `WireError` variants (`BadMagic`, `BadVersion`, `LebOverflow`, `BadOpcodeTag`, `BadValueTag`, `BadTrapTag`, `BadBool`, `BadUtf8`, `Truncated`, `TrailingGarbage`), capping `Vec::with_capacity` against remaining bytes to prevent OOM DoS, and enforcing canonical minimal-byte LEB128 + strict `u128` 19th-byte overflow checks.
- **Verifier & RSI hardening (`src/verify.rs`, `src/rsi_harness.rs`, `src/exec.rs`)**:
  - `verify()` rejects `rule == "genesis"` when `parents` is non-empty (`VerifyError::GenesisWithParents`).
  - `verify_strict()` enforces **Axiom A2 / Invariant I2 capability monotonicity** (`VerifyError::CapabilityEscalation`), rejecting derived Forms that mint capabilities not held by any parent in the ledger.
  - `RsiIgnitionHarness::run_epoch` dissolves any split child attention token if a post-`Split` opcode (such as `Invoke`) traps, preventing `I6` budget leaks, and guards `per_epoch_budget == 0`.
  - Fixed swapped `Opcode::Eq` error messages and added `Hash` operand type validation to `Append`, `Why`, and `BindSlot`.
- **Expanded A9.4 cross-substrate suite (`src/asm_harness.rs`)**: `ignis0 asm-verify` now checks 8 differential cases across Rust `ignis0` and `ignis0-asm`, including `--blake3-selftest`, `SELFHASH`/`EQ`/`ASSERT` parity, and cryptographic rejection of tampered `ISF1` wire hashes.

### 4. Kernel Specification, `.form`, and `.proof` Audit Fixes
- Eliminated all **14 non-IL opcodes** (`SWAP`, `PAIR_FIRST`, `PAIR_SECOND`, `PAIRPROJ`) across 7 `.form` files (`S-05`, `S-08`, `forest-schema`, `s08-ops`, `primitives`, `parser-bytes`, `intrinsics`) so every one of the 287 Forms uses strictly the 35 IL opcodes.
- Added missing `:type-tag`, `:declared-caps`, `:declared-traps`, and `:arity` headers to `kernel/forms/helpers/compute.form`, aligned `PROOF_CHECKER_HASH` in `helpers/s09-ops.form`, added `EMPTY_BYTES` and `SELF_ATTENTION_ID` to `kernel/manifest.json`, and fixed stale opcode-count (`34` → `35`) and ULEB128 `u128` max-byte (`10` → `19`) docs in `kernel/IL.md`.
- Repaired mismatched s-expression parentheses across **10 primary `.proof` files** (`S-01`..`S-07`, `S-09`..`S-11`) and added a permanent CI balance gate in `.github/workflows/ci.yml`.

---

## Verification Summary

| Check | Result |
|---|---|
| `ignis0` Rust test suite (`cargo test --locked`) | **171 passed, 0 failed** (1 ignored golden-regen helper) |
| `ignis0` formatting & clippy (`--all-targets --all-features -- -D warnings`) | **PASS** |
| `ignis0` reproducible release build (consecutive clean builds) | **Byte-identical SHA-256** |
| `ignis0 seal-seed --kernel ../kernel` | **PASS** — 39 files, 287/287 Forms, 7,625 opcodes, 49 immediates, round-trip verified |
| `make -C ignis0-asm test` | **PASS** — 18 KB zero-libc ELF + 23 KB Multiboot 1 kernel, BLAKE3-256 + A9.3 + AVX2 Q8 |
| `ignis0 asm-verify` (A9.4 cross-substrate parity) | **PASS** — 8/8 differential cases (incl. BLAKE3 tamper rejection) |
| `ignis0 bench-allocator` (S-05 vs FIFO + independent I6/I7 checker) | **PASS** — `19/60` on-time, `0` I6 violations, cheat-mint rejected |
| `bash tools/build-iso.sh --test-qemu` (live `-cdrom` QEMU boot) | **PASS** — BLAKE3-256 + A9.3 + `IGSB` seed + `ASMB` Q8 GEMV + REPL `halt` |
| Status dashboard drift (`tools/status/build-status.sh`) | **Zero drift** |

---

## Artifacts Attached by CI (`.github/workflows/release-iso.yml`)

- `ignissynth-ignition-appliance.iso` — Hybrid BIOS + UEFI bootable zero-OS ignition appliance image (`ignis0/asm-x86_64/0.2.0` + `IGRD` v1 initrd).
- `ignissynth-ignition-appliance.iso.sha256` — SHA-256 checksum for verification before booting or flashing.
