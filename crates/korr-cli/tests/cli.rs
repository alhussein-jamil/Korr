use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn korr() -> Command {
    Command::new(env!("CARGO_BIN_EXE_korr"))
}

fn scratch(label: &str) -> PathBuf {
    let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("korr-{label}-{pid}-{nanos}-{n}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn read_bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for ent in fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display())) {
        let ent = ent.unwrap_or_else(|e| panic!("dirent: {e}"));
        names.push(ent.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    names
}

fn has_debug_artifact(dir: &Path) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    let mut seen = 0u32;
    while let Some(cur) = stack.pop() {
        seen += 1;
        if seen > 10_000 {
            break;
        }
        let Ok(rd) = fs::read_dir(&cur) else { continue };
        for ent in rd.flatten() {
            let path = ent.path();
            if !path.is_dir() {
                continue;
            }
            let debug = path.file_name().and_then(|s| s.to_str()) == Some("debug");
            let under_target = path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                == Some("target");
            if debug
                && under_target
                && fs::read_dir(&path)
                    .ok()
                    .is_some_and(|mut it| it.next().is_some())
            {
                return true;
            }
            stack.push(path);
        }
    }
    false
}

fn contains_file(dir: &Path, file_name: &str) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    let mut seen = 0u32;
    while let Some(cur) = stack.pop() {
        seen += 1;
        if seen > 10_000 {
            break;
        }
        let Ok(rd) = fs::read_dir(&cur) else { continue };
        for ent in rd.flatten() {
            let path = ent.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.file_name().and_then(|s| s.to_str()) == Some(file_name) {
                return true;
            }
        }
    }
    false
}

#[test]
fn version_flags_print_version() {
    for flag in ["--version", "-V"] {
        let out = korr().arg(flag).output().expect("spawn korr");
        assert!(out.status.success(), "{flag} status {:?}", out.status);
        let stdout = String::from_utf8(out.stdout).expect("stdout utf8");
        assert!(
            stdout.contains(env!("CARGO_PKG_VERSION")),
            "{flag} stdout {stdout:?}"
        );
    }
}

#[test]
fn help_flags_mention_fmt_check() {
    for flag in ["--help", "-h"] {
        let out = korr().arg(flag).output().expect("spawn korr");
        assert!(out.status.success(), "{flag} status {:?}", out.status);
        let stdout = String::from_utf8(out.stdout).expect("stdout utf8");
        assert!(stdout.contains("fmt"), "{flag} stdout {stdout:?}");
        assert!(stdout.contains("--check"), "{flag} stdout {stdout:?}");
    }
}

