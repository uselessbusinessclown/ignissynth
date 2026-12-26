# ignis0-asm/core/constants.inc
# Shared constants for the IgnisSynth pure x86-64 assembly stage-0 substrate
# (ignis0/asm-x86_64/0.2.0). Exact wire parity with ignis0/src/wire.rs.

# Value tags (matching wire.rs Cursor::read_value)
.equ VAL_UNIT,          0x00
.equ VAL_BOOL,          0x01
.equ VAL_NAT,           0x02
.equ VAL_HASH,          0x03
.equ VAL_BYTES,         0x04
.equ VAL_CELL,          0x05
.equ VAL_CONT,          0x06

# Opcode tags (matching wire.rs Cursor::read_opcode)
.equ OP_PUSH,           0x00
.equ OP_POP,            0x01
.equ OP_LOAD,           0x02
.equ OP_STORE,          0x03
.equ OP_ADD,            0x04
.equ OP_SUB,            0x05
.equ OP_EQ,             0x06
.equ OP_LT,             0x07
.equ OP_JMP,            0x08
.equ OP_JMPZ,           0x09
.equ OP_CALL,           0x0A
.equ OP_RET,            0x0B
.equ OP_MAKEPAIR,       0x0C
.equ OP_FST,            0x0D
.equ OP_SND,            0x0E
.equ OP_MAKEVEC,        0x0F
.equ OP_SEAL,           0x10
.equ OP_READ,           0x11
.equ OP_PIN,            0x12
.equ OP_UNPIN,          0x13
.equ OP_CAPHELD,        0x14
.equ OP_ATTENUATE,      0x15
.equ OP_INVOKE,         0x16
.equ OP_REVOKE,         0x17
.equ OP_APPEND,         0x18
.equ OP_WHY,            0x19
.equ OP_YIELD,          0x1A
.equ OP_SPLIT,          0x1B
.equ OP_TRAP,           0x1C
.equ OP_ASSERT,         0x1D
.equ OP_SELFHASH,       0x1E
.equ OP_PARSEFORM,      0x1F
.equ OP_BINDSLOT,       0x20
.equ OP_READSLOT,       0x21
.equ OP_CALLI,          0x22

# TrapKind tags (matching wire.rs read_trapkind_nom)
.equ TRAP_BADLOCAL,     0x00
.equ TRAP_TYPE,         0x01
.equ TRAP_UNDERFLOW,    0x02
.equ TRAP_UNHELD,       0x03
.equ TRAP_NOTHELD,      0x04
.equ TRAP_STALE,        0x05
.equ TRAP_OVERBUDGET,   0x06
.equ TRAP_ASSERT,       0x07
.equ TRAP_UNAUTHORISED, 0x08
.equ TRAP_IGNITED,      0x09
.equ TRAP_REPLAYDIV,    0x0A
.equ TRAP_STEPS,        0xFE
.equ TRAP_INTERNAL,     0xFF

# VM geometry (static BSS — zero heap, identical on Linux and bare metal)
.equ VM_MAX_FORMS,      32
.equ VM_FORM_SIZE,      64
# Form entry layout:
#   +0  : hash[32]
#   +32 : code_ptr  (u64)
#   +40 : code_end  (u64)
#   +48 : code_len  (u64)
#   +56 : locals_n  (u64)
.equ FORM_OFF_HASH,     0
.equ FORM_OFF_CODE_PTR, 32
.equ FORM_OFF_CODE_END, 40
.equ FORM_OFF_CODE_LEN, 48
.equ FORM_OFF_LOCALS_N, 56

.equ VM_MAX_FRAMES,     32
.equ VM_STACK_CAP,      64
.equ VM_LOCALS_CAP,     32
.equ VM_MAX_STEPS,      65536
# Frame layout (1600 bytes):
#   +0    : form_idx   (u64)
#   +8    : pc         (u64)
#   +16   : code_start (u64)
#   +24   : code_cur   (u64)
#   +32   : code_end   (u64)
#   +40   : code_len   (u64)
#   +48   : locals_n   (u64)
#   +56   : sp         (u64)
#   +64   : stack[64]  (16B each = 1024B)
#   +1088 : locals[32] (16B each = 512B)
.equ FRAME_OFF_FORM,       0
.equ FRAME_OFF_PC,         8
.equ FRAME_OFF_CODE_START, 16
.equ FRAME_OFF_CODE_CUR,   24
.equ FRAME_OFF_CODE_END,   32
.equ FRAME_OFF_CODE_LEN,   40
.equ FRAME_OFF_LOCALS_N,   48
.equ FRAME_OFF_SP,         56
.equ FRAME_OFF_STACK,      64
.equ FRAME_OFF_LOCALS,     1088
.equ VM_FRAME_SIZE,        1600

# CPUID feature bitmask
.equ FEAT_SSE2,         1
.equ FEAT_AVX,          2
.equ FEAT_AVX2,         4
.equ FEAT_FMA,          8
.equ FEAT_F16C,         16

# Fixed-point output struct offsets (40 bytes)
.equ FP_OUT_DIRECT,     0
.equ FP_OUT_INDIRECT1,  8
.equ FP_OUT_DEPTH1,     16
.equ FP_OUT_INDIRECT2,  24
.equ FP_OUT_DEPTH2,     32

# Multiboot initrd appliance formats (little-endian magic tags)
.equ MAGIC_IGRD,        0x44524749      # "IGRD" combined appliance initrd
.equ MAGIC_IGSB,        0x42534749      # "IGSB" sealed ISF1 seed wire bundle
.equ MAGIC_ASMB,        0x424D5341      # "ASMB" .asmbin Q8_0 weights blob

# IGRD header offsets (64 bytes)
.equ IGRD_HDR_SIZE,     64
.equ IGRD_OFF_MAGIC,    0
.equ IGRD_OFF_VER,      4
.equ IGRD_OFF_FLAGS,    8
.equ IGRD_OFF_SEED_OFF, 16
.equ IGRD_OFF_SEED_LEN, 24
.equ IGRD_OFF_W_OFF,    32
.equ IGRD_OFF_W_LEN,    40

# IGSB header offsets (32 bytes)
.equ IGSB_HDR_SIZE,     32
.equ IGSB_OFF_MAGIC,    0
.equ IGSB_OFF_VER,      4
.equ IGSB_OFF_COUNT,    8
.equ IGSB_OFF_ENTRY,    12
.equ IGSB_OFF_INPUT,    16
.equ IGSB_OFF_EXPECTED, 24

# ASMB (.asmbin) header offsets (64 bytes)
.equ ASMB_HDR_SIZE,     64
.equ ASMB_OFF_MAGIC,    0
.equ ASMB_OFF_VER,      4
.equ ASMB_OFF_LAYERS,   8
.equ ASMB_OFF_DIM,      12
.equ ASMB_OFF_VOCAB,    16
.equ ASMB_OFF_GROUP,    20
.equ ASMB_OFF_FLAGS,    24
.equ ASMB_OFF_DATA_OFF, 28
.equ ASMB_OFF_NAME,     32

.equ INITRD_MAX_ACT_DIM, 4096
.equ INITRD_MAX_GEMV_ROWS, 256

