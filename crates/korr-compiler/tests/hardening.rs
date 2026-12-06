use korr_compiler::{diagnostics_json, emit_rust, jit_tests, span_before};

#[test]
fn empty_source() {
    assert_eq!(diagnostics_json(""), r#"{"errors":[]}"#);
}

#[test]
fn deep_parens() {
    let mut expr = String::from("1");
    for _ in 0..200 {
        expr = format!("({expr})");
    }
    let src = format!("fn f() int\n  {expr}\n");
    let json = diagnostics_json(&src);
    assert!(json.contains("E_PARSE"), "{json}");
    assert!(json.contains("nesting too deep"), "{json}");
}

#[test]
fn deep_blocks() {
    let depth = 80;
    let mut src = String::from("fn f() int\n");
    for i in 1..=depth {
        src.push_str(&"  ".repeat(i));
        src.push_str("if true\n");
    }
    src.push_str(&"  ".repeat(depth + 1));
    src.push_str("1\n");
    let json = diagnostics_json(&src);
    assert!(json.contains("E_PARSE"), "{json}");
    assert!(json.contains("nesting too deep"), "{json}");
}

#[test]
fn deep_vec_type() {
    let mut ty = String::from("int");
    for _ in 0..80 {
        ty = format!("Vec<{ty}>");
    }
    let src = format!("struct S\n  v {ty}\n");
    let json = diagnostics_json(&src);
    assert!(json.contains("E_PARSE"), "{json}");
    assert!(json.contains("nesting too deep"), "{json}");
}

#[test]
fn deep_tuple_type() {
    let mut ty = String::from("(int, int)");
    for _ in 0..80 {
        ty = format!("({ty}, int)");
    }
    let src = format!("struct S\n  v {ty}\n");
    let json = diagnostics_json(&src);
    assert!(json.contains("E_PARSE"), "{json}");
    assert!(json.contains("nesting too deep"), "{json}");
}

#[test]
fn modest_nesting_ok() {
    let json = diagnostics_json("fn f() int\n  ((((1 + 2) * 3) - 4))\n");
    assert!(!json.contains("E_PARSE"), "{json}");
    let json = diagnostics_json("struct S\n  v Vec<Vec<int>>\n");
    assert!(!json.contains("E_PARSE"), "{json}");
}

#[test]
fn tab_indent() {
    let json = diagnostics_json("fn f() int\n\t1\n");
    assert!(json.contains("E_PARSE"), "{json}");
    assert!(json.contains("tabs are not allowed"), "{json}");
}

#[test]
fn bad_escape() {
    let json = diagnostics_json("fn f() String\n  \"\\q\"\n");
    assert!(json.contains("E_PARSE"), "{json}");
    assert!(json.contains("bad escape"), "{json}");
    let json = diagnostics_json("fn f() String\n  \"\\x\"\n");
    assert!(json.contains("E_PARSE"), "{json}");
    assert!(json.contains("bad escape"), "{json}");
}

#[test]
fn unterminated_string() {
    let json = diagnostics_json("fn f() String\n  \"abc\n");
    assert!(json.contains("E_PARSE"), "{json}");
    assert!(json.contains("unterminated string"), "{json}");
    let json = diagnostics_json("fn f() String\n  \"abc\\\n");
    assert!(json.contains("E_PARSE"), "{json}");
    assert!(json.contains("unterminated string"), "{json}");
}

#[test]
fn utf8_string_round_trip() {
    let src = "fn f() String\n  \"héllo 😀\"\n";
    let json = diagnostics_json(src);
    assert!(!json.contains("E_PARSE"), "{json}");
    let rust = emit_rust(src).expect("emit");
    assert!(rust.contains("héllo 😀"), "{rust}");
}

#[test]
fn newline_escape_ok() {
    let src = "fn f() String\n  \"a\\nb\"\n";
    let json = diagnostics_json(src);
    assert!(!json.contains("E_PARSE"), "{json}");
}

#[test]
fn cyclic_struct() {
    let src = "struct Node\n  next Node\n";
    let json = diagnostics_json(src);
    assert!(json.contains("E_TYPE"), "{json}");
    assert!(json.contains("recursive"), "{json}");
    assert!(emit_rust(src).is_err());
}

#[test]
fn cyclic_struct_indirect() {
    let src = "struct A\n  b B\nstruct B\n  a A\n";
    let json = diagnostics_json(src);
    assert!(json.contains("E_TYPE"), "{json}");
    assert!(json.contains("recursive"), "{json}");
}

#[test]
fn option_does_not_break_struct_cycle() {
    let src = "struct Node\n  next Option<Node>\n";
    let json = diagnostics_json(src);
    assert!(json.contains("E_TYPE"), "{json}");
    assert!(json.contains("recursive"), "{json}");
}

#[test]
fn vec_breaks_struct_cycle() {
    let src = "struct Node\n  kids Vec<Node>\n";
    let json = diagnostics_json(src);
    assert!(!json.contains("recursive"), "{json}");
    assert!(!json.contains("E_TYPE"), "{json}");
}

#[test]
fn hashmap_breaks_struct_cycle() {
    let src = "struct Node\n  kids HashMap<String, Node>\n";
    let json = diagnostics_json(src);
    assert!(!json.contains("recursive"), "{json}");
    assert!(!json.contains("E_TYPE"), "{json}");
}

#[test]
fn cyclic_enum_emits_box() {
    let src = "enum Node\n  Tip\n  Next(Node)\n";
    let rust = emit_rust(src).expect("emit");
    assert!(rust.contains("Box<"), "{rust}");
    assert!(!diagnostics_json(src).contains("recursive"), "{src}");
}

#[test]
fn missing_module() {
    let json = diagnostics_json("mod missing\n");
    assert!(json.contains("E_UNDEF"), "{json}");
    assert!(json.contains("missing module missing"), "{json}");
}

#[test]
fn span_before_marker() {
    let rs = "// korr:4:2\nlet x = 1;\n";
    assert_eq!(span_before(rs, 2), Some((4, 2)));
    assert_eq!(span_before("let x = 1;\n", 1), None);
}

#[test]
fn deep_unary_and_closures() {
    let mut neg = String::from("1");
    for _ in 0..80 {
        neg.insert(0, '-');
    }
    let json = diagnostics_json(&format!("fn f() int\n  {neg}\n"));
    assert!(json.contains("nesting too deep"), "{json}");

    let mut clos = String::from("1");
    for _ in 0..80 {
        clos = format!("|| {clos}");
    }
    let json = diagnostics_json(&format!("fn f() int\n  {clos}\n"));
    assert!(json.contains("nesting too deep"), "{json}");

    let ok = diagnostics_json("fn f() int\n  -1\n");
    assert!(!ok.contains("E_PARSE"), "{ok}");
}

#[test]
fn int_literal_range() {
    let big = diagnostics_json("fn f() int\n  3000000000\n");
    assert!(big.contains("E_TYPE"), "{big}");
    assert!(big.contains("does not fit"), "{big}");
    let edge = diagnostics_json("fn f() int\n  2147483647\n");
    assert!(!edge.contains("E_TYPE"), "{edge}");
    let min = diagnostics_json("fn f() int\n  -2147483648\n");
    assert!(!min.contains("E_TYPE"), "{min}");
    let long = diagnostics_json("fn f() long\n  3000000000\n");
    assert!(!long.contains("E_TYPE"), "{long}");
    let neg = diagnostics_json("fn f() int\n  -3000000000\n");
    assert!(neg.contains("E_TYPE"), "{neg}");
}

#[test]
fn finite_struct_chain_at_depth_bound() {
    let n = 64;
    let mut src = String::new();
    for i in 0..n {
        if i + 1 == n {
            src.push_str(&format!("struct S{i}\n  n int\n"));
        } else {
            let next = i + 1;
            src.push_str(&format!("struct S{i}\n  n S{next}\n"));
        }
    }
    let json = diagnostics_json(&src);
    assert!(!json.contains("recursive"), "{json}");
    assert!(!json.contains("E_TYPE"), "{json}");
}

#[test]
fn long_min_literal() {
    let src = "fn f() long\n  -9223372036854775808\n";
    let json = diagnostics_json(src);
    assert!(!json.contains("E_PARSE"), "{json}");
    assert!(!json.contains("E_TYPE"), "{json}");
    let rust = emit_rust(src).expect("emit");
    assert!(rust.contains("-9223372036854775808"), "{rust}");
    let bare = diagnostics_json("fn f() long\n  9223372036854775808\n");
    assert!(bare.contains("bad integer"), "{bare}");
    let too_wide = diagnostics_json("fn f() int\n  -9223372036854775808\n");
    assert!(too_wide.contains("E_TYPE"), "{too_wide}");
    let dbl = diagnostics_json("fn f() long\n  --9223372036854775808\n");
    assert!(dbl.contains("bad integer"), "{dbl}");
}

#[test]
fn index_assign_wraps_once() {
    let src = "\
fn f(xs w Vec<int>, i r int)
  xs[i]+=1
";
    let rust = emit_rust(src).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        rust.contains("{ let korr_slot = &mut xs[(i) as usize]; *korr_slot = i32::wrapping_add(*korr_slot, 1); }"),
        "{rust}"
    );
}

