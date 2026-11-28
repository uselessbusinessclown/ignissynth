# ignis0-asm/core/initrd.S
# Pure x86-64 Multiboot initrd appliance parser and runner.
# Parses an IGRD v1 combined initrd (or standalone IGSB seed bundle / ASMB
# .asmbin quantized weights blob) directly in physical RAM with zero copy and
# zero heap allocation:
#   - Registers sealed ISF1 Forms from IGSB into vm_registry and executes entry.
#   - Validates ASMB (.asmbin v1/v2) Q8_0 header and executes AVX2/scalar GEMV
#     argmax directly over the physical RAM quantized weight rows.

.intel_syntax noprefix
.include "core/constants.inc"

.section .text
.global initrd_reset
.global initrd_parse_blob
.global initrd_run_seed
.global initrd_run_weights_gemv

.global initrd_has_seed
.global initrd_seed_ptr
.global initrd_seed_len
.global initrd_seed_forms
.global initrd_seed_entry
.global initrd_seed_input
.global initrd_seed_expected

.global initrd_has_weights
.global initrd_weights_ptr
.global initrd_weights_len
.global initrd_weights_ver
.global initrd_weights_layers
.global initrd_weights_dim
.global initrd_weights_vocab
.global initrd_weights_group
.global initrd_weights_data_off
.global initrd_weights_name

# void initrd_reset(void)
initrd_reset:
    mov qword ptr [rip + initrd_has_seed], 0
    mov qword ptr [rip + initrd_seed_ptr], 0
    mov qword ptr [rip + initrd_seed_len], 0
    mov qword ptr [rip + initrd_seed_forms], 0
    mov qword ptr [rip + initrd_seed_entry], 0
    mov qword ptr [rip + initrd_seed_input], 0
    mov qword ptr [rip + initrd_seed_expected], 0

    mov qword ptr [rip + initrd_has_weights], 0
    mov qword ptr [rip + initrd_weights_ptr], 0
    mov qword ptr [rip + initrd_weights_len], 0
    mov qword ptr [rip + initrd_weights_ver], 0
    mov qword ptr [rip + initrd_weights_layers], 0
    mov qword ptr [rip + initrd_weights_dim], 0
    mov qword ptr [rip + initrd_weights_vocab], 0
    mov qword ptr [rip + initrd_weights_group], 0
    mov qword ptr [rip + initrd_weights_data_off], 0
    mov byte ptr [rip + initrd_weights_name], 0
    ret

# ----------------------------------------------------------------------------
# Internal: validate and record an IGSB v1 seed bundle slice
# uint64_t parse_igsb(const uint8_t *ptr in rdi, uint64_t len in rsi) -> 0 ok
# ----------------------------------------------------------------------------
parse_igsb:
    cmp rsi, IGSB_HDR_SIZE
    jb .Ligsb_fail
    cmp dword ptr [rdi + IGSB_OFF_MAGIC], MAGIC_IGSB
    jne .Ligsb_fail
    cmp dword ptr [rdi + IGSB_OFF_VER], 1
    jne .Ligsb_fail

    mov eax, dword ptr [rdi + IGSB_OFF_COUNT]
    test eax, eax
    jz .Ligsb_fail
    cmp eax, VM_MAX_FORMS
    ja .Ligsb_fail

    mov edx, dword ptr [rdi + IGSB_OFF_ENTRY]
    cmp edx, eax
    jae .Ligsb_fail

    mov qword ptr [rip + initrd_seed_ptr], rdi
    mov qword ptr [rip + initrd_seed_len], rsi
    mov qword ptr [rip + initrd_seed_forms], rax
    mov qword ptr [rip + initrd_seed_entry], rdx
    mov r8, qword ptr [rdi + IGSB_OFF_INPUT]
    mov qword ptr [rip + initrd_seed_input], r8
    mov r8, qword ptr [rdi + IGSB_OFF_EXPECTED]
    mov qword ptr [rip + initrd_seed_expected], r8
    mov qword ptr [rip + initrd_has_seed], 1
    xor rax, rax
    ret
.Ligsb_fail:
    mov rax, 1
    ret

