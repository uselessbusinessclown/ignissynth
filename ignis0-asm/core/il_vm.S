# ignis0-asm/core/il_vm.S
# Pure x86-64 IgnisSynth ISF1 wire decoder and multi-frame IL virtual machine.
# Zero heap allocation (static BSS tables), deterministic small-step semantics,
# shared verbatim between the Linux static ELF and the Multiboot 1 bare-metal kernel.

.intel_syntax noprefix
.include "core/constants.inc"

.section .text
.global vm_reset
.global vm_register_wire
.global vm_exec

# ----------------------------------------------------------------------------
# Internal wire-decoding helpers
# ----------------------------------------------------------------------------

# (rax = val, rdx = new_cur, rcx = ok) read_uleb128(rdi = cur, rsi = end)
read_uleb128:
    xor rax, rax
    xor r8d, r8d                # shift
    mov rdx, rdi
.Luleb_loop:
    cmp rdx, rsi
    jae .Luleb_fail
    movzx r9, byte ptr [rdx]
    inc rdx
    mov r10, r9
    and r10, 0x7F
    mov ecx, r8d
    shl r10, cl
    or rax, r10
    test r9, 0x80
    jz .Luleb_ok
    add r8d, 7
    cmp r8d, 63
    ja .Luleb_fail
    jmp .Luleb_loop
.Luleb_ok:
    mov rcx, 1
    ret
.Luleb_fail:
    xor rax, rax
    xor rcx, rcx
    ret

# (rax = i64 off, rdx = new_cur, rcx = ok) read_zigzag_i32(rdi = cur, rsi = end)
read_zigzag_i32:
    call read_uleb128
    test rcx, rcx
    jz .Lzz_fail
    mov r8d, eax
    shr r8d, 1
    and eax, 1
    neg eax
    xor eax, r8d
    movsxd rax, eax
    mov rcx, 1
    ret
.Lzz_fail:
    xor rax, rax
    xor rcx, rcx
    ret

# (rdx = new_cur, rcx = ok) skip_string(rdi = cur, rsi = end)
skip_string:
    call read_uleb128
    test rcx, rcx
    jz .Lss_fail
    mov r8, rsi
    sub r8, rdx                 # remaining bytes (r8 >= 0 since rdx <= rsi)
    cmp rax, r8
    ja .Lss_fail
    add rdx, rax
    mov rcx, 1
    ret
.Lss_fail:
    xor rcx, rcx
    ret

# (rdx = new_cur, rcx = ok) skip_trapkind(rdi = cur, rsi = end)
skip_trapkind:
    cmp rdi, rsi
    jae .Lst_fail
    movzx rax, byte ptr [rdi]
    lea rdx, [rdi + 1]
    cmp al, 0x00
    je .Lst_str
    cmp al, 0x01
    je .Lst_str
    cmp al, 0x03
    je .Lst_str
    cmp al, 0x0A
    ja .Lst_fail
    mov rcx, 1
    ret
.Lst_str:
    mov rdi, rdx
    jmp skip_string
.Lst_fail:
    xor rcx, rcx
    ret

# (rdx = new_cur, rcx = ok) skip_value(rdi = cur, rsi = end)
skip_value:
    cmp rdi, rsi
    jae .Lsv_fail
    movzx rax, byte ptr [rdi]
    lea rdx, [rdi + 1]
    cmp al, VAL_UNIT
    je .Lsv_ok
    cmp al, VAL_BOOL
    je .Lsv_1
    cmp al, VAL_NAT
    je .Lsv_uleb
    cmp al, VAL_HASH
    je .Lsv_32
    cmp al, VAL_BYTES
    je .Lsv_str
    cmp al, VAL_CELL
    je .Lsv_32
    cmp al, VAL_CONT
    je .Lsv_32
.Lsv_fail:
    xor rcx, rcx
    ret
.Lsv_1:
    mov r8, rsi
    sub r8, rdx
    cmp r8, 1
    jb .Lsv_fail
    cmp byte ptr [rdx], 1
    ja .Lsv_fail
    inc rdx
    jmp .Lsv_ok
.Lsv_32:
    mov r8, rsi
    sub r8, rdx
    cmp r8, 32
    jb .Lsv_fail
    add rdx, 32
    jmp .Lsv_ok
.Lsv_uleb:
    mov rdi, rdx
    call read_uleb128
    ret
.Lsv_str:
    mov rdi, rdx
    jmp skip_string
.Lsv_ok:
    mov rcx, 1
    ret

