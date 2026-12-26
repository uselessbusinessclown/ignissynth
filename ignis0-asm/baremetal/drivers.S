# ignis0-asm/baremetal/drivers.S
# Minimal bare-metal hardware drivers:
#   - COM1 UART serial (0x3F8, 115200 8N1) for headless QEMU / appliance I/O
#   - 80x25 VGA text-mode console (0xB8000) mirror with scrolling & hardware cursor
#   - PS/2 Set-1 keyboard polling (0x60/0x64) alongside COM1 serial input
#   - ACPI poweroff (QEMU/Bochs) and 8042/PCI hardware reboot

.intel_syntax noprefix

.equ COM1,              0x3F8
.equ PS2_DATA,          0x60
.equ PS2_STATUS,        0x64
.equ VGA_BUF,           0xB8000
.equ VGA_CRTC_IDX,      0x3D4
.equ VGA_CRTC_DATA,     0x3D5
.equ VGA_COLS,          80
.equ VGA_ROWS,          25
.equ VGA_CELLS,         (VGA_COLS * VGA_ROWS)

.section .text
.global bm_drivers_init
.global bm_clear_vga
.global bm_putc
.global bm_puts
.global bm_put_u64
.global bm_put_i64
.global bm_getc
.global bm_reboot
.global bm_poweroff

# void bm_drivers_init(void)
bm_drivers_init:
    sub rsp, 8                  # keep 16-byte stack alignment for calls

    # Probe COM1 16550 UART presence via scratch register (COM1+7) + LSR sanity.
    # On modern PCs without a physical COM1 port, I/O reads return 0xFF; without
    # this probe, bm_getc would see LSR bit 0 = 1 and flood 0xFF forever, starving
    # PS/2 keyboard input.
    mov byte ptr [rip + com1_present], 0
    mov dx, COM1 + 7
    mov al, 0xA5
    out dx, al
    in  al, dx
    cmp al, 0xA5
    jne .Lcom1_absent
    mov al, 0x5A
    out dx, al
    in  al, dx
    cmp al, 0x5A
    jne .Lcom1_absent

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

    # Final sanity check: LSR must not read as floating 0xFF
    mov dx, COM1 + 5
    in  al, dx
    cmp al, 0xFF
    je .Lcom1_absent
    mov byte ptr [rip + com1_present], 1

.Lcom1_absent:
    mov byte ptr [rip + ps2_shift], 0
    mov byte ptr [rip + ps2_e0], 0

    # Drain any stale PS/2 controller bytes (bounded loop so headless systems never hang)
    mov ecx, 64
.Lps2_drain:
    in al, PS2_STATUS
    cmp al, 0xFF
    je .Lps2_drained
    test al, 0x01
    jz .Lps2_drained
    in al, PS2_DATA
    dec ecx
    jnz .Lps2_drain
.Lps2_drained:

    call bm_clear_vga_only
    add rsp, 8
    ret

# Clear 80x25 VGA buffer and reset hardware cursor to (0, 0)
bm_clear_vga_only:
    sub rsp, 8
    mov rdi, VGA_BUF
    mov ax, 0x0720
    mov ecx, VGA_CELLS
    rep stosw
    mov qword ptr [rip + vga_cursor], 0
    xor rdi, rdi
    call vga_update_hw_cursor
    add rsp, 8
    ret

# void bm_clear_vga(void) — clears VGA and sends ANSI clear to COM1
bm_clear_vga:
    sub rsp, 8
    call bm_clear_vga_only
    lea rdi, [rip + ansi_clear_seq]
    call bm_serial_puts
    add rsp, 8
    ret

# void bm_serial_putc(char c in dil)
bm_serial_putc:
    cmp byte ptr [rip + com1_present], 0
    je .Lser_done
    mov dx, COM1 + 5
    mov ecx, 100000             # bounded TX timeout so faulty UART never hangs VGA
.Lser_wait_only:
    in al, dx
    test al, 0x20
    jnz .Lser_tx
    dec ecx
    jnz .Lser_wait_only
    ret
.Lser_tx:
    mov dx, COM1
    mov al, dil
    out dx, al
.Lser_done:
    ret

# void bm_serial_puts(const char *s in rdi)
bm_serial_puts:
    push rbx
    mov rbx, rdi
.Lsputs_loop:
    movzx edi, byte ptr [rbx]
    test dil, dil
    jz .Lsputs_done
    call bm_serial_putc
    inc rbx
    jmp .Lsputs_loop
