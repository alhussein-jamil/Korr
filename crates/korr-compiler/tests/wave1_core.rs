use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use korr_compiler::{diagnostics_json, emit_rust, jit_tests};

fn ok(src: &str) {
    let json = diagnostics_json(src);
    assert_eq!(json, r#"{"errors":[]}"#, "{json}\n{src}");
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn run_emitted(dir_name: &str, src: &str) {
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("emit failed: {e}"));
    let root = repo_root().join("target").join(dir_name);
    let src_dir = root.join("src");
    fs::create_dir_all(&src_dir).expect("mkdir");
    let crate_name = dir_name.replace('-', "_");
    let cargo_toml = format!(
        "[package]\nname = \"{crate_name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"
    );
    write_if_changed(&root.join("Cargo.toml"), &cargo_toml);
    write_if_changed(&src_dir.join("lib.rs"), &rs);
    let out = Command::new("cargo")
        .args(["test", "--offline", "--manifest-path"])
        .arg(root.join("Cargo.toml"))
        .output()
        .expect("cargo test");
    assert!(
        out.status.success(),
        "cargo test failed\n--- rust ---\n{rs}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn rustc_lib(name: &str, src: &str) {
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit: {e}"));
    let path = std::env::temp_dir().join(format!("korr_wave1_{name}.rs"));
    let out = std::env::temp_dir().join(format!("korr_wave1_{name}.rlib"));
    fs::write(&path, &rs).expect("write emit");
    let status = Command::new("rustc")
        .args([
            "--edition",
            "2021",
            "--crate-type",
            "lib",
            "--crate-name",
            &format!("korr_wave1_{name}"),
        ])
        .arg(&path)
        .arg("-o")
        .arg(&out)
        .output()
        .expect("rustc");
    assert!(
        status.status.success(),
        "{name} rustc failed\n{rs}\n{}",
        String::from_utf8_lossy(&status.stderr)
    );
}

fn write_if_changed(path: &Path, content: &str) {
    if fs::read_to_string(path).ok().as_deref() != Some(content) {
        fs::write(path, content).expect("write");
    }
}

#[test]
fn byte_casts_and_literals() {
    let round = "\
fn round(n r int) int
  (n as byte) as int

fn fit() byte
  255

fn via(b r byte) byte
  b
";
    ok(round);
    let rust = emit_rust(round).expect("emit");
    assert!(rust.contains("as u8"), "{rust}");
    assert!(rust.contains("as i32"), "{rust}");

    let too_big = diagnostics_json("fn fit() byte\n  256\n");
    assert!(too_big.contains("E_TYPE"), "{too_big}");
    assert!(too_big.contains("does not fit byte"), "{too_big}");

    let neg = diagnostics_json("fn fit() byte\n  -1\n");
    assert!(neg.contains("E_TYPE"), "{neg}");
    assert!(neg.contains("does not fit byte"), "{neg}");

    let use_lit = "\
fn via(b r byte) byte
  b
fn use_lit() byte
  via(255)
";
    ok(use_lit);
    let rust = emit_rust(use_lit).expect("emit");
    assert!(rust.contains("255_u8") || rust.contains("255u8"), "{rust}");
    rustc_lib("byte", use_lit);
}

#[test]
fn bitwise_ops_and_bare_ampersand() {
    let src = "\
fn bits() int
  let a = 1 << 3
  let b = 1 ^ 2
  let c = bit_and(a, b)
  let d = bit_or(c, 1)
  bit_not(d)
";
    ok(src);
    let rust = emit_rust(src).expect("emit");
    assert!(rust.contains("wrapping_shl"), "{rust}");
    assert!(rust.contains('^'), "{rust}");
    assert!(rust.contains('&'), "{rust}");
    assert!(rust.contains('|'), "{rust}");
    rustc_lib("bits", src);

    let amp = diagnostics_json("fn f() int\n  1 & 2\n");
    assert!(amp.contains("E_PARSE"), "{amp}");
    assert!(amp.contains("remove &"), "{amp}");
}

#[test]
fn bitwise_jit() {
    let src = "\
@test
fn t_bits()
  assert(1 << 3 == 8)
  assert(8 >> 1 == 4)
  assert(7 ^ 1 == 6)
  assert(1 + 2 << 1 == 6)
";
    jit_tests(src).expect("jit shifts");
}

#[test]
fn prelude_io_and_time() {
    let src = "\
fn demo(p r String, bytes r Vec<byte>) int!Error
  let a = args()
  let e = env(p)
  let b = read_bytes(p)?
  let n = write_bytes(p, bytes)?
  let ex = exists(p)
  let ls = list_dir(p)?
  let m = mkdir(p)?
  let t = time_ms()
  if ex
    Ok(a.len() + b.len() + ls.len() + n + m + (t as int))
  else
    Ok(e.unwrap_or(\"\").len())
";
    ok(src);
    let rust = emit_rust(src).expect("emit");
    for name in [
        "korr_args",
        "korr_env",
        "korr_read_bytes",
        "korr_write_bytes",
        "korr_exists",
        "korr_list_dir",
        "korr_mkdir",
        "korr_time_ms",
    ] {
        assert!(rust.contains(name), "missing {name}\n{rust}");
    }
    rustc_lib("prelude", src);
}

#[test]
fn json_types_and_round_trip() {
    let sig = "\
fn touch(s r String) String!Error
  let v = json_parse(s)?
  Ok(json_stringify(v))
";
    ok(sig);
    let rust = emit_rust(sig).expect("emit");
    assert!(rust.contains("KorrJson"), "{rust}");

    let src = "\
fn nests(n r int) String
  let mut s = \"\"
  for i in 0..n
    s += \"[\"
  s += \"1\"
  for i in 0..n
    s += \"]\"
  s

@test
fn t_json()
  let parsed = json_parse(\"{{\\\"a\\\":[1,true,null]}}\")
  match parsed
    Ok(v) =>
      let a = v.get(\"a\")
      assert(a.len() == 3)
      assert(a.at(0).as_int() == 1)
      assert(a.at(1).as_bool())
      assert(a.at(2).is_null())
      assert(v.len() == 1)
      let text = json_stringify(v)
      let again = json_parse(text)
      match again
        Ok(v2) =>
          assert(v2.get(\"a\").at(0).as_int() == 1)
        Err(_) =>
          assert(false)
    Err(_) =>
      assert(false)
  let uni = json_parse(\"{{\\\"s\\\":\\\"hi\\\\u0041\\\"}}\")
  match uni
    Ok(v) =>
      assert(v.get(\"s\").as_str() == \"hiA\")
    Err(_) =>
      assert(false)
  let deep = json_parse(nests(70))
  match deep
    Ok(_) =>
      assert(false)
    Err(_) =>
      assert(true)
  let shallow = json_parse(nests(2))
  match shallow
    Ok(v) =>
      assert(v.at(0).at(0).as_int() == 1)
    Err(_) =>
      assert(false)
  let big = json_parse(\"3000000000\")
  match big
    Ok(v) =>
      assert(v.as_int() == 2147483647)
    Err(_) =>
      assert(false)
  let inf = json_parse(\"1e9999\")
  match inf
    Ok(_) =>
      assert(false)
    Err(_) =>
      assert(true)
  let brace = json_parse(\"{)\")
  match brace
    Ok(_) =>
      assert(false)
    Err(_) =>
      assert(true)
";
    ok(src);
    run_emitted("korr-wave1-json", src);
}

#[test]
fn string_interpolation() {
    let hi = "\
fn hi(name r String) String
  \"hi {name}\"
";
    ok(hi);
    let rust = emit_rust(hi).expect("emit");
    assert!(rust.contains("format!"), "{rust}");
    assert!(rust.contains("hi {}"), "{rust}");

    let braces = "\
fn braces() String
  \"{{x}}\"
";
    ok(braces);
    let rust = emit_rust(braces).expect("emit");
    assert!(rust.contains("String::from(\"{x}\")"), "{rust}");
    assert!(!rust.contains("format!"), "{rust}");
    rustc_lib("interp", &format!("{hi}{braces}"));

    let bad = "\
fn bad() String
  \"{1+}\"
";
    ok(bad);
    let rust = emit_rust(bad).expect("emit");
    assert!(rust.contains("String::from(\"{1+}\")"), "{rust}");
    assert!(!rust.contains("{{1+}}"), "{rust}");
    let nested = "\
fn nested() String
  \"{1+{2}}\"
";
    ok(nested);
    let rust = emit_rust(nested).expect("emit");
    assert!(rust.contains("String::from(\"{1+{2}}\")"), "{rust}");
    let empty = "\
fn empty() String
  \"{}\"
";
    ok(empty);
    let rust = emit_rust(empty).expect("emit");
    assert!(rust.contains("String::from(\"{}\")"), "{rust}");
    ok("fn f() Json!Error\n  json_parse(\"{)\")\n");
}

#[test]
fn hashset_infer() {
    let src = "\
fn hs() int
  let mut s = HashSet::new()
  let added = s.insert(1)
  let has = s.contains(1)
  let n = s.len()
  if added && has
    n
  else
    0

fn hs_explicit() int
  let s = HashSet<int>::new()
  s.len()
";
    ok(src);
    let rust = emit_rust(src).expect("emit");
    assert!(rust.contains("HashSet"), "{rust}");
    assert!(rust.contains("insert"), "{rust}");
    assert!(rust.contains("contains"), "{rust}");
    rustc_lib("hashset", src);
}

#[test]
fn match_guard_and_block() {
    let src = "\
fn f(n r int) int
  match n
    x if x > 0 =>
      let y = x + 1
      y
    _ => 0
";
    ok(src);
    let rust = emit_rust(src).expect("emit");
    assert!(rust.contains(" if "), "{rust}");
    assert!(rust.contains("let y"), "{rust}");
    rustc_lib("matcharm", src);
}

#[test]
fn fn_types_and_sort_by() {
    let src = "\
fn apply(f fn(int) int, x r int) int
  f(x)

fn inc(n r int) int
  n + 1

fn use_it() int
  apply(inc, 3)

fn sort_it(xs w Vec<int>)
  xs.sort_by(|a, b| a - b)
";
    ok(src);
    let rust = emit_rust(src).expect("emit");
    assert!(rust.contains("impl Fn(i32) -> i32"), "{rust}");
    assert!(rust.contains("sort_by"), "{rust}");
    assert!(rust.contains("Ordering"), "{rust}");
    rustc_lib("fnty", src);
}
