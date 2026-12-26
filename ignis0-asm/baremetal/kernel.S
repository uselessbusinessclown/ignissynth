# ignis0-asm/baremetal/kernel.S
# Bare-metal IgnisSynth Zero-OS Ignition Appliance (ignis0/asm-x86_64/0.2.0).
# Boots with NO Linux, NO Windows, NO libc, NO filesystem.
# Parses Multiboot 1 initrd module(s) directly in physical RAM:
#   - IGRD v1 combined container (sealed ISF1 seed wire bundle + .asmbin Q8_0 weights)
#   - or separate IGSB v1 seed bundle + ASMB v1/v2 .asmbin modules
# Runs pure-assembly BLAKE3-256 self-test, A9.3 fixed-point check (with full
# cryptographic BLAKE3 wire verification), executes the sealed seed wire bundle,
# runs live AVX2/scalar Q8_0 GEMV argmax over .asmbin weights, and exposes a REPL.

.intel_syntax noprefix
.include "core/constants.inc"

.section .text
.global ignis0_baremetal_main

# void ignis0_baremetal_main(uint32_t mb_magic, uint32_t mb_info_phys)
ignis0_baremetal_main:
    push rbx
    push r12
    push r13
    push r14
    push r15                    # 8 (ret) + 40 = 48 (0 mod 16)
    mov r12d, edi               # mb_magic
    mov r13d, esi               # mb_info physical address

    call bm_drivers_init
    call initrd_reset
    mov qword ptr [rip + bm_last_seed_out], 43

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

    # Parse Multiboot 1 initrd module table if present
    cmp r12d, 0x2BADB002
    jne .Lskip_mb_mods
    test r13d, r13d
    jz .Lskip_mb_mods
    mov eax, dword ptr [r13 + 0]    # mb_info->flags
    test eax, (1 << 3)              # bit 3 = mods_count / mods_addr valid
    jz .Lskip_mb_mods

    mov r14d, dword ptr [r13 + 20]  # mods_count
    mov r15d, dword ptr [r13 + 24]  # mods_addr (phys addr of 16B entries)
    test r15d, r15d
    jz .Lskip_mb_mods

    lea rdi, [rip + bm_msg_mods]
    call bm_puts
    mov rdi, r14
    call bm_put_u64
    lea rdi, [rip + bm_msg_nl]
    call bm_puts

    xor rbx, rbx                    # module index
.Lmod_loop:
    cmp rbx, r14
    jae .Lskip_mb_mods
    mov rax, rbx
    shl rax, 4                      # entry offset = idx * 16
    mov edi, dword ptr [r15 + rax + 0]  # mod_start
    mov esi, dword ptr [r15 + rax + 4]  # mod_end
    cmp esi, edi
    jbe .Lmod_next
    sub esi, edi                    # mod_len = mod_end - mod_start

    push rdi
    push rsi                        # 16 bytes pushed -> remains 0 mod 16
    lea rdi, [rip + bm_msg_mod_entry]
    call bm_puts
    mov rdi, rbx
    call bm_put_u64
    lea rdi, [rip + bm_msg_mod_bytes]
    call bm_puts
    mov rdi, qword ptr [rsp + 0]    # mod_len
    call bm_put_u64
    lea rdi, [rip + bm_msg_nl]
    call bm_puts
    pop rsi
    pop rdi

    call initrd_parse_blob
    test rax, rax
    jz .Lmod_next
    lea rdi, [rip + bm_msg_mod_unrec]
    call bm_puts

.Lmod_next:
    inc rbx
    jmp .Lmod_loop

.Lskip_mb_mods:
    # Run built-in BLAKE3-256 self-test, A9.3 fixed-point check, and Q8 SIMD self-test
    call bm_run_blake3
    call bm_run_fp
    call bm_run_simd

    # If initrd payloads were discovered, run full appliance ignition immediately
    mov rax, qword ptr [rip + initrd_has_seed]
    or  rax, qword ptr [rip + initrd_has_weights]
    test rax, rax
    jz .Lenter_repl
    call bm_run_ignite

.Lenter_repl:
    lea rdi, [rip + bm_msg_repl_help]
    call bm_puts

.Lrepl_loop:
    lea rdi, [rip + bm_msg_prompt]
    call bm_puts

    # Read a line from COM1/PS2 into bm_line_buf (max 63 chars)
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
    cmp al, 0x7F                # DEL (common over serial terminals)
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
    mov dil, 0x08
    call bm_putc
    mov dil, ' '
    call bm_putc
    mov dil, 0x08
    call bm_putc
    jmp .Lread_char