.Lsputs_done:
    pop rbx
    ret

# void vga_update_hw_cursor(uint64_t pos in rdi)
vga_update_hw_cursor:
    mov rcx, rdi
    mov dx, VGA_CRTC_IDX
    mov al, 0x0F                # cursor location low register
    out dx, al
    mov dx, VGA_CRTC_DATA
    mov al, cl
    out dx, al
    mov dx, VGA_CRTC_IDX
    mov al, 0x0E                # cursor location high register
    out dx, al
    mov dx, VGA_CRTC_DATA
    mov al, ch
    out dx, al
    ret

# void bm_putc(char c in dil)
bm_putc:
    push rbx
    push rsi
    push rdi
    mov bl, dil

    # Serial transmit (convert \n -> \r\n for clean terminal formatting)
    cmp bl, '\n'
    jne .Lser_raw
    mov dil, '\r'
    call bm_serial_putc
.Lser_raw:
    mov dil, bl
    call bm_serial_putc

    # Mirror to 80x25 VGA text buffer
    mov rax, qword ptr [rip + vga_cursor]
    cmp bl, '\n'
    je .Lvga_nl
    cmp bl, '\r'
    je .Lvga_done
    cmp bl, 0x08                # backspace
    je .Lvga_bs

    mov rcx, VGA_BUF
    mov bh, 0x07
    mov word ptr [rcx + rax * 2], bx
    inc rax
    jmp .Lvga_check_scroll

.Lvga_bs:
    test rax, rax
    jz .Lvga_done
    dec rax
    mov rcx, VGA_BUF
    mov word ptr [rcx + rax * 2], 0x0720
    jmp .Lvga_store

.Lvga_nl:
    xor rdx, rdx
    mov rcx, VGA_COLS
    div rcx
    inc rax
    imul rax, rcx

.Lvga_check_scroll:
    cmp rax, VGA_CELLS
    jb .Lvga_store
    # Scroll VGA up by 1 line: copy rows 1..24 -> 0..23
    mov rdi, VGA_BUF
    mov rsi, VGA_BUF + (VGA_COLS * 2)
    mov ecx, VGA_COLS * (VGA_ROWS - 1)
    rep movsw
    # Clear bottom row (row 24)
    mov ax, 0x0720
    mov ecx, VGA_COLS
    rep stosw
    mov rax, VGA_COLS * (VGA_ROWS - 1)

.Lvga_store:
    mov qword ptr [rip + vga_cursor], rax
    mov rdi, rax
    call vga_update_hw_cursor
.Lvga_done:
    pop rdi
    pop rsi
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
    sub rsp, 40                 # 8 (ret) + 40 = 48 (0 mod 16)
    mov rsi, rsp
    call fmt_u64_dec
    mov byte ptr [rsp + rax], 0
    mov rdi, rsp
    call bm_puts
    add rsp, 40
    ret

# void bm_put_i64(int64_t val in rdi)
bm_put_i64:
    test rdi, rdi
    jns bm_put_u64
    push rdi                    # 8 (ret) + 8 = 16 (0 mod 16)
    mov dil, '-'
    call bm_putc
    pop rdi
    neg rdi
    jmp bm_put_u64

# char bm_getc(void) -> al
# Polls BOTH COM1 serial (if present) and PS/2 keyboard (0x60/0x64) so users
# can interact from either a VM/bare-metal keyboard or headless serial console.
bm_getc:
.Lgetc_poll:
    # 1. Check COM1 LSR bit 0 (Data Ready) only when COM1 hardware was detected
    cmp byte ptr [rip + com1_present], 0
    je .Lcheck_ps2
    mov dx, COM1 + 5
    in al, dx
    cmp al, 0xFF
    je .Lcheck_ps2
    test al, 0x01
    jz .Lcheck_ps2
    mov dx, COM1
    in al, dx
    ret

.Lcheck_ps2:
    # 2. Check 8042 PS/2 status: bit 0 = OBF (output full), bit 5 = AUX (mouse)
    in al, PS2_STATUS
    cmp al, 0xFF
    je .Lgetc_pause
    and al, 0x21
    cmp al, 0x01
    jne .Lgetc_pause

    in al, PS2_DATA

    # Swallow extended 0xE0 scancode prefix and its following byte
    cmp byte ptr [rip + ps2_e0], 0
    je .Lps2_check_e0
    mov byte ptr [rip + ps2_e0], 0
    jmp .Lgetc_poll