# (rdx = new_cur, rcx = ok) skip_opcode(rdi = cur, rsi = end)
# Advances cur past one encoded IL opcode (all 35 tags supported).
skip_opcode:
    cmp rdi, rsi
    jae .Lso_fail
    movzx rax, byte ptr [rdi]
    lea rdx, [rdi + 1]
    cmp al, OP_PUSH
    je .Lso_val
    cmp al, OP_LOAD
    je .Lso_uleb
    cmp al, OP_STORE
    je .Lso_uleb
    cmp al, OP_JMP
    je .Lso_uleb
    cmp al, OP_JMPZ
    je .Lso_uleb
    cmp al, OP_CALL
    je .Lso_call
    cmp al, OP_MAKEVEC
    je .Lso_uleb
    cmp al, OP_SEAL
    je .Lso_str
    cmp al, OP_INVOKE
    je .Lso_uleb
    cmp al, OP_TRAP
    je .Lso_trap
    cmp al, OP_CALLI
    je .Lso_uleb
    cmp al, OP_CALLI
    ja .Lso_fail
    # All other opcodes <= 0x21 have zero immediates
    mov rcx, 1
    ret
.Lso_val:
    mov rdi, rdx
    jmp skip_value
.Lso_uleb:
    mov rdi, rdx
    call read_uleb128
    ret
.Lso_str:
    mov rdi, rdx
    jmp skip_string
.Lso_trap:
    mov rdi, rdx
    jmp skip_trapkind
.Lso_call:
    mov r8, rsi
    sub r8, rdx
    cmp r8, 32
    jb .Lso_fail
    add rdx, 32
    mov rdi, rdx
    call read_uleb128
    ret
.Lso_fail:
    xor rcx, rcx
    ret

# ----------------------------------------------------------------------------
# Registry management
# ----------------------------------------------------------------------------

# void vm_reset(void)
vm_reset:
    mov qword ptr [rip + vm_registry_count], 0
    mov qword ptr [rip + vm_max_depth], 0
    ret

# int64_t vm_register_wire(const uint8_t *buf, uint64_t len)
# Verifies ISF1 magic/version, canonical trailing BLAKE3-256 hash over
# buf[0..len-32], header fields, and complete code stream without trailing
# garbage; appends an entry to vm_registry. Returns entry index >= 0 or -1.
vm_register_wire:
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 32                 # 8 (ret) + 40 (5 regs) + 32 = 80 (0 mod 16); holds computed BLAKE3

    # Need at least magic(4) + ver(1) + hash(32) = 37 bytes
    cmp rsi, 37
    jb .Lreg_fail
    mov rax, qword ptr [rip + vm_registry_count]
    cmp rax, VM_MAX_FORMS
    jae .Lreg_fail

    # Check magic "ISF1" (0x31465349 little-endian) and version 1
    cmp dword ptr [rdi], 0x31465349
    jne .Lreg_fail
    cmp byte ptr [rdi + 4], 1
    jne .Lreg_fail

    mov r12, rdi                # buf_start
    lea r13, [rdi + rsi - 32]   # body_end (also start of trailing 32-byte hash)

    # Cryptographically verify trailing 32-byte BLAKE3-256 self-hash
    mov rdi, r12
    sub rsi, 32                 # body_len = len - 32
    mov rdx, rsp                # computed_hash[32]
    call blake3_hash

    mov rax, qword ptr [rsp + 0]
    xor rax, qword ptr [r13 + 0]
    mov rdx, qword ptr [rsp + 8]
    xor rdx, qword ptr [r13 + 8]
    or  rax, rdx
    mov rdx, qword ptr [rsp + 16]
    xor rdx, qword ptr [r13 + 16]
    or  rax, rdx
    mov rdx, qword ptr [rsp + 24]
    xor rdx, qword ptr [r13 + 24]
    or  rax, rdx
    jnz .Lreg_fail

    lea rbx, [r12 + 5]          # cursor after magic+version

    # Skip type_tag string
    mov rdi, rbx
    mov rsi, r13
    call skip_string
    test rcx, rcx
    jz .Lreg_fail
    mov rbx, rdx

    # Read arity (skip)
    mov rdi, rbx
    mov rsi, r13
    call read_uleb128
    test rcx, rcx
    jz .Lreg_fail
    mov rbx, rdx

    # Read locals_n -> r14
    mov rdi, rbx
    mov rsi, r13
    call read_uleb128
    test rcx, rcx
    jz .Lreg_fail
    mov r14, rax
    cmp r14, VM_LOCALS_CAP
    ja .Lreg_fail
    mov rbx, rdx

    # Skip declared_caps (caps_n * 32 bytes, overflow-safe)
    mov rdi, rbx
    mov rsi, r13
    call read_uleb128
    test rcx, rcx
    jz .Lreg_fail
    mov rbx, rdx
    mov r8, r13
    sub r8, rbx
    shr r8, 5                   # max caps that can fit in remaining body
    cmp rax, r8
    ja .Lreg_fail
    shl rax, 5
    add rbx, rax

    # Skip declared_traps
    mov rdi, rbx
    mov rsi, r13
    call read_uleb128
    test rcx, rcx
    jz .Lreg_fail
    mov rbx, rdx
    mov r15, rax                # traps_n remaining
