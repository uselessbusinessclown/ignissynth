# ignis0-asm/baremetal/drivers.S
# Minimal bare-metal hardware drivers:
#   - COM1 UART serial (0x3F8, 115200 8N1) for headless QEMU / appliance I/O
#   - 80x25 VGA text-mode console (0xB8000) mirror
#   - QEMU/Bochs ACPI shutdown helper

.intel_syntax noprefix

.equ COM1,              0x3F8
.equ VGA_BUF,           0xB8000
.equ VGA_COLS,          80
.equ VGA_ROWS,          25

.section .text
.global bm_drivers_init
.global bm_putc
.global bm_puts
.global bm_put_u64
.global bm_put_i64
.global bm_getc
.global bm_poweroff

# void bm_drivers_init(void)
bm_drivers_init:
    # Configure COM1: 115200 baud, 8N1, FIFO enabled
    mov dx, COM1 + 1
    xor al, al
    out dx, al                  # disable interrupts
    mov dx, COM1 + 3
    mov al, 0x80
    out dx, al                  # enable DLAB
    mov dx, COM1 + 0
    mov al, 0x01                # divisor = 1 (115200 baud)
    out dx, al
    mov dx, COM1 + 1
    xor al, al
    out dx, al
    mov dx, COM1 + 3
    mov al, 0x03                # 8 bits, no parity, 1 stop
    out dx, al
    mov dx, COM1 + 2
    mov al, 0xC7                # enable FIFO, clear, 14-byte threshold
    out dx, al
    mov dx, COM1 + 4
    mov al, 0x0B                # IRQs enabled, RTS/DSR set
    out dx, al

    # Clear 80x25 VGA buffer with light-gray on black (0x0720)
    mov rdi, VGA_BUF
    mov ax, 0x0720
    mov ecx, VGA_COLS * VGA_ROWS
    rep stosw
    mov qword ptr [rip + vga_cursor], 0
    ret

# void bm_putc(char c in dil)
bm_putc:
    push rbx
    mov bl, dil

    # Serial transmit wait (LSR bit 5 = THRE)
    mov dx, COM1 + 5
.Lser_wait:
    in al, dx
    test al, 0x20
    jz .Lser_wait
    mov dx, COM1
    mov al, bl
    out dx, al

    # Mirror to 80x25 VGA text buffer
    mov rax, qword ptr [rip + vga_cursor]
    cmp bl, '\n'
    je .Lvga_nl
    cmp bl, '\r'
    je .Lvga_done
    mov rcx, VGA_BUF
    mov bh, 0x07
    mov word ptr [rcx + rax * 2], bx
    inc rax
    jmp .Lvga_check_scroll
.Lvga_nl:
    xor rdx, rdx
    mov rcx, VGA_COLS
    div rcx
    inc rax
    imul rax, rcx
.Lvga_check_scroll:
    cmp rax, VGA_COLS * VGA_ROWS
    jb .Lvga_store
    # Simple wrap to top row when full
    xor rax, rax
.Lvga_store:
    mov qword ptr [rip + vga_cursor], rax
.Lvga_done:
    pop rbx
    ret

# void bm_puts(const char *s in rdi)
bm_puts:
    push rbx
    mov rbx, rdi
.Lputs_loop:
    movzx edi, byte ptr [rbx]
    test dil, dil
    jz .Lputs_done
    call bm_putc
    inc rbx
    jmp .Lputs_loop
.Lputs_done:
    pop rbx
    ret

# void bm_put_u64(uint64_t val in rdi)
bm_put_u64:
    sub rsp, 32
    mov rsi, rsp
    call fmt_u64_dec
    mov byte ptr [rsp + rax], 0
    mov rdi, rsp
    call bm_puts
    add rsp, 32
    ret

# void bm_put_i64(int64_t val in rdi)
bm_put_i64:
    test rdi, rdi
    jns bm_put_u64
    push rdi
    mov dil, '-'
    call bm_putc
    pop rdi
    neg rdi
    jmp bm_put_u64

# char bm_getc(void) -> al (blocking read from COM1)
bm_getc:
    mov dx, COM1 + 5
.Lgetc_wait:
    in al, dx
    test al, 0x01
    jz .Lgetc_wait
    mov dx, COM1
    in al, dx
    ret

# void bm_poweroff(void)
bm_poweroff:
    # QEMU PIIX4 / Q35 ACPI shutdown ports
    mov dx, 0x604
    mov ax, 0x2000
    out dx, ax
    mov dx, 0xB004
    mov ax, 0x2000
    out dx, ax
    # Fallback: halt forever
.Lpo_hlt:
    cli
    hlt
    jmp .Lpo_hlt

.section .bss
.balign 8
vga_cursor:
    .quad 0
