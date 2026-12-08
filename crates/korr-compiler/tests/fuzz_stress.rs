use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use korr_compiler::{
    diagnostics_json, diagnostics_project, emit_rust, emit_units, format_source, jit_tests,
};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct XorShift64(u64);

impl XorShift64 {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range(&mut self, n: usize) -> usize {
        (self.next() as usize) % n
    }
}

fn compile_and_run_bin(name: &str, src: &str) -> Output {
    let diag = diagnostics_json(src);
    assert_eq!(
        diag, r#"{"errors":[]}"#,
        "{name} diagnostics:\n{diag}\n{src}"
    );
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_fuzz_stress_{name}_{id}"));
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
    let _ = fs::remove_dir_all(&dir);
    run
}

fn gen_token_soup(rng: &mut XorShift64) -> String {
    const TOKENS: &[&str] = &[
        "fn",
        "struct",
        "enum",
        "impl",
        "extern",
        "mod",
        "use",
        "let",
        "mut",
        "if",
        "elif",
        "else",
        "while",
        "loop",
        "for",
        "in",
        "break",
        "continue",
        "match",
        "return",
        "as",
        "true",
        "false",
        "self",
        "move",
        "pub",
        "const",
        "defer",
        "trait",
        "unsafe",
        "select",
        "dyn",
        "static",
        "own",
        "r",
        "w",
        "@test",
        "@repr(C)",
        "int",
        "i64",
        "u32",
        "u64",
        "u8",
        "f64",
        "bool",
        "String",
        "Json",
        "Vec<int>",
        "HashMap<String, int>",
        "Option<int>",
        "*const int",
        "*mut u8",
        "[int; 4]",
        "[int; 0]",
        "[int; -1]",
        "dyn Speak",
        "int!(A | B)",
        "x",
        "y",
        "main",
        "foo",
        "0",
        "-1",
        "2147483647",
        "-2147483648",
        "9223372036854775807",
        "9223372036854775808",
        "-9223372036854775808",
        "9999999999999999999999999",
        "1e9999",
        "0xdead",
        "0b1010",
        "\"\"",
        "\"hello\"",
        "\"hi {x}\"",
        "\"{1+\"",
        "\"{{}\"",
        "\"unterminated",
        "r\"raw\\n\"",
        "r\"unterminated",
        "\"\"\"multi\nline\"\"\"",
        "\"\"\"unterminated",
        "\"émoji🦀日本語\"",
        "+",
        "-",
        "*",
        "/",
        "%",
        "==",
        "!=",
        "<",
        "<=",
        ">",
        ">=",
        "&&",
        "||",
        "|",
        "^",
        "<<",
        ">>",
        "!",
        "?",
        "??",
        "=>",
        "::",
        "..",
        "..=",
        "=",
        "+=",
        "-=",
        "*=",
        "/=",
        "%=",
        "(",
        ")",
        "[",
        "]",
        "{",
        "}",
        ",",
        ":",
        ";",
        ".",
        "// comment",
    ];
    let lines = 1 + rng.range(18);
    let mut out = String::new();
    for _ in 0..lines {
        match rng.range(8) {
            0 => out.push('\n'),
            1 => out.push_str("\tlet x = 1\n"),
            _ => {
                let indent = match rng.range(5) {
                    0 => "",
                    1 => "  ",
                    2 => "    ",
                    3 => "      ",
                    _ => " ",
                };
                out.push_str(indent);
                let count = 1 + rng.range(10);
                for j in 0..count {
                    if j > 0 {
                        out.push(' ');
                    }
                    let tok = TOKENS[rng.range(TOKENS.len())];
                    // Avoid infinite loops if random soup ever happens to form `@test`.
                    if tok == "loop" || tok == "while" {
                        out.push_str("if");
                    } else {
                        out.push_str(tok);
                    }
                }
                out.push('\n');
            }
        }
    }
    out
}

fn gen_deep_nesting(rng: &mut XorShift64) -> String {
    let depth = 30 + rng.range(90);
    match rng.range(6) {
        0 => {
            let mut s = String::from("fn f() int\n  ");
            s.push_str(&"(".repeat(depth));
            s.push('1');
            s.push_str(&")".repeat(rng.range(depth + 1)));
            s.push('\n');
            s
        }
        1 => {
            let mut s = String::from("fn f() Vec<int>\n  ");
            s.push_str(&"[".repeat(depth));
            s.push('1');
            s.push_str(&"]".repeat(rng.range(depth + 1)));
            s.push('\n');
            s
        }
        2 => {
            let mut s = String::from("fn f()\n  let x = ");
            s.push_str(&"{".repeat(depth));
            s.push_str("a: 1");
            s.push_str(&"}".repeat(rng.range(depth + 1)));
            s.push('\n');
            s
        }
        3 => {
            let mut s = String::from("fn f(x r ");
            for _ in 0..depth.min(48) {
                s.push_str("Vec<");
            }
            s.push_str("int");
            for _ in 0..rng.range(48) {
                s.push('>');
            }
            s.push_str(") int\n  0\n");
            s
        }
        4 => {
            let mut s = String::from("fn f(a r int) int\n");
            for d in 0..depth.min(40) {
                s.push_str(&"  ".repeat(d + 1));
                s.push_str("if a > 0\n");
            }
            s.push_str(&"  ".repeat(depth.min(40) + 1));
            s.push_str("return a\n");
            s
        }
        _ => {
            let mut s = String::from("fn f(a r *const ");
            for _ in 0..depth.min(40) {
                s.push_str("*const ");
            }
            s.push_str("int) [int; 4]\n  [0, 1, 2, 3]\n");
            s
        }
    }
}

