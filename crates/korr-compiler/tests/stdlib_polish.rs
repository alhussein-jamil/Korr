use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use korr_compiler::{diagnostics_json, emit_rust, jit_tests};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn run_tier2(src: &str) -> String {
    let rs = emit_rust(src).expect("emit");
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("korr-stdlib-polish-{}-{id}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let rs_path = dir.join("main.rs");
    let bin = dir.join("prog");
    fs::write(&rs_path, &rs).unwrap();
    let out = Command::new("rustc")
        .args(["--edition", "2021", "-A", "warnings", "-o"])
        .arg(&bin)
        .arg(&rs_path)
        .output()
        .expect("rustc");
    assert!(
        out.status.success(),
        "rustc failed:\n{}\n--- generated ---\n{rs}",
        String::from_utf8_lossy(&out.stderr)
    );
    let run = Command::new(&bin).output().expect("run");
    let _ = fs::remove_dir_all(&dir);
    assert!(
        run.status.success(),
        "binary failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8_lossy(&run.stdout).into_owned()
}

#[test]
fn loop_runs_in_tier1_jit_and_tier2() {
    let src = "\
fn sum_evens(limit r int) int
  let mut i = 0
  let mut acc = 0
  loop
    i += 1
    if i > limit
      break
    if i % 2 != 0
      continue
    acc += i
  acc

@test
fn test_loop_jit()
  assert(sum_evens(10) == 30)

fn main()
  print(sum_evens(10))
";
    jit_tests(src).expect("jit_tests should run loop in Tier 1");

    let out = run_tier2(src);
    assert_eq!(out.trim(), "30");
}

#[test]
fn llm_parse_fix_hints_for_arrow_and_braces() {
    let arrow = "fn add(a r int, b r int) -> int\n  a + b\n";
    let json = diagnostics_json(arrow);
    assert!(json.contains("\"fix\":\"omit ->\""), "got: {json}");

    let brace_fn = "fn main() {\n  print(1)\n}\n";
    let json = diagnostics_json(brace_fn);
    assert!(
        json.contains("\"fix\":\"use 2-space indent, no braces\""),
        "got: {json}"
    );

    let brace_if = "fn main()\n  if true {\n    print(1)\n  }\n";
    let json = diagnostics_json(brace_if);
    assert!(
        json.contains("\"fix\":\"use 2-space indent, no braces\""),
        "got: {json}"
    );
}

#[test]
fn stdlib_string_vec_result_float_and_os() {
    let src = "\
fn parse_pos(s r String) int!String
  let n = s.parse_int()?
  if n < 0
    return Err(\"neg\")
  Ok(n)

fn main()
  // Result is_ok / is_err
  let ok_r = parse_pos(\"42\")
  let err_r = parse_pos(\"-1\")
  assert(ok_r.is_ok())
  assert(!ok_r.is_err())
  assert(err_r.is_err())
  assert(!err_r.is_ok())

  // String slice / index_of / repeat / bytes
  let s = \"hello world\"
  assert(s.slice(0, 5) == \"hello\")
  assert(s.slice(6, 99) == \"world\")
  assert(s.slice(5, 2) == \"\")
  assert((s.index_of(\"world\") ?? -1) == 6)
  assert((s.index_of(\"nope\") ?? -1) == -1)
  assert(\"ab\".repeat(3) == \"ababab\")
  assert(\"ab\".repeat(0) == \"\")
  let bs = \"hi\".bytes()
  assert(bs.len() == 2)

  // Vec first / last / slice / clear
  let mut v = [10, 20, 30, 40]
  assert((v.first() ?? 0) == 10)
  assert((v.last() ?? 0) == 40)
  let sub = v.slice(1, 3)
  assert(sub.len() == 2)
  assert(sub[0] == 20)
  assert(sub[1] == 30)
  assert(v.slice(3, 1).len() == 0)
  v.clear()
  assert(v.is_empty())
  assert((v.first() ?? -1) == -1)

  // Float math
  assert(9.0.sqrt() == 3.0)
  assert(3.7.floor() == 3.0)
  assert(3.2.ceil() == 4.0)
  assert(3.6.round() == 4.0)

  // OS prelude: cwd, sleep_ms, write_string, remove_file
  let dir = cwd() ?? \"\"
  assert(dir.len() > 0)
  let t0 = time_ms()
  sleep_ms(5)
  let t1 = time_ms()
  assert(t1 >= t0)

  let tmp = \"{dir}/.korr_stdlib_polish_tmp.txt\"
  let w = write_string(tmp, \"ok\")
  assert(w.is_ok())
  assert(exists(tmp))
  let rm = remove_file(tmp)
  assert(rm.is_ok())
  assert(!exists(tmp))
  print(\"all_ok\")
";
    let out = run_tier2(src);
    assert_eq!(out.trim(), "all_ok");
}
