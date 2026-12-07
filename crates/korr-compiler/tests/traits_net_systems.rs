use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use korr_compiler::{diagnostics_json, emit_rust, jit_tests, IdeSession};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn ok(src: &str) {
    let json = diagnostics_json(src);
    assert_eq!(json, r#"{"errors":[]}"#, "{json}\n{src}");
}

fn err_contains(src: &str, code: &str, needle: &str) {
    let json = diagnostics_json(src);
    assert!(json.contains(code), "expected {code} in {json}\n{src}");
    assert!(
        json.contains(needle),
        "expected {needle:?} in {json}\n{src}"
    );
}

fn run_rustc_test(name: &str, src: &str) -> String {
    ok(src);
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_tns_{name}_{id}"));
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

fn run_rustc_main(name: &str, src: &str) -> String {
    ok(src);
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_tns_main_{name}_{id}"));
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
        "{name} rustc failed\n--- rust ---\n{rs}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin_path).output().expect("run main_bin");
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
fn trait_impl_and_bounded_generics_execute() {
    let src = "\
pub trait Show
  fn show(self r) String

trait Scale
  fn scale(self w, factor r int)

struct Point
  x int
  y int

struct Label
  text String

impl Show for Point
  fn show(self r) String
    \"({self.x}, {self.y})\"

impl Scale for Point
  fn scale(self w, factor r int)
    self.x *= factor
    self.y *= factor

impl Show for Label
  fn show(self r) String
    \"{self.text}\"

impl Show for int
  fn show(self r) String
    to_string(self)

fn render<T: Show>(x r T) String
  x.show()

fn render_twice<T: Show + Scale>(x w T, factor r int) String
  x.scale(factor)
  x.show()

trait Tag
  fn tag(self r, prefix r String) String

impl Tag for Point
  fn tag(self r, prefix r String) String
    \"{prefix}:{self.x},{self.y}\"

fn render_nested<T: Show>(x r T) String
  render(x)

fn render_with_tag<T: Show + Tag>(x r T, p r String) String
  let a = render_nested(x)
  let b = x.tag(p)
  \"{a}|{b}\"

fn take_owned<T: Show>(x own T) String
  x.show()

@test
fn t_traits()
  let mut p = Point{x: 2, y: 3}
  assert_eq(render(p), \"(2, 3)\")
  assert_eq(render_with_tag(p, \"pt\"), \"(2, 3)|pt:2,3\")
  assert_eq(render_twice(p, 4), \"(8, 12)\")
  let l = Label{text: \"hi\"}
  assert_eq(render(l), \"hi\")
  assert_eq(take_owned(l), \"hi\")
  assert_eq(render(42), \"42\")
";
    let rs = run_rustc_test("traits_exec", src);
    assert!(rs.contains("pub trait Show"), "{rs}");
    assert!(rs.contains("impl Show for Point"), "{rs}");
    assert!(rs.contains("fn render<T: Show>(x: &T) -> String"), "{rs}");
    assert!(
        rs.contains("fn render_twice<T: Show + Scale>(x: &mut T, factor: i32) -> String"),
        "{rs}"
    );
    assert!(rs.contains("render(&p)"), "{rs}");
    assert!(rs.contains("render_twice(&mut p, 4)"), "{rs}");
    assert!(rs.contains("take_owned(l)"), "{rs}");
    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");

    let ide = IdeSession::from_source(src);
    let syms = ide.symbols();
    assert!(syms
        .iter()
        .any(|s| s.name == "Show" && s.kind == "interface"));
}

#[test]
fn trait_errors_missing_impl_and_signature_mismatch() {
    let missing_impl = "\
trait Show
  fn show(self r) String

struct Foo
  v int

fn render<T: Show>(x r T) String
  x.show()

fn check() String
  let f = Foo{v: 1}
  render(f)
";
    err_contains(missing_impl, "E_TYPE", "Foo does not implement Show");

    let missing_method = "\
trait Show
  fn show(self r) String
  fn tag(self r) int

struct Foo
  v int

impl Show for Foo
  fn show(self r) String
    \"ok\"
";
    err_contains(
        missing_method,
        "E_TYPE",
        "missing method tag in impl Show for Foo",
    );

    let bad_param_count = "\
trait Show
  fn show(self r) String

struct Foo
  v int

impl Show for Foo
  fn show(self r, extra r int) String
    \"ok\"
";
    err_contains(bad_param_count, "E_TYPE", "method show has 2 parameters");

    let bad_ret = "\
trait Show
  fn show(self r) String

struct Foo
  v int

impl Show for Foo
  fn show(self r) int
    self.v
";
    err_contains(bad_ret, "E_TYPE", "method show returns int");

    let undef_trait = "\
fn render<T: Nope>(x r T)
  let _ = x
";
    err_contains(undef_trait, "E_UNDEF", "undefined trait Nope");

    let unimpl_method_call = "\
trait Show
  fn show(self r) String

fn bad<T: Show>(x r T) String
  x.nope()
";
    err_contains(unimpl_method_call, "E_UNDEF", "no method nope");
}

#[test]
fn networking_tcp_echo_http_get_and_channels_execute() {
    let src = "\
fn serve_echo(listener own TcpListener) int!Error
  let conn = listener.accept()?
  let peer = conn.peer_addr()?
  assert(peer.len() > 0)
  let line1 = conn.read_line()?
  let _ = conn.write(\"{line1}\\n\")?
  let rest = conn.read_all()?
  assert_eq(rest, \"tail\")
  Ok(0)

fn serve_http(listener own TcpListener) int!Error
  let conn = listener.accept()?
  let req = conn.read_line()?
  assert(req.starts_with(\"GET /hello HTTP/1.1\"))
  loop
    let hdr = conn.read_line()?
    if hdr.is_empty()
      break
  let _ = conn.write(\"HTTP/1.1 200 OK\\nContent-Length: 11\\nConnection: close\\n\\nhello world\")?
  Ok(0)

fn run_echo_client(addr r String) int!Error
  let client = tcp_connect(addr)?
  let _ = client.write(\"ping\\ntail\")?
  let got = client.read_line()?
  assert_eq(got, \"ping\")
  Ok(0)

fn main() int!Error
  let echo_ln = tcp_listen(\"127.0.0.1:0\")?
  let echo_addr = echo_ln.local_addr()?
  let echo_h = spawn(move || serve_echo(echo_ln))
  let _ = run_echo_client(echo_addr)?
  let r_echo = echo_h.join()?
  assert_eq(r_echo, 0)

  let http_ln = tcp_listen(\"127.0.0.1:0\")?
  let http_addr = http_ln.local_addr()?
  let http_h = spawn(move || serve_http(http_ln))
  let body = http_get(\"http://{http_addr}/hello\")?
  assert_eq(body, \"hello world\")
  let r_http = http_h.join()?
  assert_eq(r_http, 0)

  let (tx, rx) = channel<int>()
  assert(rx.try_recv().is_none())
  assert(rx.recv_timeout(10).is_none())
  assert(tx.send(101))
  assert_eq(rx.try_recv().unwrap_or(0), 101)
  assert(tx.send(202))
  assert_eq(rx.recv_timeout(10).unwrap_or(0), 202)
  Ok(0)
";
    let rs = run_rustc_main("net_main", src);
    assert!(rs.contains("pub struct KorrTcpListener"), "{rs}");
    assert!(rs.contains("pub struct KorrTcpStream"), "{rs}");
    assert!(rs.contains("korr_tcp_listen"), "{rs}");
    assert!(rs.contains("korr_tcp_connect"), "{rs}");
    assert!(rs.contains("korr_http_get"), "{rs}");
    assert!(rs.contains(".try_recv().ok()"), "{rs}");
    assert!(rs.contains(".recv_timeout("), "{rs}");
    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");
}

#[test]
fn systems_repr_c_unsafe_and_fixed_arrays_execute() {
    let src = "\
@repr(C)
struct Header
  magic int
  flags int
  data [int; 4]

fn sum_arr(a r [int; 4]) int
  let mut total = 0
  for i in 0..a.len()
    total += a[i]
  total

fn bump_first(a w [int; 4], delta r int)
  a[0] += delta

fn make_zeros() [int; 4]
  [0; 4]

fn unsafe_tail() int
  unsafe
    100

@test
fn t_systems()
  let h = Header{magic: 7, flags: 1, data: [1, 2, 3, 4]}
  assert_eq(h.magic, 7)
  assert_eq(h.data.len(), 4)
  assert_eq(sum_arr(h.data), 10)

  let mut arr = make_zeros()
  assert_eq(arr.len(), 4)
  arr[1] = 5
  arr[2] = 6
  bump_first(arr, 3)
  assert_eq(arr[0], 3)
  assert_eq(sum_arr(arr), 14)

  arr = [10, 20, 30, 40]
  assert_eq(sum_arr(arr), 100)

  let mut val = 0
  unsafe
    val = 99
  assert_eq(val, 99)
  assert_eq(unsafe_tail(), 100)
";
    let rs = run_rustc_test("systems_exec", src);
    assert!(rs.contains("#[repr(C)]"), "{rs}");
    assert!(rs.contains("[i32; 4]"), "{rs}");
    assert!(rs.contains("[0; 4]"), "{rs}");
    assert!(rs.contains("[1, 2, 3, 4]"), "{rs}");
    assert!(rs.contains("unsafe {"), "{rs}");
    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");
}

#[test]
fn fixed_array_errors_and_repr_c_parse_error() {
    let bad_len = "\
fn bad() [int; 4]
  [1, 2]
";
    err_contains(bad_len, "E_TYPE", "expected array of length 4, found 2");

    let bad_repeat_len = "\
fn bad() [int; 4]
  [0; 2]
";
    err_contains(bad_repeat_len, "E_TYPE", "expected array length 4, found 2");

    let bad_repr_target = "\
@repr(C)
fn not_a_struct() int
  1
";
    err_contains(bad_repr_target, "E_PARSE", "expected struct after @repr(C)");
}