fn mutate_template(rng: &mut XorShift64) -> String {
    const TEMPLATES: &[&str] = &[
        "\
trait Speak
  fn speak(self r) String
struct Dog
  name String
impl Speak for Dog
  fn speak(self r) String
    self.name
fn hear(s r dyn Speak) String
  s.speak()
fn main()
  let d dyn Speak = Dog{name: \"rex\"}
  println(hear(d))
",
        "\
struct E1
  code int
struct E2
  msg String
fn step(x r int) int!(E1 | E2)
  if x < 0
    return Err(E1{code: x})
  if x == 0
    return Err(E2{msg: \"zero\"})
  Ok(x)
fn run(x r int) int
  match step(x)
    Ok(v) => v
    Err(E1(e)) => e.code
    Err(E2(_)) => -1
",
        "\
extern \"C\"
  fn puts(s r *const u8) int
fn raw_test(buf r [u8; 4]) *const u8
  unsafe
    let p = buf.as_ptr()
    p
",
        "\
fn sel()
  let (tx, rx) = channel<int>()
  tx.send(1)
  select
    v = rx.recv() =>
      defer println(\"{v}\")
    timeout(5) =>
      println(\"to\")
",
        "\
fn strings() String
  let a = r\"raw\\path\\n\"
  let b = \"\"\"
line one
line two
\"\"\"
  \"{a}:{b}\"
",
    ];
    let base = TEMPLATES[rng.range(TEMPLATES.len())];
    let mut chars: Vec<char> = base.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    let ops = 1 + rng.range(6);
    for _ in 0..ops {
        if chars.is_empty() {
            break;
        }
        match rng.range(5) {
            0 => {
                // Delete a random slice.
                let a = rng.range(chars.len());
                let b = (a + 1 + rng.range(12)).min(chars.len());
                chars.drain(a..b);
            }
            1 => {
                // Insert adversarial characters/keywords.
                const INS: &[&str] = &[
                    "\t",
                    "\"",
                    "r\"",
                    "\"\"\"",
                    "{",
                    "}",
                    "(",
                    ")",
                    "[",
                    "]",
                    "=>",
                    "|",
                    "*const ",
                    "[int; -1]",
                    "match ",
                    "trait ",
                    "select ",
                    "extern ",
                    "dyn ",
                    "🦀",
                    "\\x",
                ];
                let pos = rng.range(chars.len() + 1);
                let add: Vec<char> = INS[rng.range(INS.len())].chars().collect();
                chars.splice(pos..pos, add);
            }
            2 => {
                // Truncate at UTF-8 char boundary.
                let cut = rng.range(chars.len());
                chars.truncate(cut);
            }
            3 => {
                // Duplicate a random segment.
                let a = rng.range(chars.len());
                let b = (a + 1 + rng.range(10)).min(chars.len());
                let seg: Vec<char> = chars[a..b].to_vec();
                let pos = rng.range(chars.len() + 1);
                chars.splice(pos..pos, seg);
            }
            _ => {
                // Replace a char with punctuation or UTF-8 char.
                const CH: &[char] = &[
                    '\t', '\n', '{', '}', '(', ')', '[', ']', ':', ';', '!', '?', 'é', '🦀',
                ];
                let pos = rng.range(chars.len());
                chars[pos] = CH[rng.range(CH.len())];
            }
        }
    }
    chars.into_iter().collect()
}

fn adversarial_corpus() -> Vec<String> {
    vec![
        String::new(),
        "   \n\n\t\n  \r\n".to_string(),
        "\tfn main()\n\t\tlet x = 1\n".to_string(),
        "fn f() String\n  r\"unterminated".to_string(),
        "fn f() String\n  \"\"\"\nunterminated".to_string(),
        "fn f() String\n  \"hi {1 + \"".to_string(),
        "fn f() String\n  \"utf8 🦀 café \\q\"".to_string(),
        "match\n  =>\n  _ =>".to_string(),
        "trait\n  fn\ntrait T\n  fn a(self r)\nimpl T for int\n  fn b()".to_string(),
        "select\n  a = b\n  timeout()\n  =>".to_string(),
        "extern\nextern \"Rust\"\n  fn a::b::\nextern \"C\"\n  fn".to_string(),
        "fn f(p r *const, q w *mut, a r [int; -5], b r [; 2]) *const [int; 99999999999999999999]\n  0".to_string(),
        "fn f() int\n  9223372036854775807 + -9223372036854775808 + 9223372036854775808".to_string(),
        "fn f() int!(Missing | int | )\n  Ok(1)".to_string(),
        "fn f(x r dyn)\n  dyn".to_string(),
    ]
}

#[test]
fn fuzz_parser_checker_emitter_never_panics() {
    let mut rng = XorShift64(0x9e37_79b9_7f4a_7c15);
    let mut cases = adversarial_corpus();
    for i in 0..640 {
        let src = match i % 3 {
            0 => gen_token_soup(&mut rng),
            1 => gen_deep_nesting(&mut rng),
            _ => mutate_template(&mut rng),
        };
        cases.push(src);
    }
    assert!(cases.len() >= 600);

    for (idx, src) in cases.iter().enumerate() {
        let res = catch_unwind(AssertUnwindSafe(|| {
            let _ = diagnostics_json(src);
            let _ = emit_rust(src);
            let _ = jit_tests(src);
            let formatted = format_source(src);
            let _ = format_source(&formatted);
        }));
        assert!(
            res.is_ok(),
            "compiler panicked on fuzz case #{idx}:\n{src:?}"
        );
    }
}

#[test]
fn runtime_panic_reports_korr_line() {
    let src = "\
fn main()
  let mut xs = Vec<int>::new()
  xs.push(10)
  let x = xs[99]
  println(\"{x}\")
";
    let run = compile_and_run_bin("panic_oob", src);
    assert!(
        !run.status.success(),
        "expected non-zero exit on out-of-bounds panic, stdout: {}, stderr: {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("korr panic at main.kr:4:"),
        "expected source-mapped panic in stderr, got:\n{stderr}"
    );

    let helper_src = "\
fn boom(xs r Vec<int>) int
  xs[99]

fn main() int!Error
  let mut xs = Vec<int>::new()
  xs.push(1)
  let v = boom(xs)
  println(\"{v}\")
  Ok(0)
";
    let run2 = compile_and_run_bin("panic_helper", helper_src);
    assert!(!run2.status.success());
    let stderr2 = String::from_utf8_lossy(&run2.stderr);
    assert!(
        stderr2.contains("korr panic at main.kr:2:"),
        "expected helper panic mapped to line 2, got:\n{stderr2}"
    );

    let elif_src = "\
fn main()
  let mut xs = Vec<int>::new()
  xs.push(1)
  if false
    println(\"no\")
  elif true
    let x = xs[99]
    println(\"{x}\")
";
    let run3 = compile_and_run_bin("panic_elif", elif_src);
    assert!(!run3.status.success());
    let stderr3 = String::from_utf8_lossy(&run3.stderr);
    assert!(
        stderr3.contains("korr panic at main.kr:7:"),
        "expected elif panic mapped to line 7, got:\n{stderr3}"
    );

    let entry = "\
mod helper
fn main()
  let mut xs = Vec<int>::new()
  let _ = helper::one()
  let x = xs[99]
  println(\"{x}\")
";
    let helper_mod = "\
pub fn one() int
  1
";
    assert_eq!(
        diagnostics_project(entry, &[("helper", helper_mod)]),
        r#"{"errors":[]}"#
    );
    let units = emit_units(entry, &[("helper", helper_mod)]).expect("emit_units");
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_fuzz_stress_units_{id}"));
    fs::create_dir_all(&dir).expect("mkdir");
    for (rel, content) in &units {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("mkdir parent");
        }
        fs::write(&path, content).expect("write unit");
    }
    let bin_path = dir.join("units_bin");
    let compile = Command::new("rustc")
        .args(["--edition", "2021"])
        .arg(dir.join("main.rs"))
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("rustc");
    assert!(
        compile.status.success(),
        "units rustc failed:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run4 = Command::new(&bin_path).output().expect("run units_bin");
    let _ = fs::remove_dir_all(&dir);
    assert!(!run4.status.success());
    let stderr4 = String::from_utf8_lossy(&run4.stderr);
    assert!(
        stderr4.contains("korr panic at main.kr:5:"),
        "expected emit_units panic mapped to line 5, got:\n{stderr4}"
    );
}

#[test]
fn stress_json_pipeline_and_worker_pool() {
    let src = "\
struct ParseStageErr
  msg String

struct WorkerErr
  worker int
  detail String

trait Transform
  fn apply(self r, v r int) int
  fn label(self r) String

struct ScaleTransform
  factor int

struct OffsetTransform
  delta int

impl Transform for ScaleTransform
  fn apply(self r, v r int) int
    v * self.factor
  fn label(self r) String
    \"scale\"

impl Transform for OffsetTransform
  fn apply(self r, v r int) int
    v + self.delta
  fn label(self r) String
    \"offset\"

fn run_transforms(pipeline own Vec<dyn Transform>, seed r int) int
  let mut acc = seed
  for t in pipeline
    acc = t.apply(acc)
  acc

fn parse_job_payload(raw r String) Json!ParseStageErr
  match json_parse(raw)
    Ok(doc) => Ok(doc)
    Err(_) => Err(ParseStageErr{msg: \"invalid-json\"})

fn extract_score(doc r Json, worker_id r int) int!WorkerErr
  let active = doc.get(\"active\").as_bool()
  if !active
    return Err(WorkerErr{worker: worker_id, detail: \"inactive\"})
  let nums = doc.get(\"nums\")
  if nums.len() == 0
    return Err(WorkerErr{worker: worker_id, detail: \"empty-nums\"})
  let mut sum = 0
  for i in 0..nums.len()
    sum += nums.at(i).as_int()
  Ok(sum)

fn run_job(raw r String, worker_id r int) int!(ParseStageErr | WorkerErr)
  let doc = parse_job_payload(raw)?
  let score = extract_score(doc, worker_id)?
  Ok(score)

fn build_payload(tag r String, a r int, b r int, active r bool) String
  let mut root = Json::obj()
  root.set(\"tag\", Json::str(tag))
  root.set(\"active\", Json::bool(active))
  let mut nums = Json::arr()
  nums.push(Json::int(a))
  nums.push(Json::int(b))
  root.set(\"nums\", nums)
  json_stringify(root)

fn worker_task(
  worker_id r int,
  payload own String,
  res_tx own Sender<int>,
  audit_tx own Sender<String>,
)
  defer audit_tx.send(\"done:{worker_id}\")
  match run_job(payload, worker_id)
    Ok(score) =>
      let _ = res_tx.send(score)
    Err(_) =>
      let _ = res_tx.send(-1)

fn main() int!Error
  let bad_parse = run_job(\"{broken\", 1)
  match bad_parse
    Ok(_) => assert(false)
    Err(ParseStageErr(e)) => assert_eq(e.msg, \"invalid-json\")
    Err(WorkerErr(_)) => assert(false)

  let inactive_payload = build_payload(\"skip\", 1, 2, false)
  match run_job(inactive_payload, 2)
    Ok(_) => assert(false)
    Err(ParseStageErr(_)) => assert(false)
    Err(WorkerErr(e)) =>
      assert_eq(e.worker, 2)
      assert_eq(e.detail, \"inactive\")

  let p1 = build_payload(\"w1\", 3, 4, true)
  let p2 = build_payload(\"w2\", 5, 6, true)

  let (tx1, rx1) = channel<int>()
  let (tx2, rx2) = channel<int>()
  let (audit_tx1, audit_rx1) = channel<String>()
  let (audit_tx2, audit_rx2) = channel<String>()

  let h1 = spawn(move || worker_task(1, p1, tx1, audit_tx1))
  let h2 = spawn(move || worker_task(2, p2, tx2, audit_tx2))

  let mut total = 0
  let mut got1 = false
  let mut got2 = false
  for _step in 0..2
    select
      v = rx1.recv() =>
        assert(!got1)
        got1 = true
        total += v
      v = rx2.recv() =>
        assert(!got2)
        got2 = true
        total += v
      timeout(5000) =>
        assert(false)

  h1.join()
  h2.join()
  assert(got1 && got2)
  assert_eq(total, 18)

  let a1 = audit_rx1.recv_timeout(1000).unwrap_or(\"missing\")
  let a2 = audit_rx2.recv_timeout(1000).unwrap_or(\"missing\")
  assert_eq(a1, \"done:1\")
  assert_eq(a2, \"done:2\")

  let mut pipeline Vec<dyn Transform> = Vec<dyn Transform>::new()
  pipeline.push(ScaleTransform{factor: 2})
  pipeline.push(OffsetTransform{delta: 6})
  let final_score = run_transforms(pipeline, total)
  assert_eq(final_score, 42)

  let mut summary = Json::obj()
  summary.set(\"total\", Json::int(total))
  summary.set(\"final\", Json::int(final_score))
  let summary_str = json_stringify(summary)
  let reparsed = json_parse(summary_str)?
  assert_eq(reparsed.get(\"total\").as_int(), 18)
  assert_eq(reparsed.get(\"final\").as_int(), 42)
  println(\"stress_ok\")
  Ok(0)
";
    let run = compile_and_run_bin("stress_pool", src);
    assert!(
        run.status.success(),
        "stress test failed\n--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "stress_ok");
}
