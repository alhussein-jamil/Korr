use korr_compiler::{diagnostics_json, emit_rust, jit_tests};

#[test]
fn omitted_parameter_mode_is_identical_to_explicit_ownership() {
    for (implicit, explicit) in [
        (
            "fn identity<T>(value T) T\n  value\n",
            "fn identity<T>(value own T) T\n  value\n",
        ),
        (
            "struct Count\n  value int\nimpl Count\n  fn value(self) int\n    self.value\n",
            "struct Count\n  value int\nimpl Count\n  fn value(self own) int\n    self.value\n",
        ),
        (
            "fn use_fn(f fn(int) int, value int) int\n  f(value)\n",
            "fn use_fn(f own fn(int) int, value own int) int\n  f(value)\n",
        ),
    ] {
        assert_eq!(diagnostics_json(implicit), r#"{"errors":[]}"#, "{implicit}");
        assert_eq!(emit_rust(implicit).unwrap(), emit_rust(explicit).unwrap());
    }
}

#[test]
fn implicit_ownership_still_prevents_use_after_move() {
    let source = "fn consume(text String) int\n  text.len()\nfn main()\n  let text = \"hello\"\n  consume(text)\n  consume(text)\n";
    let diagnostics = diagnostics_json(source);
    assert!(diagnostics.contains("E_MOVED"), "{diagnostics}");
    assert!(!diagnostics.contains("E_PARSE"), "{diagnostics}");
}

#[test]
fn mixed_implicit_ownership_and_explicit_shared_loans_execute() {
    let source = "fn sum(a int, b r int) int\n  a + b\n@test\nfn exercise()\n  let value = sum(3, 4)\n  assert_eq(value, 7)\n";
    assert_eq!(diagnostics_json(source), r#"{"errors":[]}"#);
    jit_tests(source).unwrap();
}
