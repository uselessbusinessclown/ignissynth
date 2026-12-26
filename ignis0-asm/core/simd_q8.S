# ignis0-asm/core/simd_q8.S
# Pure x86-64 quantized INT8xINT8 dot-product kernel (scalar + AVX2).
# Mirrors the core Q8_0 inner-loop primitive used by bare-metal assembly
# LLM inference engines (e.g. alesha-pro/llm.asm FAST_Q8=1) and verifies
# bit-exact I7 parity between scalar and AVX2 paths.

.intel_syntax noprefix
.include "core/constants.inc"

.section .text
.global q8_dot_scalar
.global q8_dot_avx2
.global q8_dot_dispatch
.global simd_q8_selftest

# int64_t q8_dot_scalar(const int8_t *a, const int8_t *b, uint64_t len)
q8_dot_scalar:
    xor rax, rax
    xor rcx, rcx
.Lqs_loop:
    cmp rcx, rdx
    jae .Lqs_done
    movsx r8, byte ptr [rdi + rcx]
    movsx r9, byte ptr [rsi + rcx]
    imul r8, r9
    add rax, r8
    inc rcx
    jmp .Lqs_loop
.Lqs_done:
    ret

# int64_t q8_dot_avx2(const int8_t *a, const int8_t *b, uint64_t len)
# Processes 16 int8 pairs per iteration using AVX2 vpmovsxbw + vpmaddwd.
q8_dot_avx2:
    vpxor ymm0, ymm0, ymm0      # 8 x int32 accumulator lanes
    xor rcx, rcx
    mov r8, rdx
    and r8, -16                 # floor(len / 16) * 16

.Lqa_loop16:
    cmp rcx, r8
    jae .Lqa_hsum
    vpmovsxbw ymm1, xmmword ptr [rdi + rcx]
    vpmovsxbw ymm2, xmmword ptr [rsi + rcx]
    vpmaddwd  ymm1, ymm1, ymm2  # 8 x int32 pairwise sums of products
    vpaddd    ymm0, ymm0, ymm1
    add rcx, 16
    jmp .Lqa_loop16

.Lqa_hsum:
    # Horizontal sum of 8 x int32 in ymm0 -> rax (sign-extended int64)
    vextracti128 xmm1, ymm0, 1
    vpaddd xmm0, xmm0, xmm1     # 4 x int32
    vpshufd xmm1, xmm0, 0xEE    # lanes [2, 3, 2, 3]
    vpaddd xmm0, xmm0, xmm1     # 2 x int32
    vpshufd xmm1, xmm0, 0x55    # lane [1, 1, 1, 1]
    vpaddd xmm0, xmm0, xmm1     # lane 0 = total int32 sum
    vmovd eax, xmm0
    movsxd rax, eax
    vzeroupper

    # Scalar tail for len % 16
.Lqa_tail:
    cmp rcx, rdx
    jae .Lqa_done
    movsx r9, byte ptr [rdi + rcx]
    movsx r10, byte ptr [rsi + rcx]
    imul r9, r10
    add rax, r9
    inc rcx
    jmp .Lqa_tail

.Lqa_done:
    ret

# (int64_t sum, uint64_t used_avx2) q8_dot_dispatch(a, b, len)
# Returns rax = sum, rdx = 1 if AVX2 path used else 0.
q8_dot_dispatch:
    cmp byte ptr [rip + q8_feat_cached], 0
    jne .Lqd_have_feat
    push rdi
    push rsi
    push rdx
    call detect_cpu_features
    mov dword ptr [rip + q8_feat_bits], eax
    mov byte ptr [rip + q8_feat_cached], 1
    pop rdx
    pop rsi
    pop rdi
    jmp .Lqd_dispatch
.Lqd_have_feat:
    mov eax, dword ptr [rip + q8_feat_bits]
.Lqd_dispatch:
    test eax, FEAT_AVX2
    jz .Lqd_scalar
    call q8_dot_avx2
    mov rdx, 1
    ret
.Lqd_scalar:
    call q8_dot_scalar
    xor rdx, rdx
    ret

# (uint64_t status, int64_t dot, uint64_t used_avx2) simd_q8_selftest(void)
# Runs deterministic 64-byte Q8 dot product across scalar and dispatched paths.
# Returns rax = 0 on pass (bit-exact parity & expected value 1024), rdx = dot, rcx = used_avx2.
simd_q8_selftest:
    push rbx
    push r12
    push r13

    lea rdi, [rip + simd_vec_a]
    lea rsi, [rip + simd_vec_b]
    mov rdx, 64
    call q8_dot_scalar
    mov r12, rax                # scalar reference

    lea rdi, [rip + simd_vec_a]
    lea rsi, [rip + simd_vec_b]
    mov rdx, 64
    call q8_dot_dispatch
    mov rbx, rax                # dispatched result
    mov r13, rdx                # used_avx2 flag

    # Require exact scalar == dispatched equality (I7 determinism)
    cmp rbx, r12
    jne .Lst_fail
    # Expected dot product for the 64-element test vectors below is 1024
    cmp rbx, 1024
    jne .Lst_fail

    xor rax, rax
    mov rdx, rbx
    mov rcx, r13
    pop r13
    pop r12
    pop rbx
    ret

.Lst_fail:
    mov rax, 1
    mov rdx, rbx
    mov rcx, r13
    pop r13
    pop r12
    pop rbx
    ret

.section .rodata
.balign 32
# 64 elements: alternating [4, -4, 4, -4, ...] dot [4, -4, 4, -4, ...] = 64 * 16 = 1024
# Uses mixed signs so signed int8 widening (vpmovsxbw) is exercised.
simd_vec_a:
    .byte  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4
    .byte  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4
    .byte  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4
    .byte  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4

.balign 32
simd_vec_b:
    .byte  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4
    .byte  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4
    .byte  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4
    .byte  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4,  4, -4

.section .bss
.balign 8
q8_feat_bits:
    .long 0
q8_feat_cached:
    .byte 0
