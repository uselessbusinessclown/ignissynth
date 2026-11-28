# ignis0-asm/linux/main.S
# Zero-libc static Linux x86-64 ELF entrypoint for ignis0/asm-x86_64/0.1.0.
# Raw Linux syscalls only (read=0, write=1, exit=60). Zero C, zero libc.

.intel_syntax noprefix
.include "core/constants.inc"

.equ SYS_READ,          0
.equ SYS_WRITE,         1
.equ SYS_EXIT,          60
.equ WIRE_BUF_CAP,      65536

.section .text
.global _start

# ----------------------------------------------------------------------------
# Syscall I/O helpers
# ----------------------------------------------------------------------------

# void write_bytes(const void *buf, size_t len)
write_bytes:
    mov rdx, rsi
    mov rsi, rdi
    mov edi, 1                  # stdout
    mov eax, SYS_WRITE
    syscall
    ret

# void write_cstr(const char *s)
write_cstr:
    push rdi
    call str_len
    mov rsi, rax
    pop rdi
    jmp write_bytes

# void write_u64(uint64_t val)
write_u64:
    sub rsp, 32
    mov rsi, rsp
    call fmt_u64_dec
    mov rdi, rsp
    mov rsi, rax
    call write_bytes
    add rsp, 32
    ret

# size_t read_all_stdin(uint8_t *buf, size_t cap) -> bytes read
read_all_stdin:
    push rbx
    push r12
    push r13
    mov r12, rdi                # buf
    mov r13, rsi                # cap
    xor rbx, rbx                # total read
.Lrd_loop:
    mov rdx, r13
    sub rdx, rbx
    jz .Lrd_done
    lea rsi, [r12 + rbx]
    xor edi, edi                # stdin
    mov eax, SYS_READ
    syscall
    test rax, rax
    jle .Lrd_done
    add rbx, rax
    jmp .Lrd_loop
.Lrd_done:
    mov rax, rbx
    pop r13
    pop r12
    pop rbx
    ret

# void exit_code(int code)
exit_code:
    mov eax, SYS_EXIT
    syscall

# ----------------------------------------------------------------------------
# Entry point: Linux ABI places argc at [rsp], argv[0] at [rsp+8], ...
# ----------------------------------------------------------------------------
_start:
    mov r12, qword ptr [rsp]        # argc
    lea r13, [rsp + 8]              # argv
    and rsp, -16                    # align stack to 16 bytes

    cmp r12, 2
    jb .Lcmd_fixed_point

    mov r14, qword ptr [r13 + 8]    # argv[1]

    mov rdi, r14
    lea rsi, [rip + arg_fp]
    call str_eq
    test eax, eax
    jnz .Lcmd_fixed_point

    mov rdi, r14
    lea rsi, [rip + arg_info]
    call str_eq
    test eax, eax
    jnz .Lcmd_info

    mov rdi, r14
    lea rsi, [rip + arg_simd]
    call str_eq
    test eax, eax
    jnz .Lcmd_simd

    mov rdi, r14
    lea rsi, [rip + arg_exec_wire]
    call str_eq
    test eax, eax
    jnz .Lcmd_exec_wire

    mov rdi, r14
    lea rsi, [rip + arg_exec_chain]
    call str_eq
    test eax, eax
    jnz .Lcmd_exec_chain

    lea rdi, [rip + msg_usage]
    call write_cstr
    mov edi, 2
    call exit_code

# ----------------------------------------------------------------------------
# Command: --fixed-point
# ----------------------------------------------------------------------------
.Lcmd_fixed_point:
    sub rsp, 48
    mov rdi, rsp
    call run_fixed_point
    mov r15, rax                    # status

    lea rdi, [rip + msg_banner]
    call write_cstr

    test r15, r15
    jnz .Lfp_failed

    lea rdi, [rip + msg_fp_pass]
    call write_cstr

    lea rdi, [rip + msg_direct]
    call write_cstr
    mov rdi, qword ptr [rsp + FP_OUT_DIRECT]
    call write_u64
    lea rdi, [rip + msg_rparen_nl]
    call write_cstr

    lea rdi, [rip + msg_ind1]
    call write_cstr
    mov rdi, qword ptr [rsp + FP_OUT_INDIRECT1]
    call write_u64
    lea rdi, [rip + msg_depth_pre]
    call write_cstr
    mov rdi, qword ptr [rsp + FP_OUT_DEPTH1]
    call write_u64
    lea rdi, [rip + msg_rparen_nl]
    call write_cstr

    lea rdi, [rip + msg_ind2]
    call write_cstr
    mov rdi, qword ptr [rsp + FP_OUT_INDIRECT2]
    call write_u64
    lea rdi, [rip + msg_depth_pre]
    call write_cstr
    mov rdi, qword ptr [rsp + FP_OUT_DEPTH2]
    call write_u64
    lea rdi, [rip + msg_rparen_nl]
    call write_cstr

    add rsp, 48
    xor edi, edi
    call exit_code

