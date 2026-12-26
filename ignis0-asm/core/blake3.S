# ignis0-asm/core/blake3.S
# Pure x86-64 GNU assembly BLAKE3-256 cryptographic hash implementation.
# Zero C, zero Rust, zero libc, zero heap allocation.
# Supports arbitrary input lengths (empty, single-chunk <= 1024B, and
# full multi-chunk binary Merkle tree up to 2^54 KiB).
#
# Public symbols (System V AMD64 ABI):
#   void     blake3_hash(const uint8_t *data, uint64_t len, uint8_t out32[32])
#   uint64_t blake3_selftest(void)  -> 0 on PASS, non-zero (1..3) on FAIL

.intel_syntax noprefix

.equ B3_CHUNK_LEN,      1024
.equ B3_BLOCK_LEN,      64
.equ B3_CHUNK_START,    1
.equ B3_CHUNK_END,      2
.equ B3_PARENT,         4
.equ B3_ROOT,           8
.equ B3_MAX_STACK,      54

.macro B3_G a, b, c, d, mx, my
    mov eax, dword ptr [r12 + (\a) * 4]
    mov ebx, dword ptr [r12 + (\b) * 4]
    mov ecx, dword ptr [r12 + (\c) * 4]
    mov edx, dword ptr [r12 + (\d) * 4]
    add eax, ebx
    add eax, dword ptr [r13 + (\mx) * 4]
    xor edx, eax
    ror edx, 16
    add ecx, edx
    xor ebx, ecx
    ror ebx, 12
    add eax, ebx
    add eax, dword ptr [r13 + (\my) * 4]
    xor edx, eax
    ror edx, 8
    add ecx, edx
    xor ebx, ecx
    ror ebx, 7
    mov dword ptr [r12 + (\a) * 4], eax
    mov dword ptr [r12 + (\b) * 4], ebx
    mov dword ptr [r12 + (\c) * 4], ecx
    mov dword ptr [r12 + (\d) * 4], edx
.endm

.section .text
.global blake3_hash
.global blake3_selftest

# ----------------------------------------------------------------------------
# Internal: blake3_compress
#   rdi = const uint32_t cv[8]
#   rsi = const uint8_t  block[64]
#   rdx = uint64_t       counter
#   ecx = uint32_t       block_len
#   r8d = uint32_t       flags
#   r9  = uint32_t       out_cv[8]
# ----------------------------------------------------------------------------
blake3_compress:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    sub rsp, 200                # aligned: 8 (ret) + 48 (6 regs) + 200 = 256 (0 mod 16)
    # Stack map:
    #   [rsp +   0.. 63] : uint32_t v[16]
    #   [rsp +  64..127] : uint32_t m_a[16]
    #   [rsp + 128..191] : uint32_t m_b[16]
    #   [rsp + 192..199] : saved out_cv pointer (r9)

    mov qword ptr [rsp + 192], r9
    lea r12, [rsp + 0]          # v
    lea r13, [rsp + 64]         # current message words m
    lea r14, [rsp + 128]        # scratch message words m_next

    # v[0..7] = cv[0..7]
    mov rax, qword ptr [rdi + 0]
    mov qword ptr [r12 + 0], rax
    mov rax, qword ptr [rdi + 8]
    mov qword ptr [r12 + 8], rax
    mov rax, qword ptr [rdi + 16]
    mov qword ptr [r12 + 16], rax
    mov rax, qword ptr [rdi + 24]
    mov qword ptr [r12 + 24], rax

    # v[8..11] = IV[0..3]
    lea r10, [rip + blake3_iv]
    mov rax, qword ptr [r10 + 0]
    mov qword ptr [r12 + 32], rax
    mov rax, qword ptr [r10 + 8]
    mov qword ptr [r12 + 40], rax

    # v[12] = counter_lo, v[13] = counter_hi, v[14] = block_len, v[15] = flags
    mov dword ptr [r12 + 48], edx
    shr rdx, 32
    mov dword ptr [r12 + 52], edx
    mov dword ptr [r12 + 56], ecx
    mov dword ptr [r12 + 60], r8d

    # Copy 64-byte block into m_a[0..15] (little-endian x86-64 matches BLAKE3)
    xor rcx, rcx
.Lb3_cp_blk:
    mov rax, qword ptr [rsi + rcx]
    mov qword ptr [r13 + rcx], rax
    add rcx, 8
    cmp rcx, 64
    jb .Lb3_cp_blk

    # 7 rounds
    xor r15d, r15d
