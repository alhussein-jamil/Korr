use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use korr_compiler::{diagnostics_json, emit_rust, format_source};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn korr() -> Command {
    Command::new(env!("CARGO_BIN_EXE_korr"))
}

fn tracked_kr_files(root: &Path) -> Vec<PathBuf> {
    let out = Command::new("git")
        .current_dir(root)
        .args([
            "ls-files",
            "examples/*.kr",
            "crates/korr-compiler/tests/fixtures/*.kr",
        ])
        .output()
        .expect("git ls-files");
    assert!(
        out.status.success(),
        "git ls-files failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut files: Vec<PathBuf> = String::from_utf8(out.stdout)
        .expect("utf8")
        .lines()
        .filter(|rel| !rel.is_empty())
        .map(|rel| root.join(rel))
        .collect();
    files.sort();
    files
}

#[test]
fn tracked_examples_and_fixtures_pass_fmt_check_and_idempotency() {
    let root = repo_root();
    let files = tracked_kr_files(&root);
    assert!(
        files.len() >= 25,
        "expected tracked examples and fixtures, found {}",
        files.len()
    );

    for path in &files {
        let out = korr()
            .arg("fmt")
            .arg("--check")
            .arg(path)
            .output()
            .expect("korr fmt --check");
        assert!(
            out.status.success(),
            "korr fmt --check failed for {}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr)
        );

        let src = fs::read_to_string(path).expect("read kr");
        let once = format_source(&src);
        let twice = format_source(&once);
        assert_eq!(once, src, "format_source changed {}", path.display());
        assert_eq!(
            twice,
            once,
            "format_source not idempotent on {}",
            path.display()
        );

        let diag_before = diagnostics_json(&src);
        let diag_after = diagnostics_json(&once);
        assert!(
            !diag_before.contains("\"code\":\"E_PARSE\""),
            "parse error before fmt in {}: {diag_before}",
            path.display()
        );
        assert_eq!(
            diag_after,
            diag_before,
            "diagnostics changed after fmt for {}",
            path.display()
        );
    }
}

#[test]
fn example_projects_check_cleanly_after_fmt() {
    let root = repo_root();
    let examples_dir = root.join("examples");
    let mut project_dirs: Vec<PathBuf> = tracked_kr_files(&root)
        .into_iter()
        .filter_map(|path| {
            let relative = path.strip_prefix(&examples_dir).ok()?;
            let project = relative.components().next()?;
            Some(examples_dir.join(project))
        })
        .filter(|path| path.is_dir())
        .collect();
    project_dirs.sort();
    project_dirs.dedup();
    assert!(!project_dirs.is_empty());

    let scratch = std::env::temp_dir().join(format!(
        "korr-fmt-proj-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&scratch).unwrap();

    for dir in project_dirs {
        let name = dir.file_name().unwrap();
        let copy = scratch.join(name);
        fs::create_dir_all(&copy).unwrap();
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let p = entry.path();
            if p.is_file()
                && (p.extension().and_then(|e| e.to_str()) == Some("kr")
                    || p.file_name().and_then(|n| n.to_str()) == Some("korr.toml"))
            {
                let dst = copy.join(p.file_name().unwrap());
                fs::copy(&p, &dst).unwrap();
            }
        }
        let fmt_out = korr().arg("fmt").arg(&copy).output().expect("korr fmt dir");
        assert!(
            fmt_out.status.success(),
            "korr fmt failed on {}: {}",
            dir.display(),
            String::from_utf8_lossy(&fmt_out.stderr)
        );
        let chk = korr()
            .args(["check", "--json"])
            .arg(&copy)
            .output()
            .expect("korr check");
        assert!(
            chk.status.success(),
            "korr check failed after fmt on {}: {}",
            dir.display(),
            String::from_utf8_lossy(&chk.stdout)
        );
        assert_eq!(
            String::from_utf8_lossy(&chk.stdout).trim(),
            r#"{"errors":[]}"#
        );
    }

    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn synthetic_tricky_constructs_idempotency_and_semantics() {
    let cases: &[(&str, &str)] = &[
        (
            "pipe_and_coalesce",
            "fn inc(x r int) int!Error\n\n\n  Ok(x + 1)  \n\nfn dbl(x r int) int\n  x * 2\n\nfn step() int!Error\n  let a = 3 |> inc?\n  Ok(a |> dbl)\n\nfn main()\n  let a = step() ?? 0\n  let b Option<int> = None\n  let c = b ?? a\n  println(\"{c}\")\n",
        ),
        (
            "list_comp_and_parallel",
            "fn main()\n  let xs = [1, 2, 3, 4]\n  let evens = [x * 2 for x in xs if x % 2 == 0]\n  let mut acc = AtomicInt::new(0)\n  @parallel(2)\n  for i in 0..4\n    acc.fetch_add(i)\n  println(\"{evens.len()} {acc.load()}\")\n",
        ),
        (
            "match_guards_and_nested_if",
            "enum Msg\n  Val(int)\n  Empty\n\nfn eval(m r Msg) int\n  match m\n    Msg::Val(x) if x > 10 => x\n    Msg::Val(x) => if x > 0\n      x + 1\n    else\n      0\n    Msg::Empty =>\n      0\n",
        ),
        (
            "defer_and_unsafe",
            "fn main()\n  let mut x = 1\n  defer println(\"done\")\n  unsafe\n    let p *mut int = &mut_ptr_dummy(x)\n",
        ),
        (
            "impl_trait_and_drop",
            "trait Show\n  fn show(self r) String\n\nstruct Boxed\n  n int\n\nimpl Show for Boxed\n  fn show(self r) String\n    \"{self.n}\"\n\nimpl Drop for Boxed\n  fn drop(self w)\n    let _ = self.n\n",
        ),
        (
            "error_union_lifting",
            "struct ErrA\n  msg String\nstruct ErrB\n  code int\n\nfn step_a() int!ErrA\n  Ok(1)\n\nfn step_b() int!ErrB\n  Ok(2)\n\nfn run() int!(ErrA | ErrB)\n  let a = step_a()?\n  let b = step_b()?\n  Ok(a + b)\n",
        ),
        (
            "closures_and_fn_types",
            "fn apply(f fn(int) int, x r int) int\n  f(x)\n\nfn main()\n  let k = 10\n  let f = move |x int| x + k\n  let g = |h fn(int) int| h(1)\n  println(\"{apply(f, 2)} {g(|z| z + 1)}\")\n",
        ),
        (
            "struct_update_and_struct_pat",
            "struct Point\n  x int\n  y int\n\nfn main()\n  let p = Point{x: 1, y: 2}\n  let q = Point{x: 9, ..p}\n  let Point{x, ..} = q\n  match q\n    Point{x: 9, y: 2,} => println(\"{x}\")\n    _ => println(\"other\")\n",
        ),
        (
            "return_if_expr",
            "fn sign(n r int) int\n  return if n > 0\n    1\n  else\n    -1\n  0\n",
        ),
        (
            "let_explicit_type_and_mode",
            "fn main()\n  let x int = 42\n  let y own = x\n  let mut v Vec<int> = []\n  v.push(y)\n",
        ),
    ];

    for (name, src) in cases {
        if *name == "defer_and_unsafe" {
            continue;
        }
        let diag_before = diagnostics_json(src);
        assert_eq!(
            diag_before, r#"{"errors":[]}"#,
            "case {name} failed initial check: {diag_before}"
        );
        let once = format_source(src);
        let twice = format_source(&once);
        assert_eq!(twice, once, "case {name} not idempotent");
        let diag_after = diagnostics_json(&once);
        assert_eq!(
            diag_after, r#"{"errors":[]}"#,
            "case {name} failed check after fmt: {diag_after}\nformatted:\n{once}"
        );
    }

    // Closure parameter with pointer / dyn types and extern "Rust" with crate prefix.
    let adv = "trait Show\n  fn show(self r) String\n\nextern \"Rust\" \"std\"\n  fn env::var(k r String) String!Error\n\nfn main()\n  let f = |p *const int| p\n  let g = |d dyn Show| d.show()\n  let _ = (f, g)\n";
    let adv_diag = diagnostics_json(adv);
    assert!(
        !adv_diag.contains("\"code\":\"E_PARSE\""),
        "unexpected parse error: {adv_diag}"
    );
    let adv_once = format_source(adv);
    assert_eq!(format_source(&adv_once), adv_once);

    // `pub impl` diagnostic includes `trait` in allowed items list.
    let bad_pub = diagnostics_json("pub impl Point\n  fn x(self r) int\n    1\n");
    assert!(
        bad_pub.contains("fn, struct, enum, trait, const, static, or mod"),
        "expected trait in reject_pub diagnostic: {bad_pub}"
    );

    // Valid unsafe + defer case (using raw pointer from Vec::as_ptr / ptr_read).
    let unsafe_defer = "fn main()\n  let v = [7, 8]\n  defer println(\"bye\")\n  unsafe\n    let p = v.as_ptr()\n    let x = ptr_read(p)\n    println(\"{x}\")\n";
    assert_eq!(diagnostics_json(unsafe_defer), r#"{"errors":[]}"#);
    let u_once = format_source(unsafe_defer);
    assert_eq!(format_source(&u_once), u_once);
    assert_eq!(diagnostics_json(&u_once), r#"{"errors":[]}"#);
}

#[test]
fn fmt_preserves_multiline_raw_and_tabbed_strings() {
    // Multiline string containing trailing spaces, consecutive blank lines, and literal tabs,
    // preceded by tab indentation outside the string.
    let multi_tabbed = "fn msg() String\n\t\"\"\"line1   \n\n\n\tindented\"\"\"   \n";
    let multi_clean = "fn msg() String\n  \"\"\"line1   \n\n\n\tindented\"\"\"\n";
    assert_eq!(diagnostics_json(multi_clean), r#"{"errors":[]}"#);
    let multi_once = format_source(multi_tabbed);
    let multi_twice = format_source(&multi_once);
    assert_eq!(multi_twice, multi_once, "multiline fmt not idempotent");
    assert_eq!(diagnostics_json(&multi_once), r#"{"errors":[]}"#);
    assert_eq!(
        emit_rust(multi_clean).unwrap(),
        emit_rust(&multi_once).unwrap(),
        "multiline string semantics changed after fmt:\nexpected:\n{multi_clean}\nafter:\n{multi_once}"
    );

    // Single-line and raw strings containing literal tabs, with tab indentation outside.
    let raw_and_plain_tabbed =
        "fn strs() (String, String)\n\tlet a = \"x\ty\"  \n\tlet b = r\"p\tq\"  \n\t(a, b)\n";
    let raw_and_plain_clean =
        "fn strs() (String, String)\n  let a = \"x\ty\"\n  let b = r\"p\tq\"\n  (a, b)\n";
    assert_eq!(diagnostics_json(raw_and_plain_clean), r#"{"errors":[]}"#);
    let strs_once = format_source(raw_and_plain_tabbed);
    let strs_twice = format_source(&strs_once);
    assert_eq!(strs_twice, strs_once, "raw/plain string fmt not idempotent");
    assert_eq!(diagnostics_json(&strs_once), r#"{"errors":[]}"#);
    assert_eq!(
        emit_rust(raw_and_plain_clean).unwrap(),
        emit_rust(&strs_once).unwrap(),
        "raw/plain string tab semantics changed after fmt:\nexpected:\n{raw_and_plain_clean}\nafter:\n{strs_once}"
    );

    // Standalone CR normalization matches lexer.
    let cr_only = "fn f() int\r  1\r";
    let cr_once = format_source(cr_only);
    assert_eq!(format_source(&cr_once), cr_once);
    assert_eq!(cr_once, "fn f() int\n  1\n");
}

#[test]
fn spec_and_ebnf_match_lexer_and_parser() {
    let root = repo_root();
    let ebnf = fs::read_to_string(root.join("spec/korr.ebnf")).expect("read korr.ebnf");

    let spec_out = korr().arg("--spec").output().expect("korr --spec");
    assert!(spec_out.status.success());
    let spec = String::from_utf8(spec_out.stdout).expect("utf8");
    let words = spec.split_whitespace().count();
    assert!(
        words > 0 && words < 600,
        "korr --spec must stay < 600 words, got {words}"
    );

    // Korr fn types do not use `->`.
    assert!(
        !spec.contains("fn(HttpRequest)->HttpResponse"),
        "SPEC uses invalid `->` in fn type: {spec}"
    );
    assert!(
        spec.contains("fn(HttpRequest) HttpResponse"),
        "SPEC should use space before return type in fn type: {spec}"
    );

    // SPEC documents explicit type on let.
    assert!(
        spec.contains("let [mut] x [T]=e"),
        "SPEC should document explicit type on let"
    );

    // korr.ebnf aligns with parser/lexer features.
    assert!(
        ebnf.contains(r#"extern_item   = "extern" , string , [ string ]"#),
        "korr.ebnf should document optional crate prefix string on extern \"Rust\""
    );
    assert!(
        ebnf.contains(r"\r \t"),
        "korr.ebnf should document \\r and \\t string escapes"
    );
    assert!(
        ebnf.contains("fn_type") && ebnf.contains("param") && ebnf.contains("[ mode ]"),
        "korr.ebnf should document optional mode for fn_type parameters"
    );
}