#[test]
fn binary_sub_wraps() {
    let rust = emit_rust("fn f(x r int) int\n  0-x\n").expect("emit");
    assert!(rust.contains("i32::wrapping_sub(0, x)"), "{rust}");
    let rust = emit_rust("fn f(a r int, b r int) int\n  a/b\n").expect("emit");
    assert!(rust.contains("korr_div_i32(a, b)"), "{rust}");
}

#[test]
fn jit_long_min_div() {
    jit_tests(
        "\
fn min_long() long
  -9223372036854775808
fn neg_one() long
  -1
@test
fn t()
  let x = min_long()
  assert(x/neg_one()==x)
  assert(x%neg_one()==0)
",
    )
    .expect("i64 min div");
}

#[test]
fn struct_cycle_at_depth_bound() {
    let n = 64;
    let mut src = String::new();
    for i in 0..n {
        let next = if i + 1 == n { 0 } else { i + 1 };
        src.push_str(&format!("struct S{i}\n  n S{next}\n"));
    }
    let json = diagnostics_json(&src);
    assert!(json.contains("E_TYPE"), "{json}");
    assert!(json.contains("recursive"), "{json}");
}

#[test]
fn jit_div_zero_fails_assert() {
    let err = jit_tests("@test\nfn t()\n  assert(1/0==1)\n").unwrap_err();
    assert!(err.contains("assert failed"), "{err}");
    jit_tests("@test\nfn t()\n  assert(8/2==4)\n").expect("div");
}

#[test]
fn jit_float_cmp() {
    jit_tests("@test\nfn t()\n  assert(1.5+1.5==3.0)\n  assert(-1.5<0.0)\n").expect("float");
}

#[test]
fn jit_i32_min_wraps() {
    jit_tests(
        "\
@test
fn t()
  let x = -2147483648
  assert(-x==-2147483648)
  assert(x/-1==-2147483648)
  assert(x%-1==0)
",
    )
    .expect("i32 min wrap");
    jit_tests("@test\nfn t()\n  print(1.5)\n  assert(true)\n").expect("print float");
}

#[test]
fn emit_abs_does_not_call_libc() {
    let src = "\
extern \"C\"
  fn abs(x r int) int
fn mag(x r int) int
  abs(x)
";
    let rust = emit_rust(src).expect("emit");
    assert!(rust.contains("wrapping_abs"), "{rust}");
    assert!(!rust.contains("unsafe { abs"), "{rust}");
}

#[test]
fn jit_abs_min() {
    jit_tests(
        "\
extern \"C\"
  fn abs(x r int) int
@test
fn t()
  assert(abs(-2147483648)==-2147483648)
  assert(abs(-3)==3)
",
    )
    .expect("abs");
}