.Lps2_check_e0:
    cmp al, 0xE0
    jne .Lps2_not_e0
    mov byte ptr [rip + ps2_e0], 1
    jmp .Lgetc_poll
.Lps2_not_e0:

    # Track Left Shift (bit 0: 0x2A/0xAA) and Right Shift (bit 1: 0x36/0xB6)
    cmp al, 0x2A
    je .Llshift_down
    cmp al, 0x36
    je .Lrshift_down
    cmp al, 0xAA
    je .Llshift_up
    cmp al, 0xB6
    je .Lrshift_up

    # Ignore key-release (break) and unmapped scancodes
    test al, 0x80
    jnz .Lgetc_poll
    cmp al, 58
    jae .Lgetc_poll

    movzx ecx, al
    cmp byte ptr [rip + ps2_shift], 0
    jne .Lps2_shifted
    lea rdx, [rip + ps2_scancode_ascii]
    jmp .Lps2_lookup
.Lps2_shifted:
    lea rdx, [rip + ps2_scancode_shift]
.Lps2_lookup:
    mov al, byte ptr [rdx + rcx]
    test al, al
    jz .Lgetc_poll
    ret

.Llshift_down:
    or  byte ptr [rip + ps2_shift], 0x01
    jmp .Lgetc_poll
.Lrshift_down:
    or  byte ptr [rip + ps2_shift], 0x02
    jmp .Lgetc_poll
.Llshift_up:
    and byte ptr [rip + ps2_shift], 0xFE
    jmp .Lgetc_poll
.Lrshift_up:
    and byte ptr [rip + ps2_shift], 0xFD
    jmp .Lgetc_poll

.Lgetc_pause:
    pause
    jmp .Lgetc_poll

# void bm_reboot(void)
bm_reboot:
    # 1. Pulse 8042 keyboard controller reset line (0xFE -> port 0x64)
    mov ecx, 10000
.Lreb_wait:
    in al, PS2_STATUS
    test al, 0x02
    jz .Lreb_pulse
    dec ecx
    jnz .Lreb_wait
.Lreb_pulse:
    mov al, 0xFE
    out PS2_STATUS, al
    # 2. PCI / ICH reset control register (0xCF9)
    mov dx, 0xCF9
    mov al, 0x06
    out dx, al
    # Fallback: halt
.Lreb_hlt:
    cli
    hlt
    jmp .Lreb_hlt

# void bm_poweroff(void)
bm_poweroff:
    # QEMU PIIX4 / Q35 / Bochs / VirtualBox ACPI shutdown ports
    mov dx, 0x604
    mov ax, 0x2000
    out dx, ax
    mov dx, 0xB004
    mov ax, 0x2000
    out dx, ax
    mov dx, 0x4004
    mov ax, 0x3400
    out dx, ax
    # Fallback: halt forever
.Lpo_hlt:
    cli
    hlt
    jmp .Lpo_hlt

.section .rodata
ansi_clear_seq:
    .asciz "\x1b[2J\x1b[H"

# PS/2 Set-1 scancodes 0..57 -> ASCII (unshifted)
ps2_scancode_ascii:
    .byte 0,   27,  '1', '2', '3', '4', '5', '6', '7', '8', '9', '0', '-', '=', 8,   '\t'
    .byte 'q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p', '[', ']', '\n', 0,  'a', 's'
    .byte 'd', 'f', 'g', 'h', 'j', 'k', 'l', ';', '\'', '`', 0,  '\\','z', 'x', 'c', 'v'
    .byte 'b', 'n', 'm', ',', '.', '/', 0,   '*', 0,   ' '

# PS/2 Set-1 scancodes 0..57 -> ASCII (shifted)
ps2_scancode_shift:
    .byte 0,   27,  '!', '@', '#', '$', '%', '^', '&', '*', '(', ')', '_', '+', 8,   '\t'
    .byte 'Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P', '{', '}', '\n', 0,  'A', 'S'
    .byte 'D', 'F', 'G', 'H', 'J', 'K', 'L', ':', '"', '~', 0,   '|', 'Z', 'X', 'C', 'V'
    .byte 'B', 'N', 'M', '<', '>', '?', 0,   '*', 0,   ' '

.section .bss
.balign 8
vga_cursor:
    .quad 0
com1_present:
    .byte 0
ps2_shift:
    .byte 0
ps2_e0:
    .byte 0
