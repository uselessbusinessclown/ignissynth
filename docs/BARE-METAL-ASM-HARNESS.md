# Bare-Metal Assembler Ignition Harness (`ignis0/asm-x86_64`)

> Research synthesis and architecture specification for running IgnisSynth's
> stage-0 ignition substrate and recursive self-improvement (RSI) inference
> loop on a zero-OS pure x86-64 assembly harness.

## 1. Research Context (Late 2026)

A wave of bare-metal LLM systems in 2026 demonstrated that neural inference
requires almost none of the conventional operating system stack:

- **`alesha-pro/llm.asm` (Nov 2026)** — pure x86-64 NASM assembly with zero
  C, zero Rust, zero `libc`, and zero OS dependencies:
  - `01-qwen3-inference` (14.7 KB static Linux ELF): Qwen3-0.6B (`Q8_0`
    `.asmbin` v2 with FP16 block scales), AVX2+FMA+F16C `vpmaddubsw`/`vpmaddwd`
    kernels, built-in BPE tokenizer, GQA + QK-Norm + RoPE + SwiGLU. Runs
    +18%..+36% faster on CPU decode than `llama.cpp` (`-ngl 0`), and is
    **bit-exact deterministic** across 1..40 threads.
  - `02-baremetal-os` (24.2 KB bootable Multiboot 1 x86-64 ELF): skips Linux
    and Windows entirely. Boots in 74–94 ms straight into 64-bit Long Mode,
    maps physical RAM with 2 MiB huge pages, enables AVX2/FMA/F16C, brings up
    all cores via ACPI MADT + Local APIC INIT-SIPI-SIPI with lock-free spin
    barriers, loads weights directly from Multiboot initrd (0 GB disk), and
    communicates over COM1 serial / VGA / PS/2. Achieves up to +54% higher
    token-generation throughput than Linux `llama.cpp` at 4 threads (134.9
    tok/s at 16 vCPUs on EPYC 7642) while remaining **100% token-exact and
    byte-for-byte identical** across 1..32 vCPUs.
  - `03-minigpt-train` (32.9 KB): pure assembly forward/backward pass + AdamW.
  - `04-ring1-kernel-surgeon`: Ring -1 AMD SVM hypervisor coupled with an LLM.
- **Related bare-metal efforts (2026)**: UEFI bare-metal LLM/SSM runtimes
  (*Operating Organism* / `llm-baremey` with state-dump "Sovereign Jump"
  migration) and `NightRun` (booting local LLMs on Raspberry Pi 5 bare metal
  without Linux).

## 2. First-Principles Fit with IgnisSynth

Measured against IgnisSynth's constitution (`axioms/A0..A9` and
`synthesis/INVARIANTS.md`), the bare-metal assembler harness is a direct match
for **Axiom A9 (Ignition Substrate)** and **Hephaistion's RSI loop
(`S-10` / `S-09`)**:

| IgnisSynth Principle | Conventional OS + HTTP Stack | Bare-Metal Assembler Harness |
|---|---|---|
| **Manifesto / A0.3** (No POSIX, no ambient authority) | Depends on Linux/Windows, filesystems, TCP/HTTP, libc, scheduler, env vars | Zero OS, zero libc, zero network stack, zero ambient state; binary + initrd weights only |
| **I7** (Determinism unless declared) | OS scheduler jitter, non-deterministic reduction order, opaque remote server state | Bit-exact deterministic execution across core counts; content-addressable binary + weights |
| **A9.1 / A9.2** (External stage-0 substrate, minimal TCB) | ~30M LOC Linux kernel + libc + HTTP runtime + C++/Python inference stack | ~4–30 KB auditable pure x86-64 assembly binary |
| **A9.4** (Stage-0 replaceable via checkpoint + A9.3 fixed-point) | Single Rust implementation (`ignis0`) | Dual independent substrates (`ignis0` Rust + `ignis0/asm-x86_64`) cross-verified over byte-exact `ISF1` wire bytes |
| **A7.1–A7.4** (Proof-gated self-modification + rollback) | Remote HTTP inference via `Synthesis/infer/v1` | Deterministic local/serial assembler harness (`Synthesis/infer-asm/v1`) gated by `FormEnvelope` + `verify` + A9.3 check |

## 3. Hard Physical and Epistemic Limits (Honest Boundaries)

Skipping the OS does **not** magically enable unconstrained bare-metal
self-rewriting. Three hard boundaries govern how IgnisSynth uses this
architecture:

1. **No raw self-patching in RAM (A7.1, A7.2, A9.4).** A 0.6B–7B model cannot
   safely write bug-free PCIe drivers or live-patch x86-64 machine code — one
   bad pointer faults the entire machine. In IgnisSynth, the LLM **never**
   mutates bare-metal code directly. Every synthesis output is a candidate
   `Form` / `FormEnvelope` gated by `verify` (derivation lineage, canonical
   BLAKE3 hash, declared capabilities, proof status) and A9.3 fixed-point
   checks, with guaranteed rollback (`A7.4`). Replacing stage-0 itself is
   always an atomic offline checkpoint → swap → A9.3 verify → resume (`A9.4`).