.Lb3_round:
    # Column step
    B3_G 0, 4,  8, 12,  0,  1
    B3_G 1, 5,  9, 13,  2,  3
    B3_G 2, 6, 10, 14,  4,  5
    B3_G 3, 7, 11, 15,  6,  7
    # Diagonal step
    B3_G 0, 5, 10, 15,  8,  9
    B3_G 1, 6, 11, 12, 10, 11
    B3_G 2, 7,  8, 13, 12, 13
    B3_G 3, 4,  9, 14, 14, 15

    inc r15d
    cmp r15d, 7
    jae .Lb3_rounds_done

    # Permute message words: m_next[i] = m[MSG_PERMUTATION[i]]
    lea rsi, [rip + blake3_msg_perm]
    xor rcx, rcx
.Lb3_perm:
    movzx eax, byte ptr [rsi + rcx]
    mov edx, dword ptr [r13 + rax * 4]
    mov dword ptr [r14 + rcx * 4], edx
    inc rcx
    cmp rcx, 16
    jb .Lb3_perm
    xchg r13, r14
    jmp .Lb3_round

.Lb3_rounds_done:
    # out_cv[i] = v[i] ^ v[i + 8] for i = 0..7
    mov r9, qword ptr [rsp + 192]
    xor rcx, rcx
.Lb3_fin:
    mov eax, dword ptr [r12 + rcx * 4]
    xor eax, dword ptr [r12 + rcx * 4 + 32]
    mov dword ptr [r9 + rcx * 4], eax
    inc rcx
    cmp rcx, 8
    jb .Lb3_fin

    add rsp, 200
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

# ----------------------------------------------------------------------------
# Internal: blake3_chunk_cv
#   rdi = const uint8_t *data
#   rsi = uint64_t       len (0..=1024)
#   rdx = uint64_t       chunk_counter
#   ecx = uint32_t       is_root (0 or 1)
#   r8  = uint32_t       out_cv[8]
# ----------------------------------------------------------------------------
blake3_chunk_cv:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    sub rsp, 120                # 8 + 48 + 120 = 176 (0 mod 16)
    # Stack map:
    #   [rsp +  0.. 31] : uint32_t cv[8]
    #   [rsp + 32.. 95] : uint8_t  block[64]
    #   [rsp + 96..103] : saved out_cv (r8)
    #   [rsp + 104..111]: saved is_root (rcx)

    mov r12, rdi                # data
    mov r13, rsi                # len
    mov r14, rdx                # chunk_counter
    mov qword ptr [rsp + 96], r8
    mov qword ptr [rsp + 104], rcx

    # cv = IV
    lea rax, [rip + blake3_iv]
    mov rdx, qword ptr [rax + 0]
    mov qword ptr [rsp + 0], rdx
    mov rdx, qword ptr [rax + 8]
    mov qword ptr [rsp + 8], rdx
    mov rdx, qword ptr [rax + 16]
    mov qword ptr [rsp + 16], rdx
    mov rdx, qword ptr [rax + 24]
    mov qword ptr [rsp + 24], rdx

    # Special case: empty chunk (len == 0) -> single 0-byte block
    test r13, r13
    jnz .Lch_nonempty

    xor rax, rax
    mov qword ptr [rsp + 32], rax
    mov qword ptr [rsp + 40], rax
    mov qword ptr [rsp + 48], rax
    mov qword ptr [rsp + 56], rax
    mov qword ptr [rsp + 64], rax
    mov qword ptr [rsp + 72], rax
    mov qword ptr [rsp + 80], rax
    mov qword ptr [rsp + 88], rax

    mov r8d, B3_CHUNK_START | B3_CHUNK_END
    cmp qword ptr [rsp + 104], 0
    je .Lch_empty_noroot
    or  r8d, B3_ROOT
.Lch_empty_noroot:
    lea rdi, [rsp + 0]
    lea rsi, [rsp + 32]
    mov rdx, r14
    xor ecx, ecx                # block_len = 0
    mov r9, qword ptr [rsp + 96]
    call blake3_compress
    jmp .Lch_ret

.Lch_nonempty:
    xor r15, r15                # off = 0
.Lch_blk_loop:
    cmp r15, r13
    jae .Lch_copy_out

    # blen = min(64, len - off) -> rbx
    mov rbx, r13
    sub rbx, r15
    cmp rbx, B3_BLOCK_LEN
    jbe .Lch_blen_ok
    mov rbx, B3_BLOCK_LEN
