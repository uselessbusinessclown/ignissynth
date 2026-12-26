# Security Policy

This document covers the security posture of the `ignissynth`
research repository. It is **not** a production security policy: nothing
in this repo is intended to run untrusted Forms or untrusted substances
in a hostile environment.

## Scope

Three artefacts live in this repo:

1. **The IgnisSynth specification** (`kernel/`, `axioms/`, `synthesis/`,
   `breakdown/`, `docs/`) — Markdown, `.form` files, `.proof` files,
   and `manifest.json`. These are *specifications*, not running code.
   Security-relevant bugs here are inconsistencies, ambiguities, or
   contract violations between sections.

2. **The `ignis0` Rust stage-0 substrate** (`ignis0/`) — a Rust crate that
   implements the IL interpreter, persistent `TrieStore`, `FormEnvelope`
   gating control plane, RSI harness, and `IGRD` initrd packager. This is
   *executable* code with a real attack surface (parser, wire codec,
   capability dispatch).

3. **The `ignis0-asm` pure x86-64 assembly stage-0 substrate** (`ignis0-asm/`)
   — a zero-C, zero-`libc` 18 KB static Linux ELF and 23 KB bootable
   Multiboot 1 bare-metal ignition appliance kernel. Its attack surface is
   intentionally minimal (no OS, no network stack, no filesystem, static
   BSS tables, pure-assembly BLAKE3-256 cryptographic wire-hash verification,
   and overflow-safe bounds checks on `ISF1`/`IGRD`/`IGSB`/`ASMB` inputs).

Per axiom A9.2, both `ignis0` and `ignis0-asm` are *external* substrates
that IgnisSynth depends on. They live in this repo during the scaffold phase.

## Non-goals for the stage-0 scaffold

`ignis0` v0.x and `ignis0-asm` v0.2 are research scaffolds. The following
are **explicitly out of scope** and should not be assumed to hold:

- **No OS-level sandboxing in `ignis0`.** `ignis0` runs Forms in-process.
  A malicious Form with the right capabilities can make network calls (via
  `Synthesis/infer/v1`), invoke local binaries/serial devices (via
  `Synthesis/infer-asm/v1`), or dispatch GPU compute. Do not run untrusted
  Forms.
- **No full `S-08` proof checker.** Step 4 of the ignition sequence
  (`kernel/IGNITION-BOOTSTRAP.md` § Step 4) is not yet running inside the
  habitat. `FormEnvelope` (`ignis0/src/verify.rs`) enforces derivation
  lineage, canonical BLAKE3 hashes, parent capability monotonicity (A2/I2
  in `verify_strict`), capability containment, and coarse `ProofStatus`
  gating, while full natural-deduction proof walking awaits live seed
  execution.
- **No signed substances.** There is no signature step on `S-03.seal`
  and no signature check on `S-03.read`. Substance hashes attest to byte
  content, not provenance.
- **No durable disk store.** Both `SubstanceStore` (`HashMap`) and
  `TrieStore` (persistent HAMT with substitutive BLAKE3 digests) live in
  memory; `ignis0-asm` operates purely in identity-mapped physical RAM.
- **No multi-tenant isolation.** A single `Interpreter` shares one
  `CapabilityRegistry` and one `Store` across all call frames.

If you need any of these properties, do not use `ignis0` v0.x in production.

## Capability threat model

The `INVOKE` opcode is the only IL surface that crosses the
substrate/Form boundary. All non-IL effects flow through it:

| Capability | Descriptor | What it can do | Trust level |
| --- | --- | --- | --- |
| `Synthesis/infer/v1` | `ignis0/capability/Synthesis/infer/v1` | HTTP POST to the inference server URL configured by `IGNIS0_INFER_URL` (`--features infer`) | **Trusted to the URL** — defaults to `http://localhost:11434`, env-overridable |
| `Synthesis/infer-asm/v1` | `ignis0/capability/Synthesis/infer-asm/v1` | Zero-HTTP dispatch to a local static assembly LLM (`llm.asm`), raw subprocess, or COM1 bare-metal serial appliance; enforces `I7` zero-temperature determinism and records BLAKE3 `HarnessAttestation` | **Trusted to the local binary / serial device** — no network stack; host controls configured paths |
| `Compute/gpu/v1` | `ignis0/capability/Compute/gpu/v1` | Compile and dispatch arbitrary WGSL via wgpu (`--features gpu`) | **Trusted to the GPU driver** — shader bugs can hang or crash the driver |

### Bare-metal self-modification boundary (`A7` + `A9.4` + `I6`)

The bare-metal assembler pivot explicitly forbids letting an LLM directly
patch x86-64 machine code or touch hardware registers at runtime:

- Every LLM synthesis output is treated as an untrusted byte sequence,
  parsed into a `FormEnvelope`, and gated by `verify::verify_strict`
  (canonical BLAKE3 hash, parent linkage, declared capabilities, **Axiom
  A2 / Invariant I2 parent capability monotonicity**, `ProofStatus::Verified`,
  and **zero unresolved `open_obligations`**) plus optional live `ignis0-asm`
  A9.4 cross-substrate verification before promotion (`ignis0/src/rsi_harness.rs`).
