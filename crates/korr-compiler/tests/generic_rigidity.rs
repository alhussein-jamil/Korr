use korr_compiler::{diagnostics_json, emit_rust};

#[test]
fn generic_definitions_cannot_fabricate_or_interchange_type_parameters() {
    for source in [
        "fn fabricate<T>(value r T) T\n  1\n",
        "fn fabricate_vec<T>(value r T) Vec<T>\n  [1]\n",
        "fn mix<A, B>(a own A, b own B) A\n  b\n",
        "fn overwrite<T>(value w T)\n  value = 1\n",
    ] {
        let diagnostics = diagnostics_json(source);
        assert!(diagnostics.contains("E_TYPE"), "{diagnostics}\n{source}");
        assert!(emit_rust(source).is_err());
    }
}

#[test]
fn generic_call_inference_keeps_valid_callbacks_and_forwarding() {
    for source in [
        "fn identity<T>(value own T) T\n  value\nfn forward<T>(value own T) T\n  identity(value)\nfn main()\n  assert_eq(forward(42), 42)\n",
        "fn apply<T>(f fn(int) T, value r int) T\n  f(value)\nfn main()\n  assert_eq(apply(|x| x + 1, 4), 5)\n",
        "struct Cell<T>\n  value T\nfn make<T>(value own T) Cell<T>\n  Cell{value: value}\nfn main()\n  let cell = make(7)\n  assert_eq(cell.value, 7)\n",
    ] {
        assert_eq!(diagnostics_json(source), r#"{"errors":[]}"#, "{source}");
        assert!(emit_rust(source).is_ok());
    }
}
