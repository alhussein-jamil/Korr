//! Differential regressions: the same assertions must pass both execution tiers.
use korr_compiler::{emit_rust, jit_tests};
use std::process::Command;

fn assert_both_tiers(name: &str, body: &str) {
    let source = format!("{body}\nfn main()\n  exercise()\n");
    let directory = std::env::temp_dir().join(format!(
        "korr_jit_semantics_{}_{}",
        std::process::id(),
        name
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let rust = directory.join("main.rs");
    let binary = directory.join(format!("main{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(
        &rust,
        emit_rust(&source.replace("@test\n", "")).expect("valid Korr"),
    )
    .unwrap();
    let compile = Command::new("rustc")
        .args(["--edition=2021"])
        .arg(&rust)
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&binary).output().unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    std::fs::remove_dir_all(&directory).unwrap();
    jit_tests(&source).expect("JIT must match native semantics");
}

#[test]
fn logical_operators_short_circuit() {
    assert_both_tiers(
        "short_circuit",
        r#"
fn hit(count w Vec<int>) bool
  count.push(1)
  true

@test
fn exercise()
  let mut count = [0]
  assert_eq(false && hit(count), false)
  assert(true || hit(count))
  assert_eq(count.len(), 1)
  assert(true && hit(count))
  assert(false || hit(count))
  assert_eq(count.len(), 3)
"#,
    );
}

#[test]
fn unsigned_order_division_and_remainder() {
    assert_both_tiers(
        "unsigned",
        r#"
@test
fn exercise()
  let top = (0 as ulong) - (1 as ulong)
  let two = 2 as ulong
  assert(top > two)
  assert(top >= two)
  assert(two < top)
  assert(two <= top)
  let half long = 9223372036854775807
  assert_eq(top / two, half as ulong)
  assert_eq(top % two, 1 as ulong)
  let high = (1 as ulong) << 63
  assert_eq(high / top, 0 as ulong)
  assert_eq(high % top, high)
  let min long = -9223372036854775808
  assert_eq(min / (-1 as long), min)
  assert_eq(min % (-1 as long), 0 as long)
"#,
    );
}

#[test]
fn numeric_casts_convert_and_narrow() {
    assert_both_tiers(
        "casts",
        r#"
@test
fn exercise()
  let wide long = 4294967297
  let max_unsigned long = 4294967295
  assert_eq(wide as int, 1)
  assert_eq((-1 as long) as uint, max_unsigned as uint)
  assert_eq(42 as float, 42.0)
  assert_eq(42.9 as int, 42)
  assert_eq(-42.9 as long, -42 as long)
  assert_eq((0.0 / 0.0) as int, 0)
  assert_eq((1.0 / 0.0) as int, 2147483647)
  assert_eq((-1.0 / 0.0) as uint, 0 as uint)
  let unsigned = (0 as ulong) - (1 as ulong)
  assert((unsigned as float) > 0.0)
  assert_eq(42.9 as uint, 42 as uint)
  assert_eq(42.9 as ulong, 42 as ulong)
  assert_eq((0.0 / 0.0) as ulong, 0 as ulong)
"#,
    );
}

#[test]
fn float_fields_use_float_registers() {
    assert_both_tiers(
        "float_fields",
        r#"
struct Point
  x float
  y int

@test
fn exercise()
  let p = Point{x: 1.5, y: 7}
  assert_eq(p.x + 0.5, 2.0)
  assert_eq(p.y, 7)
"#,
    );
}

#[test]
fn block_bindings_restore_outer_scope() {
    assert_both_tiers(
        "block_scope",
        r#"
@test
fn exercise()
  let number = 42
  let mut total = 0
  if true
    total += 7
    let number = 9
    assert_eq(number, 9)
  assert_eq(number, 42)
  assert_eq(total, 7)
  for number in 0..2
    assert(number < 2)
  assert_eq(number, 42)
"#,
    );
}

#[test]
fn function_calls_follow_resolved_module_identity() {
    assert_both_tiers(
        "module_identity",
        r#"
fn value() int
  1

mod left
  pub fn value() int
    2
  pub fn read() int
    value()

mod right
  pub fn value() int
    3
  pub fn read() int
    value()

@test
fn exercise()
  assert_eq(value(), 1)
  assert_eq(left::read(), 2)
  assert_eq(right::read(), 3)
"#,
    );
}

#[test]
fn nested_generic_arguments_specialize_recursively() {
    assert_both_tiers(
        "nested_generic",
        r#"
fn count<T>(values r Vec<T>) int
  values.len()

fn nested<T>(values r Vec<T>) int
  count(values)

@test
fn exercise()
  assert_eq(nested([1, 2]), 2)
  assert_eq(nested([1.5, 2.5, 3.5]), 3)
"#,
    );
}

#[test]
fn unsupported_user_methods_request_native_fallback() {
    let source = r#"
struct Counter
  value int

impl Counter
  fn read(self r) int
    self.value

@test
fn exercise()
  let counter = Counter{value: 7}
  assert_eq(counter.read(), 0)
"#;
    assert_eq!(jit_tests(source), Err("JIT_FALLBACK".into()));
}

#[test]
fn unsupported_builtins_request_native_fallback() {
    let source = r#"
@test
fn exercise()
  log_info("must not silently skip logging")
"#;
    assert_eq!(jit_tests(source), Err("JIT_FALLBACK".into()));
}

#[test]
fn invalid_test_signatures_are_rejected_before_jit_execution() {
    for source in [
        "@test\nfn exercise(value r int)\n  assert_eq(value, 0)\n",
        "@test\nfn exercise<T>()\n  assert(true)\n",
        "@test\nfn exercise() int\n  42\n",
    ] {
        let error = jit_tests(source).expect_err("invalid test ABI must be rejected");
        assert!(error.contains("@test functions must have"), "{error}");
    }
}

#[test]
fn struct_layout_follows_declaration_order() {
    assert_both_tiers(
        "field_order",
        r#"
struct Point
  x int
  y int

@test
fn exercise()
  let p = Point{y: 7, x: 3}
  assert_eq(p.x, 3)
  assert_eq(p.y, 7)
"#,
    );
}

#[test]
fn copied_structs_do_not_alias() {
    assert_both_tiers(
        "copy_struct",
        r#"
struct Point
  x int
  y int

@test
fn exercise()
  let original = Point{x: 1, y: 2}
  let mut copy = original
  copy.x = 7
  assert_eq(original.x, 1)
  assert_eq(copy.x, 7)
"#,
    );
}

#[test]
fn rebinding_writable_parameters_requests_native_fallback() {
    for source in [
        "fn increment(value w int)\n  value += 1\n@test\nfn exercise()\n  let mut value = 7\n  increment(value)\n  assert_eq(value, 8)\n",
        "fn reset(values w Vec<int>)\n  values = [42]\n@test\nfn exercise()\n  let mut values = [1]\n  reset(values)\n  assert_eq(values[0], 42)\n",
    ] {
        assert_eq!(jit_tests(source), Err("JIT_FALLBACK".into()));
    }
}

#[test]
fn nested_vector_indexing_requests_native_fallback() {
    let source = "@test\nfn exercise()\n  let values = [[1]]\n  let mut copied = values[0]\n  copied[0] = 2\n  assert_eq(values[0][0], 1)\n";
    assert_eq!(jit_tests(source), Err("JIT_FALLBACK".into()));
}

#[test]
fn multi_argument_print_requests_native_fallback() {
    let source = "@test\nfn exercise()\n  print(\"value:\", 42)\n";
    assert_eq!(jit_tests(source), Err("JIT_FALLBACK".into()));
}

#[test]
fn concurrent_jit_test_failures_remain_isolated() {
    let threads: Vec<_> = (0..8)
        .map(|index| {
            std::thread::spawn(move || {
                for _ in 0..10 {
                    let fails = index % 2 == 0;
                    let source = format!("@test\nfn exercise()\n  assert({})\n", !fails);
                    assert_eq!(jit_tests(&source).is_err(), fails);
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
}

#[test]
fn string_lengths_count_utf8_bytes_in_both_tiers() {
    assert_both_tiers(
        "unicode_length",
        r#"
@test
fn exercise()
  assert_eq("héllo".len(), 6)
  assert_eq("😀".len(), 4)
  assert_eq("hi 😀".len(), 7)
  assert_eq("".len(), 0)
"#,
    );
}

#[test]
fn composite_comparisons_request_native_fallback() {
    for expression in ["[1, 2] == [1, 2]", "\"alpha\" < \"beta\""] {
        let source = format!("@test\nfn exercise()\n  assert({expression})\n");
        assert_eq!(jit_tests(&source), Err("JIT_FALLBACK".into()));
    }
}

#[test]
fn array_returns_copy_shared_storage() {
    assert_both_tiers(
        "array_return",
        r#"
fn identity(values r [int; 2]) [int; 2]
  values

@test
fn exercise()
  let original [int; 2] = [1, 2]
  let mut copy = identity(original)
  copy[0] = 9
  assert_eq(original[0], 1)
  assert_eq(copy[0], 9)
"#,
    );
}