# ----------------------------------------------------------------------------
# Internal: validate and record an ASMB (.asmbin v1/v2) weights slice
# uint64_t parse_asmb(const uint8_t *ptr in rdi, uint64_t len in rsi) -> 0 ok
# ----------------------------------------------------------------------------
parse_asmb:
    cmp rsi, ASMB_HDR_SIZE
    jb .Lasmb_fail
    cmp dword ptr [rdi + ASMB_OFF_MAGIC], MAGIC_ASMB
    jne .Lasmb_fail

    mov eax, dword ptr [rdi + ASMB_OFF_VER]
    cmp eax, 1
    jb .Lasmb_fail
    cmp eax, 2
    ja .Lasmb_fail

    mov ecx, dword ptr [rdi + ASMB_OFF_DIM]
    test ecx, ecx
    jz .Lasmb_fail
    cmp ecx, INITRD_MAX_ACT_DIM
    ja .Lasmb_fail

    mov edx, dword ptr [rdi + ASMB_OFF_VOCAB]
    test edx, edx
    jz .Lasmb_fail

    mov r8d, dword ptr [rdi + ASMB_OFF_DATA_OFF]
    cmp r8, ASMB_HDR_SIZE
    jb .Lasmb_fail
    cmp r8, rsi
    ja .Lasmb_fail

    # Record metadata
    mov qword ptr [rip + initrd_weights_ptr], rdi
    mov qword ptr [rip + initrd_weights_len], rsi
    mov qword ptr [rip + initrd_weights_ver], rax
    mov eax, dword ptr [rdi + ASMB_OFF_LAYERS]
    mov qword ptr [rip + initrd_weights_layers], rax
    mov qword ptr [rip + initrd_weights_dim], rcx
    mov qword ptr [rip + initrd_weights_vocab], rdx
    mov eax, dword ptr [rdi + ASMB_OFF_GROUP]
    mov qword ptr [rip + initrd_weights_group], rax
    mov qword ptr [rip + initrd_weights_data_off], r8

    # Copy up to 31 bytes of model_name and force NUL termination
    xor r9, r9
    lea r10, [rip + initrd_weights_name]
.Lasmb_name:
    cmp r9, 31
    jae .Lasmb_name_end
    mov al, byte ptr [rdi + ASMB_OFF_NAME + r9]
    mov byte ptr [r10 + r9], al
    test al, al
    jz .Lasmb_name_done
    inc r9
    jmp .Lasmb_name
.Lasmb_name_end:
    mov byte ptr [r10 + 31], 0
.Lasmb_name_done:
    mov qword ptr [rip + initrd_has_weights], 1
    xor rax, rax
    ret
.Lasmb_fail:
    mov rax, 1
    ret

# ----------------------------------------------------------------------------
# uint64_t initrd_parse_blob(const uint8_t *ptr in rdi, uint64_t len in rsi)
# Accepts:
#   - IGRD v1 combined initrd (seed bundle + .asmbin weights)
#   - standalone IGSB v1 seed bundle
#   - standalone ASMB v1/v2 .asmbin weights blob
# Returns 0 on success, non-zero if unrecognized or bounds check fails.
# ----------------------------------------------------------------------------
initrd_parse_blob:
    push rbx
    push r12
    push r13
    mov r12, rdi                # blob base
    mov r13, rsi                # blob len

    cmp r13, 4
    jb .Lipb_fail
    mov eax, dword ptr [r12]

    cmp eax, MAGIC_IGRD
    je .Lipb_igrd
    cmp eax, MAGIC_IGSB
    je .Lipb_igsb
    cmp eax, MAGIC_ASMB
    je .Lipb_asmb
    jmp .Lipb_fail

.Lipb_igsb:
    mov rdi, r12
    mov rsi, r13
    call parse_igsb
    pop r13
    pop r12
    pop rbx
    ret

.Lipb_asmb:
    mov rdi, r12
    mov rsi, r13
    call parse_asmb
    pop r13
    pop r12
    pop rbx
    ret

