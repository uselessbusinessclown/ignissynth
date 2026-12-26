# ignis0-asm/Makefile
# Pure x86-64 GNU assembly build — zero C, zero Rust, zero libc.
# Requires only GNU binutils (as, ld, objcopy, readelf).

AS      := as
LD      := ld
ASFLAGS := --64 -I.
BUILD   := build

CORE_SRCS := \
	core/cpuid.S \
	core/fmt.S \
	core/blake3.S \
	core/simd_q8.S \
	core/il_vm.S \
	core/fixed_point.S \
	core/initrd.S

CORE_OBJS := $(patsubst core/%.S,$(BUILD)/core_%.o,$(CORE_SRCS))

LINUX_BIN := $(BUILD)/ignis0-asm
BM_ELF    := $(BUILD)/ignis0-baremetal.elf

.PHONY: all linux baremetal iso iso-test test clean

all: linux baremetal

$(BUILD):
	mkdir -p $(BUILD)

$(BUILD)/core_%.o: core/%.S core/constants.inc | $(BUILD)
	$(AS) $(ASFLAGS) -o $@ $<

$(BUILD)/linux_main.o: linux/main.S core/constants.inc | $(BUILD)
	$(AS) $(ASFLAGS) -o $@ $<

linux: $(LINUX_BIN)

$(LINUX_BIN): $(CORE_OBJS) $(BUILD)/linux_main.o
	$(LD) -m elf_x86_64 --nostdlib -z noexecstack --gc-sections -s -o $@ $^
	@ls -lh $@

$(BUILD)/bm_boot.o: baremetal/boot.S | $(BUILD)
	$(AS) $(ASFLAGS) -o $@ $<

$(BUILD)/bm_drivers.o: baremetal/drivers.S | $(BUILD)
	$(AS) $(ASFLAGS) -o $@ $<

$(BUILD)/bm_kernel.o: baremetal/kernel.S core/constants.inc | $(BUILD)
	$(AS) $(ASFLAGS) -o $@ $<

baremetal: $(BM_ELF)

$(BM_ELF): $(BUILD)/bm_boot.o $(BUILD)/bm_drivers.o $(BUILD)/bm_kernel.o $(CORE_OBJS) baremetal/linker.ld
	$(LD) -m elf_x86_64 --nostdlib -z max-page-size=0x1000 -z noexecstack -T baremetal/linker.ld -o $(BUILD)/ignis0-baremetal.elf64 \
		$(BUILD)/bm_boot.o $(BUILD)/bm_drivers.o $(BUILD)/bm_kernel.o $(CORE_OBJS)
	objcopy -O elf32-i386 --strip-all $(BUILD)/ignis0-baremetal.elf64 $@
	@ls -lh $@

iso:
	bash ../tools/build-iso.sh

iso-test:
	bash ../tools/build-iso.sh --test-qemu

test: all
	@echo "--- [1] Zero-libc verification (readelf -d) ---"
	@! readelf -d $(LINUX_BIN) | grep -q "NEEDED"
	@echo "readelf: zero dynamic dependencies ✓"
	@echo "--- [2] CPUID & substrate info ---"
	./$(LINUX_BIN) --info
	@echo "--- [3] Pure-assembly BLAKE3-256 self-test ---"
	./$(LINUX_BIN) --blake3-selftest
	@echo "--- [4] Axiom A9.3 3-level fixed-point check (with BLAKE3 wire verification) ---"
	./$(LINUX_BIN) --fixed-point
	@echo "--- [5] Q8_0 SIMD dot-product self-test ---"
	./$(LINUX_BIN) --simd-selftest
	@echo "--- [6] Multiboot 1 header verification ($(BM_ELF)) ---"
	@python3 -c 'import struct; b=open("$(BM_ELF)","rb").read(8192); i=b.find(struct.pack("<I",0x1BADB002)); assert i>=0, "Multiboot magic missing"; m,f,c=struct.unpack_from("<III",b,i); assert (m+f+c)&0xFFFFFFFF==0, "Bad Multiboot checksum"; print(f"Multiboot 1 header verified at offset {i}: magic=0x{m:08x} flags=0x{f:08x} checksum=0x{c:08x} ✓")'

clean:
	rm -rf $(BUILD)
