use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use korr_compiler::{diagnostics_json, emit_rust, jit_tests};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn ok(src: &str) {
    let json = diagnostics_json(src);
    assert_eq!(json, r#"{"errors":[]}"#, "{json}\n{src}");
}

fn compile_and_run_bin(name: &str, src: &str) -> String {
    ok(src);
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("korr_ergonomics_{name}_{id}"));
    fs::create_dir_all(&dir).expect("mkdir");
    let rs_path = dir.join("main.rs");
    let bin_path = dir.join("app");
    fs::write(&rs_path, &rs).expect("write rs");
    let compile = Command::new("rustc")
        .args(["--edition", "2021"])
        .arg(&rs_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("invoke rustc");
    assert!(
        compile.status.success(),
        "rustc failed for {name}:\n--- rust ---\n{rs}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin_path).output().expect("run binary");
    let _ = fs::remove_dir_all(&dir);
    assert!(
        run.status.success(),
        "binary failed for {name} (exit {:?}):\n--- stdout ---\n{}\n--- stderr ---\n{}",
        run.status.code(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8(run.stdout).expect("utf8 stdout")
}

fn compile_and_run_tests(name: &str, src: &str) {
    ok(src);
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("korr_ergonomics_test_{name}_{id}"));
    fs::create_dir_all(&dir).expect("mkdir");
    let rs_path = dir.join("lib.rs");
    let bin_path = dir.join("tests");
    fs::write(&rs_path, &rs).expect("write rs");
    let compile = Command::new("rustc")
        .args(["--edition", "2021", "--test"])
        .arg(&rs_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("invoke rustc --test");
    assert!(
        compile.status.success(),
        "rustc --test failed for {name}:\n--- rust ---\n{rs}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin_path).output().expect("run tests");
    let _ = fs::remove_dir_all(&dir);
    assert!(
        run.status.success(),
        "test binary failed for {name}:\n--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn const_top_level_and_block() {
    let src = "\
const DOUBLE = BASE * 2
const BASE int = 21
pub const PI float = 3.14159
const GREETING = \"hi\"
const FLAG = true

mod cfg
  pub const PORT int = 8080
  pub const HOST = \"127.0.0.1\"

use cfg::PORT
use cfg::HOST

fn main()
  const LOCAL_N = 8
  const LOCAL_MSG = \"local\"
  assert_eq(DOUBLE, 42)
  assert_eq(BASE, 21)
  assert(PI > 3.14)
  assert(FLAG)
  assert_eq(PORT, 8080)
  assert_eq(cfg::PORT, 8080)
  println(GREETING)
  println(GREETING)
  println(HOST)
  println(cfg::HOST)
  println(LOCAL_MSG)
  println(LOCAL_MSG)
  println(LOCAL_N + DOUBLE)
";
    let rs = emit_rust(src).expect("emit");
    assert!(rs.contains("const BASE: i32 = 21;"), "{rs}");
    assert!(rs.contains("pub const PI: f64 = 3.14159"), "{rs}");
    assert!(rs.contains("const LOCAL_N: i32 = 8;"), "{rs}");
    let out = compile_and_run_bin("const_all", src);
    assert_eq!(out, "hi\nhi\n127.0.0.1\n127.0.0.1\nlocal\nlocal\n50\n");

    let jit_src = "\
const K = 10
@test
fn t()
  assert_eq(K, 10)
";
    assert_eq!(jit_tests(jit_src), Ok(()));

    let fallback_src = "\
const S = \"hi\"
@test
fn t()
  assert_eq(S, \"hi\")
";
    assert_eq!(jit_tests(fallback_src), Err("JIT_FALLBACK".into()));
    compile_and_run_tests("const_jit_fallback", fallback_src);
}

#[test]
fn const_errors() {
    let assign_top = "\
const MAX = 10
fn main()
  MAX = 20
";
    let d1 = diagnostics_json(assign_top);
    assert!(d1.contains("E_MODE") && d1.contains("constant"), "{d1}");

    let assign_local = "\
fn main()
  const X = 5
  X = 6
";
    let d2 = diagnostics_json(assign_local);
    assert!(d2.contains("E_MODE") && d2.contains("constant"), "{d2}");

    let bad_ty = "\
const X int = \"nope\"
";
    let d3 = diagnostics_json(bad_ty);
    assert!(d3.contains("E_TYPE"), "{d3}");

    let cycle = "\
const A = B
const B = A
";
    let d4 = diagnostics_json(cycle);
    assert!(d4.contains("E_TYPE") && d4.contains("cyclic"), "{d4}");
}

#[test]
fn pub_visibility_and_backwards_compat() {
    let src = "\
pub mod math
  pub const FACTOR = 3
  pub struct Pair
    a int
    b int
  pub enum Tag
    One
    Two(int)
  pub fn scale(x r int) int
    helper(x) * FACTOR
  fn helper(x r int) int
    x + 1

mod legacy
  fn ping() int
    99

pub fn top_entry() int
  let p = math::Pair{a: 1, b: 2}
  let t = math::Tag::Two(p.a + p.b)
  let v = match t
    One => 0
    Two(n) => n
  math::scale(v) + legacy::ping()

fn main()
  assert_eq(top_entry(), 111)
  println(top_entry())
";
    let rs = emit_rust(src).expect("emit");
    assert!(rs.contains("pub mod math {"), "{rs}");
    assert!(rs.contains("pub const FACTOR: i32 = 3;"), "{rs}");
    assert!(rs.contains("pub fn scale("), "{rs}");
    assert!(rs.contains("pub fn top_entry("), "{rs}");
    assert!(rs.contains("\nmod legacy {"), "{rs}");
    let out = compile_and_run_bin("pub_vis", src);
    assert_eq!(out, "111\n");

    let priv_fn = "\
mod m
  pub fn ok() int
    1
  fn secret() int
    2
fn main()
  m::secret()
";
    let d1 = diagnostics_json(priv_fn);
    assert!(d1.contains("E_MODE") && d1.contains("private"), "{d1}");

    let priv_const = "\
mod m
  pub fn ok() int
    1
  const HIDDEN = 7
use m::HIDDEN
";
    let d2 = diagnostics_json(priv_const);
    assert!(d2.contains("E_MODE") && d2.contains("private"), "{d2}");

    let priv_struct = "\
mod m
  pub fn ok() int
    1
  struct Secret
    x int
fn main()
  let s = m::Secret{x: 1}
";
    let d3 = diagnostics_json(priv_struct);
    assert!(d3.contains("E_MODE") && d3.contains("private"), "{d3}");
}

#[test]
fn defer_lifo_early_return_try_and_side_effects() {
    let src = "\
fn may_fail(fail r bool) int!String
  defer println(\"inner-1\")
  defer println(\"inner-2\")
  if fail
    return Err(\"boom\")
  Ok(7)

fn outer(fail r bool) int!String
  defer println(\"outer-1\")
  if true
    defer println(\"nested\")
  defer println(\"outer-2\")
  let v = may_fail(fail)?
  if v == 7
    defer println(\"early\")
    return Ok(v + 1)
  Ok(v)

fn main() int!Error
  let a = outer(false)
  assert(a.is_ok())
  let b = outer(true)
  assert(b.is_err())
  let path = \"korr_defer_test_tmp.txt\"
  write_string(path, \"ok\")?
  if true
    defer remove_file(path)
    assert(exists(path))
  assert(!exists(path))
  let (tx, rx) = channel()
  if true
    defer tx.send(42)
  let got = rx.recv()
  assert(got.is_some())
  assert_eq(got ?? 0, 42)
  println(\"done\")
  Ok(0)
";
    let out = compile_and_run_bin("defer_all", src);
    assert_eq!(
        out,
        "\
nested
inner-2
inner-1
early
outer-2
outer-1
nested
inner-2
inner-1
outer-2
outer-1
done
"
    );

    let jit_src = "\
@test
fn t()
  defer eprintln(\"x\")
";
    assert_eq!(jit_tests(jit_src), Err("JIT_FALLBACK".into()));
}

#[test]
fn default_and_named_arguments() {
    let src = "\
fn serve(host r String = \"127.0.0.1\", port r int = 8080) String
  \"{host}:{port}\"

fn connect(host r String, port r int = 443, tls r bool = true) String
  \"{host}:{port}:{tls}\"

struct Formatter
  prefix String

impl Formatter
  fn fmt(self r, text r String = \"empty\", times r int = 1) String
    \"{self.prefix}{text}x{times}\"

fn tag<T>(val own T, label own String = \"item\") (T, String)
  (val, label)

fn main()
  println(serve())
  println(serve(\"0.0.0.0\"))
  println(serve(port: 9090))
  println(serve(\"0.0.0.0\", port: 3000))
  println(serve(port: 4000, host: \"localhost\"))
  println(connect(\"example.com\"))
  println(connect(\"example.com\", tls: false))
  let f = Formatter{prefix: \"> \"}
  println(f.fmt())
  println(f.fmt(times: 3, text: \"hi\"))
  let (v, lbl) = tag(9, label: \"num\")
  assert_eq(v, 9)
  println(lbl)
";
    let jit_src = "\
fn add_def(a r int = 5, b r int = 10) int
  a + b

@test
fn jit_defaults_and_named()
  assert(add_def() == 15)
  assert(add_def(b: 20) == 25)
  assert(add_def(3, b: 4) == 7)
  assert(add_def(b: 2, a: 1) == 3)
";
    jit_tests(jit_src).expect("jit_tests should run defaults/named args directly");
    let out = compile_and_run_bin("defaults_named", src);
    assert_eq!(
        out,
        "\
127.0.0.1:8080
0.0.0.0:8080
127.0.0.1:9090
0.0.0.0:3000
localhost:4000
example.com:443:true
example.com:443:false
> emptyx1
> hix3
num
"
    );
}

#[test]
fn default_and_named_argument_errors() {
    let unknown = "\
fn f(a r int = 1) int
  a
fn main()
  f(b: 2)
";
    let d1 = diagnostics_json(unknown);
    assert!(
        d1.contains("E_TYPE") && d1.contains("unknown argument b"),
        "{d1}"
    );

    let dup = "\
fn f(a r int = 1, b r int = 2) int
  a + b
fn main()
  f(1, a: 3)
";
    let d2 = diagnostics_json(dup);
    assert!(
        d2.contains("E_TYPE") && d2.contains("duplicate argument a"),
        "{d2}"
    );

    let missing = "\
fn f(a r int, b r int = 2) int
  a + b
fn main()
  f(b: 3)
";
    let d3 = diagnostics_json(missing);
    assert!(
        d3.contains("E_TYPE") && d3.contains("missing required argument a"),
        "{d3}"
    );

    let pos_after_named = "\
fn f(a r int = 1, b r int = 2) int
  a + b
fn main()
  f(a: 1, 2)
";
    let d4 = diagnostics_json(pos_after_named);
    assert!(
        d4.contains("E_TYPE") && d4.contains("positional argument after named"),
        "{d4}"
    );

    let bad_default = "\
fn f(a r int = \"bad\") int
  a
";
    let d5 = diagnostics_json(bad_default);
    assert!(d5.contains("E_TYPE"), "{d5}");

    let mut_default = "\
fn f(a w int = 1)
  a = 2
";
    let d6 = diagnostics_json(mut_default);
    assert!(d6.contains("E_MODE"), "{d6}");
}

#[test]
fn elif_chain_selects_each_branch() {
    let src = "\
fn label(n r int) String
  if n<0
    return \"negative\"
  elif n==0
    return \"zero\"
  elif n<10
    return \"small\"
  else
    return \"large\"

fn expression_label(n r int) String
  return if n==0
    \"zero\"
  elif n<0
    \"negative\"
  else
    \"nonzero\"

fn main()
  println(label(-1))
  println(label(0))
  println(label(7))
  println(label(10))
  println(expression_label(0))
";
    let out = compile_and_run_bin("elif_chain", src);
    assert_eq!(out, "negative\nzero\nsmall\nlarge\nzero\n");
}

#[test]
fn try_auto_coerce_to_error() {
    let src = "\
struct Detail
  line int

enum ParseErr
  Empty
  BadAt(Detail)

struct DbErr
  code int
  msg String

fn step_enum(fail r bool) int!ParseErr
  if fail
    return Err(ParseErr::BadAt(Detail{line: 12}))
  Ok(10)

fn step_struct(fail r bool) int!DbErr
  if fail
    return Err(DbErr{code: 500, msg: \"down\"})
  Ok(20)

fn step_int(fail r bool) int!int
  if fail
    return Err(404)
  Ok(30)

fn step_str(fail r bool) int!String
  if fail
    return Err(\"raw message\")
  Ok(40)

fn pipeline(mode r int) int!Error
  if mode == 1
    let a = step_enum(true)?
    return Ok(a)
  if mode == 2
    let b = step_struct(true)?
    return Ok(b)
  if mode == 3
    let c = step_int(true)?
    return Ok(c)
  if mode == 4
    let d = step_str(true)?
    return Ok(d)
  let total = step_enum(false)? + step_struct(false)? + step_int(false)? + step_str(false)?
  Ok(total)

fn main()
  match pipeline(0)
    Ok(v) => println(v)
    Err(e) => println(e)
  match pipeline(1)
    Ok(_) => println(\"unexpected\")
    Err(e) => println(e)
  match pipeline(2)
    Ok(_) => println(\"unexpected\")
    Err(e) => println(e)
  match pipeline(3)
    Ok(_) => println(\"unexpected\")
    Err(e) => println(e)
  match pipeline(4)
    Ok(_) => println(\"unexpected\")
    Err(e) => println(e)
";
    let rs = emit_rust(src).expect("emit");
    assert!(rs.contains("Debug"), "{rs}");
    assert!(rs.contains(".map_err(|e| format!(\"{e:?}\"))?"), "{rs}");
    let out = compile_and_run_bin("try_coerce", src);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 5, "{out}");
    assert_eq!(lines[0], "100");
    assert!(
        lines[1].contains("BadAt") && lines[1].contains("12"),
        "{out}"
    );
    assert!(
        lines[2].contains("DbErr") && lines[2].contains("500") && lines[2].contains("down"),
        "{out}"
    );
    assert_eq!(lines[3], "404");
    assert_eq!(lines[4], "raw message");

    let mismatch = "\
enum A
  X
enum B
  Y
fn helper() int!A
  Err(A::X)
fn caller() int!B
  let v = helper()?
  Ok(v)
";
    let d = diagnostics_json(mismatch);
    assert!(d.contains("E_TYPE"), "{d}");
}
