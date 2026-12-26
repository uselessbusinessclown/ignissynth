# ignis0-asm/linux/main.S
# Zero-libc static Linux x86-64 ELF entrypoint for ignis0/asm-x86_64/0.2.0.
# Raw Linux syscalls only (read=0, write=1, mmap=9, exit=60). Zero C, zero libc.

.intel_syntax noprefix
.include "core/constants.inc"

.equ SYS_READ,          0
.equ SYS_WRITE,         1
.equ SYS_MMAP,          9
.equ SYS_EXIT,          60
.equ WIRE_BUF_CAP,      65536
.equ MMAP_BUF_CAP,      67108864        # 64 MiB demand-paged virtual buffer for large .asmbin initrds

.section .text
.global _start

# ----------------------------------------------------------------------------
# Syscall I/O helpers (16-byte stack aligned per System V AMD64 ABI)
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
    push rdi                    # 8 (ret) + 8 = 16 (0 mod 16)
    call str_len
    mov rsi, rax
    pop rdi
    jmp write_bytes

# void write_u64(uint64_t val)
write_u64:
    sub rsp, 40                 # 8 (ret) + 40 = 48 (0 mod 16)
    mov rsi, rsp
    call fmt_u64_dec
    mov rdi, rsp
    mov rsi, rax
    call write_bytes
    add rsp, 40
    ret

# void write_i64(int64_t val)
write_i64:
    test rdi, rdi
    jns write_u64
    push rdi                    # 8 (ret) + 8 = 16 (0 mod 16)
    lea rdi, [rip + msg_minus]
    mov rsi, 1
    call write_bytes
    pop rdi
    neg rdi
    jmp write_u64

# (uint8_t *buf, size_t cap) alloc_stdin_buf(void)
# Reserves a 64 MiB anonymous demand-paged buffer via SYS_MMAP; falls back to
# static 64 KiB wire_buf if mmap fails.
alloc_stdin_buf:
    xor edi, edi                # addr = NULL
    mov rsi, MMAP_BUF_CAP       # len = 64 MiB
    mov edx, 3                  # PROT_READ | PROT_WRITE
    mov r10d, 0x22              # MAP_PRIVATE | MAP_ANONYMOUS
    mov r8, -1                  # fd = -1
    xor r9d, r9d                # offset = 0
    mov eax, SYS_MMAP
    syscall
    cmp rax, -4096
    ja .Lasb_fallback
    mov rdx, MMAP_BUF_CAP
    ret
.Lasb_fallback:
    lea rax, [rip + wire_buf]
    mov rdx, WIRE_BUF_CAP
    ret

# (size_t bytes_read, uint64_t truncated) read_all_stdin(uint8_t *buf, size_t cap)
# Returns rax = bytes read, rdx = 1 if stdin exceeded cap (truncated), else 0.
read_all_stdin:
    push rbx
    push r12
    push r13                    # 8 (ret) + 24 = 32 (0 mod 16)
    sub rsp, 16                 # extra probe byte at [rsp]
    mov r12, rdi                # buf
    mov r13, rsi                # cap
    xor rbx, rbx                # total read
.Lrd_loop:
    mov rdx, r13
    sub rdx, rbx
    jz .Lrd_check_trunc
    lea rsi, [r12 + rbx]
    xor edi, edi                # stdin
    mov eax, SYS_READ
    syscall
    test rax, rax
    jle .Lrd_ok
    add rbx, rax
    jmp .Lrd_loop
.Lrd_check_trunc:
    # Probe 1 more byte to detect whether stdin exceeds buffer capacity
    mov rdx, 1
    mov rsi, rsp
    xor edi, edi
    mov eax, SYS_READ
    syscall
    test rax, rax
    jg .Lrd_trunc
.Lrd_ok:
    mov rax, rbx
    xor rdx, rdx
    add rsp, 16
    pop r13
    pop r12
    pop rbx
    ret
.Lrd_trunc:
    mov rax, rbx
    mov rdx, 1
    add rsp, 16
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
    and rsp, -16                    # align stack to 16 bytes before all calls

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
    lea rsi, [rip + arg_blake3]
    call str_eq
    test eax, eax
    jnz .Lcmd_blake3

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

    mov rdi, r14
    lea rsi, [rip + arg_exec_initrd]
    call str_eq
    test eax, eax
    jnz .Lcmd_exec_initrd

    lea rdi, [rip + msg_usage]
    call write_cstr
    mov edi, 2
    call exit_code

# ----------------------------------------------------------------------------
# Command: --fixed-point
# ----------------------------------------------------------------------------
.Lcmd_fixed_point:
    sub rsp, 48                     # 0 mod 16 preserved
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
# Command: --blake3-selftest
# ----------------------------------------------------------------------------
.Lcmd_blake3:
    call blake3_selftest
    test rax, rax
    jnz .Lb3_fail
    lea rdi, [rip + msg_b3_pass]
    call write_cstr
    xor edi, edi
    call exit_code
.Lb3_fail:
    mov r15, rax
    lea rdi, [rip + msg_b3_fail]
    call write_cstr
    mov rdi, r15
    call write_u64
    lea rdi, [rip + msg_nl]
    call write_cstr
    mov edi, 1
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
    call alloc_stdin_buf
    mov r14, rax                    # buf_ptr
    mov rdi, rax
    mov rsi, rdx                    # cap
    call read_all_stdin
    test rdx, rdx
    jnz .Lew_too_large
    mov rbx, rax

    call vm_reset
    mov rdi, r14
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

.Lew_too_large:
    lea rdi, [rip + msg_err_trunc]
    call write_cstr
    mov edi, 1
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
    call alloc_stdin_buf
    mov r12, rax                    # cursor = buf_ptr
    mov rdi, rax
    mov rsi, rdx                    # cap
    call read_all_stdin
    test rdx, rdx
    jnz .Lew_too_large
    mov rbx, rax                    # total bytes in buffer
    cmp rbx, 4
    jb .Lew_bad_wire

    call vm_reset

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
    mov rax, r13
    sub rax, r12
    cmp rax, 4
    jb .Lew_bad_wire
    mov ebx, dword ptr [r12]        # form byte len
    add r12, 4
    mov rax, r13
    sub rax, r12
    cmp rbx, rax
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

# ----------------------------------------------------------------------------
# Command: --exec-initrd
# Reads an IGRD v1 appliance initrd from stdin (up to 64 MiB via SYS_MMAP),
# runs initrd_parse_blob, executes the sealed ISF1 seed bundle (IGSB) +
# .asmbin Q8_0 GEMV argmax, and prints a deterministic single-line summary.
# ----------------------------------------------------------------------------
.Lcmd_exec_initrd:
    call alloc_stdin_buf
    mov r15, rax                    # buf_ptr
    mov rdi, rax
    mov rsi, rdx                    # cap
    call read_all_stdin
    test rdx, rdx
    jnz .Lew_too_large
    mov rbx, rax

    call initrd_reset
    mov rdi, r15
    mov rsi, rbx
    call initrd_parse_blob
    test rax, rax
    jnz .Linitrd_bad

    call initrd_run_seed
    # rax=status, rdx=val, rcx=depth, r8=forms
    test rax, rax
    jnz .Linitrd_seed_fail
    mov r12, rdx                # seed_result
    mov r13, rcx                # seed_depth
    mov r14, r8                 # form_count

    mov rdi, r12
    call initrd_run_weights_gemv
    # rax=status, rdx=best_row, rcx=best_score, r8=used_avx2
    test rax, rax
    jnz .Linitrd_w_fail
    mov r15, rdx                # best_row
    mov rbp, rcx                # best_score
    mov rbx, r8                 # used_avx2 (kept in callee-saved reg; stack remains 16B aligned)

    lea rdi, [rip + msg_initrd_ok]
    call write_cstr
    mov rdi, r14
    call write_u64
    lea rdi, [rip + msg_initrd_res]
    call write_cstr
    mov rdi, r12
    call write_u64
    lea rdi, [rip + msg_initrd_depth]
    call write_cstr
    mov rdi, r13
    call write_u64
    lea rdi, [rip + msg_initrd_model]
    call write_cstr
    lea rdi, [rip + initrd_weights_name]
    call write_cstr
    lea rdi, [rip + msg_initrd_tok]
    call write_cstr
    mov rdi, r15
    call write_u64
    lea rdi, [rip + msg_initrd_score]
    call write_cstr
    mov rdi, rbp
    call write_i64
    lea rdi, [rip + msg_simd_path]
    call write_cstr
    test rbx, rbx
    jz .Lir_sc
    lea rdi, [rip + msg_avx2]
    jmp .Lir_done
.Lir_sc:
    lea rdi, [rip + msg_scalar]
.Lir_done:
    call write_cstr
    lea rdi, [rip + msg_nl]
    call write_cstr
    xor edi, edi
    call exit_code

.Linitrd_bad:
    lea rdi, [rip + msg_err_initrd]
    call write_cstr
    mov edi, 1
    call exit_code
.Linitrd_seed_fail:
    lea rdi, [rip + msg_err_seed]
    call write_cstr
    mov edi, 1
    call exit_code
.Linitrd_w_fail:
    lea rdi, [rip + msg_err_weights]
    call write_cstr
    mov edi, 1
    call exit_code

.section .rodata
arg_fp:         .asciz "--fixed-point"
arg_info:       .asciz "--info"
arg_blake3:     .asciz "--blake3-selftest"
arg_simd:       .asciz "--simd-selftest"
arg_exec_wire:  .asciz "--exec-wire"
arg_exec_chain: .asciz "--exec-chain"
arg_exec_initrd:.asciz "--exec-initrd"

msg_banner:     .asciz "ignis0/asm-x86_64/0.2.0\n"
msg_fp_pass:    .asciz "fixed-point: PASS\n"
msg_fp_fail:    .asciz "fixed-point: FAIL code="
msg_direct:     .asciz "  direct     = Nat("
msg_ind1:       .asciz "  indirect_1 = Nat("
msg_ind2:       .asciz "  indirect_2 = Nat("
msg_depth_pre:  .asciz ") (max frame depth "
msg_rparen_nl:  .asciz ")\n"
msg_rparen:     .asciz ")"
msg_minus:      .asciz "-"
msg_nl:         .asciz "\n"

msg_info_hdr:   .asciz "substrate=ignis0/asm-x86_64/0.2.0 arch=x86_64-none-elf libc=none blake3=pure-asm "
msg_feat_sse2:  .asciz "sse2="
msg_feat_avx2:  .asciz " avx2="
msg_feat_fma:   .asciz " fma="
msg_feat_f16c:  .asciz " f16c="

msg_b3_pass:    .asciz "blake3-256: PASS (empty, abc, 2500B Merkle tree)\n"
msg_b3_fail:    .asciz "blake3-256: FAIL vec="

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
msg_err_trunc:  .asciz "ERROR input_too_large\n"
msg_err_wire:   .asciz "ERROR invalid_isf1_wire\n"
msg_err_initrd: .asciz "ERROR invalid_igrd_initrd\n"
msg_err_seed:   .asciz "ERROR initrd_seed_failed\n"
msg_err_weights:.asciz "ERROR initrd_weights_failed\n"
msg_initrd_ok:  .asciz "INITRD PASS forms="
msg_initrd_res: .asciz " seed=Nat("
msg_initrd_depth:.asciz ") depth="
msg_initrd_model:.asciz " model="
msg_initrd_tok: .asciz " argmax_tok="
msg_initrd_score:.asciz " score="
msg_usage:      .asciz "usage: ignis0-asm [--fixed-point | --info | --blake3-selftest | --simd-selftest | --exec-wire <n> | --exec-chain <n> | --exec-initrd]\n"

.section .bss
.balign 16
wire_buf:
    .space WIRE_BUF_CAP
