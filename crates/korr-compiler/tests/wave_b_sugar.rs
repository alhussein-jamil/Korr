use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use korr_compiler::{
    diagnostics_json, diagnostics_project, emit_rust, emit_units, jit_tests, IdeSession,
};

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
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_wave_b_{name}_{id}"));
    fs::create_dir_all(&dir).expect("mkdir");
    let rs_path = dir.join("main.rs");
    let bin_path = dir.join(format!("main_bin{}", std::env::consts::EXE_SUFFIX));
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
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_wave_b_units_{name}_{id}"));
    fs::create_dir_all(&dir).expect("mkdir");
    for (rel, content) in &units {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("mkdir parent");
        }
        fs::write(&path, content).expect("write unit");
    }
    let bin_path = dir.join(format!("proj_bin{}", std::env::consts::EXE_SUFFIX));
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
fn pipe_operator_chains_closures_named_args_and_modules() {
    let entry = "\
mod math

fn inc(x r int) int
  x + 1

fn sub_by(x r int, amount r int = 1) int
  x - amount

fn combine(x r int, y r int) int
  x * 10 + y

fn maybe_even(x r int) Option<int>
  if x % 2 == 0
    Some(x)
  else
    None

fn parse_pos(s r String) int!String
  let n = s.parse_int()?
  if n < 0
    return Err(\"neg\")
  Ok(n)

fn run_try() int!String
  let v = \"41\" |> parse_pos? |> inc
  Ok(v)

fn main()
  let a = 3
  let b = 4
  let chained = a + b |> inc |> combine(10)
  println(chained)

  let named = 20 |> sub_by(amount: 5)
  println(named)

  let defaulted = 20 |> sub_by()
  println(defaulted)

  let closure_res = 5 |> (|v| v * 3) |> inc
  println(closure_res)

  let mod_res = 6 |> math::double |> math::add(3)
  println(mod_res)

  let coal_lhs = Some(9) ?? 0 |> inc
  println(coal_lhs)

  let coal_rhs = 7 |> maybe_even ?? 99
  println(coal_rhs)

  match run_try()
    Ok(n) => println(n)
    Err(e) => println(e)
";
    let math_src = "\
pub fn double(x r int) int
  x * 2

pub fn add(x r int, y r int) int
  x + y
";
    let out = run_rustc_units("pipe", entry, &[("math", math_src)]);
    assert_eq!(out, "90\n15\n19\n16\n15\n10\n99\n42\n");

    let ide = IdeSession::from_source("fn f(x r int) int\n  x + 1\nfn g(x r int) int\n  x |> f\n");
    let toks = ide.tokens();
    assert!(toks.iter().any(|t| t.line == 4 && t.len == 2), "{toks:?}");
}

#[test]
fn list_comprehensions_and_filters() {
    let src = "\
fn double_all(xs r Vec<int>) Vec<int>
  [x * 2 for x in xs]

fn sum_arr(arr r [int; 4]) Vec<int>
  [x + 1 for x in arr if x > 1]

fn parse_nums(ss r Vec<String>) Vec<int>!String
  let out = [s.parse_int()? for s in ss]
  Ok(out)

fn main()
  let xs = [1, 2, 3, 4]
  let ys = [x * 2 for x in xs]
  println(\"{xs.len()}:{ys.len()}:{ys[2]}\")

  let evens = [x for x in 0..10 if x % 2 == 0]
  println(\"{evens.len()}:{evens[4]}\")

  let incl = [x * x for x in 1..=4]
  println(\"{incl.len()}:{incl[3]}\")

  let names = [\"ada\", \"grace\", \"linus\"]
  let lens = [s.len() for s in names]
  let long_names = [s for s in names if s.len() > 3]
  println(\"{names.len()}:{lens[1]}:{long_names.len()}:{long_names[0]}\")

  let pairs = [(1, 2), (3, 4)]
  let sums = [a + b for (a, b) in pairs]
  println(\"{sums[0]}:{sums[1]}\")

  let borrowed = double_all(xs)
  println(\"{borrowed[0]}:{borrowed[3]}\")

  let arr [int; 4] = [1, 2, 3, 4]
  let filt_arr = sum_arr(arr)
  println(\"{filt_arr.len()}:{filt_arr[0]}:{filt_arr[2]}\")

  match parse_nums([\"10\", \"20\"])
    Ok(v) => println(\"{v[0] + v[1]}\")
    Err(e) => println(e)
";
    let out = run_rustc_main("list_comp", src);
    assert_eq!(out, "4:4:6\n5:8\n4:16\n3:5:2:grace\n3:7\n2:8\n3:3:5\n30\n");

    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");

    let ide = IdeSession::from_source(src);
    assert!(ide.lint().is_empty(), "{:?}", ide.lint());

    err_contains(
        "fn bad() Vec<int>\n  [x for x in 42]\n",
        "E_TYPE",
        "cannot iterate int",
    );
    err_contains(
        "fn bad() Vec<int>\n  [x for x in 0..5 if x]\n",
        "E_TYPE",
        "expected bool, found int",
    );
}

#[test]
fn struct_update_copy_borrowed_and_errors() {
    let src = "\
struct Point
  x int
  y int

struct User
  name String
  age int

fn shift_x(p r Point, nx r int) Point
  Point{x: nx, ..p}

fn with_age(u r User, age r int) User
  User{age: age, ..u}

fn main()
  let p = Point{x: 1, y: 2}
  let q = Point{x: 10, ..p}
  let r_copy = Point{..p}
  let s = shift_x(p, 99)
  println(\"{p.x}:{q.x},{q.y}:{r_copy.x},{r_copy.y}:{s.x},{s.y}\")

  let u = User{name: \"alice\", age: 30}
  let u2 = with_age(u, 31)
  let u3 = User{name: \"bob\", ..u}
  println(\"{u2.name}:{u2.age}:{u3.name}:{u3.age}\")
";
    let out = run_rustc_main("struct_update", src);
    assert_eq!(out, "1:10,2:1,2:99,2\nalice:31:bob:30\n");

    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");

    let ide = IdeSession::from_source(src);
    assert!(ide.lint().is_empty(), "{:?}", ide.lint());

    err_contains(
        "\
struct Point
  x int
  y int
struct Size
  w int
  h int
fn bad() Point
  let s = Size{w: 1, h: 2}
  Point{x: 10, ..s}
",
        "E_TYPE",
        "expected Point, found Size",
    );

    err_contains(
        "\
struct User
  name String
  age int
fn moved_err() String
  let u = User{name: \"alice\", age: 30}
  let _u2 = User{age: 31, ..u}
  u.name
",
        "E_MOVED",
        "use of moved value u",
    );

    err_contains(
        "\
struct Point
  x int
  y int
fn unknown_field() Point
  let p = Point{x: 1, y: 2}
  Point{z: 10, ..p}
",
        "E_TYPE",
        "Point has no field z",
    );
}

#[test]
fn implicit_and_custom_display_for_structs_and_enums() {
    let src = "\
struct Point
  x int
  y int

struct Person
  name String
  home Point

enum Color
  Red
  Rgb(int, int, int)

struct CustomPt
  x int
  y int

impl Display for CustomPt
  fn fmt(self r) String
    \"({self.x}, {self.y})\"

enum CustomTag
  Empty
  Named(String)

impl Display for CustomTag
  fn fmt(self r) String
    match self
      CustomTag::Empty => \"<empty>\"
      CustomTag::Named(s) => \"tag:{s}\"

fn main()
  let p = Point{x: 3, y: 4}
  print(p)
  println(\"interp:{p}\")

  let person = Person{name: \"ada\", home: p}
  println(person)
  println(\"{person}\")

  let c1 = Color::Red
  let c2 = Color::Rgb(10, 20, 30)
  print(c1)
  println(\"{c2}\")

  let cp = CustomPt{x: 7, y: 8}
  print(cp)
  println(\"custom:{cp}\")

  let t1 = CustomTag::Empty
  let t2 = CustomTag::Named(\"v1\")
  println(\"{t1}|{t2}\")
";
    let rs = emit_rust(src).expect("emit display");
    assert!(rs.contains("impl std::fmt::Display for Point"), "{rs}");
    assert!(rs.contains("impl std::fmt::Display for Person"), "{rs}");
    assert!(rs.contains("impl std::fmt::Display for Color"), "{rs}");
    assert_eq!(
        rs.matches("impl std::fmt::Display for CustomPt").count(),
        1,
        "{rs}"
    );
    assert_eq!(
        rs.matches("impl std::fmt::Display for CustomTag").count(),
        1,
        "{rs}"
    );

    let out = run_rustc_main("display", src);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 9, "{out}");
    assert_eq!(lines[0], "Point { x: 3, y: 4 }");
    assert_eq!(lines[1], "interp:Point { x: 3, y: 4 }");
    assert_eq!(
        lines[2],
        "Person { name: \"ada\", home: Point { x: 3, y: 4 } }"
    );
    assert_eq!(
        lines[3],
        "Person { name: \"ada\", home: Point { x: 3, y: 4 } }"
    );
    assert_eq!(lines[4], "Red");
    assert_eq!(lines[5], "Rgb(10, 20, 30)");
    assert_eq!(lines[6], "(7, 8)");
    assert_eq!(lines[7], "custom:(7, 8)");
    assert_eq!(lines[8], "<empty>|tag:v1");

    err_contains(
        "\
struct Bad
  x int
impl Display for Bad
  fn fmt(self r) int
    self.x
",
        "E_TYPE",
        "Display::fmt must return String",
    );
}

#[test]
fn non_copy_struct_list_comp_and_index_update() {
    let src = "\
struct User
  name String
  age int

fn main()
  let users = [User{name: \"ada\", age: 36}, User{name: \"bob\", age: 40}]
  let names = [u.name for u in users if u.age >= 36]
  let older = User{age: 37, ..users[0]}
  println(\"{names[0]}:{names[1]}:{older.name}:{older.age}:{users.len()}\")
";
    let out = run_rustc_main("non_copy_sugar", src);
    assert_eq!(out, "ada:bob:ada:37:2\n");
}
