use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use korr_compiler::{diagnostics_json, emit_rust, jit_tests};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn ok(src: &str) {
    let json = diagnostics_json(src);
    assert_eq!(json, r#"{"errors":[]}"#, "{json}\n{src}");
}

fn err_contains(src: &str, code: &str) {
    let json = diagnostics_json(src);
    assert!(json.contains(code), "expected {code} in {json}\n{src}");
}

fn run_rustc_test(name: &str, src: &str) -> String {
    ok(src);
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_rpf_{name}_{id}"));
    fs::create_dir_all(&dir).expect("mkdir");
    let rs_path = dir.join("test.rs");
    let bin_path = dir.join("test_bin");
    fs::write(&rs_path, &rs).expect("write rs");
    let compile = Command::new("rustc")
        .args(["--edition", "2021", "--test"])
        .arg(&rs_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("rustc");
    assert!(
        compile.status.success(),
        "{name} rustc failed\n--- rust ---\n{rs}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin_path).output().expect("run test_bin");
    assert!(
        run.status.success(),
        "{name} execution failed\n--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
    rs
}

#[test]
fn typed_error_union_lift_err_and_match() {
    let src = "\
struct IoErr
  msg String

struct ParseErr
  line int

struct OtherErr
  code int

fn read_num(flag r int) int!IoErr
  if flag == 1
    return Err(IoErr{msg: \"disk\"})
  Ok(10)

fn parse_num(flag r int) int!ParseErr
  if flag == 2
    return Err(ParseErr{line: 7})
  Ok(32)

fn combine(a r int, b r int) int!(ParseErr | IoErr)
  if a < 0
    return Err(IoErr{msg: \"neg\"})
  let x = read_num(a)?
  let y = parse_num(b)?
  Ok(x + y)

fn handle_union(u own (IoErr | ParseErr)) String
  match u
    IoErr(e) => \"io:\" + e.msg
    ParseErr(e) => \"parse:{e.line}\"

fn outer_sub(a r int, b r int) int!(IoErr | OtherErr | ParseErr)
  let x = combine(a, b)?
  Ok(x)

@test
fn t_union()
  assert_eq(combine(0, 0).unwrap_or(-1), 42)
  match combine(1, 0)
    Ok(_) => assert(false)
    Err(IoErr(e)) => assert_eq(e.msg, \"disk\")
    Err(ParseErr(_)) => assert(false)
  match combine(0, 2)
    Ok(_) => assert(false)
    Err(IoErr(_)) => assert(false)
    Err(ParseErr(e)) => assert_eq(e.line, 7)
  match combine(-1, 0)
    Ok(_) => assert(false)
    Err(e) => assert_eq(handle_union(e), \"io:neg\")
  assert_eq(outer_sub(0, 0).unwrap_or(-1), 42)
";
    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");
    let rs = run_rustc_test("error_union", src);
    assert!(rs.contains("enum KorrUnion_IoErr_ParseErr"), "{rs}");
    assert!(
        rs.contains(".map_err(KorrUnion_IoErr_ParseErr::IoErr)?"),
        "{rs}"
    );
    assert!(
        rs.contains(".map_err(KorrUnion_IoErr_ParseErr::ParseErr)?"),
        "{rs}"
    );
    assert!(rs.contains("Err(KorrUnion_IoErr_ParseErr::IoErr("), "{rs}");
    assert!(rs.contains("KorrUnion_IoErr_ParseErr::IoErr(e) =>"), "{rs}");
}

#[test]
fn typed_error_union_rejects_unlisted_error() {
    let bad = "\
struct IoErr
  msg String

struct ParseErr
  line int

struct OtherErr
  code int

fn fail_other() int!OtherErr
  Err(OtherErr{code: 99})

fn combine() int!(IoErr | ParseErr)
  let x = fail_other()?
  Ok(x)
";
    err_contains(bad, "E_TYPE");
}

#[test]
fn colorless_select_channels_and_timeout() {
    let src = "\
@test
fn t_select()
  let timeout = 20
  let (tx1, rx1) = channel<int>()
  let (tx2, rx2) = channel<String>()

  tx1.send(11)
  let mut got = 0
  select
    v = rx1.recv() =>
      got = v
    s = rx2.recv() =>
      got = s.len()
    timeout(timeout) =>
      got = -1
  assert_eq(got, 11)

  tx2.send(\"hello\")
  let mut msg = \"\"
  select
    v = rx1.recv() =>
      msg = \"{v}\"
    s = rx2.recv() =>
      msg = s
    timeout(20) =>
      msg = \"timeout\"
  assert_eq(msg, \"hello\")

  let mut timed_out = false
  select
    v = rx1.recv() =>
      let _ = v
    s = rx2.recv() =>
      let _ = s
    timeout(20) =>
      timed_out = true
  assert(timed_out)
";
    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");
    let rs = run_rustc_test("select", src);
    assert!(rs.contains("std::time::Instant::now()"), "{rs}");
    assert!(rs.contains(".try_recv()"), "{rs}");
}

#[test]
fn http_post_against_local_listener() {
    let src = "\
fn serve_post(listener own TcpListener) String!Error
  let stream = listener.accept()?
  let req = stream.read_all()?
  let _ = stream.write(\"HTTP/1.1 200 OK\\nContent-Length: 4\\nConnection: close\\n\\npong\")?
  Ok(req)

fn main() int!Error
  let listener = tcp_listen(\"127.0.0.1:0\")?
  let addr = listener.local_addr()?
  let h = spawn(move || serve_post(listener))
  let body = http_post(\"http://{addr}/submit\", \"hello-body\")?
  assert_eq(body, \"pong\")
  let full_req = h.join()?
  assert(full_req.starts_with(\"POST /submit HTTP/1.1\"))
  assert(full_req.contains(\"Content-Length: 10\"))
  assert(full_req.ends_with(\"hello-body\"))
  Ok(0)
";
    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");
    ok(src);
    let rs = emit_rust(src).expect("emit");
    assert!(rs.contains("korr_http_post("), "{rs}");
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_rpf_http_{id}"));
    fs::create_dir_all(&dir).expect("mkdir");
    let rs_path = dir.join("main.rs");
    let bin_path = dir.join("main_bin");
    fs::write(&rs_path, &rs).expect("write rs");
    let compile = Command::new("rustc")
        .args(["--edition", "2021"])
        .arg(&rs_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("rustc");
    assert!(
        compile.status.success(),
        "http_post rustc failed\n--- rust ---\n{rs}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin_path).output().expect("run main_bin");
    assert!(
        run.status.success(),
        "http_post execution failed\n--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn qualified_and_bare_extern_rust_calls() {
    let src = "\
extern \"Rust\"
  fn std::env::var(key own String) String!String

@test
fn t_qualified_extern_rust()
  let a = std::env::var(\"PATH\")
  let b = var(\"PATH\")
  assert(a.is_ok())
  assert(b.is_ok())
";
    let rs = run_rustc_test("qualified_extern", src);
    assert!(rs.contains("std::env::var(key)"), "{rs}");

    let addlib_src = "\
extern \"Rust\"
  fn addlib::add_ten(x r int) int

fn use_both(n r int) int
  addlib::add_ten(n) + add_ten(n)
";
    ok(addlib_src);
    let addlib_rs = emit_rust(addlib_src).expect("emit");
    assert!(addlib_rs.contains("addlib::add_ten(x)"), "{addlib_rs}");
    assert!(
        addlib_rs.contains("i32::wrapping_add(add_ten(n), add_ten(n))"),
        "{addlib_rs}"
    );
}

#[test]
fn zero_copy_r_view_lowering() {
    let src = "\
trait Tag
  fn tag(self r, prefix r String) String

struct Boxed
  name String

impl Tag for Boxed
  fn tag(self r, prefix r String) String
    \"{prefix}:{self.name}\"

impl Boxed
  fn matches(self r, s r String, xs r Vec<int>) bool
    self.name == s && xs.len() > 0

fn count(s r String, xs r Vec<int>) int
  s.len() + xs.len()

fn forward(s r String, xs r Vec<int>) int
  let b = Boxed{name: \"ok\"}
  let other = \"ok\"
  let _ = b.tag(s)
  let _ = b.matches(s, xs)
  assert_eq(s, \"ok\")
  assert_eq(xs, [1, 2])
  let mut m = HashMap::new()
  m.insert(\"ok\", 9)
  assert_eq(m.get(s).unwrap_or(0), 9)
  let words = [\"ok\", \"no\"]
  assert(words.contains(s))
  let sub_s = s.slice(0, 1)
  assert_eq(sub_s, \"o\")
  let sub_xs = xs.slice(0, 1)
  assert_eq(sub_xs, [1])
  if s == \"ok\" && s == other && xs == [1, 2] && s.contains(\"o\")
    return count(s, xs)
  0

@test
fn t_views()
  let s = \"ok\"
  let xs = [1, 2]
  assert_eq(forward(s, xs), 4)
  assert_eq(count(s, xs), 4)
  let b = Boxed{name: \"ok\"}
  assert(b.matches(s, xs))
";
    let rs = run_rustc_test("zero_copy_views", src);
    assert!(rs.contains("fn count(s: &str, xs: &[i32]) -> i32"), "{rs}");
    assert!(
        rs.contains("fn matches(&self, s: &str, xs: &[i32]) -> bool"),
        "{rs}"
    );
    assert!(rs.contains("count(s, xs)"), "{rs}");
    assert!(!rs.contains("fn count(s: &String"), "{rs}");
    assert!(!rs.contains("xs: &Vec<i32>"), "{rs}");
}