.Lch_blen_ok:
    # Zero block[64]
    xor rax, rax
    mov qword ptr [rsp + 32], rax
    mov qword ptr [rsp + 40], rax
    mov qword ptr [rsp + 48], rax
    mov qword ptr [rsp + 56], rax
    mov qword ptr [rsp + 64], rax
    mov qword ptr [rsp + 72], rax
    mov qword ptr [rsp + 80], rax
    mov qword ptr [rsp + 88], rax

    # Copy blen bytes from data + off into block[0..blen]
    xor rcx, rcx
.Lch_cp_bytes:
    cmp rcx, rbx
    jae .Lch_cp_done
    mov al, byte ptr [r12 + r15]
    mov byte ptr [rsp + 32 + rcx], al
    inc r15
    inc rcx
    jmp .Lch_cp_bytes
.Lch_cp_done:

    # Compute block flags -> r8d
    xor r8d, r8d
    # First block? (r15 == rbx means starting off was 0)
    cmp r15, rbx
    jne .Lch_not_start
    or  r8d, B3_CHUNK_START
.Lch_not_start:
    # Last block? (r15 == r13)
    cmp r15, r13
    jne .Lch_not_end
    or  r8d, B3_CHUNK_END
    cmp qword ptr [rsp + 104], 0
    je .Lch_not_end
    or  r8d, B3_ROOT
.Lch_not_end:
    lea rdi, [rsp + 0]          # cv
    lea rsi, [rsp + 32]         # block
    mov rdx, r14                # chunk_counter
    mov ecx, ebx                # block_len
    lea r9,  [rsp + 0]          # out_cv = cv
    call blake3_compress
    jmp .Lch_blk_loop

.Lch_copy_out:
    mov r9, qword ptr [rsp + 96]
    mov rax, qword ptr [rsp + 0]
    mov qword ptr [r9 + 0], rax
    mov rax, qword ptr [rsp + 8]
    mov qword ptr [r9 + 8], rax
    mov rax, qword ptr [rsp + 16]
    mov qword ptr [r9 + 16], rax
    mov rax, qword ptr [rsp + 24]
    mov qword ptr [r9 + 24], rax

.Lch_ret:
    add rsp, 120
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

# ----------------------------------------------------------------------------
# Public: void blake3_hash(const uint8_t *data, uint64_t len, uint8_t out32[32])
# ----------------------------------------------------------------------------
blake3_hash:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    # Stack frame:
    #   [rsp +    0..  31] : cur_cv[32]
    #   [rsp +   32..  95] : parent_block[64]
    #   [rsp +   96..1823] : cv_stack[54][32]  (1728 bytes)
    #   [rsp + 1824..1831] : saved out32 pointer (rdx)
    # Total = 1832 + 8 (ret) + 48 (6 regs) = 1888 (0 mod 16!)
    sub rsp, 1832

    mov r12, rdi                # data cursor
    mov r13, rsi                # remaining length
    mov qword ptr [rsp + 1824], rdx

    # Fast path: single chunk (len <= 1024)
    cmp r13, B3_CHUNK_LEN
    ja .Lb3h_multi

    mov rdi, r12
    mov rsi, r13
    xor rdx, rdx                # chunk_counter = 0
    mov ecx, 1                  # is_root = 1
    mov r8, qword ptr [rsp + 1824]
    call blake3_chunk_cv
    jmp .Lb3h_done

.Lb3h_multi:
    xor r14, r14                # chunk_counter = 0
    xor r15, r15                # cv_stack_len = 0

.Lb3h_chunk_loop:
    cmp r13, B3_CHUNK_LEN
    jbe .Lb3h_final_chunk

    # Compress full 1024-byte chunk -> cur_cv
    mov rdi, r12
    mov rsi, B3_CHUNK_LEN
    mov rdx, r14
    xor ecx, ecx                # is_root = 0
    lea r8, [rsp + 0]
    call blake3_chunk_cv

    add r12, B3_CHUNK_LEN
    sub r13, B3_CHUNK_LEN
    inc r14                     # total_chunks = chunk_counter + 1

    # Merge completed binary subtrees while (total_chunks & 1) == 0
    mov rbx, r14