.Lline_done:
    mov byte ptr [rbx + r12], 0
    lea rdi, [rip + bm_msg_nl]
    call bm_puts

    test r12, r12
    jz .Lrepl_loop

    mov rdi, rbx
    lea rsi, [rip + cmd_help]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_help

    mov rdi, rbx
    lea rsi, [rip + cmd_blake3]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_blake3

    mov rdi, rbx
    lea rsi, [rip + cmd_fp]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_fp

    mov rdi, rbx
    lea rsi, [rip + cmd_seed]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_seed

    mov rdi, rbx
    lea rsi, [rip + cmd_weights]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_weights

    mov rdi, rbx
    lea rsi, [rip + cmd_ignite]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_ignite

    mov rdi, rbx
    lea rsi, [rip + cmd_simd]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_simd

    mov rdi, rbx
    lea rsi, [rip + cmd_clear]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_clear

    mov rdi, rbx
    lea rsi, [rip + cmd_reboot]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_reboot

    mov rdi, rbx
    lea rsi, [rip + cmd_halt]
    call str_eq
    test eax, eax
    jnz .Ldo_cmd_halt

    lea rdi, [rip + bm_msg_unknown]
    call bm_puts
    jmp .Lrepl_loop

.Ldo_cmd_help:
    lea rdi, [rip + bm_msg_repl_help]
    call bm_puts
    jmp .Lrepl_loop

.Ldo_cmd_blake3:
    call bm_run_blake3
    jmp .Lrepl_loop

.Ldo_cmd_fp:
    call bm_run_fp
    jmp .Lrepl_loop

.Ldo_cmd_seed:
    call bm_run_seed
    jmp .Lrepl_loop

.Ldo_cmd_weights:
    mov rdi, qword ptr [rip + bm_last_seed_out]
    call bm_run_weights
    jmp .Lrepl_loop

.Ldo_cmd_ignite:
    call bm_run_ignite
    jmp .Lrepl_loop

.Ldo_cmd_simd:
    call bm_run_simd
    jmp .Lrepl_loop

.Ldo_cmd_clear:
    call bm_clear_vga
    jmp .Lrepl_loop

.Ldo_cmd_reboot:
    lea rdi, [rip + bm_msg_reboot]
    call bm_puts
    call bm_reboot
    jmp .Lrepl_loop

.Ldo_cmd_halt:
    lea rdi, [rip + bm_msg_halt]
    call bm_puts
    call bm_poweroff
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ----------------------------------------------------------------------------
# Subsystem runners (all maintain 16-byte stack alignment across calls)
# ----------------------------------------------------------------------------

# uint64_t bm_run_blake3(void) -> 0 on pass
bm_run_blake3:
    sub rsp, 8                  # 8 (ret) + 8 = 16 (0 mod 16)
    call blake3_selftest
    test rax, rax
    jnz .Lbm_b3_fail
    lea rdi, [rip + bm_msg_b3_pass]
    call bm_puts
    xor rax, rax
    add rsp, 8
    ret
.Lbm_b3_fail:
    push rax
    lea rdi, [rip + bm_msg_b3_fail]
    call bm_puts
    pop rdi
    call bm_put_u64
    lea rdi, [rip + bm_msg_nl]
    call bm_puts
    mov rax, 1
    add rsp, 8
    ret

# uint64_t bm_run_fp(void) -> 0 on pass
bm_run_fp:
    sub rsp, 56                 # 8 (ret) + 56 = 64 (0 mod 16)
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
    xor rax, rax
    add rsp, 56
    ret

.Lbm_fp_fail:
    lea rdi, [rip + bm_msg_fp_fail]
    call bm_puts
    mov rax, 1
    add rsp, 56
    ret

# void bm_run_simd(void)
bm_run_simd:
    push rbx
    push r12
    push r13                    # 8 (ret) + 24 = 32 (0 mod 16)
    call simd_q8_selftest
    mov r13, rax
    mov rbx, rdx                # dot
    mov r12, rcx                # used_avx2
    test r13, r13
    jnz .Lbm_simd_fail
    lea rdi, [rip + bm_msg_simd_pass]
    call bm_puts
    mov rdi, rbx
    call bm_put_u64
    test r12, r12
    jz .Lbm_s_sc
    lea rdi, [rip + bm_msg_avx2]
    jmp .Lbm_s_end
.Lbm_s_sc:
    lea rdi, [rip + bm_msg_scalar]
.Lbm_s_end:
    call bm_puts
    pop r13
    pop r12
    pop rbx
    ret
.Lbm_simd_fail:
    lea rdi, [rip + bm_msg_simd_fail]
    call bm_puts
    pop r13
    pop r12
    pop rbx
    ret