.Lipb_igrd:
    cmp r13, IGRD_HDR_SIZE
    jb .Lipb_fail
    cmp dword ptr [r12 + IGRD_OFF_VER], 1
    jne .Lipb_fail

    mov ebx, dword ptr [r12 + IGRD_OFF_FLAGS]
    test ebx, 3
    jz .Lipb_fail               # at least one payload required

    # Sub-payload 1: sealed seed wire bundle (flag bit 0)
    test ebx, 1
    jz .Lipb_check_weights
    mov rax, qword ptr [r12 + IGRD_OFF_SEED_OFF]
    mov rcx, qword ptr [r12 + IGRD_OFF_SEED_LEN]
    # Bounds check: off + len <= blob_len (avoid overflow)
    cmp rax, r13
    ja .Lipb_fail
    mov rdx, r13
    sub rdx, rax
    cmp rcx, rdx
    ja .Lipb_fail
    lea rdi, [r12 + rax]
    mov rsi, rcx
    call parse_igsb
    test rax, rax
    jnz .Lipb_fail

.Lipb_check_weights:
    # Sub-payload 2: .asmbin quantized weights (flag bit 1)
    test ebx, 2
    jz .Lipb_ok
    mov rax, qword ptr [r12 + IGRD_OFF_W_OFF]
    mov rcx, qword ptr [r12 + IGRD_OFF_W_LEN]
    cmp rax, r13
    ja .Lipb_fail
    mov rdx, r13
    sub rdx, rax
    cmp rcx, rdx
    ja .Lipb_fail
    lea rdi, [r12 + rax]
    mov rsi, rcx
    call parse_asmb
    test rax, rax
    jnz .Lipb_fail

.Lipb_ok:
    xor rax, rax
    pop r13
    pop r12
    pop rbx
    ret

.Lipb_fail:
    mov rax, 1
    pop r13
    pop r12
    pop rbx
    ret

# ----------------------------------------------------------------------------
# (rax = status, rdx = result_val_or_trap, rcx = max_depth, r8 = form_count)
# initrd_run_seed(void)
# Status codes:
#   0 = PASS (executed and matched expected_output when constrained)
#   1 = NO_SEED loaded
#   2 = BAD_SEED wire decoding error
#   3 = VM TRAP (rdx = trap code)
#   4 = OUTPUT MISMATCH vs expected_output (rdx = actual output)
# ----------------------------------------------------------------------------
initrd_run_seed:
    push rbx
    push r12
    push r13
    push r14
    push r15

    cmp qword ptr [rip + initrd_has_seed], 0
    je .Lirs_no_seed

    call vm_reset

    mov r12, qword ptr [rip + initrd_seed_ptr]
    mov rax, qword ptr [rip + initrd_seed_len]
    lea r13, [r12 + rax]        # seed_end
    add r12, IGSB_HDR_SIZE      # cursor at first [u32 len][ISF1]
    mov r14, qword ptr [rip + initrd_seed_forms]
    xor r15, r15                # registered count

.Lirs_reg_loop:
    cmp r15, r14
    jae .Lirs_exec
    lea rax, [r12 + 4]
    cmp rax, r13
    ja .Lirs_bad
    mov ebx, dword ptr [r12]    # form wire length
    add r12, 4
    lea rax, [r12 + rbx]
    cmp rax, r13
    ja .Lirs_bad

    mov rdi, r12
    mov rsi, rbx
    call vm_register_wire
    test rax, rax
    js .Lirs_bad

    add r12, rbx
    inc r15
    jmp .Lirs_reg_loop

.Lirs_exec:
    mov rdi, qword ptr [rip + initrd_seed_entry]
    mov rsi, qword ptr [rip + initrd_seed_input]
    call vm_exec
    # rax=0 ok / 1 trap, rdx=val_or_trap, rcx=max_depth, r8=tag
    test rax, rax
    jnz .Lirs_trap
    cmp r8, VAL_NAT
    jne .Lirs_bad

    # Verify expected_output unless unconstrained (-1)
    mov r9, qword ptr [rip + initrd_seed_expected]
    cmp r9, -1
    je .Lirs_pass
    cmp rdx, r9
    jne .Lirs_mismatch

.Lirs_pass:
    xor rax, rax
    mov r8, r14
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

.Lirs_no_seed:
    mov rax, 1
    xor rdx, rdx
    xor rcx, rcx
    xor r8, r8
    jmp .Lirs_ret
.Lirs_bad:
    mov rax, 2
    xor rdx, rdx
    xor rcx, rcx
    mov r8, r15
    jmp .Lirs_ret
.Lirs_trap:
    mov rax, 3
    mov r8, r14
    jmp .Lirs_ret
.Lirs_mismatch:
    mov rax, 4
    mov r8, r14
