use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use korr_compiler::{diagnostics_json, emit_rust};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let sequence = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("korr-soundness-{}-{sequence}", std::process::id()));
        fs::create_dir_all(&path).expect("create scratch directory");
        Self(path)
    }

    fn compile_and_run(&self, source: &str) -> Output {
        assert_eq!(
            diagnostics_json(source),
            r#"{"errors":[]}"#,
            "valid source produced diagnostics:\n{source}"
        );
        let rust = emit_rust(source).expect("emit accepted Korr source");
        let rust_path = self.0.join("main.rs");
        let bin_path = self.0.join("main");
        fs::write(&rust_path, rust).expect("write emitted Rust");
        let compile = Command::new("rustc")
            .args(["--edition", "2021"])
            .arg(&rust_path)
            .arg("-o")
            .arg(&bin_path)
            .output()
            .expect("run rustc");
        assert!(
            compile.status.success(),
            "emitted Rust failed to compile:\n{}",
            String::from_utf8_lossy(&compile.stderr)
        );
        Command::new(bin_path).output().expect("run native program")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn generic_trait_enum_and_error_union_pipeline_compile_and_run() {
    let source = "\
trait Measure
  fn measure(self r) int

struct Cell<T>
  value T
  label String

impl Measure for Cell<int>
  fn measure(self r) int
    self.value

fn measure<T: Measure>(cell r T) int
  cell.measure()

enum Slot<T>
  Empty
  Full(T)

struct IoErr
  code int

struct ParseErr
  code int

fn read_value(fail r bool) int!IoErr
  if fail
    return Err(IoErr{code: 1})
  Ok(5)

fn parse_value(fail r bool) int!ParseErr
  if fail
    return Err(ParseErr{code: 2})
  Ok(7)

fn combined(fail r int) int!(IoErr | ParseErr)
  let a = read_value(fail == 1)?
  let b = parse_value(fail == 2)?
  Ok(a + b)

fn add_one(value r int) int
  value + 1

fn main()
  let cell = Cell{value: 3, label: \"original\"}
  let updated = Cell{label: \"updated\", ..cell}
  let measured = measure(updated)
  let value = combined(0) ?? 0 |> add_one
  let slot = Slot::Full(value)
  match slot
    Slot::Empty => print(0)
    Slot::Full(n) => print(measured + n)
";

    let run = Scratch::new().compile_and_run(source);
    assert!(
        run.status.success(),
        "native execution failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"16\n");
}

#[test]
fn partial_moves_move_closures_and_defer_across_try_compile_and_run() {
    let source = "\
struct Pair
  left String
  right String

fn fallible(fail r bool) int!String
  if fail
    return Err(\"failed\")
  Ok(5)

fn take(text own String) int
  text.len()

fn through_try(fail r bool) int!String
  defer println(\"cleanup\")
  let value = fallible(fail)?
  Ok(value)

fn main()
  let pair = Pair{left: \"a\", right: \"bc\"}
  let left_len = take(pair.left)
  let suffix = \"!\"
  let join = move |text String| text + suffix
  let joined = join(pair.right)
  let success = through_try(false) ?? 0
  let failure = through_try(true) ?? -1
  print(left_len + joined.len() + success + failure)
";

    let run = Scratch::new().compile_and_run(source);
    assert!(
        run.status.success(),
        "native execution failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"cleanup\ncleanup\n8\n");
}
