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

fn err_contains(src: &str, code: &str, needle: &str) {
    let json = diagnostics_json(src);
    assert!(json.contains(code), "expected {code} in {json}\n{src}");
    assert!(
        json.contains(needle),
        "expected {needle:?} in {json}\n{src}"
    );
}

fn err_with_fix(src: &str, code: &str, msg_needle: &str, fix_needle: &str) {
    let json = diagnostics_json(src);
    assert!(json.contains(code), "expected {code} in {json}\n{src}");
    assert!(
        json.contains(msg_needle),
        "expected message {msg_needle:?} in {json}\n{src}"
    );
    assert!(
        json.contains("\"fix\":"),
        "expected fix hint in {json}\n{src}"
    );
    assert!(
        json.contains(fix_needle),
        "expected fix {fix_needle:?} in {json}\n{src}"
    );
}

fn run_rustc_test(name: &str, src: &str) {
    ok(src);
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_dense_test_{name}_{id}"));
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
}

fn run_rustc_main(name: &str, src: &str) -> (String, String) {
    ok(src);
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_dense_{name}_{id}"));
    fs::create_dir_all(&dir).expect("mkdir");
    let rs_path = dir.join("main.rs");
    let bin_path = dir.join("main_bin");
    fs::write(&rs_path, &rs).expect("write rs");
    let compile = Command::new("rustc")
        .args(["--edition", "2021", "-O"])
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
    let stdout = String::from_utf8_lossy(&run.stdout).into_owned();
    let _ = fs::remove_dir_all(&dir);
    (rs, stdout)
}

