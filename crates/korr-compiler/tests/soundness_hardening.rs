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

#[test]
fn generic_tuple_inference_rejects_mixed_arguments() {
    let source = "\
fn first<T>(pair own (T, T)) T
  let (a, b) = pair
  a
fn main()
  let value = first((1, \"wrong\"))
";
    let diagnostics = diagnostics_json(source);
    assert!(diagnostics.contains("E_TYPE"), "{diagnostics}");
    assert!(diagnostics.contains("expected (int, int)"), "{diagnostics}");
}

#[test]
fn tuple_generics_infer_result_and_enforce_trait_bounds() {
    let source = "\
trait Measure
  fn measure(self r) int
struct Count
  value int
impl Measure for Count
  fn measure(self r) int
    self.value
fn first<T: Measure>(pair own (T, T)) T
  let (a, b) = pair
  a
fn main()
  let value = first((Count{value: 7}, Count{value: 9}))
  print(value.measure())
";
    let run = Scratch::new().compile_and_run(source);
    assert!(run.status.success());
    assert_eq!(run.stdout, b"7\n");

    let invalid = source.replace("(Count{value: 7}, Count{value: 9})", "(1, 2)");
    let diagnostics = diagnostics_json(&invalid);
    assert!(
        diagnostics.contains("int does not implement Measure"),
        "{diagnostics}"
    );
}

#[test]
fn self_referential_import_reports_diagnostic_instead_of_overflowing() {
    for source in ["use missing\n", "mod nested\n  use missing\n"] {
        let diagnostics = diagnostics_json(source);
        assert!(diagnostics.contains("E_UNDEF"), "{diagnostics}");
        assert!(
            diagnostics.contains("undefined import missing"),
            "{diagnostics}"
        );
    }
}

#[test]
fn native_expression_lowering_preserves_grouping_and_short_circuiting() {
    let source = "\
fn hit(count w int) bool
  count += 1
  true
fn main()
  let mut count = 0
  assert(!(false && hit(count)))
  assert_eq(count, 0)
  assert_eq(-(1.0 + 2.0), -3.0)
  assert_eq(10000000000000000.0 + (-10000000000000000.0 + 1.0), 0.0)
  assert_eq(1.0 * (10.0 / 3.0), 10.0 / 3.0)
  assert((1 < 2) == (3 < 4))
  print(42)
";
    let run = Scratch::new().compile_and_run(source);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"42\n");
}

#[test]
fn mutable_copy_parameters_read_write_and_reborrow_correctly() {
    let source = "\
fn bump(value w int)
  value += 1
fn echo(value r int) int
  value
fn update(value w int) int
  bump(value)
  value *= 3
  value = value - 1
  echo(value)
fn flip(value w bool)
  value = !value
struct Pair
  value int
fn replace(pair w Pair)
  pair = Pair{value: pair.value + 1}
fn arrays(left w [int; 2], right w [int; 2]) [int; 2]
  left += right
  left + right
fn main()
  let mut value = 1
  assert_eq(update(value), 5)
  assert_eq(value, 5)
  let mut flag = true
  flip(flag)
  assert(!flag)
  let mut pair = Pair{value: 7}
  replace(pair)
  assert_eq(pair.value, 8)
  let mut left [int; 2] = [1, 2]
  let mut right [int; 2] = [3, 4]
  let result = arrays(left, right)
  assert_eq(result[0], 7)
  assert_eq(result[1], 10)
  print(42)
";
    let run = Scratch::new().compile_and_run(source);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"42\n");
}