2. **Memory-bandwidth & accelerator ceiling.** Pure CPU AVX2/FMA/F16C
   assembly excels for small/medium quantized models (0.6B–7B) acting as a
   fast, deterministic, air-gapped *Token Appliance* or inner-loop vigil/triage
   mind. Frontier-scale synthesis models still require GPU/accelerator
   compute. IgnisSynth handles this cleanly through capability separation:
   - `Synthesis/infer-asm/v1` — zero-HTTP local static assembly ELF or
     bare-metal COM1 serial appliance (deterministic, air-gapped, low TCB).
   - `Synthesis/infer/v1` — optional bridge (`A8`) to a larger accelerator
     backend when deeper synthesis is needed.
3. **Minimal hardware surface is a feature, not a bug.** Adding full NIC
   drivers, filesystems, and IRQ multiplexing to the bare-metal kernel would
   recreate a crippled Linux and erase both the TCB reduction and the cache
   locality advantage. The bare-metal ignition kernel keeps only Multiboot
   initrd, 2 MiB huge-page physical RAM, APIC/SMP, COM1 serial, and VGA text.

## 4. Architecture Implemented in This Repository

### 4.1 Pure x86-64 Assembly Stage-0 Harness (`ignis0-asm/`)

Declares substrate version `ignis0/asm-x86_64/0.2.0` per
`kernel/IGNITION-BOOTSTRAP.md § Naming and versioning`. Built with GNU `as` +
`ld` only (zero C, zero Rust, zero libc):

```
ignis0-asm/
├── core/
│   ├── constants.inc    ISF1/IGRD/IGSB/ASMB wire tags, trap codes, VM limits
│   ├── cpuid.S          Runtime CPUID check (LM, SSE2, AVX2, FMA, F16C)
│   ├── blake3.S         Pure x86-64 BLAKE3-256 cryptographic hash + Merkle tree
│   ├── il_vm.S          Pure x86-64 ISF1 wire decoder (BLAKE3-verified) + IL VM
│   ├── fixed_point.S    Golden ISF1 Forms (F, micro-S07, micro-S07²) + A9.3 runner
│   ├── simd_q8.S        AVX2 / scalar INT8 Q8_0 quantized dot-product kernel
│   ├── initrd.S         Zero-copy IGRD/IGSB/ASMB Multiboot initrd parser + GEMV
│   └── fmt.S            Zero-libc integer/decimal formatting & overflow-safe parsing
├── linux/
│   └── main.S           Static zero-dep Linux x86-64 ELF (raw syscalls + 64 MiB mmap)
└── baremetal/
    ├── boot.S           Multiboot 1 -> 4-level 2 MiB huge pages -> Long Mode -> AVX2
    ├── drivers.S        COM1 (0x3F8) + 80x25 VGA scrolling/cursor + PS/2 Set-1 keyboard + reboot/ACPI halt
    ├── kernel.S         Bare-metal ignition kernel + VGA/PS/2/COM1 REPL
    └── linker.ld        Multiboot 1 ELF64 layout at 0x00100000
```

Both `build/ignis0-asm` (static Linux ELF, zero dynamic section) and
`build/ignis0-baremetal.elf` (bootable Multiboot 1 kernel with zero host OS)
compile the **exact same** `core/` IL VM, A9.3 fixed-point check, `initrd.S`
parser, and Q8 SIMD primitives.

### 4.2 Rust `ignis0` Assembler Harness, Budgeted RSI & Controlled Allocator Benchmark

- **`ignis0/src/asm_harness.rs`**:
  - `AsmHarnessInferenceCapability` (`ignis0/capability/Synthesis/infer-asm/v1`):
    zero-HTTP `CapabilityInvoker` supporting `AsmTransport::LlmAsmCli`,
    `Subprocess`, `SerialDevice`, and `DeterministicMock`.
  - Produces a `HarnessAttestation` receipt on every call (BLAKE3 of harness
    binary + weights + prompt + sealed completion) for `A0.4` / `I7`.
  - `CrossSubstrateVerifier`: sends live Rust-encoded `ISF1` wire bundles to
    `ignis0-asm --exec-chain` and verifies byte-for-byte agreement between
    `ignis0/rust` and `ignis0/asm-x86_64` per **Axiom A9.4**.
- **`ignis0/src/verify.rs` (`verify_strict`)**:
  - Strict verifier gate for promotion paths: hard-rejects any `Verified`
    `FormEnvelope` carrying non-empty `open_obligations` rather than treating
    them as warnings.