#[test]
fn fixed_array_elementwise_arithmetic_and_compound_assign() {
    let src = "\
fn add_in_place(dst w [float; 4], src r [float; 4], scale r float)
  dst += scale * src
  dst += dst

fn main()
  let mut a [float; 4] = [1.0, 2.0, 3.0, 4.0]
  let b [float; 4] = [10.0, 20.0, 30.0, 40.0]
  let sum = a + b
  let diff = b - a
  let scaled_r = a * 2.0
  let scaled_l = 3.0 * a
  let div_r = b / 2.0
  let div_l = 120.0 / b
  let prod = a * b
  let quot = b / a
  let nested [float; 4] = (a + [1.0, 1.0, 1.0, 1.0]) * 2.0
  assert(sum[0] == 11.0 && sum[3] == 44.0)
  assert(diff[1] == 18.0 && diff[2] == 27.0)
  assert(scaled_r[2] == 6.0 && scaled_l[2] == 9.0)
  assert(div_r[0] == 5.0 && div_l[2] == 4.0)
  assert(prod[1] == 40.0 && quot[3] == 10.0)
  assert(nested[0] == 4.0 && nested[3] == 10.0)

  a += b
  assert(a[0] == 11.0 && a[3] == 44.0)
  a -= 1.0
  assert(a[0] == 10.0 && a[3] == 43.0)
  a *= 2.0
  assert(a[0] == 20.0 && a[1] == 42.0)
  a /= [2.0, 2.0, 2.0, 2.0]
  assert(a[0] == 10.0 && a[1] == 21.0)
  a += a
  assert(a[0] == 20.0 && a[1] == 42.0)

  let mut c [float; 4] = [0.0, 0.0, 0.0, 0.0]
  add_in_place(c, b, 0.5)
  assert(c[0] == 10.0 && c[3] == 40.0)

  let mut ints [int; 4] = [1, 2, 3, 4]
  ints = ints + 10
  ints *= [2, 3, 4, 5]
  assert(ints[0] == 22 && ints[3] == 70)

  let mut longs [long; 2] = [100, 200]
  longs += 5
  let longs2 = longs * 2
  assert(longs2[0] == 210 && longs2[1] == 410)

  let mut grid Vec<[float; 4]> = [[1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0]]
  grid[0] += 2.0 * grid[1]
  assert(grid[0][0] == 11.0 && grid[0][3] == 20.0)
  println(\"array-arith-ok\")
";
    let (rs, stdout) = run_rustc_main("array_arith", src);
    assert!(stdout.contains("array-arith-ok"));
    assert!(rs.contains("std::array::from_fn"), "{rs}");
    assert!(rs.contains("for __i in 0..4"), "{rs}");
    assert!(!rs.contains("KorrMatrix"));
    assert!(!rs.contains("korr_matmul"));
}

#[test]
fn fixed_array_arithmetic_errors() {
    err_contains(
        "\
fn bad(a r [float; 4], b r [float; 3]) [float; 4]
  a + b
",
        "E_TYPE",
        "expected [float; 4], found [float; 3]",
    );

    err_contains(
        "\
fn bad(a r [int; 4], b r [float; 4]) [int; 4]
  a + b
",
        "E_TYPE",
        "expected [int; 4], found [float; 4]",
    );

    err_contains(
        "\
fn bad(a r [float; 4]) [float; 4]
  a * 2
",
        "E_TYPE",
        "expected [float; 4] or float, found int",
    );

    err_contains(
        "\
fn bad(a r [String; 2]) [String; 2]
  a + a
",
        "E_TYPE",
        "expected numeric array, found [String; 2]",
    );

    err_contains(
        "\
fn bad(a r [int; 4]) [int; 4]
  a % a
",
        "E_TYPE",
        "expected number, found [int; 4]",
    );

    err_contains(
        "\
fn bad()
  let mut a [int; 4] = [1, 2, 3, 4]
  a %= 2
",
        "E_TYPE",
        "cannot apply assignment to [int; 4]",
    );

    err_contains(
        "\
fn bad()
  let mut a [int; 4] = [1, 2, 3, 4]
  let b [int; 3] = [1, 2, 3]
  a += b
",
        "E_TYPE",
        "cannot apply assignment to [int; 4]",
    );
}

#[test]
fn jit_fallback_for_array_arithmetic_and_parallel_builtins() {
    let samples = [
        "\
@test
fn array_arith_test()
  let mut a [float; 4] = [1.0, 2.0, 3.0, 4.0]
  a += 2.0 * [2.0, 2.0, 2.0, 2.0]
  assert(a[0] == 5.0 && a[3] == 8.0)
",
        "\
@test
fn cpu_count_test()
  assert(cpu_count() >= 1)
",
        "\
@test
fn par_map_test()
  let xs = [1, 2, 3, 4, 5]
  let ys = par_map(xs, |x| x * x)
  assert(ys == [1, 4, 9, 16, 25])
",
        "\
@test
fn parallel_for_test()
  let xs = [1, 2, 3, 4]
  @parallel(2)
  for i in 0..xs.len()
    assert(xs[i] == i + 1)
",
    ];
    for (idx, sample) in samples.iter().enumerate() {
        assert_eq!(jit_tests(sample).unwrap_err(), "JIT_FALLBACK", "{sample}");
        run_rustc_test(&format!("jit_fallback_{idx}"), sample);
    }
}

#[test]
fn cpu_count_par_map_and_parallel_for_execute() {
    let src = "\
fn sq(x r int) int
  x * x

fn main()
  let cpus = cpu_count()
  assert(cpus >= 1)

  let mut xs Vec<int> = []
  for i in 0..200
    xs.push(i)
  let squares = par_map(xs, |x| x * x)
  assert(squares.len() == 200)
  for i in 0..200
    assert(squares[i] == i * i)

  let named = par_map([2, 3, 4], sq)
  assert(named == [4, 9, 16])

  let empty Vec<int> = []
  let empty_out = par_map(empty, |x| x + 1)
  assert(empty_out.len() == 0)

  let factor = 3
  let vecs Vec<[int; 2]> = [[1, 2], [3, 4], [5, 6]]
  let scaled = par_map(vecs, |v| factor * v)
  assert(scaled[0][0] == 3 && scaled[2][1] == 18)

  // @parallel and @parallel(threads) on exclusive, inclusive, single-thread, and empty ranges
  let shared = [10, 20, 30, 40, 50, 60]
  @parallel
  for i in 0..shared.len()
    assert(shared[i] == (i + 1) * 10)

  @parallel(3)
  for i in 0..=5
    assert(shared[i] == (i + 1) * 10)

  @parallel(1)
  for i in 0..3
    assert(shared[i] == (i + 1) * 10)

  @parallel(4)
  for i in 5..2
    assert(false)

  println(\"conc-ok\")
";
    let (rs, stdout) = run_rustc_main("conc", src);
    assert!(stdout.contains("conc-ok"));
    assert!(rs.contains("std::thread::scope"), "{rs}");
    assert!(rs.contains("korr_cpu_count()"), "{rs}");
    assert!(rs.contains("korr_par_map("), "{rs}");
}

#[test]
fn parallel_for_runs_across_threads_and_handles_ranges() {
    let src = "\
fn main()
  let xs = [1, 2, 3, 4, 5, 6, 7, 8]
  @parallel(4)
  for i in 0..xs.len()
    assert(xs[i] == i + 1)

  let t0 = time_ms()
  @parallel(4)
  for _i in 0..4
    sleep_ms(40)
  let elapsed = time_ms() - t0
  assert(elapsed >= 30)
  println(\"par-exec-ok\")
";
    let (rs, stdout) = run_rustc_main("par_exec", src);
    assert!(stdout.contains("par-exec-ok"));
    assert!(rs.contains("std::thread::scope"));
}

#[test]
fn parallel_and_concurrency_errors() {
    err_contains(
        "\
fn bad()
  let xs = [1, 2, 3]
  @parallel
  for x in xs
    println(x)
",
        "E_PARSE",
        "@parallel requires a range loop",
    );

    err_contains(
        "\
fn bad()
  @parallel(\"four\")
  for i in 0..4
    println(i)
",
        "E_TYPE",
        "expected int, found String",
    );

    err_contains(
        "\
fn bad()
  @parallel
  let x = 1
",
        "E_PARSE",
        "expected for loop after @parallel",
    );

    err_contains(
        "\
@parallel
fn bad()
  let x = 1
",
        "E_PARSE",
        "@parallel is only allowed on a for loop",
    );

    err_contains(
        "\
fn bad() int
  cpu_count(1)
",
        "E_TYPE",
        "cpu_count",
    );

    err_contains(
        "\
fn bad()
  let _ = par_map(42, |x| x)
",
        "E_TYPE",
        "par_map expects Vec<T>, found int",
    );
}

#[test]
fn descriptive_parser_errors_and_foreign_syntax_hints() {
    err_contains(
        "\
fn bad()
  let x = 1 foo
",
        "E_PARSE",
        "unexpected 'foo', expected newline",
    );

    err_contains(
        "\
fn bad()
  let x = 1:
",
        "E_PARSE",
        "unexpected ':', expected newline",
    );

    err_with_fix(
        "\
fn bad()
  let x: int = 1
",
        "E_PARSE",
        "without ':'",
        "remove ':'",
    );

    err_with_fix(
        "\
fn bad()
  let mut x: int = 1
",
        "E_PARSE",
        "without ':'",
        "remove ':'",
    );

    err_with_fix(
        "\
def add(a r int, b r int) int
  a + b
",
        "E_PARSE",
        "`fn`",
        "replace with `fn`",
    );

    err_with_fix(
        "\
function add(a r int, b r int) int
  a + b
",
        "E_PARSE",
        "`fn`",
        "replace with `fn`",
    );

    err_with_fix(
        "\
fn bad()
  var x = 1
",
        "E_PARSE",
        "`let`",
        "let",
    );

    err_with_fix(
        "\
class Point
  x int
",
        "E_PARSE",
        "`struct`",
        "replace with `struct`",
    );

    // Ensure identifiers named `var` still work when called as functions.
    ok("\
fn var(s r String) int
  s.len()
fn good() int
  var(\"ok\")
");
}
