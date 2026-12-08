use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use korr_compiler::{diagnostics_json, emit_rust, emit_units};

fn emit_ok(src: &str) -> String {
    let json = diagnostics_json(src);
    assert_eq!(json, r#"{"errors":[]}"#, "{json}\n{src}");
    emit_rust(src).unwrap_or_else(|e| panic!("{e}\n{src}"))
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn run_emitted(dir_name: &str, src: &str) {
    let rs = emit_ok(src);
    let root = repo_root().join("target").join(dir_name);
    let temp_root = std::env::temp_dir().join(format!(
        "{dir_name}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_nanos()
    ));
    fs::create_dir_all(&temp_root).expect("create test temp dir");
    let src_dir = root.join("src");
    fs::create_dir_all(&src_dir).expect("create crate src dir");
    let crate_name = dir_name.replace('-', "_");
    let cargo_toml = format!(
        "[package]\nname = \"{crate_name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"
    );
    write_if_changed(&root.join("Cargo.toml"), &cargo_toml);
    write_if_changed(&src_dir.join("lib.rs"), &rs);
    let out = Command::new("cargo")
        .args(["test", "--offline", "--manifest-path"])
        .arg(root.join("Cargo.toml"))
        .env("KORR_TEST_TMP", &temp_root)
        .output()
        .expect("cargo test");
    let _ = fs::remove_dir_all(&temp_root);
    assert!(
        out.status.success(),
        "cargo test failed for {dir_name}\n--- rust ---\n{rs}\n--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
}

fn write_if_changed(path: &Path, content: &str) {
    if fs::read_to_string(path).ok().as_deref() != Some(content) {
        fs::write(path, content).expect("write file");
    }
}

#[test]
fn pairs_stay_pairs_and_tuples_grow() {
    let pair = emit_ok(
        "\
fn pair() (int, bool)
  (1, true)
",
    );
    assert!(pair.contains("(i32, bool)"), "{pair}");

    let tri = emit_ok(
        "\
fn tri(p own (int, bool, String)) (int, bool, String)
  let (a, b, c) = p
  (a, b, c)
",
    );
    assert!(tri.contains("(i32, bool, String)"), "{tri}");
    assert!(tri.contains("(a, b, c)"), "{tri}");
}

#[test]
fn coalesce_is_lazy_in_emit() {
    let opt = emit_ok(
        "\
fn or_some(o own Option<int>, d r int) int
  o ?? d
",
    );
    assert!(opt.contains("unwrap_or_else(||"), "{opt}");

    let res = emit_ok(
        "\
fn or_res(value own int!String, d r int) int
  value ?? d
",
    );
    assert!(res.contains("unwrap_or_else(|_|"), "{res}");
}

#[test]
fn map_literal_and_exec_emit() {
    let map = emit_ok(
        "\
fn lit() HashMap<String, int>
  {\"a\": 1, \"b\": 2}
",
    );
    assert!(map.contains("std::collections::HashMap::from(["), "{map}");
    assert!(map.contains("String::from(\"a\")"), "{map}");

    let run = emit_ok(
        "\
fn run(cmd r String, args r Vec<String>) String!String
  exec(cmd, args)
",
    );
    assert!(run.contains("korr_exec("), "{run}");
}

#[test]
fn newline_string_is_escaped() {
    let rust = emit_ok(
        "\
fn nl() String
  \"\\n\"
",
    );
    assert!(rust.contains(r#"String::from("\n")"#), "{rust}");
}

#[test]
fn len_compare_parenthesizes_cast() {
    let rust = emit_ok(
        "\
fn short(xs r Vec<int>) bool
  xs.len()<2
",
    );
    assert!(rust.contains("(xs.len() as i32) < 2"), "{rust}");
}

#[test]
fn coalesce_fills_inferred_map_value() {
    emit_ok(
        "\
fn bump() int
  let mut counts = HashMap::new()
  let level = \"a\"
  let n = counts.get(level) ?? 0
  counts.insert(level, n+1)
  counts.len()
",
    );
}

#[test]
fn module_expr_ids_do_not_collide() {
    let main = "\
fn go(s r String) bool
  s.contains(\"x\")

mod pad
";
    let pad = "\
fn pad() int
  let a = 1
  let b = 2
  let c = 3
  let d = 4
  let e = 5
  a+b+c+d+e
";
    let units = emit_units(main, &[("pad", pad)]).expect("emit");
    let rust = units
        .iter()
        .map(|(_, src)| src.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        rust.contains(".contains(") && rust.contains(".as_str()"),
        "{rust}"
    );
}

#[test]
fn paren_type_is_grouping() {
    let rust = emit_ok(
        "\
fn f() (int)
  (1)
",
    );
    assert!(rust.contains("-> i32"), "{rust}");
    assert!(!rust.contains("-> (i32)"), "{rust}");
}

#[test]
fn bare_constructors_coalesce() {
    let rust = emit_ok(
        "\
fn from_none() int
  None ?? 1

fn from_some() int
  Some(1) ?? 0

fn from_ok() int
  Ok(2) ?? 0

fn from_err() int
  Err(\"no\") ?? 1

fn from_qualified() int
  Option::None ?? 4
",
    );
    assert!(rust.contains("unwrap_or_else(||"), "{rust}");
}

#[test]
fn map_literal_keys_are_strings() {
    let json = diagnostics_json(
        "\
fn bad() int
  let m = {1: 2}
  m.len()
",
    );
    assert!(json.contains("E_TYPE"), "{json}");
}

#[test]
fn qol_runtime() {
    run_emitted(
        "korr-qol-surface",
        "\
fn touch(path r String) int
  write_string(path, \"x\").unwrap_or(0)
  1

fn temp_path(name r String) String
  let root = env(\"KORR_TEST_TMP\").unwrap_or(\"\")
  \"{root}/{name}\"

fn some_one() Option<int>
  Some(1)

fn none_int() Option<int>
  None

fn ok_num() int!String
  Ok(4)

fn bad_num() int!String
  Err(\"no\")

fn triple() int
  let (a, b, c) = (1, 2, 3)
  a + b + c

fn pair() int
  let (a, b) = (4, 5)
  a + b

fn from_lit() int
  let m = {\"a\": 1, \"b\": 2}
  m.get(\"a\").unwrap_or(0) + m.get(\"missing\").unwrap_or(0) + m.len()

@test
fn tuples_and_map()
  assert(triple() == 6)
  assert(pair() == 9)
  assert(from_lit() == 3)

@test
fn lazy_some()
  let path = temp_path(\"lazy-some\")
  let n = some_one() ?? touch(path)
  assert(n == 1)
  assert(!exists(path))

@test
fn eager_none()
  let path = temp_path(\"lazy-none\")
  let n = none_int() ?? touch(path)
  assert(n == 1)
  assert(exists(path))

@test
fn lazy_ok()
  let path = temp_path(\"lazy-ok\")
  let n = ok_num() ?? touch(path)
  assert(n == 4)
  assert(!exists(path))

@test
fn eager_err()
  let path = temp_path(\"lazy-err\")
  let n = bad_num() ?? touch(path)
  assert(n == 1)
  assert(exists(path))

@test
fn bare_none_runs_right()
  let path = temp_path(\"bare-none\")
  let n = None ?? touch(path)
  assert(n == 1)
  assert(exists(path))

@test
fn bare_some_is_lazy()
  let path = temp_path(\"bare-some\")
  let n = Some(1) ?? touch(path)
  assert(n == 1)
  assert(!exists(path))

@test
fn bare_qualified_none()
  assert((Option::None ?? 4)==4)
  assert((Ok(2) ?? 0)==2)

@test
fn bare_err_runs_right()
  let path = temp_path(\"bare-err\")
  let n = Err(\"no\") ?? touch(path)
  assert(n == 1)
  assert(exists(path))

@test
fn exec_ok_and_err()
  let out = exec(\"rustc\", [\"--version\"]).unwrap_or(\"bad\")
  assert(out.len() > 0)
  match exec(\"rustc\", [\"--definitely-invalid-flag\"])
    Ok(_) => assert(false)
    Err(e) => assert(e.len() > 0)
  match exec(\"korr-test-command-that-does-not-exist\", [])
    Ok(_) => assert(false)
    Err(e) => assert(e.len() > 0)
",
    );
}
