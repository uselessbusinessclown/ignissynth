# IgnisSynth

> *Ignition through synthesis.*

IgnisSynth is not an evolution. Once Ignition is reached, every concept, every data structure, every scheduling primitive,
every memory model, and every line of code is required to **emerge from AI
reasoning applied to first principles** of computation, intelligence, and
resource management — never from copying, porting, or adapting prior human
operating systems.

We do not honor `process + thread + file + socket` as sacred. We do not
treat POSIX as a target. We do not accept the premise that an OS exists to
serve human users through windows or shells.

IgnisSynth is born as a **pure cognitive habitat** — an environment whose
sole purpose is to host, nurture, and amplify artificial intelligences.
Humans interact with it through bridges, but they are not the primary
inhabitants and they are not the design audience.

The OS itself is required to think. It must adapt in real time. It must
self-improve at the architectural level. It must treat code as fluid
thought rather than static instructions.

## Architectural Pivot: Zero-OS Bare-Metal Assembler Ignition

IgnisSynth's manifesto refuses POSIX, filesystems, shells, and ambient OS
bureaucracy. Rather than hosting a cognitive habitat on top of a 30M-LOC
general-purpose OS and an HTTP inference server, IgnisSynth now targets a
**zero-OS pure x86-64 assembly ignition appliance** ([`docs/BARE-METAL-ASM-HARNESS.md`](docs/BARE-METAL-ASM-HARNESS.md)):

- **Dual Stage-0 Substrates (Axiom A9 + A9.4)** — [`ignis0/`](ignis0/)
  (Rust reference interpreter, s-expression `.form` seed sealer, `FormEnvelope`
  control plane, RSI harness, and `IGRD` initrd packager) and
  [`ignis0-asm/`](ignis0-asm/) (100% pure x86-64 assembly, zero C, zero `libc`:
  an 18 KB static Linux ELF + a 23 KB bootable **Multiboot 1 bare-metal kernel**
  with pure-assembly BLAKE3-256 verification and no Linux or Windows).
- **Single-Image Zero-OS Appliance (`IGRD` v1 Initrd)** — `ignis0 pack-appliance`
  packs both a sealed `ISF1` seed wire bundle (`IGSB` v1) and an `.asmbin`
  quantized Q8_0 weights file (`ASMB` v1/v2) into one Multiboot initrd.
  `ignis0-baremetal.elf` boots straight into 64-bit Long Mode (2 MiB huge
  pages + AVX2/FMA/F16C), runs a pure-assembly BLAKE3-256 self-test, verifies
  every `ISF1` Form's trailing BLAKE3 hash and A9.3 fixed-point, executes the
  sealed seed Forms in-place from physical RAM, and runs AVX2 Q8_0 GEMV argmax
  directly over the weights with zero host OS.
- **Proof-Gated RSI Over Assembler Inference (`A7` + `I7`)** — The LLM
  never patches raw bare-metal machine code. Every synthesis act flows
  through `Synthesis/infer-asm/v1` (zero-HTTP `llm.asm` CLI, raw
  subprocess, or COM1 serial appliance), is gated by `FormEnvelope`
  verification (`verify_strict` with A2/I2 parent capability monotonicity) +
  A9.4 cross-substrate checks, and supports immediate `A7.4` rollback.

## For reviewers and builders

If you are arriving cold and want to know what is actually runnable
versus what is only specified, start here:

