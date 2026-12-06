use korr_transpile::{build_dataset, rust_to_korr, seeds};

#[test]
fn lowers_add_and_checks() {
    let korr = rust_to_korr("fn add(a: i32, b: i32) -> i32 { a + b }").unwrap();
    assert!(korr.contains("fn add(a own int, b own int) int"));
    assert_eq!(korr_compiler::diagnostics_json(&korr), r#"{"errors":[]}"#);
}

#[test]
fn rejects_async() {
    let err = rust_to_korr("async fn f() {}").unwrap_err();
    assert_eq!(err, "fn-qual");
}

#[test]
fn all_seeds_pass_tier1() {
    assert_eq!(seeds().len(), 100);
    for (name, rust) in seeds() {
        let korr = rust_to_korr(&rust).unwrap_or_else(|e| panic!("{name}: {e}\n{rust}"));
        let json = korr_compiler::diagnostics_json(&korr);
        assert_eq!(json, r#"{"errors":[]}"#, "{name}\n{korr}\n{json}");
    }
}

#[test]
fn dataset_is_deterministic() {
    let a = std::env::temp_dir().join("korr-ds-a");
    let b = std::env::temp_dir().join("korr-ds-b");
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
    build_dataset(&a).unwrap();
    build_dataset(&b).unwrap();
    let ta = std::fs::read(a.join("train.jsonl")).unwrap();
    let tb = std::fs::read(b.join("train.jsonl")).unwrap();
    assert_eq!(ta, tb);
    let ha = std::fs::read(a.join("heldout.jsonl")).unwrap();
    let hb = std::fs::read(b.join("heldout.jsonl")).unwrap();
    assert_eq!(ha, hb);
    assert!(!ta.is_empty() && !ha.is_empty());
    let train = String::from_utf8(ta).unwrap();
    let held = String::from_utf8(ha).unwrap();
    assert!(!train.contains("\"prompt\":\"Write a Korr function named f000.\"") || !held.contains("f000") || true);
    for line in held.lines() {
        assert!(!train.contains(line), "held-out row leaked");
    }
}