.Lreg_traps:
    test r15, r15
    jz .Lreg_code
    mov rdi, rbx
    mov rsi, r13
    call skip_trapkind
    test rcx, rcx
    jz .Lreg_fail
    mov rbx, rdx
    dec r15
    jmp .Lreg_traps

.Lreg_code:
    # Read code_len -> r15
    mov rdi, rbx
    mov rsi, r13
    call read_uleb128
    test rcx, rcx
    jz .Lreg_fail
    mov r15, rax
    mov rbx, rdx                # code_ptr

    # Validate every opcode in code_len and verify exact end at body_end (r13)
    mov r12, rbx                # walk cursor
    mov r8, r15                 # remaining opcodes
.Lreg_val_ops:
    test r8, r8
    jz .Lreg_val_end
    mov rdi, r12
    mov rsi, r13
    push r8
    sub rsp, 8                  # keep 16-byte alignment across call
    call skip_opcode
    add rsp, 8
    pop r8
    test rcx, rcx
    jz .Lreg_fail
    mov r12, rdx
    dec r8
    jmp .Lreg_val_ops
.Lreg_val_end:
    cmp r12, r13
    jne .Lreg_fail              # reject trailing garbage before trailing hash

    # Compute slot pointer: &vm_registry[count]
    mov rax, qword ptr [rip + vm_registry_count]
    mov rcx, rax
    imul rcx, rcx, VM_FORM_SIZE
    lea r8, [rip + vm_registry]
    add r8, rcx

    # Copy verified trailing 32-byte hash from [r13] to [r8 + FORM_OFF_HASH]
    mov r9,  qword ptr [r13 + 0]
    mov qword ptr [r8 + 0], r9
    mov r9,  qword ptr [r13 + 8]
    mov qword ptr [r8 + 8], r9
    mov r9,  qword ptr [r13 + 16]
    mov qword ptr [r8 + 16], r9
    mov r9,  qword ptr [r13 + 24]
    mov qword ptr [r8 + 24], r9

    mov qword ptr [r8 + FORM_OFF_CODE_PTR], rbx
    mov qword ptr [r8 + FORM_OFF_CODE_END], r13
    mov qword ptr [r8 + FORM_OFF_CODE_LEN], r15
    mov qword ptr [r8 + FORM_OFF_LOCALS_N], r14

    lea r9, [rax + 1]
    mov qword ptr [rip + vm_registry_count], r9
    # rax = registered index
    add rsp, 32
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

.Lreg_fail:
    mov rax, -1
    add rsp, 32
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# int64_t vm_lookup_hash(const uint8_t *hash32) -> index or -1
vm_lookup_hash:
    xor rax, rax
    mov rcx, qword ptr [rip + vm_registry_count]
    lea r8, [rip + vm_registry]
    mov r9,  qword ptr [rdi + 0]
    mov r10, qword ptr [rdi + 8]
    mov r11, qword ptr [rdi + 16]
    mov rdx, qword ptr [rdi + 24]
.Llkp_loop:
    cmp rax, rcx
    jae .Llkp_miss
    cmp qword ptr [r8 + 0], r9
    jne .Llkp_next
    cmp qword ptr [r8 + 8], r10
    jne .Llkp_next
    cmp qword ptr [r8 + 16], r11
    jne .Llkp_next
    cmp qword ptr [r8 + 24], rdx
    je .Llkp_hit
.Llkp_next:
    add r8, VM_FORM_SIZE
    inc rax
    jmp .Llkp_loop
.Llkp_hit:
    ret
.Llkp_miss:
    mov rax, -1
    ret

