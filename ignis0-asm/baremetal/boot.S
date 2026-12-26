# ignis0-asm/baremetal/boot.S
# Multiboot 1 -> 4-level 2 MiB huge-page identity map (0..4 GiB) -> 64-bit Long Mode
# -> SSE2 + AVX/AVX2/FMA enable -> ignis0_baremetal_main(mb_magic, mb_info).
# Zero Linux, zero Windows, zero C, zero libc.

.intel_syntax noprefix

.equ MB_MAGIC,          0x1BADB002
.equ MB_FLAGS,          0x00000003      # align modules on 4K + provide memory map
.equ MB_CHECKSUM,       -(MB_MAGIC + MB_FLAGS)

.section .multiboot, "a"
.balign 4
multiboot_header:
    .long MB_MAGIC
    .long MB_FLAGS
    .long MB_CHECKSUM

.section .text
.code32
.global _start32
.extern ignis0_baremetal_main

_start32:
    cli
    cld
    mov esp, offset bm_stack_top

    # Save Multiboot 1 registers (EAX = magic 0x2BADB002, EBX = mb_info phys addr)
    mov [bm_mb_magic], eax
    mov [bm_mb_info], ebx

    # Zero page table region (PML4 + PDPT + 4 PDs = 6 * 4096 = 24576 bytes)
    mov edi, offset bm_pml4
    xor eax, eax
    mov ecx, (6 * 4096) / 4
    rep stosd

    # PML4[0] -> PDPT (present | writable)
    mov eax, offset bm_pdpt
    or eax, 0x03
    mov [bm_pml4], eax

    # PDPT[0..3] -> PD0..PD3 (identity-maps 0..4 GiB using 2 MiB huge pages)
    mov ecx, 0
    mov edi, offset bm_pdpt
    mov eax, offset bm_pd0
.Lfill_pdpt:
    mov edx, eax
    or edx, 0x03
    mov [edi + ecx * 8], edx
    add eax, 4096
    inc ecx
    cmp ecx, 4
    jb .Lfill_pdpt

    # Fill 4 * 512 = 2048 2 MiB huge-page entries (flags: Present | RW | PS=2MiB = 0x83)
    mov edi, offset bm_pd0
    xor ecx, ecx
    xor eax, eax                # low 32 bits of physical address
    xor edx, edx                # high 32 bits
.Lfill_pds:
    mov ebx, eax
    or ebx, 0x83
    mov [edi], ebx
    mov [edi + 4], edx
    add eax, 0x00200000         # +2 MiB
    adc edx, 0
    add edi, 8
    inc ecx
    cmp ecx, 2048
    jb .Lfill_pds

    # Load PML4 into CR3
    mov eax, offset bm_pml4
    mov cr3, eax

    # Enable PAE (CR4.PAE = bit 5)
    mov eax, cr4
    or eax, (1 << 5)
    mov cr4, eax

    # Enable Long Mode (IA32_EFER.LME = bit 8, MSR 0xC0000080)
    mov ecx, 0xC0000080
    rdmsr
    or eax, (1 << 8)
    wrmsr

    # Enable Paging (CR0.PG = bit 31) and Protected Mode (CR0.PE = bit 0)
    mov eax, cr0
    or eax, 0x80000001
    mov cr0, eax

    # Load 64-bit GDT and far jump into 64-bit Long Mode
    lgdt [bm_gdt64_ptr]
    ljmp 0x08, offset _start64

.code64
_start64:
    cld
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax

    lea rsp, [rip + bm_stack_top]
    and rsp, -16

    # Enable SSE / SSE2: clear CR0.EM (bit 2), set CR0.MP (bit 1)
    mov rax, cr0
    and rax, ~(1 << 2)
    or  rax, (1 << 1)
    mov cr0, rax

    # Set CR4.OSFXSR (bit 9) and CR4.OSXMMEXCPT (bit 10)
    mov rax, cr4
    or  rax, (1 << 9) | (1 << 10)
    mov cr4, rax

    # Check CPUID leaf 1 for XSAVE (ECX[26]) and AVX (ECX[28]) before enabling YMM
    mov eax, 1
    xor ecx, ecx
    cpuid
    test ecx, (1 << 26)
    jz .Lno_xsave
    test ecx, (1 << 28)
    jz .Lno_xsave

    # Enable CR4.OSXSAVE (bit 18) and set XCR0 = x87 | SSE | AVX (0x7)
    mov rax, cr4
    or  rax, (1 << 18)
    mov cr4, rax
    xor ecx, ecx
    xgetbv
    or  eax, 0x07
    xsetbv

.Lno_xsave:
    mov edi, dword ptr [rip + bm_mb_magic]
    mov esi, dword ptr [rip + bm_mb_info]
    call ignis0_baremetal_main

.Lhalt_forever:
    cli
    hlt
    jmp .Lhalt_forever

.section .rodata
.balign 8
bm_gdt64:
    .quad 0x0000000000000000    # null descriptor
    .quad 0x00AF9A000000FFFF    # 0x08: 64-bit code segment
    .quad 0x00AF92000000FFFF    # 0x10: 64-bit data segment
bm_gdt64_end:

bm_gdt64_ptr:
    .word bm_gdt64_end - bm_gdt64 - 1
    .quad bm_gdt64

.section .bss
.balign 4096
bm_pml4:
    .space 4096
bm_pdpt:
    .space 4096
bm_pd0:
    .space 4 * 4096

.balign 16
bm_mb_magic:
    .long 0
bm_mb_info:
    .long 0

.balign 16
bm_stack_bottom:
    .space 65536
bm_stack_top:
