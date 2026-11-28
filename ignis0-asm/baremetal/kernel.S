# ignis0-asm/baremetal/kernel.S
# Bare-metal IgnisSynth Stage-0 Ignition Kernel (ignis0/asm-x86_64/0.1.0).
# Boots with NO Linux, NO Windows, NO libc, NO filesystem.
# Shares core/il_vm.S, core/fixed_point.S, core/simd_q8.S verbatim with the
# Linux static ELF build, and exposes a minimal COM1 serial ignition REPL.

.intel_syntax noprefix
.include "core/constants.inc"

.section .text
.global ignis0_baremetal_main

# void ignis0_baremetal_main(uint32_t mb_magic, uint32_t mb_info_phys)
ignis0_baremetal_main:
    push rbx
    push r12
    push r13
    mov r12d, edi               # mb_magic
    mov r13d, esi               # mb_info physical address

    call bm_drivers_init

    lea rdi, [rip + bm_msg_boot]
    call bm_puts

    # Report CPUID capabilities
    call detect_cpu_features
    mov rbx, rax
    lea rdi, [rip + bm_msg_cpuid]
    call bm_puts
    mov rdi, rbx
    and rdi, FEAT_AVX2
    setnz dil
    movzx rdi, dil
    call bm_put_u64
    lea rdi, [rip + bm_msg_fma]
    call bm_puts
    mov rdi, rbx
    and rdi, FEAT_FMA
    setnz dil
    movzx rdi, dil
    call bm_put_u64
    lea rdi, [rip + bm_msg_f16c]
    call bm_puts
    mov rdi, rbx
    and rdi, FEAT_F16C
    setnz dil
    movzx rdi, dil
    call bm_put_u64
    lea rdi, [rip + bm_msg_nl]
    call bm_puts

    # Check Multiboot 1 initrd module count (for .asmbin weights / seed bundle)
    cmp r12d, 0x2BADB002
    jne .Lskip_mb_mods
    mov eax, dword ptr [r13 + 0]    # mb_info->flags
    test eax, (1 << 3)              # bit 3 = mods_count / mods_addr valid
    jz .Lskip_mb_mods
    lea rdi, [rip + bm_msg_mods]
    call bm_puts
    mov edi, dword ptr [r13 + 20]   # mods_count
    call bm_put_u64
    lea rdi, [rip + bm_msg_nl]
    call bm_puts

.Lskip_mb_mods:
    # Run Axiom A9.3 canonical 3-level fixed-point check on bare metal
    call bm_run_fp

    # Run Q8_0 SIMD self-test on bare metal
    call bm_run_simd

    # Enter interactive COM1 serial Ignition Harness REPL
    lea rdi, [rip + bm_msg_repl_help]
    call bm_puts

.Lrepl_loop:
    lea rdi, [rip + bm_msg_prompt]
    call bm_puts

    # Read a line from COM1 into bm_line_buf (max 63 chars)
    lea rbx, [rip + bm_line_buf]
    xor r12, r12
.Lread_char:
    call bm_getc
    cmp al, '\r'
    je .Lline_done
    cmp al, '\n'
    je .Lline_done
    cmp al, 0x08                # backspace
    je .Lbs
    cmp r12, 62
    jae .Lread_char
    mov byte ptr [rbx + r12], al
    inc r12
    mov dil, al
    call bm_putc
    jmp .Lread_char
.Lbs:
    test r12, r12
    jz .Lread_char
    dec r12
    jmp .Lread_char

.Lline_done:
    mov byte ptr [rbx + r12], 0
    lea rdi, [rip + bm_msg_nl]
    call bm_puts

    test r12, r12
    jz .Lrepl_loop

    mov rdi, rbx
    lea rsi, [rip + cmd_fp]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_fp

    mov rdi, rbx
    lea rsi, [rip + cmd_simd]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_simd

    mov rdi, rbx
    lea rsi, [rip + cmd_halt]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_halt

    lea rdi, [rip + bm_msg_unknown]
    call bm_puts
    jmp .Lrepl_loop

.Ldo_cmd_fp:
    call bm_run_fp
    jmp .Lrepl_loop

.Ldo_cmd_simd:
    call bm_run_simd
    jmp .Lrepl_loop

.Ldo_cmd_halt:
    lea rdi, [rip + bm_msg_halt]
    call bm_puts
    call bm_poweroff
    pop r13
    pop r12
    pop rbx
    ret

# Helper: run A9.3 fixed-point check and print verdict to COM1 + VGA
bm_run_fp:
    sub rsp, 48
    mov rdi, rsp
    call run_fixed_point
    test rax, rax
    jnz .Lbm_fp_fail

    lea rdi, [rip + bm_msg_fp_pass]
    call bm_puts
    mov rdi, qword ptr [rsp + FP_OUT_DIRECT]
    call bm_put_u64
    lea rdi, [rip + bm_msg_fp_d1]
    call bm_puts
    mov rdi, qword ptr [rsp + FP_OUT_DEPTH1]
    call bm_put_u64
    lea rdi, [rip + bm_msg_fp_d2]
    call bm_puts
    mov rdi, qword ptr [rsp + FP_OUT_DEPTH2]
    call bm_put_u64
    lea rdi, [rip + bm_msg_nl]
    call bm_puts
    add rsp, 48
    ret

.Lbm_fp_fail:
    lea rdi, [rip + bm_msg_fp_fail]
    call bm_puts
    add rsp, 48
    ret

# Helper: run Q8 SIMD self-test and print verdict
bm_run_simd:
    call simd_q8_selftest
    push rcx
    push rdx
    test rax, rax
    jnz .Lbm_simd_fail
    lea rdi, [rip + bm_msg_simd_pass]
    call bm_puts
    pop rdi                     # dot
    call bm_put_u64
    pop rax                     # used_avx2
    test rax, rax
    jz .Lbm_s_sc
    lea rdi, [rip + bm_msg_avx2]
    jmp .Lbm_s_end
.Lbm_s_sc:
    lea rdi, [rip + bm_msg_scalar]
.Lbm_s_end:
    call bm_puts
    ret
.Lbm_simd_fail:
    pop rdx
    pop rcx
    lea rdi, [rip + bm_msg_simd_fail]
    call bm_puts
    ret

.section .rodata
bm_msg_boot:      .asciz "\n=== IgnisSynth Bare-Metal Ignition Harness (ignis0/asm-x86_64/0.1.0) ===\n"
bm_msg_cpuid:     .asciz "cpu: 64-bit Long Mode (2MiB huge pages) avx2="
bm_msg_fma:       .asciz " fma="
bm_msg_f16c:      .asciz " f16c="
bm_msg_mods:      .asciz "multiboot initrd modules="
bm_msg_fp_pass:   .asciz "A9.3 fixed-point: PASS Nat("
bm_msg_fp_d1:     .asciz ") depth1="
bm_msg_fp_d2:     .asciz " depth2="
bm_msg_fp_fail:   .asciz "A9.3 fixed-point: FAIL\n"
bm_msg_simd_pass: .asciz "Q8 SIMD kernel: PASS dot="
bm_msg_avx2:      .asciz " (AVX2)\n"
bm_msg_scalar:    .asciz " (SCALAR)\n"
bm_msg_simd_fail: .asciz "Q8 SIMD kernel: FAIL\n"
bm_msg_repl_help: .asciz "COM1 harness ready. Commands: fp | simd | halt\n"
bm_msg_prompt:    .asciz "ignis0-bm> "
bm_msg_unknown:   .asciz "unknown command (try: fp, simd, halt)\n"
bm_msg_halt:      .asciz "Halting bare-metal ignition substrate.\n"
bm_msg_nl:        .asciz "\n"

cmd_fp:           .asciz "fp"
cmd_simd:         .asciz "simd"
cmd_halt:         .asciz "halt"

.section .bss
.balign 16
bm_line_buf:
    .space 64
