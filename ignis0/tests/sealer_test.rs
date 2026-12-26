//! End-to-end integration tests for `ignis0::sealer`:
//! compiles and seals EVERY s-expression `.form` file in `../kernel/forms/`
//! (all 11 primary seed Forms + all 28 helper `.form` files) into canonical
//! `ISF1` wire bytes and verifies determinism, round-trip integrity, and
//! immediate resolution.

use std::path::PathBuf;

use ignis0::{
    decode_form, is_sexp_form_source, pretty_print_sexp_source, seal_kernel_seed, FormRegistry,
    SealerConfig,
};

fn kernel_dir() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir.parent().unwrap().join("kernel")
}

#[test]
fn seals_entire_kernel_seed_deterministically_with_zero_errors() {
    let kdir = kernel_dir();
    let cfg = SealerConfig::default();

    let bundle_a = seal_kernel_seed(&kdir, &cfg).expect("kernel seed must seal cleanly");
    let bundle_b = seal_kernel_seed(&kdir, &cfg).expect("second seal must succeed");

    assert_eq!(
        bundle_a.report.kernel_files, 39,
        "expected all 39 .form files"
    );
    assert_eq!(bundle_a.report.total_forms, 287, "expected all 287 Forms");
    assert!(
        bundle_a.report.total_opcodes > 7500,
        "expected >7500 lowered opcodes, got {}",
        bundle_a.report.total_opcodes
    );

    // Determinism: two independent seals must yield byte-identical reports and roots.
    assert_eq!(
        bundle_a.report.seed_merkle_root, bundle_b.report.seed_merkle_root,
        "seed Merkle root must be deterministic"
    );
    assert_eq!(
        bundle_a.report.trie_store_digest, bundle_b.report.trie_store_digest,
        "TrieStore digest must be deterministic"
    );
    assert_eq!(bundle_a.report, bundle_b.report);

    // Every manifest placeholder immediate was resolved (zero $$BLAKE3$$ left).
    for (k, v) in &bundle_a.report.resolved_immediates {
        assert!(
            !v.contains("$$BLAKE3$$"),
            "unresolved sentinel in immediate {}: {}",
            k,
            v
        );
    }
    assert!(bundle_a
        .report
        .resolved_immediates
        .contains_key("IGNITED_FORM_HASH"));
    assert!(bundle_a
        .report
        .resolved_immediates
        .contains_key("PROOF_CHECKER_HASH"));
    assert!(bundle_a
        .report
        .resolved_immediates
        .contains_key("LEMMA_LIBRARY_HASH"));
    assert!(bundle_a
        .report
        .resolved_immediates
        .contains_key("EMPTY_BYTES"));

    // Every sealed wire artifact decodes cleanly and registers into FormRegistry
    // under its exact canonical trailing 32-byte form_hash.
    let mut reg = FormRegistry::new();
    for art in &bundle_a.artifacts {
        let decoded = decode_form(&art.wire_bytes).expect("sealed wire bytes must decode");
        assert_eq!(decoded, art.wire_form);
        let reg_hash = reg
            .register_wire(&art.name, &art.wire_bytes)
            .expect("sealed wire form must register");
        assert_eq!(reg_hash, art.form_hash);
    }
}

#[test]
fn pretty_print_handles_real_sexp_kernel_form() {
    let s01_path = kernel_dir().join("forms/S-01-ignite.form");
    let src = std::fs::read_to_string(&s01_path).expect("S-01-ignite.form readable");
    assert!(is_sexp_form_source(&src));
    let rendered = pretty_print_sexp_source(&src).expect("S-01-ignite.form pretty-prints");
    assert!(rendered.contains("; Form: ignite"));
    assert!(rendered.contains("; Form: IGNITED"));
    assert!(rendered.contains("SELFHASH"));
    assert!(rendered.contains("BINDSLOT"));
    assert!(rendered.contains("TRAP EIGNITED"));
}
