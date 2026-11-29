# Contributing to IgnisSynth

This repo holds three coupled artefacts: the IgnisSynth specification
(Markdown + `.form` + `.proof`), the `ignis0` stage-0 Rust substrate, and
the `ignis0-asm` pure x86-64 assembly bare-metal ignition substrate. Each
artefact has its own contribution flow. Read the relevant section before
opening a PR.

## 60-second reviewer quickstart

If you are reviewing — not contributing — start here.

1. **Is the spec layer self-consistent?**
   - `kernel/manifest.json` should mention every primary Form
     `S-01..S-11` and all 10 axioms (`A0..A9`).
   - `kernel/IL.md` § Opcodes should declare "Thirty-five exactly"
     (CI enforces this; see `.github/workflows/ci.yml`).
   - `tools/status/status.json` and `STATUS.md` must match
     `bash tools/status/build-status.sh` (zero drift).
2. **Are both stage-0 substrates aligned?**
   - `ignis0/src/opcode.rs` enumerates 35 `Opcode` variants and
     `cargo test --locked` passes on a clean checkout.
   - `make -C ignis0-asm test` builds both the 14 KB zero-libc Linux ELF
     and the 18 KB Multiboot 1 bare-metal kernel cleanly.
   - `ignis0 asm-verify` and `ignis0-asm --exec-initrd` confirm A9.4
     Rust ↔ x86-64 parity.
3. **Is CI green on `main`?**
   - Six CI jobs: `ignis0 (Rust)` (incl. `bench-allocator` independent
     `I6`/`I7` check), `ignis0 reproducibility (release build)`,
     `ignis0-asm (x86-64 bare-metal + A9.4 cross-substrate)`, `Proof
     artifacts (structural lint)`, `Helper catalogue (STUBS.md integrity)`,
     and `Status dashboard (drift check)`.
   - Release workflow `.github/workflows/release-iso.yml` builds and
     QEMU-boot-tests the hybrid BIOS + UEFI ISO on `v*` tags.
4. **Pick an artefact section below** to see what to look for in PR diff.

## Local-parity commands

These are the exact commands CI runs. Reproduce locally to catch
issues before pushing.

```sh
# 1. Pure x86-64 assembly substrate + bare-metal Multiboot 1 kernel (needs binutils)
make -C ignis0-asm test

# 2. Rust ignis0 substrate + A9.4 cross-substrate parity + S-05 benchmark + appliance initrd
cd ignis0
cargo fmt --all --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo build --locked --verbose
cargo test --locked --verbose
cargo run --locked --quiet -- fixed-point
cargo run --locked --quiet -- asm-verify --asm ../ignis0-asm/build/ignis0-asm
cargo run --locked --quiet -- rsi-demo   --asm ../ignis0-asm/build/ignis0-asm
cargo run --locked --quiet -- bench-allocator
cargo run --locked --quiet -- pack-appliance --out ../ignis0-asm/build/ignis-appliance.initrd
../ignis0-asm/build/ignis0-asm --exec-initrd < ../ignis0-asm/build/ignis-appliance.initrd
cd ..

# 3. Optional: build hybrid BIOS + UEFI bootable ISO & live-boot test in QEMU
#    (requires grub-pc-bin, grub-efi-amd64-bin, grub-common, xorriso, mtools, qemu-system-x86)
bash tools/build-iso.sh --test-qemu

# 4. Spec & status dashboard checks
grep -q "Thirty-five exactly" kernel/IL.md          # opcode count
ls kernel/forms/S-*.proof | wc -l                    # 11 of 11
bash tools/status/build-status.sh                    # regenerate if ROADMAP/STUBS changed
```

## Artefact-specific contribution flows

### Specs (`kernel/*.md`, `axioms/*.md`, `synthesis/*.md`, `breakdown/*.md`)

The spec is normative. Changes here ripple downstream. Before editing:

- **Bumping the IL** — `kernel/IL.md` is authoritative. Any change to
  the opcode enumeration, wire grammar, or trap kinds must be reflected
  in `ignis0/src/opcode.rs`, `ignis0/src/wire.rs`, `ignis0-asm/core/il_vm.S`,
  and the per-opcode / cross-substrate tests.
- **Editing axioms** — A0..A9 are load-bearing for `synthesis/PROTOCOL.md`.
  If you change an axiom, update every `breakdown/S-XX.md` that cites it.
- **Updating roadmaps** — If you update the `### ignis0 milestone track`
  table in `ROADMAP.md`, re-run `bash tools/status/build-status.sh` and
  commit the refreshed `tools/status/status.json` + `STATUS.md`.

### Forms (`kernel/forms/**.form`)

Forms are content-addressed. Their hash is their identity.

- **Encoding a helper** — add the `.form` file under
  `kernel/forms/helpers/`, then update `kernel/forms/helpers/STUBS.md`
  to mark its row `| encoded`. CI's `Helper catalogue` job enforces the
  floor baseline (currently `230`, with `231` encoded).
- **Determinism** — every `.form` must have at least one `(form ...)`
  block (CI checks this).
- **Hash stability** — once a Form is referenced from `manifest.json`,
  its hash is part of the public surface. Do not edit it; ship a new
  Form at a new path and update the manifest.

### Proofs (`kernel/forms/S-*.proof`)

Proofs are checked structurally today and should be checked
end-to-end once `S-08` lands.

- Each `.proof` file must contain at least one `(obligation` block and
  a leading `; Verdict:` line. CI's `Proof artifacts (structural lint)`
  job enforces this.

### Substrates (`ignis0/` and `ignis0-asm/`)

Treat both stage-0 implementations as code, not as spec (Axiom A9.2).

- Run the full local-parity command list above before pushing.
- **Rust (`ignis0/`)**: keep `Cargo.lock` locked (`--locked`), preserve
  `[profile.release]` reproducibility settings, and read
  [SECURITY.md](SECURITY.md) before adding capability backends.
- **Assembly (`ignis0-asm/`)**: zero C, zero Rust, zero `libc` (CI
  verifies zero `NEEDED` dynamic entries via `readelf -d` and validates
  the Multiboot 1 header checksum on `build/ignis0-baremetal.elf`). Any
  change to `ISF1`/`IGRD`/`IGSB`/`ASMB` wire layouts must preserve
  byte-for-byte parity with `ignis0/src/wire.rs` and `ignis0/src/appliance.rs`.

## Reproducing the A9.3 & A9.4 fixed-point checks

```sh
make -C ignis0-asm all
cd ignis0
cargo run --locked -- fixed-point                                      # A9.3 PASS Nat(43)
cargo run --locked -- asm-verify --asm ../ignis0-asm/build/ignis0-asm  # A9.4 Rust <-> x86-64 PASS
```

## Issue / PR conventions

- **Labels** — `build`, `ci`, `documentation`, `security`, `test`,
  `tooling`, `research-infra`, `status-alignment`, `enhancement`, `bug`.
- **Milestones** — `Build Integrity`, `Documentation Alignment`,
  `Substrate Hardening`, `Conformance Tooling`. Attach issues to the
  matching milestone if one exists.
- **Commit prefixes** match what's already in `git log`:
  `feat(ignis0): ...`, `feat(IL): ...`, `docs: ...`, `ci: ...`,
  `build: ...`, `style(ignis0): ...`.
- **PRs against `main`** are the norm. Long-lived branches should be
  merged via PR, not direct push.

## Where to ask

- **Spec questions** → open a `question`-labelled issue.
- **Substrate bugs** → open a `bug`-labelled issue with a minimal
  reproducer (Form bytes or `.form` source).
- **Security** → see [SECURITY.md](SECURITY.md).