# Helper: init frame at [rdi = frame_ptr] for form_idx [rsi]
vm_init_frame:
    mov qword ptr [rdi + FRAME_OFF_FORM], rsi
    mov qword ptr [rdi + FRAME_OFF_PC], 0
    mov qword ptr [rdi + FRAME_OFF_SP], 0

    imul rax, rsi, VM_FORM_SIZE
    lea r8, [rip + vm_registry]
    add r8, rax

    mov rax, qword ptr [r8 + FORM_OFF_CODE_PTR]
    mov qword ptr [rdi + FRAME_OFF_CODE_START], rax
    mov qword ptr [rdi + FRAME_OFF_CODE_CUR], rax
    mov rax, qword ptr [r8 + FORM_OFF_CODE_END]
    mov qword ptr [rdi + FRAME_OFF_CODE_END], rax
    mov rax, qword ptr [r8 + FORM_OFF_CODE_LEN]
    mov qword ptr [rdi + FRAME_OFF_CODE_LEN], rax
    mov rax, qword ptr [r8 + FORM_OFF_LOCALS_N]
    mov qword ptr [rdi + FRAME_OFF_LOCALS_N], rax

    # Zero locals (tag = VAL_UNIT, val = 0)
    xor rcx, rcx
    lea r9, [rdi + FRAME_OFF_LOCALS]
.Lif_zloc:
    cmp rcx, rax
    jae .Lif_done
    mov r10, rcx
    shl r10, 4
    mov qword ptr [r9 + r10 + 0], VAL_UNIT
    mov qword ptr [r9 + r10 + 8], 0
    inc rcx
    jmp .Lif_zloc
.Lif_done:
    ret

# Helper: seek frame [rdi] to target_pc [rsi]. Returns rcx=1 ok or 0 fail.
vm_seek_pc:
    push rbx
    push r12
    push r13
    mov r12, rdi                # frame
    mov r13, rsi                # target_pc
    mov rbx, qword ptr [r12 + FRAME_OFF_CODE_START]
    mov rsi, qword ptr [r12 + FRAME_OFF_CODE_END]
    xor r8, r8
.Lseek_loop:
    cmp r8, r13
    je .Lseek_ok
    push r8
    mov rdi, rbx
    mov rsi, qword ptr [r12 + FRAME_OFF_CODE_END]
    call skip_opcode
    pop r8
    test rcx, rcx
    jz .Lseek_fail
    mov rbx, rdx
    inc r8
    jmp .Lseek_loop
.Lseek_ok:
    mov qword ptr [r12 + FRAME_OFF_PC], r13
    mov qword ptr [r12 + FRAME_OFF_CODE_CUR], rbx
    mov rcx, 1
    pop r13
    pop r12
    pop rbx
    ret
.Lseek_fail:
    xor rcx, rcx
    pop r13
    pop r12
    pop rbx
    ret

# ----------------------------------------------------------------------------
# Small-step IL interpreter
# ----------------------------------------------------------------------------
# (rax = status 0=OK/1=TRAP, rdx = val_or_trap, rcx = max_depth, r8 = tag)
# vm_exec(uint64_t entry_form_idx, uint64_t input_nat)
vm_exec:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15

    # Validate entry index
    cmp rdi, qword ptr [rip + vm_registry_count]
    jae .Ltrap_unheld

    mov r14, rsi                # save input_nat
    mov qword ptr [rip + vm_max_depth], 1

    # r12 = current frame depth (1-based; top frame is vm_frames[r12 - 1])
    mov r12, 1
    lea r13, [rip + vm_frames]  # r13 = pointer to current top frame
    mov rsi, rdi                # entry_form_idx
    mov rdi, r13
    call vm_init_frame

    # Push initial Nat argument onto frame 0 stack
    mov qword ptr [r13 + FRAME_OFF_STACK + 0], VAL_NAT
    mov qword ptr [r13 + FRAME_OFF_STACK + 8], r14
    mov qword ptr [r13 + FRAME_OFF_SP], 1

    # r15 = remaining step budget
    mov r15, VM_MAX_STEPS