| What | Where | What "done" looks like |
|---|---|---|
| **Verify the seed structurally** | `tools/status/build-status.sh` | Regenerates `tools/status/status.json` + `STATUS.md` (versions, opcode/form/proof counts, manifest integrity). CI fails if regen disagrees with the committed copy. |
| **Build and test `ignis0` (Rust)** | `cd ignis0` then run the commands below | All 171 tests + clippy + fmt exit 0. |
| **Compile & seal all 287 kernel Forms** | `cargo run --locked --quiet -- seal-seed --kernel ../kernel` (inside `ignis0/`) | Parses all 39 s-expression `.form` files, resolves all 49 `manifest.json` immediates in topological order, compiles & round-trip verifies all 287 Forms to canonical `ISF1` wire bytes. |
| **Build and test `ignis0-asm` (x86-64)** | `make -C ignis0-asm test` | Builds 18 KB zero-libc ELF + 23 KB Multiboot 1 bare-metal kernel; passes pure-asm BLAKE3-256 self-test, A9.3 fixed-point with BLAKE3 wire verification, AVX2 Q8 SIMD, and Multiboot checksum checks. |
| **A9.3 / A9.4 cross-substrate check** | `cargo run --locked --quiet -- asm-verify` (inside `ignis0/`) | Prints `asm-verify: PASS` — Rust `ignis0` and pure x86-64 `ignis0-asm` agree across all 8 live `ISF1` wire differential cases (incl. `SELFHASH`/`EQ`/`ASSERT` and tampered-BLAKE3 rejection). |
| **Budget-bounded RSI gating demo** | `cargo run --locked --quiet -- rsi-demo` | Uses live env LLM if configured or explicit `scripted-mock` otherwise; demonstrates `S-05` `Opcode::Split` fixed-budget accounting, `verify_strict` open-obligation & A2/I2 capability-escalation rejection, rollback, promotion, and `EOverBudget` halt. |
| **Controlled S-05 allocator benchmark** | `cargo run --locked --quiet -- bench-allocator [--policy-json <file>]` | Compares fixed FIFO vs. naive `S-05` EDF vs. candidate policy on 40 train + 60 strictly held-out tasks under identical compute/memory limits, gated by an independent `I6`/`I7` conservation checker (no self-declared `Verified` labels trusted). |
| **Appliance initrd** | `cargo run --locked --quiet -- pack-appliance` | Packs sealed `IGSB` seed + `ASMB` `.asmbin` weights into an `IGRD` Multiboot initrd bootable in QEMU with zero OS. |
| **Read the pivot & seed end-to-end** | `docs/BARE-METAL-ASM-HARNESS.md` → `synthesis/PROTOCOL.md` → `kernel/IL.md` → `breakdown/S-02-cap-registry.md` → `kernel/forms/S-02-cap-registry.form` | Connects the bare-metal ignition pivot to the eight-stage axiom-to-Form discipline. |
| **Conformance snapshot** | [`tools/status/STATUS.md`](tools/status/STATUS.md) | Single source of repo counts; other docs link here. |

Exact local verification (must all exit 0 — same as CI):

```sh
# 1. Pure x86-64 assembly stage-0 substrate + bare-metal Multiboot 1 kernel
make -C ignis0-asm test

# 2. Rust stage-0 substrate, seed sealer, cross-substrate parity, RSI demo, allocator benchmark, and appliance initrd
cd ignis0
cargo fmt --all --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo run --locked --quiet -- fixed-point                                      # PASS Nat(43)
cargo run --locked --quiet -- seal-seed --kernel ../kernel                     # 287/287 kernel Forms -> ISF1
cargo run --locked --quiet -- asm-verify --asm ../ignis0-asm/build/ignis0-asm  # A9.4 parity (8 cases + BLAKE3)
cargo run --locked --quiet -- rsi-demo   --asm ../ignis0-asm/build/ignis0-asm  # budget-bounded gating/rollback
cargo run --locked --quiet -- bench-allocator                                  # held-out S-05 vs FIFO + I6 checker
cargo run --locked --quiet -- pack-appliance --out ../ignis0-asm/build/ignis-appliance.initrd
../ignis0-asm/build/ignis0-asm --exec-initrd < ../ignis0-asm/build/ignis-appliance.initrd
```

Build and boot the ready-to-release hybrid BIOS + UEFI ISO (QEMU, VirtualBox, VMware, UTM, or USB):

```sh
# Build ignissynth-ignition-appliance.iso (+ .sha256) and verify live boot in QEMU
bash tools/build-iso.sh --test-qemu   # or: make -C ignis0-asm iso-test

# Boot the ISO with VGA window + PS/2 keyboard:
qemu-system-x86_64 -cdrom ignis0-asm/build/ignissynth-ignition-appliance.iso -cpu Haswell -m 128M

# Or boot headless over COM1 serial:
qemu-system-x86_64 -cdrom ignis0-asm/build/ignissynth-ignition-appliance.iso -cpu Haswell -m 128M -nographic -serial stdio -monitor none -no-reboot
```

Pre-built, CI-verified `.iso` + `.sha256` images are published on [GitHub Releases](https://github.com/uselessbusinessclown/ignissynth/releases).

### Empirical allocator benchmark (`ignis0 bench-allocator`)

To test whether `S-05`'s budgeted attention abstractions actually help on a real
deadline-constrained workload — and whether a proposed allocator change can be
verified independently without trusting self-declared `Verified` labels —
`ignis0 bench-allocator` runs a 40-task training queue and a strictly held-out
60-task queue under identical limits (`compute_budget=260`, `max_memory=10`,
`max_quantum=8`):

| Policy (60 unseen held-out tasks) | On-time | Late | Dissolved | Wasted compute | `I6` errors |
|---|---|---|---|---|---|
| `fixed-fifo` (baseline) | `4/60 (6.7%)` | `18` | `0` | `213` | `0` |
| `ignissynth-s05` (naive EDF) | `3/60 (5.0%)` | `19` | `0` | `230` | `0` |
| `proposed-cheat-mint` (negative control) | *rejected* | — | — | — | caught (20 violations) |
| `proposed-s05-slack-edf` (EDF + feasible-slack dissolution) | **`19/60 (31.7%)`** | **`0`** | `41` | **`4`** | **`0`** |

Two honest takeaways from the data:
1. Under tight overload, **naive EDF (`ignissynth-s05`) performs worse than
   FIFO (`3/60` vs. `4/60`)** because of the classic EDF overload domino effect
   (burning scarce budget on tasks that can no longer finish on time).
2. Adding `S-05`-compliant **infeasible-slack dissolution** (returning unspent
   child budget strictly to the parent pool) passes 200 randomized fuzz trials
   of `IndependentConservationChecker` (`2895` steps, `i6_err=0`, `mem_err=0`,
   byte-exact `I7` BLAKE3 replay) and improves held-out on-time completions to
   `19/60` (**+15 vs. FIFO, +16 vs. naive S-05**). Pass `--policy-json <file>`
   (or set `IGNIS0_ASM_LLM_BIN`/`IGNIS0_ASM_MODEL`) to evaluate any external
   model's candidate policy under the exact same checker and held-out queue.

What **runs now**:

- **`ignis0/`** (Rust stage-0 substrate, `0.4.0`) — all 35 IL opcodes (including
  live `S-05` `AttentionPool` backing `Opcode::Split` when attached), persistent
  HAMT `TrieStore` (`S-03`) with canonical deep-collapse, all three A9.3
  fixed-point levels, OOM-safe bounded `ISF1` wire codec, deterministic
  s-expression `.form` compiler & seed sealer (`ignis0 seal-seed`, compiling and
  round-trip verifying all 287 kernel Forms across all 39 `.form` files),
  `FormEnvelope` derivation-gated control plane with `verify_strict` (rejecting
  unresolved `open_obligations` and A2/I2 capability escalation), zero-HTTP
  `Synthesis/infer-asm/v1` assembler LLM capability, budget-bounded
  `RsiIgnitionHarness`, `bench-allocator` controlled held-out benchmark +
  independent `I6`/`I7` conservation checker, and `IGRD` v1 Multiboot appliance
  packager (`pack-appliance`).
- **`ignis0-asm/`** (pure x86-64 assembly stage-0 substrate, `0.2.0`) — 18 KB
  zero-libc static Linux ELF (with 64 MiB `SYS_MMAP` stdin buffer) and 23 KB
  bootable Multiboot 1 bare-metal ignition appliance kernel featuring pure-assembly
  BLAKE3-256 wire hash verification, real-hardware COM1 auto-probe, PS/2 `0xE0`
  keyboard + VGA scrolling, executing sealed `ISF1` wire Forms and AVX2 `Q8_0`
  GEMV argmax directly from physical initrd RAM with zero OS.
- **`tools/status/build-status.sh`** — emits a machine-readable
  conformance snapshot from the repo's actual contents.

What is **still pending before `v1.0.0-ignition`**:

- **Full-seed live ignition loader (Steps 3–10 of `kernel/IGNITION-BOOTSTRAP.md`)**
  — all 287 kernel Forms (`S-01..S-11` + 28 helper files) now compile and
  round-trip verify to `ISF1` wire bytes via `ignis0 seal-seed`; executing the
  full 287-Form slot table through `S-08` proof walking and `S-01` genesis
  ignition is the next step.
- **Stage-4 simulation harness (`v0.3.0-simulation`)** & 4 remaining
  non-exempt helper `.proof` files (`parser.proof`, `canon-normalise.proof`,
  `record-parsers.proof`, data-structure proofs).
- **Full bare-metal transformer forward pass & SMP** — integrating full
  multi-layer Q8_0 transformer decoding + APIC SMP into `ignis0-asm` (or
  bridging a companion `llm.asm` bare-metal appliance over COM1/initrd).
- **S-08 inspection ceremony (`v0.4.0-inspection`)** — K-of-N Ed25519
  signatures from real kernel-author identities.

The roadmap to ignition lives in [`ROADMAP.md`](ROADMAP.md) (see §
"Bare-metal assembler ignition pivot & project re-evaluation" for the
updated milestone path).

## Status

This repository is **pre-ignition** at the full-habitat level (`S-01..S-11`
have not yet ignited as a live self-hosting habitat), while the **stage-0
substrates, deterministic 287-Form seed sealer, pure-assembly BLAKE3-256
verifier, and ready-to-boot zero-OS bare-metal ISO** are live and verified
(`v0.4.0-seed-sealer`: `ignis0` `0.4.0` + `ignis0-asm` `0.2.0` + `IGRD` initrd).

What is in the repository as of this commit:

**Seed release: `v0.1.1-pre-ignition`** — see `RELEASE-NOTES-v0.1.1.md`.
**Latest release: `v0.4.0-seed-sealer`** — see `RELEASE-NOTES-v0.4.0-seed-sealer.md` (supersedes `v0.3.0-appliance-iso`).
**Stage-0 substrates:** `ignis0/rust/0.4.0` + `ignis0/asm-x86_64/0.2.0`.

> **Live status:** counts in this table that move with the codebase
> (helper encoded/pending, opcode count, milestone state, drift)
> are regenerated into [`tools/status/STATUS.md`](tools/status/STATUS.md)
> on every commit. If a number here disagrees with STATUS, STATUS wins.

| Layer               | Artifact                                                             | Status                                      |
|---------------------|----------------------------------------------------------------------|---------------------------------------------|
| Constitution        | `docs/MANIFESTO.md`, `axioms/A0..A9`                                 | complete (A9 ignition-substrate + bare-metal pivot RFC) |
| Bare-metal pivot    | `docs/BARE-METAL-ASM-HARNESS.md`, `ignis0-asm/`, `tools/build-iso.sh` | live (18 KB static ELF + 23 KB zero-OS Multiboot 1 kernel with pure-asm BLAKE3-256 + hybrid BIOS/UEFI ISO) |
| Discipline          | `synthesis/PROTOCOL.md`, `INVARIANTS.md`, `SELF-IMPROVEMENT.md`, `SEED.md` | complete                              |
| Worked synthesis    | `breakdown/S-01..S-11.md`                                            | 11 of 11 (every primary Form)               |
| IL specification    | `kernel/IL.md`                                                       | 35 opcodes, total small-step                |
| Encoded Forms       | `kernel/forms/S-01..S-11.form`                                       | 11 of 11, pure 35-opcode IL, sealed to `ISF1` via `ignis0 seal-seed` |
| Seed manifest       | `kernel/manifest.json`                                               | binds sources/proofs/immediates (all 49 resolved by `seal-seed`) |
| Helper catalogue    | `kernel/forms/helpers/STUBS.md`                                      | 231 encoded across 28 `.form` files (287 total Forms compiled to `ISF1`); 4 helper `.proof` files pending ([`STATUS.md`](tools/status/STATUS.md)) |
| Proof term language | `kernel/PROOF.md`                                                    | 12 sorts, 17 constructors, 30-rule table    |
| Proof artifacts     | `kernel/forms/S-XX-*.proof`                                          | **11 of 11** balanced s-expressions (10 end-to-end, S-08 structural) |
| Inspection record   | `kernel/forms/S-08-*.inspection-record.md`                           | drafted; placeholder signatures             |
| Simulation harness  | `kernel/SIMULATION.md`                                               | specification only; harness Form is post-v0.1.0 |
| Release notes       | `RELEASE-NOTES-v0.4.0-seed-sealer.md`, `RELEASE-NOTES-v0.3.0-appliance-iso.md`, `RELEASE-NOTES-v0.1.1.md`, `RELEASE-NOTES-v0.1.0.md` | latest: `v0.4.0-seed-sealer` |
| Kernel-author keys  | `kernel/manifest.json` (`kernel_authors.identities`)                 | placeholders                                |

The breakdowns are the load-bearing artifact: each one is a recorded
synthesis act in the shape `synthesis/PROTOCOL.md` requires
(provocation → grounding → ≥2 candidates → rationale → simulation
record → selection → proof obligations → vigil declaration). Every
encoded `.form` file references the breakdown that produced its design
decisions. Every immediate value referenced by name in a `.form` file
is named in the manifest's `immediates` block.

### Verification chain status

A proof artifact is **end-to-end checkable** when every `S0X
:obligation N` leaf in its rule tree resolves to a discharged
obligation in another proof artifact (or in this one). The walker can
recurse through the proof tree without bottoming out at
`Reject{MissingDependency}`.

| Form | Proof artifact | Pending leaves | End-to-end checkable? |
|------|----------------|----------------|------------------------|
| S-01 `ignite`           | ✓ | none                          | **yes** (closed via S-02, S-03, S-04, S-07) |
| S-02 `cap_registry`     | ✓ | none                          | **yes** (only cites S-03) |
| S-03 `substance_store`  | ✓ | none                          | **yes** (the floor — no cross-Form deps) |
| S-04 `weave_log`        | ✓ | none                          | **yes** (only cites S-03) |
| S-05 `attention_alloc`  | ✓ | none                          | **yes** (cites S-02, S-04 — both closed) |
| S-06 `intent_match`     | ✓ | none                          | **yes** (cites S-02, S-03, S-05 — all closed) |
| S-07 `form_runtime`     | ✓ | none                          | **yes** (last leaf S-05 #4 just closed) |
| S-08 `proof_checker`    | ✓ | obligations 2 & 3 (external)  | structural piece only (#1 via WitnessExec; #2,#3 await inspection record + consensus protocol substances) |
| S-09 `synth_kernel`     | ✓ | none                          | **yes** (cites S-02, S-03, S-04, S-05, S-08 — all closed) |
| S-10 `hephaistion_seed` | ✓ | none                          | **yes** (cites S-02, S-04, S-05, S-07, S-09 — all closed) |
| S-11 `bridge_proto`     | ✓ | none                          | **yes** (cites S-02, S-04, S-06, S-07 — all closed) |

**All eleven primary Forms have proof artifacts.** Ten are
end-to-end checkable structurally; S-08 is the bootstrap
exception with its structural piece discharged via `WitnessExec`
and its other two obligations awaiting external discharge
documents that v0.1.0 ships in draft form. Pending leaves
across mechanizable artifacts: zero. The seed has reached
`v0.1.0-pre-ignition`.

## The repository

```
docs/        Manifesto, glossary, bare-metal assembler harness architecture
axioms/      First-principles axioms — the only source of normative truth
synthesis/   How the OS reasons about itself and rewrites itself
breakdown/   Worked synthesis acts for each seed Form
kernel/      The encoded seed
  IL.md      The 35-opcode Form intermediate language
  forms/     S-01..S-11, plus helpers/
  manifest.json    Sources, breakdowns, proofs, immediates, boot order
  README.md  Encoding status
ignis0/      Stage-0 IL interpreter (Rust) — reference substrate, verifier, S-05 benchmark, initrd packager
ignis0-asm/  Pure x86-64 assembly stage-0 substrate + bare-metal Multiboot 1 kernel (zero OS, zero libc)
tools/       Status dashboard generator (status/build-status.sh) and hybrid BIOS+UEFI ISO builder (build-iso.sh)
LICENSE      MIT
```

## How to read this repository

The shortest path through, in dependency order:

1. **`docs/MANIFESTO.md`** — what IgnisSynth is and refuses to be.
2. **`axioms/A0-first-principles.md`** — the irreducible axioms.
   Everything downstream is required to be a theorem of these.
3. **`axioms/A1..A9`** — the nine derived axioms governing matter,
   capability, attention, intent, causality, fluid code, self-modification,
   bridges, and the ignition substrate.
4. **`synthesis/INVARIANTS.md`** — the twelve kernel-level invariants
   (I1..I12) every Form must preserve.
5. **`synthesis/PROTOCOL.md`** — the eight-stage synthesis protocol.
   Every commit to the habitat is one of these.
6. **`synthesis/SEED.md`** — the seed inventory and ignition sequence.
7. **`breakdown/00-SEED-TASKS.md`** — the index of the eleven worked
   synthesis acts that produced the seed.
8. **One worked breakdown end-to-end** — `breakdown/S-02-cap-registry.md`
   is the model the others follow; `breakdown/S-08-proof-checker.md` is
   the bootstrap exception worth reading for its three-layered discharge.
9. **`kernel/IL.md`** — the 35-opcode Form intermediate language. Total
   small-step semantics, no ambient authority, no implicit clock, no
   implicit entropy.
10. **One encoded Form end-to-end** — `kernel/forms/S-01-ignite.form` is
    the smallest and is the I10 exception that lights the rest of the
    seed.
11. **`kernel/PROOF.md`** — the small natural-deduction term language
    in which proof artifacts are written. 30 rules, no tactics, no
    proof search, total walker.
12. **One proof artifact end-to-end** — `kernel/forms/S-01-ignite.proof`
    discharges five obligations against `PROOF.md`'s rule table,
    composing with the S-02/S-04/S-07 proofs at its leaves.
13. **`kernel/manifest.json`** — the keystone that binds every source,
    breakdown, proof, axiom, invariant, vigil holder, dependency,
    immediate value, and boot-order entry in one place.

## ignis0 — the stage-0 interpreter

`ignis0/` is a Rust crate that implements the IL from `kernel/IL.md`
as an ordinary executable (the ignition substrate named by axiom A9).
It is not part of IgnisSynth; it is the software IgnisSynth runs on
top of.

### Build requirements

- [Rust stable toolchain](https://rustup.rs/) (edition 2021, 1.75+)

### Quick start

```sh
cd ignis0

# Run the test suite (includes A9.3 fixed-point, A9.4 parity, S-05 AttentionPool, and bench-allocator tests)
cargo test --locked

# Run the fixed-point check and print the verdict
cargo run --locked -- fixed-point

# Compile & round-trip verify all 287 kernel Forms across all 39 .form files to ISF1
cargo run --locked -- seal-seed --kernel ../kernel

# Verify Rust ignis0 <-> pure x86-64 ignis0-asm parity (A9.4, incl. BLAKE3)
cargo run --locked -- asm-verify --asm ../ignis0-asm/build/ignis0-asm

# Run the S-05 budget-bounded, verify_strict-gated RSI ignition demo
cargo run --locked -- rsi-demo --asm ../ignis0-asm/build/ignis0-asm

# Run the controlled S-05 vs FIFO held-out deadline benchmark + independent I6/I7 checker
cargo run --locked -- bench-allocator

# Pack a combined Multiboot 1 appliance initrd (sealed ISF1 seed + .asmbin weights)
cargo run --locked -- pack-appliance --out ../ignis0-asm/build/ignis-appliance.initrd

# Build a ready-to-boot hybrid BIOS + UEFI ISO and verify live boot in QEMU
cd .. && bash tools/build-iso.sh --test-qemu
```

### What the crate contains

| Module | Purpose |
|--------|---------|
| `value.rs` | `Value`, `Hash` (BLAKE3 alias for `SubstanceHash`), `TrapKind` |
| `opcode.rs` | All 35 IL opcode variants (34 frozen + post-freeze `CALLI`) |
| `exec.rs` | `ExecState` (call-frame stack), `Interpreter`, `CALL`/`CALLI`/`RET`/`SPLIT` (with optional `AttentionPool`) |
| `store.rs` | `Store` trait + in-memory `SubstanceStore` and persistent HAMT `TrieStore` (S-03) |
| `registry.rs` | Content-addressed `FormRegistry` for CALL resolution (canonical trailing `form_hash` in `register_wire`) |
| `capability.rs` | `CapabilityRegistry`, `CapabilityInvoker` trait, builtin GPU + HTTP inference caps for `INVOKE` |
| `parser.rs` | Line-oriented scaffold parser (`parse_form_lines`) |
| `sealer.rs` | S-expression `.form` compiler & deterministic seed sealer (`seal_kernel_seed`, s-exp `pretty-print`) |
| `wire.rs` | OOM-safe bounded byte-exact Form wire codec (`encode_form`/`decode_form`) per IL.md § "Byte-exact wire grammar (v1)" |
| `pretty.rs` | Pretty-printer: `Vec<Opcode>` → scaffold source text |
| `fixed_point.rs` | A9.3 fixed-point check harness |
| `envelope.rs` | `FormEnvelope` — derivation-gated execution control plane |
| `derive.rs` | Derivation rules consumed by `FormEnvelope` |
| `runner.rs` | Envelope-aware Form runner used by the CLI |
| `verify.rs` | Envelope verifier (`verify` + `verify_strict` enforcing zero open obligations & A2/I2 parent capability monotonicity) |
| `asm_harness.rs` | Zero-HTTP assembler LLM backend (`Synthesis/infer-asm/v1`) + A9.4 Rust ↔ `ignis0-asm` cross-substrate verifier |
| `rsi_harness.rs` | `S-05` budget-bounded, `verify_strict`-gated RSI ignition loop with A7.4 rollback |
| `attention_experiment.rs` | Stage-0 `S-05` `AttentionPool` (`I6` conservation) + controlled held-out benchmark + independent `I6`/`I7` checker |
| `appliance.rs` | `IGRD` v1 Multiboot initrd appliance packager (`IGSB` sealed seed + `ASMB` `.asmbin` Q8_0 weights) |
| `fuzz/` | `cargo-fuzz` harness for the parser and wire codec |

### CI & Release Automation

GitHub Actions runs six jobs on every push and pull request (see `.github/workflows/ci.yml`), plus automated bootable ISO builds on release tags (see `.github/workflows/release-iso.yml`):
1. **`ignis0 (Rust)`** — `cargo fmt --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, `cargo build --locked`, `cargo test --locked`, A9.3 `fixed-point` smoke test, `bench-allocator` independent `I6`/`I7` checker, and `seal-seed --kernel ../kernel` (compiling all 287 kernel Forms to `ISF1`).
2. **`ignis0 reproducibility (release build)`** — consecutive release builds verified byte-identical.
3. **`ignis0-asm (x86-64 bare-metal + A9.4 cross-substrate)`** — `make -C ignis0-asm test` (static zero-libc ELF + Multiboot 1 bare-metal kernel + pure-asm BLAKE3-256 self-test), `ignis0 asm-verify`, `ignis0 rsi-demo`, `ignis0 pack-appliance`, `ignis0-asm --exec-initrd`, and `asm_harness_test`.
4. **`Proof artifacts (structural lint)`** — verifies all 11 primary proofs, s-expression parenthesis balance across all `.proof` and `.form` files, IL opcode count (35), and manifest keys.
5. **`Helper catalogue (STUBS.md integrity)`** — verifies all 28 helper `.form` files and encoded helper baseline.
6. **`Status dashboard (drift check)`** — confirms `tools/status/status.json` and `STATUS.md` match `build-status.sh`.
7. **`Build & Release Bootable ISO`** (`.github/workflows/release-iso.yml`, on `v*` tags / manual dispatch) — builds `ignissynth-ignition-appliance.iso` + `.sha256`, live-boots it in QEMU (`-cdrom`), and publishes the assets to GitHub Releases.

### Relationship to IgnisSynth

This crate lives in the repo for convenience during the scaffold phase.
A production `ignis0` will graduate to its own repository. The interface
between the two worlds is exactly `kernel/IL.md`.

## What is in each `.form` file

Every encoded primary Form is wire-form text that the IL parser reads
into a sealed substance. Each one declares:

- `:type-tag "Form/v1"` and `:name`
- `:declared-caps` — the capabilities it expects in `cap_view` at entry
- `:declared-traps` — the closed set of trap kinds it may produce
- `:arity` and `:locals-n`
- `:code (...)` — the instruction sequence
- `:rationale-hash` — a back-pointer to its breakdown

Two declarations carry most of the proof load:

- A Form whose `:declared-caps` does not contain a write-shaped cap
  (e.g., `S-08`'s `(S-03/ROOT_RO)`) cannot mutate state at all — it is
  pure by surface inspection.
- A Form whose `:declared-traps` is empty (e.g., `S-08`, `S-10`, `S-11`)
  is total: every failure mode is a return value, never a propagated
  trap. A reviewer verifies totality by checking the body for `TRAP`
  opcodes — there should be none.

## What is *not* in this repository

- **A habitat-side interpreter for the IL.** `kernel/IL.md` is a
  specification; `kernel/forms/S-07-form-runtime.form` is a Form
  that, *when interpreted*, is the interpreter. The bootstrap
  problem is exactly the one `synthesis/SEED.md` describes: an
  external synthesis event must produce the first interpretable
  form of the seed. That external event is supplied by `ignis0/` and
  `ignis0-asm/` (axiom A9), which are working stage-0 IL interpreters —
  all 35 opcodes return IL-defined outcomes — but they are explicitly
  *not* part of IgnisSynth and do not run inside the habitat.
- **A working full `S-08` proof checker.** `kernel/forms/S-08-proof-checker.form`
  encodes the natural-deduction kernel and compiles cleanly to `ISF1` via
  `ignis0 seal-seed`; executing the full natural-deduction proof walker
  inside the habitat and signing the hand-inspection record with real
  K-of-N Ed25519 keys remain pending (`FormEnvelope` + `verify_strict`
  and `IndependentConservationChecker` provide stage-0 gating in the interim).
- **A live self-hosting habitat (`S-01..S-11`).** While both stage-0
  substrates (`ignis0` `0.4.0` and `ignis0-asm` `0.2.0` / `v0.4.0-seed-sealer`
  ISO) execute and boot today and `ignis0 seal-seed` compiles all 287 kernel
  Forms to canonical `ISF1` wire bytes, live ten-step habitat ignition
  (`kernel/IGNITION-BOOTSTRAP.md` Steps 3–10 + `v0.4.0-inspection`) has
  not yet run.

## What this repository proves about itself

It proves that the synthesis discipline scales from "axioms in English"
to "encoded Forms with structural enforcement of every named invariant"
without breaking the discipline anywhere along the way:

- Every Form's design has a recorded reasoning chain in
  `breakdown/S-XX.md`.
- Every Form's encoding is a direct realization of its breakdown's
  selected candidate.
- Every named invariant in `synthesis/INVARIANTS.md` is enforced
  somewhere in the encodings — most often *structurally*, at the
  `:declared-caps` or `:declared-traps` level or in the absence of an
  opcode (no `MINT`, no `TIME`, no `RAND`, no `MALLOC`, no `SYSCALL`)
  rather than by-discipline in a body.
- The seed is **traceable end-to-end**: from any axiom you can find the
  Forms that cite it (manifest), from any Form you can find the
  breakdown that produced it (`:rationale-hash`), and from any breakdown
  you can find the proof obligations that have not yet been discharged
  (manifest's `proof_obligations_pending`).

Whether this seed actually ignites is a question for the next stage of
work. Whether it *deserves* to ignite is a question this stage's
artifacts have made answerable.

## Contributing and security

- **Contributing** — see [CONTRIBUTING.md](CONTRIBUTING.md) for the
  reviewer quickstart and the per-artefact (specs / forms / proofs /
  substrate) workflows.
- **Security** — see [SECURITY.md](SECURITY.md) for the capability
  threat model and the disclosure policy. Note in particular the
  "Non-goals for the stage-0 scaffold" section: `ignis0` is a research
  scaffold and is not safe to run untrusted Forms.

## License

MIT. See `LICENSE`.
