use korr_compiler::{diagnostics_json, emit_rust};

fn emit_ok(src: &str) -> String {
    let json = diagnostics_json(src);
    assert_eq!(json, r#"{"errors":[]}"#, "{json}\n{src}");
    emit_rust(src).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

#[test]
fn fn_type_emits_impl_fn() {
    let rust = emit_ok(
        "\
fn apply(f fn(int) int, x r int) int
  f(x)
",
    );
    assert!(rust.contains("impl Fn(i32) -> i32"), "{rust}");
}

#[test]
fn hashset_emits_hashset() {
    let rust = emit_ok(
        "\
fn hs() int
  let mut s = HashSet::new()
  s.insert(1)
  s.len()
",
    );
    assert!(rust.contains("std::collections::HashSet"), "{rust}");
}

#[test]
fn json_emits_korrjson() {
    let rust = emit_ok(
        "\
fn touch(s r String) String!Error
  let v = json_parse(s)?
  Ok(json_stringify(v))
",
    );
    assert!(rust.contains("KorrJson"), "{rust}");
    assert!(rust.contains("korr_json_parse"), "{rust}");
}

#[test]
fn interpolation_emits_format() {
    let rust = emit_ok(
        "\
fn hi(name r String) String
  \"hi {name}\"
",
    );
    assert!(rust.contains("format!"), "{rust}");
    assert!(rust.contains("hi {}"), "{rust}");

    let braces = emit_ok(
        "\
fn braces() String
  \"{{x}}\"
",
    );
    assert!(braces.contains("String::from(\"{x}\")"), "{braces}");
    assert!(!braces.contains("format!"), "{braces}");
}

#[test]
fn sort_by_emits_sort_by() {
    let rust = emit_ok(
        "\
fn sort_it(xs w Vec<int>)
  xs.sort_by(|a, b| a - b)
",
    );
    assert!(rust.contains("sort_by"), "{rust}");
    assert!(rust.contains("Ordering"), "{rust}");
}

#[test]
fn match_guard_emits_if() {
    let rust = emit_ok(
        "\
fn f(n r int) int
  match n
    x if x > 0 =>
      let y = x + 1
      y
    _ => 0
",
    );
    assert!(rust.contains(" if "), "{rust}");
    assert!(rust.contains("let y"), "{rust}");
}
