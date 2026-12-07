use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use korr_compiler::{diagnostics_json, emit_rust, jit_tests};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn korr_bin() -> PathBuf {
    let root = repo_root();
    let rel = root.join("target/release/korr");
    if rel.exists() {
        return rel;
    }
    let dbg = root.join("target/debug/korr");
    if dbg.exists() {
        return dbg;
    }
    let st = Command::new("cargo")
        .args(["build", "-p", "korr-cli"])
        .current_dir(&root)
        .status()
        .expect("build korr-cli");
    assert!(st.success(), "cargo build -p korr-cli failed");
    dbg
}

fn run_emitted_tests(dir_name: &str, src: &str) {
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("emit_rust failed for {dir_name}: {e}"));
    let root = repo_root().join("target").join(dir_name);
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
        .output()
        .expect("run cargo test --offline");
    assert!(
        out.status.success(),
        "cargo test failed for {dir_name}\n--- emitted rust ---\n{rs}\n--- stdout ---\n{}\n--- stderr ---\n{}",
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
fn jit_compound_assign_and_inclusive_range() {
    let src = "\
fn arith() int
  let mut x = 10
  x += 5
  x -= 3
  x *= 4
  x /= 6
  x %= 5
  x

fn sum_inclusive(n r int) int
  let mut total = 0
  for i in 1..=n
    total += i
  total

@test
fn t_compound_and_range()
  assert(arith() == 3)
  assert(sum_inclusive(5) == 15)
  let mut acc = 0
  for k in 1..=5
    acc += k * k
  assert(acc == 55)
";
    jit_tests(src).expect("JIT compound assign and inclusive range");
}

#[test]
fn control_flow_and_tuples() {
    let src = "\
fn classify(n r int) int
  if n < 0
    -1
  else
    if n == 0
      0
    else
      1

fn swap_and_bump(a r int, b r int) int
  let pair = (a, b)
  let (p0, p1) = pair
  let mut (x, y) = (p1, p0)
  x += 10
  y += 1
  x * 10 + y

@test
fn t_control_flow_and_tuples()
  assert_eq(classify(-5), -1)
  assert_eq(classify(0), 0)
  assert_eq(classify(9), 1)

  let ys = [10, 20, 30]
  let mut s = 0
  for x in ys
    s += x
  assert_eq(s, 60)

  let mut xs = [10, 20, 30]
  let mut popped = 0
  while let Some(v) = xs.pop()
    popped += v
  assert_eq(popped, 60)
  assert(xs.is_empty())

  let items = [41]
  let maybe = items.get(0)
  let mut got = 0
  if let Some(n) = maybe
    got = n + 1
  assert_eq(got, 42)

  assert_eq(swap_and_bump(2, 7), 173)
";
    run_emitted_tests("korr-full-surface-ctrl", src);
}

#[test]
fn collection_inference_and_literals() {
    // Also verify HashMap::new() inferred solely from .get() typechecks cleanly.
    let get_only = "\
fn check_get() int
  let m = HashMap::new()
  m.get(\"missing\").unwrap_or(99)
";
    assert_eq!(diagnostics_json(get_only), r#"{"errors":[]}"#);

    let src = "\
fn sum_vec(xs r Vec<int>) int
  let mut t = 0
  for x in xs.iter()
    t += x
  t

fn lookup(m r HashMap<String, int>, k own String) int
  m.get(k).unwrap_or(-1)

@test
fn t_inference_and_literals()
  let mut a = []
  a.push(1)
  a.push(2)
  assert_eq(sum_vec(a), 3)

  let empty_arg = []
  assert_eq(sum_vec(empty_arg), 0)

  let mut v = Vec::new()
  v.push(10)
  v.push(20)
  assert_eq(v.len(), 2)

  let v_arg = Vec::new()
  assert_eq(sum_vec(v_arg), 0)

  let mut m1 = HashMap::new()
  m1.insert(\"a\", 5)
  assert_eq(m1.get(\"a\").unwrap_or(0), 5)

  let m3 = HashMap::new()
  assert_eq(lookup(m3, \"k\"), -1)

  let lit = [1, 2, 3]
  assert_eq(sum_vec(lit), 6)

  let n = 4
  let zeros = [0; n]
  assert_eq(zeros.len(), 4)
  assert_eq(sum_vec(zeros), 0)
";
    run_emitted_tests("korr-full-surface-col", src);
}

#[test]
fn closures_and_iterator_chains() {
    let src = "\
@test
fn t_closures_and_iters()
  let xs = [1, 2, 3, 4, 5]
  let bias = 10

  let doubled = xs.iter().map(|x| x * 2).collect()
  assert_eq(doubled.len(), 5)
  assert_eq(doubled[0], 2)
  assert_eq(doubled[4], 10)

  let shifted = xs.iter().map(move |x| x + bias).collect()
  assert_eq(shifted[0], 11)
  assert_eq(shifted[4], 15)

  let even_sum = xs.iter().filter(|x| x % 2 == 0).sum()
  assert_eq(even_sum, 6)

  let big_count = xs.iter().filter(|x| x > 2).count()
  assert_eq(big_count, 3)

  assert(xs.iter().any(|x| x == 4))
  assert(!xs.iter().any(|x| x == 9))
  assert(xs.iter().all(|x| x > 0))
  assert(!xs.iter().all(|x| x < 5))

  let mut enum_sum = 0
  for pair in xs.iter().enumerate().collect()
    let (idx, val) = pair
    enum_sum += idx * val
  assert_eq(enum_sum, 40)

  let ys = [10, 20, 30, 40, 50]
  let mut dot = 0
  for pair in xs.iter().zip(ys).collect()
    let (a, b) = pair
    dot += a * b
  assert_eq(dot, 550)

  let prod = xs.iter().fold(1, |acc, x| acc * x)
  assert_eq(prod, 120)

  let revd = xs.iter().rev().collect()
  assert_eq(revd[0], 5)
  assert_eq(revd[4], 1)
";
    run_emitted_tests("korr-full-surface-iter", src);
}

#[test]
fn full_stdlib() {
    let io_path = repo_root()
        .join("target/korr-full-surface-std/io_probe.txt")
        .to_string_lossy()
        .replace('\\', "/");

    let src = format!(
        "\
fn parse_plus_one(s r String) int!Error
  let n = s.trim().parse_int()?
  Ok(n + 1)

fn opt_to_res(o r Option<int>) int!Error
  let v = o.ok_or(\"missing\")?
  Ok(v * 2)

fn int_abs(x r int) int
  x.abs()

fn int_min(a r int, b r int) int
  a.min(b)

fn int_max(a r int, b r int) int
  a.max(b)

fn int_pow(base r int, exp r int) int
  base.pow(exp)

@test
fn t_stdlib()
  // String methods
  let raw = \"  Hello, Korr!  \"
  let trimmed = raw.trim()
  assert(trimmed == \"Hello, Korr!\")
  assert(!trimmed.is_empty())
  assert_eq(trimmed.len(), 12)
  assert(trimmed.contains(\"Korr\"))
  assert(trimmed.starts_with(\"Hello\"))
  assert(trimmed.ends_with(\"!\"))
  assert_eq(trimmed.to_upper(), \"HELLO, KORR!\")
  assert_eq(trimmed.to_lower(), \"hello, korr!\")
  assert_eq(trimmed.replace(\"Korr\", \"World\"), \"Hello, World!\")
  assert(\"12345\".is_digit())
  assert(!\"12a\".is_digit())
  assert(\"abc\".is_alpha())
  assert(!\"a1\".is_alpha())
  let parts = \"a,b,c\".split(\",\")
  assert_eq(parts.len(), 3)
  assert_eq(parts.join(\"-\"), \"a-b-c\")
  let ls = \"x\\ny\".lines()
  assert_eq(ls.len(), 2)
  let cs = \"hi\".chars()
  assert_eq(cs.len(), 2)
  let mut buf = \"foo\"
  buf.push_str(\"bar\")
  assert(buf == \"foobar\")
  assert_eq(\"42\".parse_int().unwrap_or(0), 42)
  assert(\"3.5\".parse_float().unwrap_or(0.0) > 3.0)

  // Vec methods
  let mut v = [3, 1, 2]
  v.push(4)
  assert_eq(v.len(), 4)
  assert(!v.is_empty())
  assert(v.contains(2))
  assert_eq(v.get(1).unwrap_or(-1), 1)
  v.insert(0, 9)
  assert_eq(v.remove(0), 9)
  v.sort()
  assert_eq(v[0], 1)
  v.reverse()
  assert_eq(v[0], 4)
  v.extend([5, 6])
  assert_eq(v.pop().unwrap_or(0), 6)

  // HashMap methods
  let mut m = HashMap::new()
  m.insert(\"one\", 1)
  m.insert(\"two\", 2)
  assert_eq(m.len(), 2)
  assert(m.contains_key(\"one\"))
  assert_eq(m.get(\"two\").unwrap_or(0), 2)
  assert_eq(m.keys().len(), 2)
  assert_eq(m.values().len(), 2)
  assert_eq(m.remove(\"one\").unwrap_or(0), 1)
  assert(!m.contains_key(\"one\"))

  // Option and T!E methods
  let some_v = m.get(\"two\")
  let none_v = m.get(\"absent\")
  assert(some_v.is_some())
  assert(none_v.is_none())
  assert_eq(some_v.unwrap_or(0), 2)
  assert_eq(none_v.unwrap_or(99), 99)
  assert_eq(opt_to_res(some_v).unwrap_or(0), 4)
  assert_eq(opt_to_res(none_v).map_err(\"fallback\").unwrap_or(-1), -1)
  assert_eq(parse_plus_one(\" 9 \").unwrap_or(0), 10)
  assert_eq(parse_plus_one(\"bad\").unwrap_or(-1), -1)

  // Numeric methods
  assert_eq(int_abs(-7), 7)
  assert_eq(int_min(2, 10), 2)
  assert_eq(int_max(2, 10), 10)
  assert_eq(int_pow(2, 10), 1024)
  let fneg = -2.5
  assert(fneg.abs() == 2.5)
  assert(1.5.min(2.5) == 1.5)
  assert(1.5.max(2.5) == 2.5)
  assert(2.0.pow(3) == 8.0)

  // Vararg print/println/eprintln & to_string
  print(\"a\", 1)
  println(\"b\", 2, true)
  eprintln(\"c\", 3.5)
  assert_eq(to_string(42), \"42\")
  assert_eq(to_string(3.5), \"3.5\")
  assert_eq(to_string(true), \"true\")
  assert_eq(to_string(\"ok\"), \"ok\")

  // File IO: write_string / read_string
  let p = \"{io_path}\"
  let w = write_string(p, \"hello korr\")
  assert_eq(w.unwrap_or(-1), 0)
  let r = read_string(p)
  assert_eq(r.unwrap_or(\"\"), \"hello korr\")
"
    );
    run_emitted_tests("korr-full-surface-std", &src);
}

#[test]
fn auto_boxed_recursive_enum_tree() {
    let src = "\
enum Tree
  Leaf
  Node(int, Tree, Tree)

fn insert(t own Tree, v r int) Tree
  match t
    Leaf => Node(v, Leaf, Leaf)
    Node(x, l, r) => if v < x
      Node(x, insert(l, v), r)
    else
      Node(x, l, insert(r, v))

fn sum(t r Tree) int
  match t
    Leaf => 0
    Node(x, l, r) => x + sum(l) + sum(r)

@test
fn t_tree()
  let mut t = Leaf
  t = insert(t, 5)
  t = insert(t, 2)
  t = insert(t, 8)
  t = insert(t, 1)
  t = insert(t, 3)
  assert_eq(sum(t), 19)
";
    run_emitted_tests("korr-full-surface-tree", src);
}

#[test]
fn diag_fix_remove_amp() {
    let src = "\
fn f(x r int) int
  x
fn g() int
  let a = 1
  f(&a)
";
    let json = diagnostics_json(src);
    assert!(json.contains(r#""fix":"remove &""#), "got: {json}");
}

#[test]
fn diag_fix_method_typo() {
    let src = "\
fn f(v r Vec<int>) int
  v.lne()
";
    let json = diagnostics_json(src);
    assert!(json.contains(r#""fix":"len""#), "got: {json}");
}

#[test]
fn diag_fix_fn_typo() {
    let src = "\
fn f()
  prntln(\"hi\")
";
    let json = diagnostics_json(src);
    assert!(json.contains(r#""fix":"println""#), "got: {json}");
}

#[test]
fn diag_fix_unused_result() {
    let src = "\
fn work() int!Error
  Ok(1)
fn caller() int!Error
  work()
  Ok(2)
";
    let json = diagnostics_json(src);
    assert!(json.contains(r#""fix":"?""#), "got: {json}");
}

#[test]
fn diag_fix_mut_local() {
    let src = "\
fn f() int
  let x = 1
  x = 2
  x
";
    let json = diagnostics_json(src);
    assert!(json.contains(r#""fix":"mut""#), "got: {json}");
}

#[test]
fn diag_branch_aware_moves_and_reassignment() {
    // Moving in one branch and using afterwards is E_MOVED.
    let bad = "\
struct Boxed
  v String
fn eat(b own Boxed)
  let _ = b
fn f(cond r bool, b own Boxed)
  if cond
    eat(b)
  eat(b)
";
    let bad_json = diagnostics_json(bad);
    assert!(
        bad_json.contains("E_MOVED"),
        "expected E_MOVED, got: {bad_json}"
    );

    // Moving in one branch, using in the other branch is valid.
    let disjoint = "\
struct Boxed
  v String
fn eat(b own Boxed)
  let _ = b
fn f(cond r bool, b own Boxed)
  if cond
    eat(b)
  else
    eat(b)
";
    assert_eq!(diagnostics_json(disjoint), r#"{"errors":[]}"#);

    // Reassignment clears the moved flag.
    let reassigned = "\
struct Boxed
  v String
fn eat(b own Boxed)
  let _ = b
fn f(cond r bool)
  let mut b = Boxed{v: \"a\"}
  if cond
    eat(b)
  b = Boxed{v: \"b\"}
  eat(b)
";
    assert_eq!(diagnostics_json(reassigned), r#"{"errors":[]}"#);
}

#[test]
fn cli_spec_check_run_and_test() {
    let bin = korr_bin();
    assert!(bin.exists(), "release binary missing at {}", bin.display());
    let root = repo_root();

    // 1. --spec: non-empty and < 600 words
    let spec_out = Command::new(&bin)
        .arg("--spec")
        .output()
        .expect("run korr --spec");
    assert!(spec_out.status.success(), "korr --spec failed");
    let spec = String::from_utf8_lossy(&spec_out.stdout);
    let words = spec.split_whitespace().count();
    assert!(
        words > 0 && words < 600,
        "unexpected --spec word count: {words}"
    );

    // 2. check - (stdin) valid
    let mut child = Command::new(&bin)
        .args(["check", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn korr check -");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"fn add(a r int, b r int) int\n  a + b\n")
        .unwrap();
    let check_ok = child.wait_with_output().expect("wait korr check -");
    assert!(
        check_ok.status.success(),
        "korr check - valid failed: {}",
        String::from_utf8_lossy(&check_ok.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&check_ok.stdout).trim(),
        r#"{"errors":[]}"#
    );

    // 2b. check - (stdin) invalid
    let mut bad_child = Command::new(&bin)
        .args(["check", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn korr check - invalid");
    bad_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"fn bad(a r int) int\n  a + true\n")
        .unwrap();
    let check_bad = bad_child.wait_with_output().expect("wait korr check - bad");
    assert!(
        !check_bad.status.success(),
        "expected korr check - to fail on type error"
    );
    assert!(
        String::from_utf8_lossy(&check_bad.stdout).contains("E_TYPE"),
        "expected E_TYPE in stdout: {}",
        String::from_utf8_lossy(&check_bad.stdout)
    );

    // 3. run examples/e2e -> stdout "21"
    let run_out = Command::new(&bin)
        .args(["run", "examples/e2e"])
        .current_dir(&root)
        .output()
        .expect("run korr run examples/e2e");
    assert!(
        run_out.status.success(),
        "korr run examples/e2e failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "21");

    // 4. test examples/e2e -> exit 0
    let test_out = Command::new(&bin)
        .args(["test", "examples/e2e"])
        .current_dir(&root)
        .output()
        .expect("run korr test examples/e2e");
    assert!(
        test_out.status.success(),
        "korr test examples/e2e failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&test_out.stdout),
        String::from_utf8_lossy(&test_out.stderr)
    );
}