# uint64_t bm_run_seed(void) -> 0 on PASS, non-zero otherwise
bm_run_seed:
    push r12
    push r13
    push r14
    push r15
    sub rsp, 8                  # 8 (ret) + 32 + 8 = 48 (0 mod 16)
    call initrd_run_seed
    # rax = status, rdx = val_or_trap, rcx = depth, r8 = forms
    mov r12, rax
    mov r13, rdx
    mov r14, rcx
    mov r15, r8

    test r12, r12
    jnz .Lbm_seed_err

    mov qword ptr [rip + bm_last_seed_out], r13

    lea rdi, [rip + bm_msg_seed_pass]
    call bm_puts
    mov rdi, r15                # form_count
    call bm_put_u64
    lea rdi, [rip + bm_msg_seed_res]
    call bm_puts
    mov rdi, r13
    call bm_put_u64
    lea rdi, [rip + bm_msg_seed_depth]
    call bm_puts
    mov rdi, r14
    call bm_put_u64
    lea rdi, [rip + bm_msg_nl]
    call bm_puts

    xor rax, rax
    add rsp, 8
    pop r15
    pop r14
    pop r13
    pop r12
    ret

.Lbm_seed_err:
    cmp r12, 1
    je .Lbm_seed_none
    lea rdi, [rip + bm_msg_seed_fail]
    call bm_puts
    mov rdi, r12
    call bm_put_u64
    lea rdi, [rip + bm_msg_nl]
    call bm_puts
    mov rax, r12
    add rsp, 8
    pop r15
    pop r14
    pop r13
    pop r12
    ret
.Lbm_seed_none:
    lea rdi, [rip + bm_msg_seed_none]
    call bm_puts
    mov rax, 1
    add rsp, 8
    pop r15
    pop r14
    pop r13
    pop r12
    ret

# uint64_t bm_run_weights(uint64_t seed_token in rdi) -> 0 on PASS
bm_run_weights:
    push rbx
    push r12
    push r13
    push r14
    push r15                    # 8 (ret) + 40 = 48 (0 mod 16)
    mov rbx, rdi

    cmp qword ptr [rip + initrd_has_weights], 0
    je .Lbm_w_none

    # Print .asmbin header metadata
    lea rdi, [rip + bm_msg_w_hdr]
    call bm_puts
    lea rdi, [rip + initrd_weights_name]
    call bm_puts
    lea rdi, [rip + bm_msg_w_ver]
    call bm_puts
    mov rdi, qword ptr [rip + initrd_weights_ver]
    call bm_put_u64
    lea rdi, [rip + bm_msg_w_layers]
    call bm_puts
    mov rdi, qword ptr [rip + initrd_weights_layers]
    call bm_put_u64
    lea rdi, [rip + bm_msg_w_dim]
    call bm_puts
    mov rdi, qword ptr [rip + initrd_weights_dim]
    call bm_put_u64
    lea rdi, [rip + bm_msg_w_vocab]
    call bm_puts
    mov rdi, qword ptr [rip + initrd_weights_vocab]
    call bm_put_u64
    lea rdi, [rip + bm_msg_nl]
    call bm_puts

    # Run live AVX2/scalar Q8_0 GEMV argmax over physical initrd weights
    mov rdi, rbx
    call initrd_run_weights_gemv
    # rax=status, rdx=best_row, rcx=best_score, r8=used_avx2
    mov r12, rax
    mov r13, rdx
    mov r14, rcx
    mov r15, r8

    test r12, r12
    jnz .Lbm_w_fail

    lea rdi, [rip + bm_msg_w_gemv]
    call bm_puts
    mov rdi, rbx
    call bm_put_u64
    lea rdi, [rip + bm_msg_w_tok]
    call bm_puts
    mov rdi, r13
    call bm_put_u64
    lea rdi, [rip + bm_msg_w_score]
    call bm_puts
    mov rdi, r14
    call bm_put_i64
    test r15, r15
    jz .Lbm_w_sc
    lea rdi, [rip + bm_msg_avx2]
    jmp .Lbm_w_end
.Lbm_w_sc:
    lea rdi, [rip + bm_msg_scalar]
.Lbm_w_end:
    call bm_puts
    xor rax, rax
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

.Lbm_w_none:
    lea rdi, [rip + bm_msg_w_none]
    call bm_puts
    mov rax, 1
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

.Lbm_w_fail:
    lea rdi, [rip + bm_msg_w_fail]
    call bm_puts
    mov rax, r12
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# void bm_run_ignite(void)
# Runs combined seed wire execution + .asmbin Q8_0 GEMV keyed by seed output.
bm_run_ignite:
    push r12
    push r13
    sub rsp, 8                  # 8 (ret) + 16 + 8 = 32 (0 mod 16)
    call bm_run_seed
    mov r12, rax
    mov rdi, qword ptr [rip + bm_last_seed_out]
    call bm_run_weights
    mov r13, rax

    test r12, r12
    jnz .Lbm_ign_partial
    test r13, r13
    jnz .Lbm_ign_partial

    lea rdi, [rip + bm_msg_ign_ready]
    call bm_puts
    add rsp, 8
    pop r13
    pop r12
    ret