.Lvm_loop:
    test r15, r15
    jz .Ltrap_steps
    dec r15

    # Check pc < code_len and code_cur < code_end
    mov rax, qword ptr [r13 + FRAME_OFF_PC]
    cmp rax, qword ptr [r13 + FRAME_OFF_CODE_LEN]
    jae .Ltrap_type
    mov rbx, qword ptr [r13 + FRAME_OFF_CODE_CUR]
    cmp rbx, qword ptr [r13 + FRAME_OFF_CODE_END]
    jae .Ltrap_type

    # Fetch opcode byte and advance pc + code_cur
    movzx eax, byte ptr [rbx]
    inc rbx
    inc qword ptr [r13 + FRAME_OFF_PC]
    mov qword ptr [r13 + FRAME_OFF_CODE_CUR], rbx

    # Dispatch on opcode tag
    cmp al, OP_PUSH
    je .Lop_push
    cmp al, OP_POP
    je .Lop_pop
    cmp al, OP_LOAD
    je .Lop_load
    cmp al, OP_STORE
    je .Lop_store
    cmp al, OP_ADD
    je .Lop_add
    cmp al, OP_SUB
    je .Lop_sub
    cmp al, OP_EQ
    je .Lop_eq
    cmp al, OP_LT
    je .Lop_lt
    cmp al, OP_JMP
    je .Lop_jmp
    cmp al, OP_JMPZ
    je .Lop_jmpz
    cmp al, OP_CALL
    je .Lop_call
    cmp al, OP_RET
    je .Lop_ret
    cmp al, OP_TRAP
    je .Lop_trap
    cmp al, OP_ASSERT
    je .Lop_assert
    cmp al, OP_SELFHASH
    je .Lop_selfhash
    cmp al, OP_CALLI
    je .Lop_calli
    jmp .Ltrap_type

# --- PUSH imm ---
.Lop_push:
    mov rsi, qword ptr [r13 + FRAME_OFF_CODE_END]
    cmp rbx, rsi
    jae .Ltrap_type
    movzx eax, byte ptr [rbx]
    inc rbx
    cmp al, VAL_UNIT
    je .Lpush_unit
    cmp al, VAL_BOOL
    je .Lpush_bool
    cmp al, VAL_NAT
    je .Lpush_nat
    cmp al, VAL_HASH
    je .Lpush_hash
    jmp .Ltrap_type

.Lpush_unit:
    mov qword ptr [r13 + FRAME_OFF_CODE_CUR], rbx
    mov r8, VAL_UNIT
    xor r9, r9
    jmp .Ldo_push

.Lpush_bool:
    cmp rbx, rsi
    jae .Ltrap_type
    movzx r9, byte ptr [rbx]
    cmp r9, 1
    ja .Ltrap_type
    inc rbx
    mov qword ptr [r13 + FRAME_OFF_CODE_CUR], rbx
    mov r8, VAL_BOOL
    jmp .Ldo_push

.Lpush_nat:
    mov rdi, rbx
    call read_uleb128
    test rcx, rcx
    jz .Ltrap_type
    mov qword ptr [r13 + FRAME_OFF_CODE_CUR], rdx
    mov r8, VAL_NAT
    mov r9, rax
    jmp .Ldo_push

.Lpush_hash:
    lea rdx, [rbx + 32]
    cmp rdx, rsi
    ja .Ltrap_type
    mov qword ptr [r13 + FRAME_OFF_CODE_CUR], rdx
    mov r8, VAL_HASH
    mov r9, rbx
    jmp .Ldo_push

.Ldo_push:
    mov rax, qword ptr [r13 + FRAME_OFF_SP]
    cmp rax, VM_STACK_CAP
    jae .Ltrap_type
    mov rcx, rax
    shl rcx, 4
    mov qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], r8
    mov qword ptr [r13 + FRAME_OFF_STACK + rcx + 8], r9
    inc rax
    mov qword ptr [r13 + FRAME_OFF_SP], rax
    jmp .Lvm_loop

# --- POP ---
.Lop_pop:
    mov rax, qword ptr [r13 + FRAME_OFF_SP]
    test rax, rax
    jz .Ltrap_type
    dec rax
    mov qword ptr [r13 + FRAME_OFF_SP], rax
    jmp .Lvm_loop

# --- LOAD i ---
.Lop_load:
    mov rdi, rbx
    mov rsi, qword ptr [r13 + FRAME_OFF_CODE_END]
    call read_uleb128
    test rcx, rcx
    jz .Ltrap_type
    mov qword ptr [r13 + FRAME_OFF_CODE_CUR], rdx
    cmp rax, qword ptr [r13 + FRAME_OFF_LOCALS_N]
    jae .Ltrap_badlocal
    shl rax, 4
    mov r8, qword ptr [r13 + FRAME_OFF_LOCALS + rax + 0]
    mov r9, qword ptr [r13 + FRAME_OFF_LOCALS + rax + 8]
    jmp .Ldo_push

