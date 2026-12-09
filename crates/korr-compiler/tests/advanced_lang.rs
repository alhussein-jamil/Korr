use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use korr_compiler::{diagnostics_json, diagnostics_project, emit_rust, emit_units, jit_tests};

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

fn run_rustc_main(name: &str, src: &str) -> String {
    ok(src);
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_adv_main_{name}_{id}"));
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
    let stdout = String::from_utf8_lossy(&run.stdout).to_string();
    let _ = fs::remove_dir_all(&dir);
    stdout
}

fn run_rustc_units(name: &str, entry: &str, files: &[(&str, &str)]) -> String {
    let diag = diagnostics_project(entry, files);
    assert_eq!(diag, r#"{"errors":[]}"#, "{diag}");
    let units = emit_units(entry, files).unwrap_or_else(|e| panic!("{name} emit_units: {e}"));
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_adv_units_{name}_{id}"));
    fs::create_dir_all(&dir).expect("mkdir");
    for (rel, content) in &units {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("mkdir parent");
        }
        fs::write(&path, content).expect("write unit");
    }
    let bin_path = dir.join("proj_bin");
    let compile = Command::new("rustc")
        .args(["--edition", "2021"])
        .arg(dir.join("main.rs"))
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("rustc");
    assert!(
        compile.status.success(),
        "{name} rustc failed\n--- units ---\n{units:#?}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&bin_path).output().expect("run proj_bin");
    assert!(
        run.status.success(),
        "{name} execution failed\n--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8_lossy(&run.stdout).to_string();
    let _ = fs::remove_dir_all(&dir);
    stdout
}

#[test]
fn imports_follow_checker_scope_and_const_lowering() {
    let source = "\
mod values
  pub const LABEL String = \"root\"
  pub fn number() int
    42
mod outer
  pub mod local
    pub fn number() int
      7
  pub mod nested
    use values::LABEL
    use local::number
    pub fn show()
      print(LABEL)
      print(number())
  use local::number
  pub fn show()
    print(number())
    nested::show()
fn main()
  outer::show()
";
    assert_eq!(run_rustc_main("scope_imports", source), "7\nroot\n7\n");
}

#[test]
fn nested_module_directories_compile_and_execute() {
    let entry = "\
mod net
use net::tcp::port
fn main()
  println(net::tcp::port())
  println(port())
  println(net::tcp::tls::version())
";
    let net_mod = "\
pub mod tcp
use tcp::port
pub fn default_port() int
  port()
";
    let net_tcp = "\
pub mod tls
pub fn port() int
  8443
";
    let net_tcp_tls = "\
pub fn version() int
  13
";
    let out = run_rustc_units(
        "nested_mods",
        entry,
        &[
            ("net", net_mod),
            ("net/tcp", net_tcp),
            ("net/tcp/tls", net_tcp_tls),
        ],
    );
    assert_eq!(out, "8443\n8443\n13\n");

    // Fallback: when "net/tcp" is absent, loader falls back to "tcp".
    let fallback_out = run_rustc_units(
        "nested_fallback",
        "mod net\nfn main()\n  println(net::tcp::port())\n",
        &[
            ("net", "pub mod tcp\n"),
            ("tcp", "pub fn port() int\n  80\n"),
        ],
    );
    assert_eq!(fallback_out, "80\n");

    // Single-file inline nested modules also emit cleanly.
    let inline = "\
pub mod net
  pub mod tcp
    pub fn port() int
      9000
fn main()
  println(net::tcp::port())
";
    let rs = emit_rust(inline).expect("emit inline");
    assert!(rs.contains("pub mod net {"), "{rs}");
    assert!(rs.contains("pub mod tcp {"), "{rs}");
    assert_eq!(run_rustc_main("inline_nested", inline), "9000\n");
}

#[test]
fn rich_match_patterns_and_exhaustiveness() {
    let src = "\
enum Color
  Red
  Green
  Blue

enum Msg
  Num(int)
  Pair(int, int)

struct Point
  x int
  y int

struct Labeled
  label String
  val int

fn classify(n r int) String
  match n
    -5..=-1 => \"neg\"
    0 | 1 | 2 => \"small\"
    3..=9 => \"digit\"
    10..20 => \"teens\"
    _ => \"big\"

fn color_code(c r Color) int
  match c
    Color::Red | Color::Blue => 1
    Color::Green => 2

fn flip(b r bool) int
  match b
    true => 0
    false => 1

fn sum_point(p r Point) int
  match p
    Point{x, y} => x + y

fn only_x(p r Point) int
  match p
    Point{x: a, ..} => a

fn labeled_val(l r Labeled) int
  match l
    Labeled{val, ..} => val

fn msg_val(m r Msg) int
  match m
    Num(v) => v
    Pair(a, _) | Pair(_, a) if a > 10 => a
    Pair(a, b) => a + b

fn main()
  println(classify(-3))
  println(classify(2))
  println(classify(7))
  println(classify(15))
  println(classify(25))
  println(color_code(Color::Red))
  println(color_code(Color::Green))
  println(flip(true))
  println(flip(false))
  let p = Point{x: 4, y: 6}
  println(sum_point(p))
  println(only_x(p))
  let lb = Labeled{label: \"k\", val: 42}
  println(labeled_val(lb))
  println(msg_val(Msg::Num(5)))
  println(msg_val(Msg::Pair(2, 3)))
";
    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");
    let out = run_rustc_main("rich_match", src);
    assert_eq!(
        out,
        "neg\nsmall\ndigit\nteens\nbig\n1\n2\n0\n1\n10\n4\n42\n5\n5\n"
    );

    // Non-exhaustive enum match (missing Green).
    err_contains(
        "\
enum Color
  Red
  Green
  Blue
fn f(c r Color) int
  match c
    Color::Red | Color::Blue => 1
",
        "E_TYPE",
        "non-exhaustive match: missing Green",
    );

    // Guarded arm does not count toward exhaustiveness.
    err_contains(
        "\
enum Color
  Red
  Green
fn f(c r Color, ok r bool) int
  match c
    Color::Red => 1
    Color::Green if ok => 2
",
        "E_TYPE",
        "non-exhaustive match: missing Green",
    );

    // Non-exhaustive bool match.
    err_contains(
        "\
fn f(b r bool) int
  match b
    true => 1
",
        "E_TYPE",
        "non-exhaustive match: missing false",
    );
}

#[test]
fn dyn_trait_objects_and_drop_execute() {
    let src = "\
trait Speak
  fn speak(self r) String

struct Dog
  name String

struct Cat
  lives int

impl Speak for Dog
  fn speak(self r) String
    \"woof:\" + self.name

impl Speak for Cat
  fn speak(self r) String
    \"meow\"

struct Guard
  tag int

impl Drop for Guard
  fn drop(self w)
    println(\"dropped:{self.tag}\")

fn hear(s r dyn Speak) String
  s.speak()

fn take(s own dyn Speak) String
  s.speak()

fn run_scope()
  let _g = Guard{tag: 7}
  println(\"inside\")

fn main()
  let x dyn Speak = Dog{name: \"rex\"}
  println(x.speak())
  println(hear(Dog{name: \"barker\"}))
  println(take(Cat{lives: 9}))
  let mut speakers Vec<dyn Speak> = Vec<dyn Speak>::new()
  speakers.push(Dog{name: \"fido\"})
  speakers.push(Cat{lives: 7})
  for s in speakers
    println(s.speak())
  run_scope()
  println(\"after\")
";
    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");
    let rs = emit_rust(src).expect("emit dyn");
    assert!(rs.contains("Box<dyn Speak>"), "{rs}");
    assert!(rs.contains("&Box<dyn Speak>"), "{rs}");
    assert!(rs.contains("Box::new("), "{rs}");
    assert!(rs.contains("impl Drop for Guard"), "{rs}");
    let out = run_rustc_main("dyn_drop", src);
    assert_eq!(
        out,
        "woof:rex\nwoof:barker\nmeow\nwoof:fido\nmeow\ninside\ndropped:7\nafter\n"
    );

    // Unknown trait in dyn Trait.
    err_contains(
        "fn f(x r dyn Missing) int\n  0\n",
        "E_UNDEF",
        "undefined trait Missing",
    );

    // Concrete type does not implement trait.
    err_contains(
        "\
trait Speak
  fn speak(self r) String
struct Rock
  w int
fn f()
  let x dyn Speak = Rock{w: 1}
",
        "E_TYPE",
        "does not implement Speak",
    );

    // Invalid Drop signature.
    err_contains(
        "\
struct Bad
  x int
impl Drop for Bad
  fn drop(self r)
    let _y = self.x
",
        "E_TYPE",
        "Drop::drop must take (self w)",
    );
}

#[test]
fn raw_pointers_unsafe_builtins_size_of_and_static() {
    let src = "\
pub static MAGIC int = 42
static FLAG = true

struct Pair
  a int
  b int

fn main()
  let mut v = [10, 20, 30]
  let p *const int = v.as_ptr()
  let mp *mut int = v.as_mut_ptr()
  let mut arr [int; 2] = [7, 8]
  let ap *const int = arr.as_ptr()
  let amp *mut int = arr.as_mut_ptr()
  unsafe
    let first = ptr_read(p)
    let a0 = ptr_read(ap)
    ptr_write(mp, 99)
    ptr_write(amp, 77)
    println(first)
    println(a0)
  println(v[0])
  println(arr[0])
  println(size_of<int>())
  println(size_of::<long>())
  println(size_of<Pair>())
  println(MAGIC)
  if FLAG
    println(\"flag\")
";
    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");
    let rs = emit_rust(src).expect("emit ptr");
    assert!(rs.contains("pub static MAGIC: i32 = 42;"), "{rs}");
    assert!(rs.contains("static FLAG: bool = true;"), "{rs}");
    assert!(rs.contains("std::ptr::read("), "{rs}");
    assert!(rs.contains("std::ptr::write("), "{rs}");
    assert!(rs.contains("std::mem::size_of::<"), "{rs}");
    let out = run_rustc_main("raw_ptr_static", src);
    assert_eq!(out, "10\n7\n99\n77\n4\n8\n8\n42\nflag\n");

    // ptr_read outside unsafe must fail with E_MODE.
    err_contains(
        "\
fn main()
  let v = [1, 2]
  let p = v.as_ptr()
  let _x = ptr_read(p)
",
        "E_MODE",
        "unsafe",
    );

    // ptr_write outside unsafe must fail with E_MODE.
    err_contains(
        "\
fn main()
  let mut v = [1, 2]
  let p = v.as_mut_ptr()
  ptr_write(p, 5)
",
        "E_MODE",
        "unsafe",
    );

    // ptr_write with *const pointer must fail with E_TYPE.
    err_contains(
        "\
fn main()
  let v = [1, 2]
  let p = v.as_ptr()
  unsafe
    ptr_write(p, 5)
",
        "E_TYPE",
        "*mut",
    );
}
