# ignis0-asm/core/fmt.S
# Zero-libc string and integer formatting/parsing helpers.

.intel_syntax noprefix

.section .text
.global str_len
.global str_eq
.global fmt_u64_dec
.global parse_u64_dec

# size_t str_len(const char *s)
str_len:
    xor rax, rax
.Lsl_loop:
    cmp byte ptr [rdi + rax], 0
    je .Lsl_done
    inc rax
    jmp .Lsl_loop
.Lsl_done:
    ret

# int str_eq(const char *a, const char *b) -> 1 if equal, 0 otherwise
str_eq:
.Lse_loop:
    mov al, byte ptr [rdi]
    mov cl, byte ptr [rsi]
    cmp al, cl
    jne .Lse_ne
    test al, al
    jz .Lse_eq
    inc rdi
    inc rsi
    jmp .Lse_loop
.Lse_eq:
    mov eax, 1
    ret
.Lse_ne:
    xor eax, eax
    ret

# size_t fmt_u64_dec(uint64_t val, char *buf)
# Writes decimal ASCII (not null-terminated) to buf; returns length.
fmt_u64_dec:
    push rbx
    mov rax, rdi
    mov rbx, rsi
    test rax, rax
    jnz .Lfud_nonzero
    mov byte ptr [rbx], '0'
    mov rax, 1
    pop rbx
    ret

.Lfud_nonzero:
    # Push digits onto a small stack buffer in reverse order
    sub rsp, 32
    xor rcx, rcx
    mov r8, 10
.Lfud_div:
    xor rdx, rdx
    div r8
    add dl, '0'
    mov byte ptr [rsp + rcx], dl
    inc rcx
    test rax, rax
    jnz .Lfud_div

    # Reverse into output buffer
    mov rax, rcx                # return length
    xor r9, r9
.Lfud_rev:
    dec rcx
    mov dl, byte ptr [rsp + rcx]
    mov byte ptr [rbx + r9], dl
    inc r9
    test rcx, rcx
    jnz .Lfud_rev

    add rsp, 32
    pop rbx
    ret

# (uint64_t val, uint64_t ok) parse_u64_dec(const char *s)
# Returns rax = parsed value, rdx = 1 on success or 0 on error (rejects u64 overflow).
parse_u64_dec:
    xor rax, rax
    xor rcx, rcx
    mov dl, byte ptr [rdi]
    test dl, dl
    jz .Lpud_fail
    mov r8, 10
.Lpud_loop:
    movzx r9, byte ptr [rdi + rcx]
    test r9b, r9b
    jz .Lpud_ok
    cmp r9b, '0'
    jb .Lpud_fail
    cmp r9b, '9'
    ja .Lpud_fail
    sub r9b, '0'
    mul r8                      # rdx:rax = rax * 10
    test rdx, rdx
    jnz .Lpud_fail
    add rax, r9
    jc .Lpud_fail
    inc rcx
    jmp .Lpud_loop
.Lpud_ok:
    mov rdx, 1
    ret
.Lpud_fail:
    xor rax, rax
    xor rdx, rdx
    ret