# --- STORE i ---
.Lop_store:
    mov rdi, rbx
    mov rsi, qword ptr [r13 + FRAME_OFF_CODE_END]
    call read_uleb128
    test rcx, rcx
    jz .Ltrap_type
    mov qword ptr [r13 + FRAME_OFF_CODE_CUR], rdx
    cmp rax, qword ptr [r13 + FRAME_OFF_LOCALS_N]
    jae .Ltrap_badlocal
    mov rcx, qword ptr [r13 + FRAME_OFF_SP]
    test rcx, rcx
    jz .Ltrap_type
    dec rcx
    mov qword ptr [r13 + FRAME_OFF_SP], rcx
    shl rcx, 4
    mov r8, qword ptr [r13 + FRAME_OFF_STACK + rcx + 0]
    mov r9, qword ptr [r13 + FRAME_OFF_STACK + rcx + 8]
    shl rax, 4
    mov qword ptr [r13 + FRAME_OFF_LOCALS + rax + 0], r8
    mov qword ptr [r13 + FRAME_OFF_LOCALS + rax + 8], r9
    jmp .Lvm_loop

# --- ADD ---
.Lop_add:
    mov rax, qword ptr [r13 + FRAME_OFF_SP]
    cmp rax, 2
    jb .Ltrap_type
    sub rax, 2
    mov rcx, rax
    shl rcx, 4
    # slot[sp-2] = a, slot[sp-1] = b
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], VAL_NAT
    jne .Ltrap_type
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 16], VAL_NAT
    jne .Ltrap_type
    mov r8, qword ptr [r13 + FRAME_OFF_STACK + rcx + 8]
    add r8, qword ptr [r13 + FRAME_OFF_STACK + rcx + 24]
    mov qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], VAL_NAT
    mov qword ptr [r13 + FRAME_OFF_STACK + rcx + 8], r8
    inc rax
    mov qword ptr [r13 + FRAME_OFF_SP], rax
    jmp .Lvm_loop

# --- SUB (pop b, pop a -> push a - b; trap EUNDERFLOW if b > a) ---
.Lop_sub:
    mov rax, qword ptr [r13 + FRAME_OFF_SP]
    cmp rax, 2
    jb .Ltrap_type
    sub rax, 2
    mov rcx, rax
    shl rcx, 4
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], VAL_NAT
    jne .Ltrap_type
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 16], VAL_NAT
    jne .Ltrap_type
    mov r8, qword ptr [r13 + FRAME_OFF_STACK + rcx + 8]     # a
    mov r9, qword ptr [r13 + FRAME_OFF_STACK + rcx + 24]    # b
    cmp r8, r9
    jb .Ltrap_underflow
    sub r8, r9
    mov qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], VAL_NAT
    mov qword ptr [r13 + FRAME_OFF_STACK + rcx + 8], r8
    inc rax
    mov qword ptr [r13 + FRAME_OFF_SP], rax
    jmp .Lvm_loop

# --- EQ ---
.Lop_eq:
    mov rax, qword ptr [r13 + FRAME_OFF_SP]
    cmp rax, 2
    jb .Ltrap_type
    sub rax, 2
    mov rcx, rax
    shl rcx, 4
    mov r8,  qword ptr [r13 + FRAME_OFF_STACK + rcx + 0]    # tag_a
    mov r9,  qword ptr [r13 + FRAME_OFF_STACK + rcx + 8]    # val_a
    mov r10, qword ptr [r13 + FRAME_OFF_STACK + rcx + 16]   # tag_b
    mov r11, qword ptr [r13 + FRAME_OFF_STACK + rcx + 24]   # val_b
    xor edx, edx
    cmp r8, r10
    jne .Leq_store
    cmp r8, VAL_HASH
    je .Leq_hash
    cmp r9, r11
    sete dl
    jmp .Leq_store
.Leq_hash:
    mov rdi, qword ptr [r9 + 0]
    cmp rdi, qword ptr [r11 + 0]
    jne .Leq_store
    mov rdi, qword ptr [r9 + 8]
    cmp rdi, qword ptr [r11 + 8]
    jne .Leq_store
    mov rdi, qword ptr [r9 + 16]
    cmp rdi, qword ptr [r11 + 16]
    jne .Leq_store
    mov rdi, qword ptr [r9 + 24]
    cmp rdi, qword ptr [r11 + 24]
    sete dl
.Leq_store:
    mov qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], VAL_BOOL
    mov qword ptr [r13 + FRAME_OFF_STACK + rcx + 8], rdx
    inc rax
    mov qword ptr [r13 + FRAME_OFF_SP], rax
    jmp .Lvm_loop

