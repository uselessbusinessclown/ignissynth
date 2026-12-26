# ignis0 — stage-0 IL interpreter scaffold

The prototypical Rust implementation of `ignis0`, the stage-0
interpreter named by axiom A9 of IgnisSynth. Written against the
contract in `../kernel/IGNITION-BOOTSTRAP.md`.

## What this is

A compilable, testable Rust implementation that:

1. Enumerates all 35 IL opcodes from `../kernel/IL.md` and
   executes each of them with IL-defined semantics. No opcode
   returns `TrapKind::NotImplemented` from `exec::step` after
   v0.2.4; `NotImplemented` remains in the enum only as a
   scaffold-only marker (e.g. the `max_steps` budget guard)
   and the wire codec refuses to encode it.
2. Wires up the A9.3 fixed-point check harness for **all three
   levels**: direct (F on 42 → 43), one-level indirect via a
   hand-encoded micro-`S-07/execute` wrapper that `CALL`s F,
   and two-level indirect via a second wrapper that `CALL`s
   the first. Each indirect level is registered through
   `FormRegistry::register_wire` and produces a call chain
   whose observed frame depth matches the expected 2 / 3.
3. Implements the byte-exact `ISF1` Form wire codec (`src/wire.rs`)
   per `IL.md` § "Byte-exact wire grammar (v1)": encode +
   decode, round-trip over all 35 opcodes, 7 Value variants,
   and 11 TrapKind variants.
4. Provides a capability dispatch table (`src/capability.rs` +
   `src/asm_harness.rs`) with a `CapabilityInvoker` trait, built-in
   GPU compute (`Compute/gpu/v1`), HTTP inference (`Synthesis/infer/v1`),
   and zero-HTTP pure-assembly / bare-metal serial inference
   (`Synthesis/infer-asm/v1`) with BLAKE3 `HarnessAttestation` receipts.