#[test]
fn declared_type_names_and_generic_arities_are_checked_before_rust_lowering() {
    for (source, expected) in [
        (
            "fn missing(value r Missing)\n  print(1)\n",
            "undefined type Missing",
        ),
        ("struct Broken\n  value Missing\n", "undefined type Missing"),
        ("enum Broken\n  Value(Missing)\n", "undefined type Missing"),
        (
            "extern \"Rust\"\n  fn external(value r Missing)\n",
            "undefined type Missing",
        ),
        (
            "trait Broken\n  fn value(self r) Missing\n",
            "undefined type Missing",
        ),
        (
            "fn main()\n  let closure = |value Missing| 1\n",
            "undefined type Missing",
        ),
        (
            "struct Cell<T>\n  value T\nfn bad(value r Cell)\n  print(1)\n",
            "Cell expects 1 type arguments, found 0",
        ),
        (
            "struct Broken\n  value HashMap<String>\n",
            "HashMap expects 2 type arguments, found 1",
        ),
        (
            "enum Broken\n  Value(Option<int, int>)\n",
            "Option expects 1 type arguments, found 2",
        ),
        (
            "fn bad(value r AtomicInt<int>)\n  print(1)\n",
            "AtomicInt expects 0 type arguments, found 1",
        ),
        (
            "fn bad(value r Vec)\n  print(1)\n",
            "Vec expects 1 type arguments, found 0",
        ),
        (
            "fn bad(value r Vec<int, String>)\n  print(1)\n",
            "Vec expects 1 type arguments, found 2",
        ),
        (
            "fn bad(value r int<String>)\n  print(1)\n",
            "int expects 0 type arguments, found 1",
        ),
        (
            "fn bad(value r missing::int)\n  print(1)\n",
            "undefined type missing::int",
        ),
    ] {
        let diagnostics = diagnostics_json(source);
        assert!(diagnostics.contains(expected), "{source}\n{diagnostics}");
        assert!(emit_rust(source).is_err());
    }
    let source = "\
struct Cell<T>
  value T
enum Wrapped<T>
  Value(Cell<T>)
trait Identity
  fn identity(self r) Self
fn valid<T>(value own Wrapped<T>) Wrapped<T>
  value
";
    assert_eq!(diagnostics_json(source), r#"{"errors":[]}"#);
}

#[test]
fn same_named_module_types_keep_distinct_identity_in_native_lowering() {
    let source = "\
mod numbers
  pub struct Item
    value int
  pub fn identity(value r Item) int
    value.value
mod words
  pub struct Item
    value String
  pub fn identity(value r Item) String
    \"{value.value}\"
fn main()
  let number = numbers::Item{value: 7}
  let text = words::Item{value: \"hello\"}
  print(numbers::identity(number))
  print(words::identity(text))
";
    let run = Scratch::new().compile_and_run(source);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"7\nhello\n");
}

#[test]
fn scoped_methods_enums_annotations_and_inherited_types_compile_natively() {
    let source = "\
struct Root
  value int
mod numbers
  pub struct Item
    value int
  impl Item
    fn read(self r) int
      self.value
  pub enum Value
    Full(int)
  pub fn unpack(value r Value) int
    match value
      Value::Full(number) => number
mod words
  pub struct Item
    value String
  impl Item
    fn read(self r) String
      \"{self.value}\"
  pub enum Value
    Full(String)
  pub fn unpack(value r Value) String
    match value
      Value::Full(text) => \"{text}\"
  pub struct Option
    value int
  impl Option
    fn is_some(self r) int
      self.value
mod outer
  pub struct Item
    value int
  pub mod inner
    pub fn from_root(value r Root) int
      value.value
    pub fn from_parent(value r Item) int
      value.value
    pub fn generic<T>(value own T) T
      let copy T = value
      copy
    pub fn demo() int
      let value Item = Item{value: 9}
      let root Root = Root{value: 4}
      generic(from_parent(value) + from_root(root))
fn main()
  let number = numbers::Item{value: 7}
  let text = words::Item{value: \"hello\"}
  print(number.read())
  print(text.read())
  print(numbers::unpack(numbers::Value::Full(8)))
  print(words::unpack(words::Value::Full(\"world\")))
  let custom = words::Option{value: 11}
  print(custom.is_some())
  print(outer::inner::demo())
";
    let run = Scratch::new().compile_and_run(source);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"7\nhello\n8\nworld\n11\n13\n");
}