.Lirs_ret:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ----------------------------------------------------------------------------
# (rax = status, rdx = best_row, rcx = best_score_i64, r8 = used_avx2)
# initrd_run_weights_gemv(uint64_t seed_token in rdi)
# Executes Q8_0 AVX2/scalar GEMV argmax directly over physical initrd .asmbin
# weight rows using deterministic activation act[i] = ((seed_token + i) & 7) - 3.
# Status: 0 = OK, 1 = NO_WEIGHTS, 2 = BOUNDS_ERROR.
# ----------------------------------------------------------------------------
initrd_run_weights_gemv:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15

    cmp qword ptr [rip + initrd_has_weights], 0
    je .Lirw_no_weights

    mov r12, qword ptr [rip + initrd_weights_dim]
    mov r13, qword ptr [rip + initrd_weights_vocab]
    cmp r13, INITRD_MAX_GEMV_ROWS
    jbe .Lirw_rows_ok
    mov r13, INITRD_MAX_GEMV_ROWS
.Lirw_rows_ok:

    # Check data bounds: data_off + rows * dim <= weights_len
    mov rax, r13
    imul rax, r12
    add rax, qword ptr [rip + initrd_weights_data_off]
    cmp rax, qword ptr [rip + initrd_weights_len]
    ja .Lirw_bounds_err

    # Build deterministic signed int8 activation vector in initrd_act_buf[0..dim]
    # act[i] = ((seed_token + i) & 7) - 3
    lea rbx, [rip + initrd_act_buf]
    xor rcx, rcx
.Lirw_act_loop:
    cmp rcx, r12
    jae .Lirw_gemv_init
    lea rax, [rdi + rcx]
    and eax, 7
    sub eax, 3
    mov byte ptr [rbx + rcx], al
    inc rcx
    jmp .Lirw_act_loop

.Lirw_gemv_init:
    mov r14, qword ptr [rip + initrd_weights_ptr]
    add r14, qword ptr [rip + initrd_weights_data_off]  # row 0 pointer
    xor r15, r15                # current row idx
    xor rbp, rbp                # best_row = 0
    # best_score stored on stack; used_avx2 stored on stack
    sub rsp, 16
    mov qword ptr [rsp + 0], 0  # best_score (initialized on row 0)
    mov qword ptr [rsp + 8], 0  # used_avx2

.Lirw_row_loop:
    cmp r15, r13
    jae .Lirw_done

    mov rdi, r14
    lea rsi, [rip + initrd_act_buf]
    mov rdx, r12
    call q8_dot_dispatch
    # rax = int64 score, rdx = used_avx2
    mov qword ptr [rsp + 8], rdx

    test r15, r15
    jz .Lirw_set_best
    cmp rax, qword ptr [rsp + 0]
    jle .Lirw_next_row

.Lirw_set_best:
    mov qword ptr [rsp + 0], rax
    mov rbp, r15

.Lirw_next_row:
    add r14, r12                # advance to next Q8 row
    inc r15
    jmp .Lirw_row_loop

.Lirw_done:
    xor rax, rax
    mov rdx, rbp                # best_row
    mov rcx, qword ptr [rsp + 0]# best_score
    mov r8,  qword ptr [rsp + 8]# used_avx2
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

.Lirw_no_weights:
    mov rax, 1
    jmp .Lirw_err_ret
.Lirw_bounds_err:
    mov rax, 2
.Lirw_err_ret:
    xor rdx, rdx
    xor rcx, rcx
    xor r8, r8
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

.section .bss
.balign 8
initrd_has_seed:        .quad 0
initrd_seed_ptr:        .quad 0
initrd_seed_len:        .quad 0
initrd_seed_forms:      .quad 0
initrd_seed_entry:      .quad 0
initrd_seed_input:      .quad 0
initrd_seed_expected:   .quad 0

initrd_has_weights:     .quad 0
initrd_weights_ptr:     .quad 0
initrd_weights_len:     .quad 0
initrd_weights_ver:     .quad 0
initrd_weights_layers:  .quad 0
initrd_weights_dim:     .quad 0
initrd_weights_vocab:   .quad 0
initrd_weights_group:   .quad 0
initrd_weights_data_off:.quad 0

.balign 16
initrd_weights_name:    .space 32

.balign 32
initrd_act_buf:         .space INITRD_MAX_ACT_DIM
