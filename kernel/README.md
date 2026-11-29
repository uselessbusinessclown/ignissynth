# kernel/

The kernel directory holds the seed: the Form intermediate language
specification, the proof term language specification, the simulation
harness specification, the encoded primary Forms, the proof
artifacts, the helper Forms, the substance schemas, the seed
manifest, and the inspection record. Every artifact here was
synthesised under `synthesis/PROTOCOL.md`. Any commit that adds a
file under `kernel/forms/` must reference the synthesis chain that
produced it.

## Layout

```
kernel/
  IL.md                                # 35-opcode Form intermediate language
  PROOF.md                             # 12 sorts, 17 term constructors, 30-rule table
  SIMULATION.md                        # Stage 4 simulation harness specification
  IGNITION-BOOTSTRAP.md                # Operational contract for stage-0 substrates (A9)
  lemma-library.md                     # 104-entry abstract-model lemma library
  manifest.json                        # the seed manifest — binds everything
  types/
    SCHEMA.md                          # core substance byte layouts
    Records.md                         # structured record schemas
    Trie.md                            # persistent HAMT layout (S-03)
    Treap.md                           # persistent treap layout (S-02)
    Forest.md                          # persistent attention forest layout (S-05)
  forms/
    S-01-ignite.form                   # primary Forms (encoded against IL.md)
    S-01-ignite.proof                  # proof artifacts (against PROOF.md)
    ...                                # S-02..S-11 .form and .proof pairs
    S-08-proof-checker.inspection-record.md  # bootstrap discharge (draft)
    helpers/
      STUBS.md                         # catalogue of all 231 encoded helper slots + 4 pending helper proofs
      *.form                           # 28 encoded helper Form files (parser, canon, trie, treap, forest, ops, projections)
```

## Status (post-v0.1.1-pre-ignition, bare-metal ignition pivot)

| Layer                          | State                                                                               |
|--------------------------------|-------------------------------------------------------------------------------------|
| 11 primary Form encodings      | ✓ all 11                                                                            |
| 11 primary Form breakdowns     | ✓ all 11 (in `../breakdown/`)                                                       |
| 11 primary Form proofs         | ✓ all 11 (70 obligations; 10 Pass + S-08 Structural bootstrap exception)            |
| Form IL specification          | ✓ `IL.md` (35 opcodes including `CALLI` `0x22`)                                     |
| Proof term language            | ✓ `PROOF.md`                                                                        |
| Simulation harness spec        | ✓ `SIMULATION.md` (executable harness Form pending `v0.3.0-simulation`)             |
| Substance & data schemas       | ✓ `SCHEMA.md`, `Records.md`, `Trie.md`, `Treap.md`, `Forest.md`                     |
| Abstract-model lemma library   | ✓ `lemma-library.md` (104 entries; sealing is `v0.5.0-build`)                       |
| Seed loader / substrate contract | ✓ `IGNITION-BOOTSTRAP.md` (supersedes `LOADER.md`; implemented by `ignis0/` and `ignis0-asm/`) |
| Helper Forms                   | **231/231 slots encoded** across 28 `.form` files; 4 non-exempt helper `.proof` files pending ([`tools/status/STATUS.md`](../tools/status/STATUS.md)) |
| Seed manifest                  | ✓ `manifest.json` (placeholders for hashes/keys until `v0.5.0-build` / `v0.4.0-inspection`) |
| Inspection record              | drafted with placeholder signatures (`v0.4.0-inspection`)                           |
| Stage-0 bare-metal target      | ✓ `ignis0/` (Rust, incl. `AttentionPool` + `verify_strict` + `bench-allocator`) + `ignis0-asm/` (18 KB zero-OS Multiboot 1 kernel + 12.3 MB hybrid BIOS/UEFI ISO `v0.3.0-appliance-iso`) |

The seed at this checkpoint is **fully proof-traced** at the primary-Form
layer and **fully encoded** at the helper-Form layer (231 slots across 28
files; only 4 non-exempt helper `.proof` files remain pending in `STUBS.md`).
The next high-leverage milestone (`v0.5.0-build`) is an s-expression compiler
and sealer that compiles `S-01..S-11` and the 28 helper files into canonical
`ISF1` wire bytes and packs them directly into an `IGSB` seed bundle inside
the bootable zero-OS ISO's `IGRD` initrd (`ignis0 pack-appliance` + `tools/build-iso.sh`).

## How to read this directory

1. `IL.md` — what every `.form` file is written in.
2. `forms/S-01-ignite.form` — the smallest worked encoding.
3. `forms/S-01-ignite.proof` — the smallest worked proof artifact.
4. `PROOF.md` — what every `.proof` file is written in.
5. `manifest.json` — the keystone that binds every artifact above.
6. `forms/helpers/STUBS.md` — the catalogue of unencoded helper
   slots, each with its expected signature.
7. `forms/S-08-proof-checker.inspection-record.md` — the
   structured review checklist that the kernel-author identities
   will eventually sign.