#[test]
fn fmt_check_clean_file_unchanged() {
    let dir = scratch("fmt-clean");
    let file = dir.join("a.kr");
    let src = b"fn main()\n  print(1)\n";
    fs::write(&file, src).expect("write");
    let out = korr()
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .expect("spawn");
    assert!(
        out.status.success(),
        "stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(read_bytes(&file), src);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fmt_check_dirty_file_unchanged() {
    let dir = scratch("fmt-dirty");
    let file = dir.join("a.kr");
    let src = b"fn main()\n  print(1) \n";
    fs::write(&file, src).expect("write");
    let out = korr()
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .expect("spawn");
    assert!(!out.status.success(), "dirty file should fail fmt --check");
    assert_eq!(read_bytes(&file), src);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fmt_check_tab_unchanged() {
    let dir = scratch("fmt-tab");
    let file = dir.join("a.kr");
    let src = b"fn main()\n\tprint(1)\n";
    fs::write(&file, src).expect("write");
    let out = korr()
        .arg("fmt")
        .arg("--check")
        .arg(&file)
        .output()
        .expect("spawn");
    assert!(!out.status.success(), "tab file should fail fmt --check");
    assert_eq!(read_bytes(&file), src);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn fmt_refuses_parse_error() {
    let dir = scratch("fmt-parse");
    let file = dir.join("a.kr");
    let src = b"fn\n";
    fs::write(&file, src).expect("write");
    let out = korr().arg("fmt").arg(&file).output().expect("spawn");
    assert!(!out.status.success(), "E_PARSE should fail fmt");
    assert_eq!(read_bytes(&file), src);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn standalone_run_uses_xdg_cache() {
    let dir = scratch("run-src");
    let cache = scratch("run-cache");
    fs::write(dir.join("app.kr"), "fn main()\n  print(7)\n").expect("write app.kr");
    let out = korr()
        .current_dir(&dir)
        .env("XDG_CACHE_HOME", &cache)
        .env_remove("CARGO_TARGET_DIR")
        .arg("run")
        .arg(dir.join("app.kr"))
        .output()
        .expect("spawn");
    assert!(
        out.status.success(),
        "status {:?} stdout {} stderr {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "7");
    assert!(
        !dir.join("target").exists(),
        "standalone run created {}",
        dir.join("target").display()
    );
    assert!(!dir.join("korr.toml").exists());
    assert_eq!(names_in(&dir), vec!["app.kr".to_string()]);
    let cache_root = cache.join("korr");
    assert!(
        cache_root.is_dir(),
        "missing cache {}",
        cache_root.display()
    );
    assert!(!cache_root.starts_with(&dir), "cache landed inside source");
    assert!(
        contains_file(&cache_root, "Cargo.toml"),
        "cache missing Cargo.toml"
    );
    assert!(has_debug_artifact(&cache_root), "cache missing debug build");
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&cache);
}

#[test]
fn fmt_expands_tabs() {
    let dir = scratch("fmt-tab-write");
    let file = dir.join("a.kr");
    fs::write(&file, b"fn main()\n\tprint(1)\n").expect("write");
    let out = korr().arg("fmt").arg(&file).output().expect("spawn");
    assert!(
        out.status.success(),
        "stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(read_bytes(&file), b"fn main()\n  print(1)\n");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn standalone_files_get_distinct_caches() {
    let dir = scratch("two-src");
    let cache = scratch("two-cache");
    fs::write(dir.join("a.kr"), "fn main()\n  print(1)\n").expect("write a");
    fs::write(dir.join("b.kr"), "fn main()\n  print(2)\n").expect("write b");
    for (file, expect) in [("a.kr", "1"), ("b.kr", "2")] {
        let out = korr()
            .current_dir(&dir)
            .env("XDG_CACHE_HOME", &cache)
            .env_remove("CARGO_TARGET_DIR")
            .arg("run")
            .arg(dir.join(file))
            .output()
            .expect("spawn");
        assert!(
            out.status.success(),
            "{file} status {:?} stderr {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), expect);
    }
    let pkgs: Vec<_> = fs::read_dir(cache.join("korr"))
        .expect("cache")
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(pkgs.len() >= 2, "shared cache package: {pkgs:?}");
    assert!(!dir.join("target").exists());
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&cache);
}

#[test]
fn native_div_zero_exits() {
    let dir = scratch("div0");
    let cache = scratch("div0-cache");
    fs::write(dir.join("app.kr"), "fn main()\n  print(1/0)\n").expect("write");
    let out = korr()
        .current_dir(&dir)
        .env("XDG_CACHE_HOME", &cache)
        .env_remove("CARGO_TARGET_DIR")
        .arg("run")
        .arg(dir.join("app.kr"))
        .output()
        .expect("spawn");
    assert!(!out.status.success(), "div zero should fail");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("division by zero"), "{err}");
    assert!(!err.contains("panicked"), "{err}");
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&cache);
}

#[test]
fn standalone_run_default_cache_is_tmpdir() {
    let dir = scratch("run-tmp-src");
    let tmp = scratch("run-tmp-root");
    fs::write(dir.join("app.kr"), "fn main()\n  print(7)\n").expect("write app.kr");
    let out = korr()
        .current_dir(&dir)
        .env("TMPDIR", &tmp)
        .env_remove("XDG_CACHE_HOME")
        .env_remove("CARGO_TARGET_DIR")
        .arg("run")
        .arg(dir.join("app.kr"))
        .output()
        .expect("spawn");
    assert!(
        out.status.success(),
        "status {:?} stdout {} stderr {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "7");
    assert!(
        !dir.join("target").exists(),
        "created {}",
        dir.join("target").display()
    );
    assert_eq!(names_in(&dir), vec!["app.kr".to_string()]);
    let cache_root = tmp.join("korr-cache");
    assert!(cache_root.is_dir(), "missing {}", cache_root.display());
    assert!(
        contains_file(&cache_root, "Cargo.toml"),
        "cache missing Cargo.toml"
    );
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn standalone_run_bare_relative_filename() {
    let dir = scratch("run-bare-rel");
    let tmp = scratch("run-bare-tmp");
    fs::write(dir.join("app.kr"), "fn main()\n  print(42)\n").expect("write app.kr");
    let out = korr()
        .current_dir(&dir)
        .env("TMPDIR", &tmp)
        .env_remove("XDG_CACHE_HOME")
        .env_remove("CARGO_TARGET_DIR")
        .arg("run")
        .arg("app.kr")
        .output()
        .expect("spawn");
    assert!(
        out.status.success(),
        "status {:?} stdout {} stderr {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "42");
    assert_eq!(names_in(&dir), vec!["app.kr".to_string()]);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn project_build_from_other_cwd_does_not_pollute_cwd() {
    let proj = scratch("proj-ext");
    let other = scratch("proj-cwd");
    fs::write(
        proj.join("korr.toml"),
        "[package]\nname = \"extproj\"\nversion = \"0.1.0\"\n",
    )
    .expect("write korr.toml");
    fs::write(proj.join("main.kr"), "fn main()\n  print(9)\n").expect("write main.kr");
    let out = korr()
        .current_dir(&other)
        .env_remove("CARGO_TARGET_DIR")
        .arg("build")
        .arg(&proj)
        .output()
        .expect("spawn");
    assert!(
        out.status.success(),
        "status {:?} stdout {} stderr {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !other.join("target").exists(),
        "polluted CWD with {}",
        other.join("target").display()
    );
    assert!(proj.join("target/korr-out/extproj").is_dir());
    let _ = fs::remove_dir_all(&proj);
    let _ = fs::remove_dir_all(&other);
}

#[test]
fn completions_support_bash_zsh_fish_and_reject_invalid() {
    let bash_out = korr()
        .args(["completions", "bash"])
        .output()
        .expect("bash completions");
    assert!(
        bash_out.status.success(),
        "{}",
        String::from_utf8_lossy(&bash_out.stderr)
    );
    let bash_script = String::from_utf8(bash_out.stdout).expect("UTF-8 bash completion script");
    assert!(!bash_script.trim().is_empty());
    assert!(bash_script.contains("complete -o default -F _korr_complete korr"));
    assert!(bash_script.contains(
        "new init add remove check test run build fmt doc repl clean doctor lsp completions"
    ));
    assert!(bash_script.contains("bash zsh fish"));

    let zsh_out = korr()
        .args(["completions", "zsh"])
        .output()
        .expect("zsh completions");
    assert!(
        zsh_out.status.success(),
        "{}",
        String::from_utf8_lossy(&zsh_out.stderr)
    );
    let zsh_script = String::from_utf8(zsh_out.stdout).expect("UTF-8 zsh completion script");
    assert!(zsh_script.starts_with("#compdef korr\n"));
    for token in [
        "new",
        "init",
        "add",
        "remove",
        "completions",
        "check",
        "test",
        "run",
        "build",
        "fmt",
        "doc",
        "repl",
        "clean",
        "doctor",
        "lsp",
        "--spec",
        "--version",
        "--help",
        "--release",
        "--check",
        "--path",
        "--features",
        "bash",
        "zsh",
        "fish",
    ] {
        assert!(zsh_script.contains(token), "zsh missing {token}");
    }

    let fish_out = korr()
        .args(["completions", "fish"])
        .output()
        .expect("fish completions");
    assert!(
        fish_out.status.success(),
        "{}",
        String::from_utf8_lossy(&fish_out.stderr)
    );
    let fish_script = String::from_utf8(fish_out.stdout).expect("UTF-8 fish completion script");
    assert!(!fish_script.trim().is_empty());
    assert!(fish_script.contains("complete -c korr"));
    for token in [
        "new",
        "init",
        "add",
        "remove",
        "completions",
        "check",
        "test",
        "run",
        "build",
        "fmt",
        "doc",
        "repl",
        "clean",
        "doctor",
        "lsp",
        "-l spec",
        "-l version",
        "-l help",
        "-l release",
        "-l check",
        "-l path",
        "-l features",
        "'bash'",
        "'zsh'",
        "'fish'",
    ] {
        assert!(fish_script.contains(token), "fish missing {token}");
    }

    let invalid = korr()
        .args(["completions", "invalid"])
        .output()
        .expect("invalid shell");
    assert_eq!(invalid.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid.stderr)
        .contains("usage: korr completions <bash|zsh|fish>"));

    let missing = korr().arg("completions").output().expect("missing shell");
    assert_eq!(missing.status.code(), Some(2));
}

#[test]
fn spec_check_run_and_test() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root");

    let spec_out = korr().arg("--spec").output().expect("run korr --spec");
    assert!(
        spec_out.status.success(),
        "korr --spec failed: {}",
        String::from_utf8_lossy(&spec_out.stderr)
    );
    let spec = String::from_utf8_lossy(&spec_out.stdout);
    let words = spec.split_whitespace().count();
    assert!(
        words > 0 && words < 600,
        "unexpected --spec word count: {words}"
    );

    let mut child = korr()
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

    let mut bad_child = korr()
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

    let run_out = korr()
        .args(["run", "examples/e2e"])
        .current_dir(&root)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("run korr run examples/e2e");
    assert!(
        run_out.status.success(),
        "korr run examples/e2e failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "21");

    let test_out = korr()
        .args(["test", "examples/e2e"])
        .current_dir(&root)
        .env_remove("CARGO_TARGET_DIR")
        .output()
        .expect("run korr test examples/e2e");
    assert!(
        test_out.status.success(),
        "korr test examples/e2e failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&test_out.stdout),
        String::from_utf8_lossy(&test_out.stderr)
    );
}

#[test]
fn new_project_defaults_and_clean() {
    let parent = scratch("new-parent");
    let out = korr()
        .current_dir(&parent)
        .args(["new", "hello_app"])
        .output()
        .expect("korr new");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let proj = parent.join("hello_app");
    assert!(proj.join("korr.toml").is_file());
    assert!(proj.join("main.kr").is_file());
    assert!(proj.join(".gitignore").is_file());

    // Default path = "." for check, test, run, fmt --check, clean
    let chk = korr()
        .current_dir(&proj)
        .arg("check")
        .output()
        .expect("check");
    assert!(chk.status.success());
    assert_eq!(
        String::from_utf8_lossy(&chk.stdout).trim(),
        r#"{"errors":[]}"#
    );

    let fmt = korr()
        .current_dir(&proj)
        .args(["fmt", "--check"])
        .output()
        .expect("fmt");
    assert!(fmt.status.success());

    let tst = korr()
        .current_dir(&proj)
        .arg("test")
        .output()
        .expect("test");
    assert!(
        tst.status.success(),
        "{}",
        String::from_utf8_lossy(&tst.stderr)
    );

    let run = korr().current_dir(&proj).arg("run").output().expect("run");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "hello, world!");

    let cln = korr()
        .current_dir(&proj)
        .arg("clean")
        .output()
        .expect("clean");
    assert!(cln.status.success());
    let _ = fs::remove_dir_all(&parent);
}

#[test]
fn doctor_and_repl_smoke() {
    let doc = korr().arg("doctor").output().expect("doctor");
    assert!(
        doc.status.success(),
        "{}",
        String::from_utf8_lossy(&doc.stdout)
    );
    let s = String::from_utf8_lossy(&doc.stdout);
    assert!(s.contains("[ok] rustc"), "{s}");
    assert!(s.contains("[ok] cargo"), "{s}");

    let tmp = scratch("repl-cache");
    let mut child = korr()
        .env("XDG_CACHE_HOME", &tmp)
        .arg("repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("repl");
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().unwrap();
        stdin.write_all(b"let x = 20\nx + 22\n:quit\n").unwrap();
    }
    let out = child.wait_with_output().expect("repl wait");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("42"), "{text}");
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn file_path_loads_referenced_sibling_modules_only() {
    let dir = scratch("file-sibling-mods");
    let cache = scratch("file-sibling-cache");
    fs::write(
        dir.join("main.kr"),
        "mod helper\n\n@test\nfn checks()\n  assert(helper::twice(21) == 42)\n\nfn main()\n  print(helper::twice(21))\n",
    )
    .expect("write main.kr");
    fs::write(
        dir.join("helper.kr"),
        "pub fn twice(n r int) int\n  n * 2\n",
    )
    .expect("write helper.kr");
    // Unreferenced broken sibling must not be loaded or break check/test/run.
    fs::write(dir.join("broken.kr"), "fn {{{ invalid syntax\n").expect("write broken.kr");

    let main_kr = dir.join("main.kr");
    let chk = korr().arg("check").arg(&main_kr).output().expect("check");
    assert!(
        chk.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&chk.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&chk.stdout).trim(),
        r#"{"errors":[]}"#
    );

    let tst = korr()
        .env("XDG_CACHE_HOME", &cache)
        .args(["test"])
        .arg(&main_kr)
        .arg("checks")
        .output()
        .expect("test");
    assert!(
        tst.status.success(),
        "test failed: {} {}",
        String::from_utf8_lossy(&tst.stdout),
        String::from_utf8_lossy(&tst.stderr)
    );

    let run = korr()
        .env("XDG_CACHE_HOME", &cache)
        .arg("run")
        .arg(&main_kr)
        .output()
        .expect("run");
    assert!(
        run.status.success(),
        "run failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&cache);
}

#[test]
fn doc_generates_markdown_for_pub_items_and_omits_private() {
    let dir = scratch("doc-single");
    let file = dir.join("lib.kr");
    let src = "\
// File banner that is not attached to an item.

// Maximum number of retries.
pub const MAX_RETRIES int = 3

// Global request counter.
pub static REQUEST_COUNT int = 0

// A 2D coordinate point.
// Supports C FFI layout.
@repr(C)
pub struct Point
  x int
  y int

// Color variants.
pub enum Color
  Red
  Rgb(int, int, int)

// Renderable types.
pub trait Drawable
  fn draw(self r Self)

// Adds two integers together.
pub fn add(a r int, b r int) int
  let sum = a + b
  sum

impl Point
  // Returns squared distance from origin.
  pub fn norm2(self r Point) int
    self.x * self.x + self.y * self.y

  fn hidden_method(self r Point) int
    0

// Internal struct must not appear.
struct Secret
  token String

const INTERNAL_LIMIT int = 99

fn private_helper() int
  42
";
    fs::write(&file, src).expect("write lib.kr");

    let out = korr().arg("doc").arg(&file).output().expect("korr doc");
    assert!(
        out.status.success(),
        "stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let md = String::from_utf8(out.stdout).expect("utf8 markdown");

    assert!(md.contains("# API Documentation"), "{md}");
    assert!(md.contains("## `lib.kr`"), "{md}");
    assert!(md.contains("### `const MAX_RETRIES`"), "{md}");
    assert!(md.contains("Maximum number of retries."), "{md}");
    assert!(md.contains("### `static REQUEST_COUNT`"), "{md}");
    assert!(md.contains("Global request counter."), "{md}");
    assert!(md.contains("### `struct Point`"), "{md}");
    assert!(
        md.contains("@repr(C)\npub struct Point\n  x int\n  y int"),
        "{md}"
    );
    assert!(
        md.contains("A 2D coordinate point.\nSupports C FFI layout."),
        "{md}"
    );
    assert!(md.contains("### `enum Color`"), "{md}");
    assert!(
        md.contains("pub enum Color\n  Red\n  Rgb(int, int, int)"),
        "{md}"
    );
    assert!(md.contains("### `trait Drawable`"), "{md}");
    assert!(
        md.contains("pub trait Drawable\n  fn draw(self r Self)"),
        "{md}"
    );
    assert!(md.contains("### `fn add`"), "{md}");
    assert!(
        md.contains("```korr\npub fn add(a r int, b r int) int\n```"),
        "{md}"
    );
    assert!(md.contains("Adds two integers together."), "{md}");
    assert!(md.contains("### `fn Point::norm2`"), "{md}");
    assert!(md.contains("Returns squared distance from origin."), "{md}");

    assert!(!md.contains("File banner"), "{md}");
    assert!(!md.contains("let sum = a + b"), "{md}");
    assert!(!md.contains("Secret"), "{md}");
    assert!(!md.contains("INTERNAL_LIMIT"), "{md}");
    assert!(!md.contains("private_helper"), "{md}");
    assert!(!md.contains("hidden_method"), "{md}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn doc_groups_project_modules_and_defaults_to_cwd() {
    let dir = scratch("doc-proj");
    fs::write(
        dir.join("main.kr"),
        "mod math\n\n// Application entrypoint docs.\npub fn run_app() int\n  math::square(4)\n\nfn main()\n  print(run_app())\n",
    )
    .expect("write main.kr");
    fs::write(
        dir.join("math.kr"),
        "// Computes n squared.\npub fn square(n r int) int\n  n * n\n\nfn helper() int\n  1\n",
    )
    .expect("write math.kr");

    let out = korr()
        .current_dir(&dir)
        .arg("doc")
        .output()
        .expect("korr doc default cwd");
    assert!(
        out.status.success(),
        "stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let md = String::from_utf8(out.stdout).expect("utf8 markdown");
    assert!(md.contains("## `main.kr`"), "{md}");
    assert!(md.contains("### `fn run_app`"), "{md}");
    assert!(md.contains("Application entrypoint docs."), "{md}");
    assert!(md.contains("## `math`"), "{md}");
    assert!(md.contains("### `fn square`"), "{md}");
    assert!(md.contains("Computes n squared."), "{md}");
    assert!(!md.contains("fn main()"), "{md}");
    assert!(!md.contains("fn helper()"), "{md}");

    let help = korr().arg("--help").output().expect("korr --help");
    let help_text = String::from_utf8(help.stdout).expect("utf8 help");
    assert!(help_text.contains("doc [path]"), "{help_text}");
    assert!(
        help_text.contains("completions <bash|zsh|fish>"),
        "{help_text}"
    );

    let _ = fs::remove_dir_all(&dir);
}
