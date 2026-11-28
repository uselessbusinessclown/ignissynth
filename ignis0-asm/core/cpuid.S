# ignis0-asm/core/cpuid.S
# Runtime x86-64 CPUID + XGETBV feature detection.
# Used by both Linux static ELF and bare-metal Multiboot kernel so SIMD
# kernels never execute an unenabled instruction.

.intel_syntax noprefix
.include "core/constants.inc"

.section .text
.global detect_cpu_features

# uint64_t detect_cpu_features(void)
# Returns bitmask of FEAT_SSE2 | FEAT_AVX | FEAT_AVX2 | FEAT_FMA | FEAT_F16C.
detect_cpu_features:
    push rbx
    push r12
    push r13
    xor r12d, r12d              # feature accumulator

    # Leaf 1: SSE2, OSXSAVE, AVX, FMA, F16C
    mov eax, 1
    xor ecx, ecx
    cpuid
    # EDX[26] = SSE2
    test edx, (1 << 26)
    jz .Lcpuid_done
    or r12d, FEAT_SSE2

    # Save ECX from leaf 1 in r13d
    mov r13d, ecx

    # Check OSXSAVE (ECX[27]) and AVX (ECX[28])
    test r13d, (1 << 27)
    jz .Lcpuid_done
    test r13d, (1 << 28)
    jz .Lcpuid_done

    # Verify XCR0 has XMM (bit 1) and YMM (bit 2) enabled
    xor ecx, ecx
    xgetbv
    and eax, 0x06
    cmp eax, 0x06
    jne .Lcpuid_done

    or r12d, FEAT_AVX

    # FMA = leaf 1 ECX[12]
    test r13d, (1 << 12)
    jz .Lcheck_f16c
    or r12d, FEAT_FMA

.Lcheck_f16c:
    # F16C = leaf 1 ECX[29]
    test r13d, (1 << 29)
    jz .Lcheck_leaf7
    or r12d, FEAT_F16C

.Lcheck_leaf7:
    # Check max basic leaf >= 7
    xor eax, eax
    cpuid
    cmp eax, 7
    jb .Lcpuid_done

    mov eax, 7
    xor ecx, ecx
    cpuid
    # EBX[5] = AVX2
    test ebx, (1 << 5)
    jz .Lcpuid_done
    or r12d, FEAT_AVX2

.Lcpuid_done:
    mov eax, r12d
    pop r13
    pop r12
    pop rbx
    ret