5. Implements both an in-memory `SubstanceStore` and a persistent
   HAMT `TrieStore` (`src/store.rs`, matching `kernel/types/Trie.md`
   and `S-03`'s substitutive BLAKE3 `digest` contract).
6. Pairs with [`../ignis0-asm/`](../ignis0-asm/) (the 23 KB zero-OS
   pure x86-64 Multiboot 1 ignition appliance with pure-assembly BLAKE3-256)
   via A9.4 cross-substrate verification (`asm-verify`), a budget-bounded
   proof-gated RSI harness (`rsi-demo`, enforcing `S-05` `Opcode::Split` +
   `verify_strict` with A2/I2 parent capability monotonicity), a controlled
   held-out allocator benchmark with an independent `I6`/`I7` conservation
   checker (`bench-allocator`), and the `IGRD` v1 Multiboot initrd packager
   (`pack-appliance`).
7. Compiles and seals all 39 s-expression `.form` files (287 Forms across
   `S-01..S-11` + 28 helper files) into canonical, round-trip-verified `ISF1`
   wire bytes via `src/sealer.rs` (`ignis0 seal-seed`) and supports both
   line-oriented and s-expression `.form` files in `ignis0 pretty-print`.

## What this is *not*

- A production self-hosting habitat. Without an attached stage-0
  `AttentionPool`, `SPLIT` preserves its bootstrap `EOverBudget` trap;
  `APPEND` traps `EStale` (no weave log) and `BINDSLOT` traps
  `EUnauthorised` (no kernel mutation cap in stage-0).
- A full `S-08` proof checker or ten-step live ignition loader. Step 2
  (A9.3 fixed-point check), A9.4 cross-substrate verification, and
  deterministic `ISF1` sealing of all 287 kernel Forms (`seal-seed`) are
  live; Step 4 (`S-08` proof walker) and Step 5 (K-of-N Ed25519
  inspection signature checks) remain pending.

## Note on the opcode count

`kernel/IL.md` § Opcodes enumerates 35 opcodes (4 stack/locals +
4 arith + 5 control + 4 structure + 4 substance + 4 capability +
2 weave + 2 attention + 2 trap + 4 reflection). The 34→35 bump
added `CALLI` (indirect call, opcode tag `0x22`) so that
`READSLOT + CALLI` composes into slot-based dynamic dispatch;
direct `CALL` with an immediate hash is retained for statically
known targets. The IL prose and all cross-references now
consistently say "Thirty-five". This scaffold implements all 35.

## Running

```sh
cd ignis0
cargo test --locked                                                           # full test suite
cargo run --locked -- fixed-point                                             # A9.3 verdict
cargo run --locked -- seal-seed --kernel ../kernel                            # compile & verify all 287 kernel Forms
cargo run --locked -- asm-verify --asm ../ignis0-asm/build/ignis0-asm         # A9.4 Rust <-> x86-64 parity
cargo run --locked -- rsi-demo   --asm ../ignis0-asm/build/ignis0-asm         # S-05 budget-bounded RSI gating demo
cargo run --locked -- bench-allocator [--policy-json <file>]                  # S-05 vs FIFO held-out & independent I6 checker
cargo run --locked -- pack-appliance --out ../ignis0-asm/build/ignis-appliance.initrd  # pack Multiboot initrd
cargo run --locked -- pretty-print ../kernel/forms/helpers/canon-normalise.form
cargo run --locked -- version
```

### Envelope (derivation-gated execution) commands

The crate also ships a small JSON-shaped *control plane* — `FormEnvelope` —
that demonstrates the principle "execution is gated by derivation and
structure, not just syntax". This is **not part of the IL**; it is a
parallel surface meant to make the gating principle exercisable
end-to-end while the spec-level apparatus (`S-08` proof checker, full
breakdown chain) matures. See [`src/envelope.rs`](src/envelope.rs) for
the data model.

```sh
cd ignis0
cargo run -- verify  path/to/form.envelope.json [--ledger DIR]
cargo run -- run     path/to/form.envelope.json [--ledger DIR]
cargo run -- explain path/to/form.envelope.json [--ledger DIR]
cargo run -- derive  path/to/parent.envelope.json --rule step --out child.envelope.json
```

Each envelope is a JSON object with `form_id`, `hash` (BLAKE3 of the
canonical encoding minus this field), `parents`, `rule`,
`proof_status` (`verified` / `deferred` / `invalid`),
`open_obligations`, `capabilities`, and a `payload`. The verifier
refuses any envelope whose hash does not match, whose parents are not
in the ledger, that claims `rule == "genesis"` with non-empty `parents`,
whose `proof_status` is `invalid`, or whose payload uses a capability
the envelope does not declare. Verified forms run in full mode; deferred
forms run in restricted mode (observable-only ops); invalid forms are
denied at the gate. Promotion paths (`RsiIgnitionHarness`) additionally
use `verify_strict`, which turns non-empty `open_obligations` on a
`Verified` form into a hard rejection and enforces Axiom A2 / Invariant I2
capability monotonicity (derived forms may only declare capabilities held
by at least one parent in the ledger).

The `derive` subcommand produces a child envelope whose `form_id` and
hash are deterministic functions of the parent — re-running `derive`
with the same parent and rule yields the same child. The child is
`deferred` by default (children inherit the burden of proof).

The test harness exercises all three levels of the A9.3
fixed-point check (direct, one-level indirect, two-level
indirect), the byte-exact wire codec over all 35 opcodes, all
287 kernel Forms via `tests/sealer_test.rs`, and each opcode's
IL-defined outcome (24 integration tests in `tests/opcode_tests.rs`).
A full `cargo test --locked` pass is a necessary (not sufficient)
condition for faithful IL interpretation.

## Layout

```
ignis0/
  Cargo.toml
  rust-toolchain.toml   # pinned stable channel (rustfmt + clippy)
  README.md             # this file
  src/
    lib.rs              # public API
    value.rs            # Value, Hash, TrapKind
    opcode.rs           # the 35 opcode variants
    exec.rs             # ExecState + small-step interpreter (CALL/RET/SPLIT)
    store.rs            # in-memory + persistent HAMT substance stores (S-03)
    registry.rs         # content-addressed FormRegistry + slot store
    capability.rs       # CapabilityRegistry + builtin GPU/inference caps
    asm_harness.rs      # zero-HTTP assembler LLM backend + A9.4 cross-substrate verifier
    rsi_harness.rs      # S-05 budget-bounded, verify_strict-gated RSI ignition loop
    attention_experiment.rs # stage-0 S-05 AttentionPool + held-out benchmark + independent I6/I7 checker
    appliance.rs        # IGRD v1 Multiboot initrd packager (IGSB seed + ASMB .asmbin)
    parser.rs           # line-oriented scaffold parser (pre-wire)
    sealer.rs           # s-expression .form compiler & deterministic seed sealer
    wire.rs             # OOM-safe bounded byte-exact wire codec
    pretty.rs           # Vec<Opcode> → scaffold source text
    fixed_point.rs      # A9.3 three-level check harness
    envelope.rs         # FormEnvelope (derivation-gating control plane)
    verify.rs           # envelope verifier (verify + verify_strict) + Ledger
    runner.rs           # envelope runner (Full/Restricted/Denied modes)
    derive.rs           # derive child envelopes from parents
    main.rs             # CLI
  tests/
    fixed_point_test.rs # A9.3 direct + indirect integration tests
    sealer_test.rs      # full 39-file / 287-Form kernel seed sealing tests
    wire.rs             # wire codec round-trip + negative tests
    opcode_tests.rs     # per-opcode IL-outcome integration tests
    envelope_test.rs    # 3 demo scenarios for derivation-gated execution
    asm_harness_test.rs # assembler harness, RSI gating, and Rust <-> x86-64 parity tests
  fuzz/
    Cargo.toml          # cargo-fuzz harness (separate crate)
    fuzz_targets/       # decode_form, parse_form_lines
    README.md           # how to run locally
```

## Relationship to IgnisSynth

This crate is not part of IgnisSynth. It is the external stage-0
substrate IgnisSynth depends on, per A9.1. It lives in this
repository for convenience during the scaffold phase; a proper
`ignis0` implementation will graduate to its own repository with
its own release cadence, test suite, and reviewers (per A9.2).

No act of this crate's development is recorded in the IgnisSynth
weave. No Form in the seed mentions this crate by name. The
interface between the two worlds is exactly the IL specification
in `../kernel/IL.md`.