.Lfp_failed:
    lea rdi, [rip + msg_fp_fail]
    call write_cstr
    mov rdi, r15
    call write_u64
    lea rdi, [rip + msg_nl]
    call write_cstr
    add rsp, 48
    mov edi, 1
    call exit_code

# ----------------------------------------------------------------------------
# Command: --info
# ----------------------------------------------------------------------------
.Lcmd_info:
    call detect_cpu_features
    mov r15, rax

    lea rdi, [rip + msg_info_hdr]
    call write_cstr

    lea rdi, [rip + msg_feat_sse2]
    call write_cstr
    mov rdi, r15
    and rdi, FEAT_SSE2
    setnz dil
    movzx rdi, dil
    call write_u64

    lea rdi, [rip + msg_feat_avx2]
    call write_cstr
    mov rdi, r15
    and rdi, FEAT_AVX2
    setnz dil
    movzx rdi, dil
    call write_u64

    lea rdi, [rip + msg_feat_fma]
    call write_cstr
    mov rdi, r15
    and rdi, FEAT_FMA
    setnz dil
    movzx rdi, dil
    call write_u64

    lea rdi, [rip + msg_feat_f16c]
    call write_cstr
    mov rdi, r15
    and rdi, FEAT_F16C
    setnz dil
    movzx rdi, dil
    call write_u64

    lea rdi, [rip + msg_nl]
    call write_cstr

    xor edi, edi
    call exit_code

# ----------------------------------------------------------------------------
# Command: --simd-selftest
# ----------------------------------------------------------------------------
.Lcmd_simd:
    call simd_q8_selftest
    # rax = status (0=ok), rdx = dot, rcx = used_avx2
    mov r15, rax
    mov r14, rdx
    mov rbx, rcx

    test r15, r15
    jnz .Lsimd_fail

    lea rdi, [rip + msg_simd_pass]
    call write_cstr
    mov rdi, r14
    call write_u64
    lea rdi, [rip + msg_simd_path]
    call write_cstr
    test rbx, rbx
    jz .Lsimd_scalar_lbl
    lea rdi, [rip + msg_avx2]
    jmp .Lsimd_print_path
.Lsimd_scalar_lbl:
    lea rdi, [rip + msg_scalar]
.Lsimd_print_path:
    call write_cstr
    lea rdi, [rip + msg_nl]
    call write_cstr
    xor edi, edi
    call exit_code

.Lsimd_fail:
    lea rdi, [rip + msg_simd_fail]
    call write_cstr
    mov edi, 1
    call exit_code

# ----------------------------------------------------------------------------
# Command: --exec-wire <input_nat>
# Reads one raw ISF1 Form from stdin and executes it on input_nat.
# ----------------------------------------------------------------------------
.Lcmd_exec_wire:
    xor r15, r15                    # default input_nat = 0
    cmp r12, 3
    jb .Lew_read
    mov rdi, qword ptr [r13 + 16]   # argv[2]
    call parse_u64_dec
    test rdx, rdx
    jz .Lew_bad_arg
    mov r15, rax

.Lew_read:
    lea rdi, [rip + wire_buf]
    mov rsi, WIRE_BUF_CAP
    call read_all_stdin
    mov rbx, rax

    call vm_reset
    lea rdi, [rip + wire_buf]
    mov rsi, rbx
    call vm_register_wire
    test rax, rax
    js .Lew_bad_wire

    mov rdi, rax
    mov rsi, r15
    call vm_exec
    jmp .Lprint_vm_result

.Lew_bad_arg:
    lea rdi, [rip + msg_err_arg]
    call write_cstr
    mov edi, 2
    call exit_code

.Lew_bad_wire:
    lea rdi, [rip + msg_err_wire]
    call write_cstr
    mov edi, 1
    call exit_code

# ----------------------------------------------------------------------------
# Command: --exec-chain <input_nat>
# Stdin format: u32_le count, then count * (u32_le len + ISF1 bytes).
# Executes the last registered Form on input_nat.
# ----------------------------------------------------------------------------
.Lcmd_exec_chain:
    xor r15, r15
    cmp r12, 3
    jb .Lec_read
    mov rdi, qword ptr [r13 + 16]
    call parse_u64_dec
    test rdx, rdx
    jz .Lew_bad_arg
    mov r15, rax

.Lec_read:
    lea rdi, [rip + wire_buf]
    mov rsi, WIRE_BUF_CAP
    call read_all_stdin
    mov rbx, rax                    # total bytes in wire_buf
    cmp rbx, 4
    jb .Lew_bad_wire

    call vm_reset

    lea r12, [rip + wire_buf]       # cursor
    lea r13, [r12 + rbx]            # end
    mov eax, dword ptr [r12]        # count
    add r12, 4
    test eax, eax
    jz .Lew_bad_wire
    mov r14d, eax                   # remaining count
    mov rbp, -1                     # last registered form idx