.Lb3h_merge:
    test rbx, 1
    jnz .Lb3h_push_cv
    dec r15                     # pop left_cv from cv_stack
    mov rax, r15
    shl rax, 5                  # offset = r15 * 32
    lea rbp, [rsp + 96 + rax]

    # parent_block[0..31] = left_cv, parent_block[32..63] = cur_cv
    mov rax, qword ptr [rbp + 0]
    mov qword ptr [rsp + 32], rax
    mov rax, qword ptr [rbp + 8]
    mov qword ptr [rsp + 40], rax
    mov rax, qword ptr [rbp + 16]
    mov qword ptr [rsp + 48], rax
    mov rax, qword ptr [rbp + 24]
    mov qword ptr [rsp + 56], rax

    mov rax, qword ptr [rsp + 0]
    mov qword ptr [rsp + 64], rax
    mov rax, qword ptr [rsp + 8]
    mov qword ptr [rsp + 72], rax
    mov rax, qword ptr [rsp + 16]
    mov qword ptr [rsp + 80], rax
    mov rax, qword ptr [rsp + 24]
    mov qword ptr [rsp + 88], rax

    lea rdi, [rip + blake3_iv]
    lea rsi, [rsp + 32]
    xor rdx, rdx                # counter = 0
    mov ecx, B3_BLOCK_LEN       # block_len = 64
    mov r8d, B3_PARENT
    lea r9, [rsp + 0]           # cur_cv
    call blake3_compress

    shr rbx, 1
    jmp .Lb3h_merge

.Lb3h_push_cv:
    mov rax, r15
    shl rax, 5
    lea rbp, [rsp + 96 + rax]
    mov rax, qword ptr [rsp + 0]
    mov qword ptr [rbp + 0], rax
    mov rax, qword ptr [rsp + 8]
    mov qword ptr [rbp + 8], rax
    mov rax, qword ptr [rsp + 16]
    mov qword ptr [rbp + 16], rax
    mov rax, qword ptr [rsp + 24]
    mov qword ptr [rbp + 24], rax
    inc r15
    jmp .Lb3h_chunk_loop

.Lb3h_final_chunk:
    # Final chunk (1..=1024 bytes), not root since cv_stack_len > 0
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    xor ecx, ecx
    lea r8, [rsp + 0]
    call blake3_chunk_cv

    # Collapse remaining cv_stack into the root digest
.Lb3h_collapse:
    dec r15
    mov rax, r15
    shl rax, 5
    lea rbp, [rsp + 96 + rax]

    mov rax, qword ptr [rbp + 0]
    mov qword ptr [rsp + 32], rax
    mov rax, qword ptr [rbp + 8]
    mov qword ptr [rsp + 40], rax
    mov rax, qword ptr [rbp + 16]
    mov qword ptr [rsp + 48], rax
    mov rax, qword ptr [rbp + 24]
    mov qword ptr [rsp + 56], rax

    mov rax, qword ptr [rsp + 0]
    mov qword ptr [rsp + 64], rax
    mov rax, qword ptr [rsp + 8]
    mov qword ptr [rsp + 72], rax
    mov rax, qword ptr [rsp + 16]
    mov qword ptr [rsp + 80], rax
    mov rax, qword ptr [rsp + 24]
    mov qword ptr [rsp + 88], rax

    lea rdi, [rip + blake3_iv]
    lea rsi, [rsp + 32]
    xor rdx, rdx
    mov ecx, B3_BLOCK_LEN
    mov r8d, B3_PARENT
    test r15, r15
    jnz .Lb3h_not_root_parent
    or  r8d, B3_ROOT
    mov r9, qword ptr [rsp + 1824]  # final merge writes straight to out32
    call blake3_compress
    jmp .Lb3h_done

.Lb3h_not_root_parent:
    lea r9, [rsp + 0]
    call blake3_compress
    jmp .Lb3h_collapse

.Lb3h_done:
    add rsp, 1832
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

# ----------------------------------------------------------------------------
# Internal helper: int b3_eq32(const uint8_t *a, const uint8_t *b) -> 1 if eq
# ----------------------------------------------------------------------------
b3_eq32:
    mov rax, qword ptr [rdi + 0]
    xor rax, qword ptr [rsi + 0]
    mov rdx, qword ptr [rdi + 8]
    xor rdx, qword ptr [rsi + 8]
    or  rax, rdx
    mov rdx, qword ptr [rdi + 16]
    xor rdx, qword ptr [rsi + 16]
    or  rax, rdx
    mov rdx, qword ptr [rdi + 24]
    xor rdx, qword ptr [rsi + 24]
    or  rax, rdx
    setz al
    movzx eax, al
    ret