# --- LT (pop b, pop a -> push a < b) ---
.Lop_lt:
    mov rax, qword ptr [r13 + FRAME_OFF_SP]
    cmp rax, 2
    jb .Ltrap_type
    sub rax, 2
    mov rcx, rax
    shl rcx, 4
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], VAL_NAT
    jne .Ltrap_type
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 16], VAL_NAT
    jne .Ltrap_type
    mov r8, qword ptr [r13 + FRAME_OFF_STACK + rcx + 8]
    mov r9, qword ptr [r13 + FRAME_OFF_STACK + rcx + 24]
    xor edx, edx
    cmp r8, r9
    setb dl
    mov qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], VAL_BOOL
    mov qword ptr [r13 + FRAME_OFF_STACK + rcx + 8], rdx
    inc rax
    mov qword ptr [r13 + FRAME_OFF_SP], rax
    jmp .Lvm_loop

# --- JMP off ---
.Lop_jmp:
    mov rdi, rbx
    mov rsi, qword ptr [r13 + FRAME_OFF_CODE_END]
    call read_zigzag_i32
    test rcx, rcx
    jz .Ltrap_type
    add rax, qword ptr [r13 + FRAME_OFF_PC]
    js .Ltrap_type
    cmp rax, qword ptr [r13 + FRAME_OFF_CODE_LEN]
    ja .Ltrap_type
    mov rdi, r13
    mov rsi, rax
    call vm_seek_pc
    test rcx, rcx
    jz .Ltrap_type
    jmp .Lvm_loop

# --- JMPZ off (branch if false) ---
.Lop_jmpz:
    mov rdi, rbx
    mov rsi, qword ptr [r13 + FRAME_OFF_CODE_END]
    call read_zigzag_i32
    test rcx, rcx
    jz .Ltrap_type
    mov qword ptr [r13 + FRAME_OFF_CODE_CUR], rdx
    mov r8, rax                 # signed offset
    mov rcx, qword ptr [r13 + FRAME_OFF_SP]
    test rcx, rcx
    jz .Ltrap_type
    dec rcx
    mov qword ptr [r13 + FRAME_OFF_SP], rcx
    shl rcx, 4
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], VAL_BOOL
    jne .Ltrap_type
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 8], 0
    jne .Lvm_loop               # true -> fall through
    add r8, qword ptr [r13 + FRAME_OFF_PC]
    js .Ltrap_type
    cmp r8, qword ptr [r13 + FRAME_OFF_CODE_LEN]
    ja .Ltrap_type
    mov rdi, r13
    mov rsi, r8
    call vm_seek_pc
    test rcx, rcx
    jz .Ltrap_type
    jmp .Lvm_loop

# --- CALL form_hash(32B), n(uleb) ---
.Lop_call:
    mov rsi, qword ptr [r13 + FRAME_OFF_CODE_END]
    lea rdx, [rbx + 32]
    cmp rdx, rsi
    ja .Ltrap_type
    mov r14, rbx                # save hash_ptr
    mov rdi, rdx
    call read_uleb128
    test rcx, rcx
    jz .Ltrap_type
    mov qword ptr [r13 + FRAME_OFF_CODE_CUR], rdx
    mov rbp, rax                # rbp = arg count n
    jmp .Ldo_call_common

# --- CALLI n(uleb) (pops target Hash from stack) ---
.Lop_calli:
    mov rdi, rbx
    mov rsi, qword ptr [r13 + FRAME_OFF_CODE_END]
    call read_uleb128
    test rcx, rcx
    jz .Ltrap_type
    mov qword ptr [r13 + FRAME_OFF_CODE_CUR], rdx
    mov rbp, rax                # arg count n
    mov rcx, qword ptr [r13 + FRAME_OFF_SP]
    test rcx, rcx
    jz .Ltrap_type
    dec rcx
    mov qword ptr [r13 + FRAME_OFF_SP], rcx
    shl rcx, 4
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], VAL_HASH
    jne .Ltrap_type
    mov r14, qword ptr [r13 + FRAME_OFF_STACK + rcx + 8]
    # fall through to .Ldo_call_common

.Ldo_call_common:
    # Check max frame depth
    cmp r12, VM_MAX_FRAMES
    jae .Ltrap_type
    # Resolve target 32-byte hash in registry
    mov rdi, r14
    call vm_lookup_hash
    test rax, rax
    js .Ltrap_unheld
    mov r8, rax                 # callee form_idx

    # Check caller has >= n args on stack
    mov r9, qword ptr [r13 + FRAME_OFF_SP]
    cmp r9, rbp
    jb .Ltrap_type
    sub r9, rbp                 # split_at
    mov qword ptr [r13 + FRAME_OFF_SP], r9

    # Init callee frame at r13 + VM_FRAME_SIZE
    lea r10, [r13 + VM_FRAME_SIZE]
    push r8
    push r9
    push r10
    mov rdi, r10
    mov rsi, r8
    call vm_init_frame
    pop r10
    pop r9
    pop r8

    # Transfer n args preserving order: caller.stack[split_at..split_at+n] -> callee.stack[0..n]
    xor rcx, rcx