- Every RSI synthesis epoch divides a fixed root budget via IL `Opcode::Split`
  backed by `AttentionPool` (`I6` conservation); exceeding the fixed budget
  traps `EOverBudget` *before* invoking the model, and any post-`Split`
  invocation trap dissolves the child token cleanly with zero tick leakage.
- Allocator policy proposals are checked by `IndependentConservationChecker`
  (`ignis0/src/attention_experiment.rs`), which ignores self-declared
  `Verified` labels and independently verifies `I6` conservation, memory
  limits, and byte-exact `I7` BLAKE3 replay across 200 randomized fuzz trials.
- Replacing the stage-0 substrate itself is always an offline atomic
  checkpoint → swap → A9.3 fixed-point verification → resume per **A9.4**.

### Trust assumptions

- **Cap registration is privileged.** Anyone who can construct the
  `CapabilityRegistry` (i.e. the host process embedding `ignis0`) can
  bind any `Hash` to any backend.
- **`from_env()` reads environment variables.** `InferenceConfig::from_env()`
  and `AsmHarnessConfig::from_env()` read `IGNIS0_*` env vars. A process
  inheriting a hostile environment will dispatch to attacker-controlled
  endpoints or binaries.
- **CapId stability is a hard interface.** The BLAKE3 hashes of the
  descriptor strings in `capability.rs` and `asm_harness.rs` are part of
  the ABI. Changing a descriptor string is a breaking change.

### What `INVOKE` does NOT do

- It does not enforce delegation trees, expiration, or rate limits at
  stage-0 beyond `cap_view.contains(c)`.
- It does not isolate stateful external capability backends between sibling
  frames (though `Synthesis/infer-asm/v1` defaults to stateless, greedy,
  bit-exact deterministic invocations).

## Wire codec, Multiboot initrd & ISO attack surface

- **`ignis0/src/wire.rs`** decodes `ISF1` Form bytes via a bounded zero-panic
  cursor that validates canonical minimal-byte LEB128, checks `u128` 19th-byte
  overflow bits, caps all `Vec::with_capacity` allocations against remaining
  input bytes (preventing OOM DoS from crafted counts), verifies the trailing
  BLAKE3-256 self-hash, and reports exact `WireError` variants. Backed by the
  `cargo-fuzz` harness under `ignis0/fuzz/` plus 1,024-form randomized
  round-trip tests in `ignis0/tests/wire.rs`.
- **`ignis0-asm/core/il_vm.S`, `core/blake3.S` & `core/initrd.S`** run in ring 0
  on bare metal with zero dynamic allocation; `vm_register_wire` cryptographically
  verifies every `ISF1` Form's trailing 32-byte BLAKE3-256 hash using pure
  x86-64 assembly (`core/blake3.S`), validates the entire opcode stream with
  zero trailing garbage, and applies overflow-safe bounds checks to every
  ULEB128 read, `declared_caps` slice, `skip_string`, `OP_TRAP` tag, `IGRD`
  slice, and `ASMB` weight-matrix access before dereferencing.
- **Bootable ISO releases (`ignissynth-ignition-appliance.iso`)** are built
  from source in GitHub Actions (`.github/workflows/release-iso.yml`),
  live-boot verified in QEMU (`-cdrom`), and accompanied by a `.sha256`
  digest. Verify the SHA-256 checksum before flashing or booting an ISO.

## Disclosure

This is a research repository with no SLA. That said:

- **Prefer GitHub Security Advisories** for anything that could be a
  real exploit on a `ignis0` host: parser panics, capability escapes,
  hash collisions, signature forgeries (when signatures land).
- **Open a public issue** for spec-level inconsistencies, contract
  bugs, or anything that is clearly a bug but not exploitable.
- Do not include zero-day exploits in public commits or PRs.

When reporting, please include:

- The commit SHA the report applies to
- A reproduction (Form bytes, IL trace, or the `.form` source)
- Expected vs actual behaviour (which trap fires, or which trap
  *should* fire and does not)
- For substrate bugs: the cargo features used (`infer`, `gpu`, or none)

We will respond on a best-effort basis.

## Boundary summary

```
┌────────────────────────────────────────────────────────────┐
│ Host process (your code)                                   │
│   ┌─────────────────────────────────────────────────────┐  │
│   │ ignis0::Interpreter                                 │  │
│   │   ┌────────────────────┐   ┌──────────────────────┐ │  │
│   │   │ IL execution       │   │ CapabilityRegistry   │ │  │
│   │   │ (35 opcodes, pure) │──▶│ (THIS IS THE BOUNDARY) │ │
│   │   └────────────────────┘   └──────────┬───────────┘ │  │
│   └────────────────────────────────────────┼─────────────┘  │
│                                            ▼                │
│                              ┌─────────────────────────┐    │
│                              │ Inference HTTP / wgpu   │    │
│                              └─────────────────────────┘    │
└────────────────────────────────────────────────────────────┘
```

Everything inside `IL execution` is a pure interpreter over an
in-memory store. Everything outside the `CapabilityRegistry` boundary
is the host's responsibility to constrain.