# ----------------------------------------------------------------------------
# Public: uint64_t blake3_selftest(void) -> 0 on PASS, 1..3 on FAIL
# Verifies empty input, "abc", and a 2500-byte multi-chunk Merkle-tree vector.
# ----------------------------------------------------------------------------
blake3_selftest:
    push rbx
    sub rsp, 32                 # 8 + 8 + 32 = 48 (0 mod 16)

    # Vector 1: "" (0 bytes)
    lea rdi, [rip + b3_input_abc]
    xor rsi, rsi
    mov rdx, rsp
    call blake3_hash
    mov rdi, rsp
    lea rsi, [rip + b3_expect_empty]
    call b3_eq32
    test eax, eax
    jz .Lb3st_f1

    # Vector 2: "abc" (3 bytes)
    lea rdi, [rip + b3_input_abc]
    mov rsi, 3
    mov rdx, rsp
    call blake3_hash
    mov rdi, rsp
    lea rsi, [rip + b3_expect_abc]
    call b3_eq32
    test eax, eax
    jz .Lb3st_f2

    # Vector 3: 2500 bytes of (i % 251) (3 chunks -> parent merge + root parent merge)
    lea rdi, [rip + b3_selftest_buf]
    xor ecx, ecx
    xor eax, eax
.Lb3st_fill:
    mov byte ptr [rdi + rcx], al
    inc eax
    cmp eax, 251
    jb .Lb3st_no_wrap
    xor eax, eax
.Lb3st_no_wrap:
    inc rcx
    cmp rcx, 2500
    jb .Lb3st_fill

    lea rdi, [rip + b3_selftest_buf]
    mov rsi, 2500
    mov rdx, rsp
    call blake3_hash
    mov rdi, rsp
    lea rsi, [rip + b3_expect_mc2500]
    call b3_eq32
    test eax, eax
    jz .Lb3st_f3

    xor rax, rax
    add rsp, 32
    pop rbx
    ret

.Lb3st_f1:
    mov rax, 1
    jmp .Lb3st_ret
.Lb3st_f2:
    mov rax, 2
    jmp .Lb3st_ret
.Lb3st_f3:
    mov rax, 3
.Lb3st_ret:
    add rsp, 32
    pop rbx
    ret

.section .rodata
.balign 16
blake3_iv:
    .long 0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A
    .long 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19

blake3_msg_perm:
    .byte 2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8

b3_input_abc:
    .ascii "abc"

# BLAKE3("") = af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262
b3_expect_empty:
    .byte 0xaf, 0x13, 0x49, 0xb9, 0xf5, 0xf9, 0xa1, 0xa6
    .byte 0xa0, 0x40, 0x4d, 0xea, 0x36, 0xdc, 0xc9, 0x49
    .byte 0x9b, 0xcb, 0x25, 0xc9, 0xad, 0xc1, 0x12, 0xb7
    .byte 0xcc, 0x9a, 0x93, 0xca, 0xe4, 0x1f, 0x32, 0x62

# BLAKE3("abc") = 6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85
b3_expect_abc:
    .byte 0x64, 0x37, 0xb3, 0xac, 0x38, 0x46, 0x51, 0x33
    .byte 0xff, 0xb6, 0x3b, 0x75, 0x27, 0x3a, 0x8d, 0xb5
    .byte 0x48, 0xc5, 0x58, 0x46, 0x5d, 0x79, 0xdb, 0x03
    .byte 0xfd, 0x35, 0x9c, 0x6c, 0xd5, 0xbd, 0x9d, 0x85

# BLAKE3([i % 251 for i in 0..2500]) = 95e809954ebdd862debeb347d5715c09e73d150cd0704d4bbd834993a730e2ff
b3_expect_mc2500:
    .byte 0x95, 0xe8, 0x09, 0x95, 0x4e, 0xbd, 0xd8, 0x62
    .byte 0xde, 0xbe, 0xb3, 0x47, 0xd5, 0x71, 0x5c, 0x09
    .byte 0xe7, 0x3d, 0x15, 0x0c, 0xd0, 0x70, 0x4d, 0x4b
    .byte 0xbd, 0x83, 0x49, 0x93, 0xa7, 0x30, 0xe2, 0xff

.section .bss
.balign 16
b3_selftest_buf:
    .space 2500