- **`ignis0/src/rsi_harness.rs`**:
  - `RsiIgnitionHarness`: wires the assembler LLM harness into IgnisSynth's
    proof-gated self-improvement cycle bounded by a live `S-05`
    `AttentionPool` (`Opcode::Split` executes inside the IL interpreter before
    `Opcode::Invoke`, unused epoch budget dissolves back to the root pool, and
    budget exhaustion traps `EOverBudget` before inference):
    `Observe (parent + provocation) → Split (S-05 budget) → Synthesize (assembler harness) → Gate (verify_strict + optional ignis0-asm A9.4 check) → Promote or Rollback (A7.4)`.
- **`ignis0/src/attention_experiment.rs`**:
  - Implements stage-0 `AttentionPool` (backing `Opcode::Split` in `exec.rs`)
    and `IndependentConservationChecker` (never trusts self-declared `Verified`
    labels; validates `I6` budget conservation, `max_memory`, and byte-exact
    `I7` BLAKE3 replay across 200 randomized fuzz trials + train queue).
  - Controlled held-out experiment (`ignis0 bench-allocator [--policy-json <file>]`)
    comparing fixed FIFO vs. naive `S-05` EDF vs. candidate policies on 40
    train + 60 unseen held-out tasks under identical limits (`compute_budget=260`,
    `max_memory=10`, `max_quantum=8`). Under tight overload, naive EDF drops
    to `3/60` vs. FIFO `4/60` (EDF overload domino effect), whereas
    `S-05`-compliant infeasible-slack dissolution achieves `19/60` (`+15` vs.
    FIFO, `+16` vs. naive `S-05`, `0` `I6` violations).
- **CLI extensions (`ignis0/src/main.rs`)**:
  - `ignis0 asm-verify [--asm <path>]` — runs A9.4 cross-substrate verification.
  - `ignis0 rsi-demo [--asm <path>]` — runs live env LLM if configured or
    explicit `scripted-mock` otherwise, demonstrating undeclared-cap rollback,
    `verify_strict` open-obligation rejection, verified + A9.4 promotion, and
    `EOverBudget` trap before inference.
  - `ignis0 bench-allocator [--policy-json <file>]` — runs the controlled
    held-out deadline benchmark and independent `I6`/`I7` checker.
  - `ignis0 pack-appliance --out <initrd> [--weights <file.asmbin>]` — packs
    a single 64-byte-aligned Multiboot 1 initrd (`IGRD` v1) containing both
    a sealed `ISF1` seed wire bundle (`IGSB` v1) and an `.asmbin` quantized
    Q8_0 weights blob (`ASMB` v1/v2).

### 4.3 Zero-OS Bootable Ignition Appliance (`IGRD` v1 Initrd)

`ignis0-asm/core/initrd.S` and `ignis0-asm/baremetal/kernel.S` walk the
Multiboot 1 module table (`mb_info->mods_count` / `mods_addr`) directly in
identity-mapped physical RAM (zero copy, zero heap):

- **`IGRD` v1 (64-byte header)**: locates both the sealed seed wire bundle
  (`seed_offset`, `seed_len`) and the `.asmbin` quantized weights blob
  (`weights_offset`, `weights_len`), or accepts standalone `IGSB`/`ASMB`
  Multiboot modules.
- **`IGSB` v1 (32-byte header + length-prefixed `ISF1` Forms)**: registers
  all sealed seed Forms in-place into `vm_registry` and executes the entry
  Form on `canonical_input`, verifying `expected_output` and frame depth.
- **`ASMB` v1/v2 (64-byte `.asmbin` header + Q8_0 rows)**: validates model
  dimensions and executes live AVX2/scalar Q8_0 GEMV argmax directly over
  physical initrd RAM keyed by the seed Form's output, reaching
  `APPLIANCE IGNITION: READY` with zero host OS.

### 4.4 Ready-to-Boot Hybrid BIOS + UEFI ISO (`v0.3.0-appliance-iso`)

`tools/build-iso.sh` (`make -C ignis0-asm iso` / `iso-test`) packages
`ignis0-baremetal.elf` and `ignis-appliance.initrd` with GRUB2 (`grub-mkrescue`
+ `xorriso`) into a single **12.3 MB hybrid BIOS + UEFI bootable ISO**
(`ignissynth-ignition-appliance.iso` + `.sha256`), also flashable directly to
USB via `dd`:

- **Legacy BIOS / CSM / VMs (QEMU, VirtualBox, VMware, UTM)**: full 80×25 VGA
  text console with hardware cursor & scrolling + PS/2 Set-1 keyboard + COM1
  serial (`115200 8N1`).
- **Pure UEFI (no CSM)**: boots via GRUB EFI (`BOOTX64.EFI`) with interactive
  I/O over COM1 serial (`115200 8N1`).
- **CI Release Automation (`.github/workflows/release-iso.yml`)**: builds the
  ISO from source on `v*` tags or manual dispatch, live-boots it in QEMU
  (`-cdrom`) asserting `APPLIANCE IGNITION: READY` + REPL responses (`help`,
  `fp`, `halt`), and publishes the `.iso` + `.sha256` assets to GitHub
  Releases.