.Lec_loop:
    test r14, r14
    jz .Lec_run
    lea rax, [r12 + 4]
    cmp rax, r13
    ja .Lew_bad_wire
    mov ebx, dword ptr [r12]        # form byte len
    add r12, 4
    lea rax, [r12 + rbx]
    cmp rax, r13
    ja .Lew_bad_wire

    mov rdi, r12
    mov rsi, rbx
    call vm_register_wire
    test rax, rax
    js .Lew_bad_wire
    mov rbp, rax

    add r12, rbx
    dec r14
    jmp .Lec_loop

.Lec_run:
    mov rdi, rbp
    mov rsi, r15
    call vm_exec
    # fall through to .Lprint_vm_result

# Shared VM result printer: rax=status, rdx=val_or_trap, rcx=max_depth, r8=tag
.Lprint_vm_result:
    mov r12, rax
    mov r13, rdx
    mov r14, rcx
    mov r15, r8

    test r12, r12
    jnz .Lpvr_trap

    cmp r15, VAL_NAT
    je .Lpvr_nat
    cmp r15, VAL_BOOL
    je .Lpvr_bool
    cmp r15, VAL_UNIT
    je .Lpvr_unit

    lea rdi, [rip + msg_ok_other]
    call write_cstr
    jmp .Lpvr_depth

.Lpvr_nat:
    lea rdi, [rip + msg_ok_nat]
    call write_cstr
    mov rdi, r13
    call write_u64
    lea rdi, [rip + msg_rparen]
    call write_cstr
    jmp .Lpvr_depth

.Lpvr_bool:
    lea rdi, [rip + msg_ok_bool]
    call write_cstr
    test r13, r13
    jz .Lpvr_false
    lea rdi, [rip + msg_true]
    jmp .Lpvr_bprint
.Lpvr_false:
    lea rdi, [rip + msg_false]
.Lpvr_bprint:
    call write_cstr
    lea rdi, [rip + msg_rparen]
    call write_cstr
    jmp .Lpvr_depth

.Lpvr_unit:
    lea rdi, [rip + msg_ok_unit]
    call write_cstr

.Lpvr_depth:
    lea rdi, [rip + msg_depth_kv]
    call write_cstr
    mov rdi, r14
    call write_u64
    lea rdi, [rip + msg_nl]
    call write_cstr
    xor edi, edi
    call exit_code

.Lpvr_trap:
    lea rdi, [rip + msg_trap_pre]
    call write_cstr
    mov rdi, r13
    call write_u64
    lea rdi, [rip + msg_depth_kv]
    call write_cstr
    mov rdi, r14
    call write_u64
    lea rdi, [rip + msg_nl]
    call write_cstr
    mov edi, 1
    call exit_code

.section .rodata
arg_fp:         .asciz "--fixed-point"
arg_info:       .asciz "--info"
arg_simd:       .asciz "--simd-selftest"
arg_exec_wire:  .asciz "--exec-wire"
arg_exec_chain: .asciz "--exec-chain"

msg_banner:     .asciz "ignis0/asm-x86_64/0.1.0\n"
msg_fp_pass:    .asciz "fixed-point: PASS\n"
msg_fp_fail:    .asciz "fixed-point: FAIL code="
msg_direct:     .asciz "  direct     = Nat("
msg_ind1:       .asciz "  indirect_1 = Nat("
msg_ind2:       .asciz "  indirect_2 = Nat("
msg_depth_pre:  .asciz ") (max frame depth "
msg_rparen_nl:  .asciz ")\n"
msg_rparen:     .asciz ")"
msg_nl:         .asciz "\n"

msg_info_hdr:   .asciz "substrate=ignis0/asm-x86_64/0.1.0 arch=x86_64-none-elf libc=none "
msg_feat_sse2:  .asciz "sse2="
msg_feat_avx2:  .asciz " avx2="
msg_feat_fma:   .asciz " fma="
msg_feat_f16c:  .asciz " f16c="

msg_simd_pass:  .asciz "simd-q8: PASS dot="
msg_simd_path:  .asciz " path="
msg_simd_fail:  .asciz "simd-q8: FAIL\n"
msg_avx2:       .asciz "AVX2"
msg_scalar:     .asciz "SCALAR"

msg_ok_nat:     .asciz "OK Nat("
msg_ok_bool:    .asciz "OK Bool("
msg_ok_unit:    .asciz "OK Unit"
msg_ok_other:   .asciz "OK Value"
msg_true:       .asciz "true"
msg_false:      .asciz "false"
msg_depth_kv:   .asciz " depth="
msg_trap_pre:   .asciz "TRAP "
msg_err_arg:    .asciz "ERROR invalid_input_nat\n"
msg_err_wire:   .asciz "ERROR invalid_isf1_wire\n"
msg_usage:      .asciz "usage: ignis0-asm [--fixed-point | --info | --simd-selftest | --exec-wire <n> | --exec-chain <n>]\n"

.section .bss
.balign 16
wire_buf:
    .space WIRE_BUF_CAP