.Lbm_ign_partial:
    lea rdi, [rip + bm_msg_ign_partial]
    call bm_puts
    add rsp, 8
    pop r13
    pop r12
    ret

.section .rodata
bm_msg_boot:        .asciz "\n=== IgnisSynth Bare-Metal Ignition Appliance (ignis0/asm-x86_64/0.2.0) ===\n"
bm_msg_cpuid:       .asciz "cpu: 64-bit Long Mode (2MiB huge pages) avx2="
bm_msg_fma:         .asciz " fma="
bm_msg_f16c:        .asciz " f16c="
bm_msg_mods:        .asciz "multiboot initrd modules="
bm_msg_mod_entry:   .asciz "  module["
bm_msg_mod_bytes:   .asciz "]: bytes="
bm_msg_mod_unrec:   .asciz "  note: module format unrecognized (expected IGRD, IGSB, or ASMB)\n"

bm_msg_b3_pass:     .asciz "BLAKE3-256 kernel: PASS (empty, abc, 2500B Merkle tree)\n"
bm_msg_b3_fail:     .asciz "BLAKE3-256 kernel: FAIL vec="

bm_msg_fp_pass:     .asciz "A9.3 fixed-point: PASS Nat("
bm_msg_fp_d1:       .asciz ") depth1="
bm_msg_fp_d2:       .asciz " depth2="
bm_msg_fp_fail:     .asciz "A9.3 fixed-point: FAIL\n"

bm_msg_simd_pass:   .asciz "Q8 SIMD kernel: PASS dot="
bm_msg_avx2:        .asciz " (AVX2)\n"
bm_msg_scalar:      .asciz " (SCALAR)\n"
bm_msg_simd_fail:   .asciz "Q8 SIMD kernel: FAIL\n"

bm_msg_seed_pass:   .asciz "initrd seed (IGSB): PASS forms="
bm_msg_seed_res:    .asciz " result=Nat("
bm_msg_seed_depth:  .asciz ") depth="
bm_msg_seed_fail:   .asciz "initrd seed (IGSB): FAIL code="
bm_msg_seed_none:   .asciz "initrd seed (IGSB): not loaded\n"

bm_msg_w_hdr:       .asciz "initrd weights (.asmbin): model="
bm_msg_w_ver:       .asciz " v"
bm_msg_w_layers:    .asciz " layers="
bm_msg_w_dim:       .asciz " dim="
bm_msg_w_vocab:     .asciz " vocab="
bm_msg_w_gemv:      .asciz "initrd Q8 GEMV: seed_tok="
bm_msg_w_tok:       .asciz " argmax_tok="
bm_msg_w_score:     .asciz " score="
bm_msg_w_none:      .asciz "initrd weights (.asmbin): not loaded\n"
bm_msg_w_fail:      .asciz "initrd weights (.asmbin): FAIL bounds\n"

bm_msg_ign_ready:   .asciz "APPLIANCE IGNITION: READY (seed + .asmbin verified on bare metal)\n"
bm_msg_ign_partial: .asciz "APPLIANCE IGNITION: INCOMPLETE (missing or failing initrd payload)\n"

bm_msg_repl_help:   .asciz "Ready (VGA + PS/2 + COM1). Commands: fp | blake3 | seed | weights | ignite | simd | clear | help | reboot | halt\n"
bm_msg_prompt:      .asciz "ignis0-bm> "
bm_msg_unknown:     .asciz "unknown command (try: help, fp, blake3, seed, weights, ignite, simd, clear, reboot, halt)\n"
bm_msg_reboot:      .asciz "Rebooting bare-metal ignition substrate...\n"
bm_msg_halt:        .asciz "Halting bare-metal ignition substrate.\n"
bm_msg_nl:          .asciz "\n"

cmd_help:           .asciz "help"
cmd_blake3:         .asciz "blake3"
cmd_fp:             .asciz "fp"
cmd_seed:           .asciz "seed"
cmd_weights:        .asciz "weights"
cmd_ignite:         .asciz "ignite"
cmd_simd:           .asciz "simd"
cmd_clear:          .asciz "clear"
cmd_reboot:         .asciz "reboot"
cmd_halt:           .asciz "halt"

.section .bss
.balign 8
bm_last_seed_out:   .quad 0
.balign 16
bm_line_buf:        .space 64
