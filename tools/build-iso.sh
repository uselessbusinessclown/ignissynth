#!/usr/bin/env bash
# tools/build-iso.sh
#
# Builds a ready-to-boot hybrid BIOS + UEFI ISO image for the IgnisSynth
# Zero-OS Bare-Metal Ignition Appliance (GRUB2 + ignis0-baremetal.elf +
# IGRD v1 initrd containing sealed ISF1 seed Forms + Q8_0 .asmbin weights).
#
# Usage:
#   bash tools/build-iso.sh [--out <path.iso>] [--weights <file.asmbin>] [--test-qemu]
#
# Boot the resulting ISO in QEMU, VirtualBox, VMware, UTM, or flash to USB:
#   qemu-system-x86_64 -cdrom ignis0-asm/build/ignissynth-ignition-appliance.iso \
#     -cpu Haswell -m 128M -serial stdio
#   # or headless:
#   qemu-system-x86_64 -cdrom ignis0-asm/build/ignissynth-ignition-appliance.iso \
#     -cpu Haswell -m 128M -nographic -serial stdio -monitor none

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_ISO="${ROOT_DIR}/ignis0-asm/build/ignissynth-ignition-appliance.iso"
WEIGHTS_FILE=""
TEST_QEMU=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --out)
      OUT_ISO="$2"
      shift 2
      ;;
    --weights)
      WEIGHTS_FILE="$2"
      shift 2
      ;;
    --test-qemu)
      TEST_QEMU=1
      shift
      ;;
    -h|--help)
      sed -n '2,18p' "$0"
      exit 0
      ;;
    *)
      echo "build-iso.sh: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

for tool in as ld objcopy cargo grub-mkrescue xorriso; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "build-iso.sh: required tool '$tool' not found in PATH." >&2
    echo "On Debian/Ubuntu install: sudo apt-get install -y binutils grub-pc-bin grub-efi-amd64-bin grub-common xorriso mtools" >&2
    exit 1
  fi
done

echo "==> [1/4] Building pure x86-64 bare-metal kernel (ignis0-asm)"
make -C "${ROOT_DIR}/ignis0-asm" all

INITRD_PATH="${ROOT_DIR}/ignis0-asm/build/ignis-appliance.initrd"
echo "==> [2/4] Packing IGRD v1 Multiboot initrd (sealed ISF1 seed + .asmbin weights)"
PACK_ARGS=(pack-appliance --out "${INITRD_PATH}")
if [[ -n "${WEIGHTS_FILE}" ]]; then
  PACK_ARGS+=(--weights "${WEIGHTS_FILE}")
fi
(cd "${ROOT_DIR}/ignis0" && cargo run --locked --quiet -- "${PACK_ARGS[@]}")

# Verify initrd directly on the native x86-64 ELF interpreter before burning ISO
"${ROOT_DIR}/ignis0-asm/build/ignis0-asm" --exec-initrd < "${INITRD_PATH}"

echo "==> [3/4] Staging ISO tree & GRUB2 configuration"
STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "${STAGE_DIR}"' EXIT

mkdir -p "${STAGE_DIR}/boot/grub"
cp "${ROOT_DIR}/ignis0-asm/build/ignis0-baremetal.elf" "${STAGE_DIR}/boot/ignis0-baremetal.elf"
cp "${INITRD_PATH}" "${STAGE_DIR}/boot/ignis-appliance.initrd"

cat > "${STAGE_DIR}/boot/grub/grub.cfg" <<'EOF'
serial --unit=0 --speed=115200 --word=8 --parity=no --stop=1
terminal_input console serial
terminal_output console serial

set timeout=3
set default=0

menuentry "IgnisSynth Zero-OS Bare-Metal Ignition Appliance (Seed + .asmbin)" {
    multiboot /boot/ignis0-baremetal.elf
    module /boot/ignis-appliance.initrd
    boot
}

menuentry "IgnisSynth Bare-Metal Kernel Only (No Initrd)" {
    multiboot /boot/ignis0-baremetal.elf
    boot
}
EOF

cat > "${STAGE_DIR}/README.TXT" <<'EOF'
IgnisSynth Zero-OS Bare-Metal Ignition Appliance (ignis0/asm-x86_64/0.2.0)
==========================================================================

