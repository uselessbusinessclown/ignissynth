# IgnisSynth `v0.3.0-appliance-iso` Release Notes

> **Status**: Pre-ignition stage-0 bare-metal ignition appliance release.
> The 11 primary seed Forms (`S-01..S-11`) and 231 helper slots remain
> pre-ignition at the full-habitat level (awaiting `v0.5.0-build` s-expression
> sealing and `v0.4.0-inspection` K-of-N Ed25519 signatures), while the stage-0
> ignition substrate now ships as a **ready-to-boot hybrid BIOS + UEFI ISO**
> verified live in QEMU.

## Highlights

1. **Ready-to-Boot Hybrid BIOS + UEFI ISO (`ignissynth-ignition-appliance.iso`)**
   - `12.3 MB` hybrid El Torito + USB-flashable ISO built reproducibly by
     `tools/build-iso.sh` (`make -C ignis0-asm iso-test`) and published via
     `.github/workflows/release-iso.yml` with `.sha256` checksum.
   - Boots GRUB2 → 18 KB pure x86-64 assembly Multiboot 1 kernel
     (`ignis0-baremetal.elf`, zero C, zero Rust, zero `libc`, zero Linux) →
     64-bit Long Mode (2 MiB huge pages, AVX2/FMA/F16C) → zero-copy `IGRD` v1
     initrd verification (`IGSB` sealed `ISF1` seed Forms → `Nat(43)` depth 3
     + `ASMB` Q8_0 `.asmbin` AVX2 GEMV argmax → `seed_tok=43 -> argmax_tok=5
     score=1408`) → interactive monitor (`APPLIANCE IGNITION: READY`).
   - Interactive bare-metal drivers (`ignis0-asm/baremetal/drivers.S`,
     `kernel.S`): 80×25 VGA scrolling + hardware cursor + PS/2 Set-1 keyboard
     input + COM1 `115200 8N1` serial mirror, with commands `fp`, `seed`,
     `weights`, `ignite`, `simd`, `clear`, `help`, `reboot`, and `halt`.

2. **Stage-0 `S-05` `AttentionPool` & Strict Promotion Gate (`ignis0`)**
   - `AttentionPool` (`ignis0/src/attention_experiment.rs`) enforces exact `I6`
     conservation (`spent + root_remaining + active_children == initial`) and
     backs live IL `Opcode::Split` when attached via
     `Interpreter::with_attention` (`ignis0/src/exec.rs`).
   - `verify_strict` (`ignis0/src/verify.rs`) hard-rejects any `Verified`
     `FormEnvelope` carrying unresolved `open_obligations`.
   - `RsiIgnitionHarness` (`ignis0/src/rsi_harness.rs`) executes IL
     `Opcode::Split` before `Opcode::Invoke`, dissolves unused epoch budget
     back to the root pool, gates promotion through `verify_strict` + optional
     A9.4 `ignis0-asm` cross-substrate verification, and traps `EOverBudget`
     before inference once the fixed root budget is exhausted.

3. **Controlled `S-05` vs. FIFO Held-Out Allocator Benchmark (`ignis0 bench-allocator`)**
   - Compares `fixed-fifo`, naive `ignissynth-s05` EDF, a budget-cheating
     negative control (`proposed-cheat-mint`), and candidate policies on 40
     training + 60 strictly held-out tasks under identical compute/memory
     limits (`compute_budget=260`, `max_memory=10`, `max_quantum=8`).
   - `IndependentConservationChecker` ignores self-certified `Verified` labels
     and validates `I6` conservation, `max_memory`, and byte-exact `I7` BLAKE3
     replay across 200 randomized fuzz trials.
   - Measured held-out result: naive EDF suffers overload domino degradation
     (`3/60` vs. FIFO `4/60`), while `S-05`-compliant infeasible-slack
     dissolution (`proposed-s05-slack-edf`) completes `19/60 (31.7%)` on time
     with `0` `I6` violations (**+15 vs. FIFO, +16 vs. naive S-05**). Supports
     `--policy-json <file>` or live env LLM backends for external evaluation.

## Booting the ISO

- **VirtualBox / VMware / UTM**: attach `ignissynth-ignition-appliance.iso` to
  an x86_64 VM (128 MB RAM, Legacy BIOS) and power on.
- **QEMU (VGA + PS/2 keyboard)**:
  ```sh
  qemu-system-x86_64 -cdrom ignissynth-ignition-appliance.iso -cpu Haswell -m 128M
  ```
- **QEMU (headless COM1 serial)**:
  ```sh
  qemu-system-x86_64 -cdrom ignissynth-ignition-appliance.iso -cpu Haswell -m 128M -nographic -serial stdio -monitor none -no-reboot
  ```
- **USB flash (bare metal)**:
  ```sh
  dd if=ignissynth-ignition-appliance.iso of=/dev/sdX bs=4M status=progress
  ```
  *(Legacy BIOS / CSM renders to 80×25 VGA with PS/2 keyboard; pure UEFI
  without CSM boots via GRUB EFI with I/O on COM1 115200 8N1 serial.)*

## Verification

- All **155** Rust `ignis0` tests, `cargo fmt --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, release reproducibility check, `ignis0-asm` tests, proof/helper/status lint checks, and live QEMU `-cdrom` ISO boot verification pass in CI.
