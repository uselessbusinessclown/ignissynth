# `ignis0-asm` — Pure x86-64 Assembly Stage-0 Ignition Substrate

> Substrate identifier: `ignis0/asm-x86_64/0.1.0` (per
> [`kernel/IGNITION-BOOTSTRAP.md`](../kernel/IGNITION-BOOTSTRAP.md)).
>
> Zero C. Zero Rust. Zero `libc`. Zero host runtime dependencies.
> Assembled directly with GNU `as` and linked with GNU `ld`.

## Overview

`ignis0-asm` is a minimal, pure x86-64 assembly implementation of the
IgnisSynth stage-0 ignition harness ([Axiom A9](../axioms/A9-ignition-substrate.md))
inspired by bare-metal assembly LLM substrates such as
[`alesha-pro/llm.asm`](https://github.com/alesha-pro/llm.asm). See
[`docs/BARE-METAL-ASM-HARNESS.md`](../docs/BARE-METAL-ASM-HARNESS.md) for the
full research synthesis and architectural rationale.

Two binaries are built from the exact same shared `core/` assembly sources:

| Target | Binary | Size | Host OS | Purpose |
|---|---|---|---|---|
| `make linux` | `build/ignis0-asm` | ~14 KB | Static Linux ELF (raw syscalls, zero `libc`) | Runs A9.3 fixed-point check, Q8 SIMD self-test, and executes live `ISF1` wire-format Forms / call chains from `stdin` for A9.4 cross-substrate verification with Rust `ignis0`. |
| `make baremetal` | `build/ignis0-baremetal.elf` | ~20 KB (~5 KB `.text`) | **None** (Multiboot 1 bare metal) | Boots directly on x86-64 hardware or QEMU KVM with no Linux or Windows: Multiboot 1 → 4-level 2 MiB huge-page identity map → 64-bit Long Mode → AVX2/FMA/F16C → COM1 serial + 80×25 VGA → A9.3 fixed-point check + Q8 SIMD + COM1 ignition REPL. |

## Build & Test

Requires only GNU `binutils` (`as`, `ld`, `objcopy`, `readelf`):

```sh
cd ignis0-asm
make test
```

Run individual commands on the static Linux ELF:

```sh
./build/ignis0-asm --info
./build/ignis0-asm --fixed-point
./build/ignis0-asm --simd-selftest
```

Pack a combined Multiboot 1 appliance initrd (`IGRD` v1 containing both the
sealed `ISF1` seed wire bundle `IGSB` and `.asmbin` Q8_0 quantized weights
`ASMB`) and boot it on bare metal under QEMU (no disk, no Linux):

```sh
# Pack sealed seed wire bundle + micro Q8_0 .asmbin weights (or pass --weights <model.asmbin>)
(cd ../ignis0 && cargo run --locked -- pack-appliance --out ../ignis0-asm/build/ignis-appliance.initrd)

# Verify the exact same core/initrd.S parser on Linux first (optional)
./build/ignis0-asm --exec-initrd < build/ignis-appliance.initrd

# Build a ready-to-boot hybrid BIOS + UEFI ISO (+ .sha256) and live-boot test it in QEMU
make iso-test
# Produces: build/ignissynth-ignition-appliance.iso (~12 MB)

# Boot the ISO in QEMU (GUI + PS/2 keyboard):
qemu-system-x86_64 -cdrom build/ignissynth-ignition-appliance.iso -cpu Haswell -m 128M

# Or boot directly via Multiboot kernel + initrd (headless serial, no disk, no Linux):
qemu-system-x86_64 \
  -kernel build/ignis0-baremetal.elf \
  -initrd build/ignis-appliance.initrd \
  -cpu Haswell -m 128M -nographic -serial stdio -monitor none -no-reboot
```

Inside the interactive bare-metal REPL (accepts both **PS/2 keyboard** and
**COM1 115200 8N1 serial**, mirrored to 80×25 VGA and COM1), commands are
`fp` (re-run A9.3 fixed-point), `seed` (execute the initrd-loaded `IGSB`
sealed seed Forms), `weights` (inspect `.asmbin` header + run AVX2 Q8_0 GEMV
argmax over physical RAM weights), `ignite` (run combined seed + weights
appliance ignition), `simd` (re-run Q8_0 SIMD self-test), `clear`, `help`,
`reboot`, and `halt` (ACPI poweroff).

## Cross-Substrate Verification (Axiom A9.4)

From `ignis0/`, run the Rust ↔ Assembly cross-substrate verifier:

```sh
cd ignis0
cargo run --locked -- asm-verify --asm ../ignis0-asm/build/ignis0-asm
```

This encodes canonical `ISF1` wire Forms in Rust (`ignis0/src/wire.rs`),
pipes the exact wire bytes to `ignis0-asm --exec-chain`, and verifies
bit-exact agreement on outputs and frame depths across both independent
stage-0 implementations.