This bootable ISO contains:
  /boot/ignis0-baremetal.elf     Pure x86-64 assembly Multiboot 1 kernel (zero Linux, zero libc, pure-asm BLAKE3-256)
  /boot/ignis-appliance.initrd   IGRD v1 container: sealed ISF1 seed Forms + Q8_0 .asmbin weights

Booting:
  - VirtualBox / VMware / UTM: attach this ISO as CD/DVD (x86_64, Legacy BIOS, 128 MB RAM) and boot.
  - QEMU (GUI + PS/2 keyboard):
      qemu-system-x86_64 -cdrom ignissynth-ignition-appliance.iso -cpu Haswell -m 128M
  - QEMU (headless serial):
      qemu-system-x86_64 -cdrom ignissynth-ignition-appliance.iso -cpu Haswell -m 128M -nographic -serial stdio -monitor none
  - USB flash (hybrid ISO):
      dd if=ignissynth-ignition-appliance.iso of=/dev/sdX bs=4M status=progress

Display & Input:
  - Legacy BIOS / CSM / VMs: 80x25 VGA screen + PS/2 keyboard + COM1 serial (115200 8N1, auto-probed).
  - Pure UEFI (no CSM): boots via GRUB EFI (BOOTX64.EFI) with I/O on COM1 serial (115200 8N1).

Interactive commands (PS/2 keyboard or COM1 115200 8N1 serial):
  fp | blake3 | seed | weights | ignite | simd | clear | help | reboot | halt

Source: https://github.com/uselessbusinessclown/ignissynth
EOF

mkdir -p "$(dirname "${OUT_ISO}")"
echo "==> [4/4] Creating hybrid BIOS + UEFI bootable ISO via grub-mkrescue"
grub-mkrescue \
  -o "${OUT_ISO}" \
  "${STAGE_DIR}" \
  -- -volid IGNISSYNTH 2>&1

(
  cd "$(dirname "${OUT_ISO}")"
  sha256sum "$(basename "${OUT_ISO}")" > "$(basename "${OUT_ISO}").sha256"
)

echo ""
echo "ISO built successfully:"
ls -lh "${OUT_ISO}" "${OUT_ISO}.sha256"
cat "${OUT_ISO}.sha256"

if [[ "${TEST_QEMU}" -eq 1 ]]; then
  if ! command -v qemu-system-x86_64 >/dev/null 2>&1; then
    echo "build-iso.sh: --test-qemu requested but qemu-system-x86_64 is not installed." >&2
    exit 1
  fi
  echo ""
  echo "==> Verifying live boot from ISO in QEMU (-cdrom)"
  BOOT_LOG="$(mktemp)"
  trap 'rm -rf "${STAGE_DIR}" "${BOOT_LOG}"' EXIT

  # Wait for GRUB 3s timeout + kernel boot, then send interactive REPL commands over COM1
  (
    sleep 6
    printf 'help\n'
    sleep 1
    printf 'blake3\n'
    sleep 1
    printf 'fp\n'
    sleep 1
    printf 'halt\n'
  ) | timeout 25 qemu-system-x86_64 \
        -cdrom "${OUT_ISO}" \
        -cpu Haswell \
        -m 128M \
        -nographic \
        -serial stdio \
        -monitor none \
        -no-reboot > "${BOOT_LOG}" 2>&1 || true

  cat "${BOOT_LOG}"

  for expected in \
    "IgnisSynth Bare-Metal Ignition Appliance (ignis0/asm-x86_64/0.2.0)" \
    "BLAKE3-256 kernel: PASS" \
    "A9.3 fixed-point: PASS Nat(43)" \
    "initrd seed (IGSB): PASS forms=3 result=Nat(43) depth=3" \
    "initrd Q8 GEMV: seed_tok=43 argmax_tok=5 score=1408" \
    "APPLIANCE IGNITION: READY" \
    "Halting bare-metal ignition substrate."
  do
    if ! grep -qF "${expected}" "${BOOT_LOG}"; then
      echo "ERROR: ISO QEMU boot test missing expected line: ${expected}" >&2
      exit 1
    fi
  done
  echo ""
  echo "ISO QEMU live boot test: PASS ✓"
fi