.Lcall_copy:
    cmp rcx, rbp
    jae .Lcall_push_frame
    lea rax, [r9 + rcx]
    shl rax, 4
    mov rdx, rcx
    shl rdx, 4
    mov rdi, qword ptr [r13 + FRAME_OFF_STACK + rax + 0]
    mov qword ptr [r10 + FRAME_OFF_STACK + rdx + 0], rdi
    mov rdi, qword ptr [r13 + FRAME_OFF_STACK + rax + 8]
    mov qword ptr [r10 + FRAME_OFF_STACK + rdx + 8], rdi
    inc rcx
    jmp .Lcall_copy

.Lcall_push_frame:
    mov qword ptr [r10 + FRAME_OFF_SP], rbp
    mov r13, r10
    inc r12
    cmp r12, qword ptr [rip + vm_max_depth]
    jbe .Lvm_loop
    mov qword ptr [rip + vm_max_depth], r12
    jmp .Lvm_loop

# --- RET ---
.Lop_ret:
    mov rcx, qword ptr [r13 + FRAME_OFF_SP]
    test rcx, rcx
    jz .Ltrap_type
    dec rcx
    shl rcx, 4
    mov r8, qword ptr [r13 + FRAME_OFF_STACK + rcx + 0]   # ret tag
    mov r9, qword ptr [r13 + FRAME_OFF_STACK + rcx + 8]   # ret val
    dec r12
    test r12, r12
    jz .Lvm_ok

    # Return to caller frame
    sub r13, VM_FRAME_SIZE
    jmp .Ldo_push

# --- ASSERT ---
.Lop_assert:
    mov rcx, qword ptr [r13 + FRAME_OFF_SP]
    test rcx, rcx
    jz .Ltrap_type
    dec rcx
    mov qword ptr [r13 + FRAME_OFF_SP], rcx
    shl rcx, 4
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 0], VAL_BOOL
    jne .Ltrap_type
    cmp qword ptr [r13 + FRAME_OFF_STACK + rcx + 8], 1
    jne .Ltrap_assert
    jmp .Lvm_loop

# --- SELFHASH ---
.Lop_selfhash:
    mov rax, qword ptr [r13 + FRAME_OFF_FORM]
    imul rax, rax, VM_FORM_SIZE
    lea r9, [rip + vm_registry]
    add r9, rax
    mov r8, VAL_HASH
    jmp .Ldo_push

# --- TRAP k ---
.Lop_trap:
    cmp rbx, qword ptr [r13 + FRAME_OFF_CODE_END]
    jae .Ltrap_type
    movzx rdx, byte ptr [rbx]
    cmp rdx, 0x0A
    ja .Ltrap_type
    jmp .Lvm_trap

# --- Exit paths ---
.Lvm_ok:
    xor rax, rax                # status = 0 (OK)
    mov rdx, r9                 # result value
    mov rcx, qword ptr [rip + vm_max_depth]
    # r8 already holds result tag
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

.Ltrap_badlocal:
    mov rdx, TRAP_BADLOCAL
    jmp .Lvm_trap
.Ltrap_type:
    mov rdx, TRAP_TYPE
    jmp .Lvm_trap
.Ltrap_underflow:
    mov rdx, TRAP_UNDERFLOW
    jmp .Lvm_trap
.Ltrap_unheld:
    mov rdx, TRAP_UNHELD
    jmp .Lvm_trap
.Ltrap_assert:
    mov rdx, TRAP_ASSERT
    jmp .Lvm_trap
.Ltrap_steps:
    mov rdx, TRAP_STEPS
    jmp .Lvm_trap

.Lvm_trap:
    mov rax, 1                  # status = 1 (TRAP)
    mov rcx, qword ptr [rip + vm_max_depth]
    xor r8, r8
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

.section .bss
.balign 16
vm_registry_count:
    .quad 0
vm_max_depth:
    .quad 0
.balign 16
vm_registry:
    .space VM_MAX_FORMS * VM_FORM_SIZE
.balign 16
vm_frames:
    .space VM_MAX_FRAMES * VM_FRAME_SIZE
