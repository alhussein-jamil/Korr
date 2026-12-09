use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

type FixCase = (
    &'static str,
    &'static str,
    u32,
    u32,
    fn(&str, &str) -> String,
);

fn korr() -> Command {
    Command::new(env!("CARGO_BIN_EXE_korr"))
}

fn check_json(path: &Path) -> (std::process::ExitStatus, String) {
    let output = korr()
        .args(["check", "--json"])
        .arg(path)
        .output()
        .expect("run korr check --json");
    (
        output.status,
        String::from_utf8(output.stdout).expect("JSON stdout utf8"),
    )
}

fn json_string_field(json: &str, name: &str) -> String {
    let key = format!("\"{name}\":\"");
    let value = json
        .split_once(&key)
        .unwrap_or_else(|| panic!("missing {name} field in {json}"))
        .1;
    value
        .split_once('"')
        .unwrap_or_else(|| panic!("unterminated {name} field in {json}"))
        .0
        .to_string()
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
            let under_build = path
                .parent()
                .and_then(Path::parent)
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                == Some("build");
            if debug
                && under_build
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
    let clean = korr()
        .current_dir(&dir)
        .env("XDG_CACHE_HOME", &cache)
        .env_remove("CARGO_TARGET_DIR")
        .args(["clean", "app.kr"])
        .output()
        .expect("clean standalone cache");
    assert!(
        clean.status.success(),
        "clean failed: {}",
        String::from_utf8_lossy(&clean.stderr)
    );
    assert!(
        !contains_file(&cache_root, "Cargo.toml"),
        "clean left generated crate behind"
    );
    assert!(
        !has_debug_artifact(&cache_root),
        "clean left build artifacts behind"
    );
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
        .env("TMP", &tmp)
        .env("TEMP", &tmp)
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
        .env("TMP", &tmp)
        .env("TEMP", &tmp)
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
        "new init add remove check bindgen import-rust test run build fmt doc repl clean doctor lsp completions"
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
    assert_eq!(zsh_script.lines().next(), Some("#compdef korr"));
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
    assert!(
        !proj.join("target/korr-out/hello_app").exists(),
        "clean left generated crate behind"
    );
    assert!(
        fs::read_dir(proj.join("target/korr-build"))
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(true),
        "clean left project build artifacts behind"
    );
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
    assert!(help_text.contains("bindgen <path>"), "{help_text}");
    assert!(help_text.contains("--pretty"), "{help_text}");
    assert!(
        help_text.contains("completions <bash|zsh|fish>"),
        "{help_text}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn check_pretty_and_json_flags() {
    let dir = scratch("check-pretty");

    let clean = dir.join("clean.kr");
    fs::write(&clean, "fn main()\n  print(1)\n").expect("write clean.kr");

    let pretty_ok = korr()
        .args(["check", "--pretty"])
        .arg(&clean)
        .output()
        .expect("check --pretty clean");
    assert!(pretty_ok.status.success());
    let ok_stdout = String::from_utf8(pretty_ok.stdout).expect("utf8");
    assert!(ok_stdout.contains("ok (0 errors)"), "{ok_stdout}");
    assert!(
        !ok_stdout.contains('\x1b'),
        "unexpected ansi: {ok_stdout:?}"
    );

    let json_ok = korr()
        .arg("check")
        .arg(&clean)
        .arg("--json")
        .output()
        .expect("check --json clean");
    assert!(json_ok.status.success());
    assert_eq!(
        String::from_utf8_lossy(&json_ok.stdout).trim(),
        r#"{"errors":[]}"#
    );

    // Type error file
    let type_err = dir.join("bad_type.kr");
    fs::write(&type_err, "fn bad(a r int) int\n  a + true\n").expect("write bad_type.kr");
    let pretty_type = korr()
        .arg("check")
        .arg(&type_err)
        .arg("--pretty")
        .output()
        .expect("check --pretty type error");
    assert!(!pretty_type.status.success());
    let type_out = String::from_utf8(pretty_type.stdout).expect("utf8");
    assert!(type_out.contains("error[E_TYPE]:"), "{type_out}");
    assert!(type_out.contains("-->"), "{type_out}");
    assert!(type_out.contains(":2:"), "{type_out}");
    assert!(type_out.contains("2 |   a + true"), "{type_out}");
    assert!(type_out.contains('^'), "{type_out}");
    assert!(!type_out.contains('\x1b'), "unexpected ansi: {type_out:?}");

    // Error with help/fix hint
    let fix_err = dir.join("bad_fix.kr");
    fs::write(&fix_err, "fn bad() -> int\n  1\n").expect("write bad_fix.kr");
    let pretty_fix = korr()
        .args(["check", "--pretty"])
        .arg(&fix_err)
        .output()
        .expect("check --pretty fix hint");
    assert!(!pretty_fix.status.success());
    let fix_out = String::from_utf8(pretty_fix.stdout).expect("utf8");
    assert!(fix_out.contains("error[E_"), "{fix_out}");
    assert!(fix_out.contains("-->"), "{fix_out}");
    assert!(fix_out.contains("1 | fn bad() -> int"), "{fix_out}");
    assert!(fix_out.contains('^'), "{fix_out}");
    assert!(fix_out.contains("= help:"), "{fix_out}");

    // Explicit --json on erroneous file outputs exact compact JSON
    let json_err = korr()
        .args(["check", "--json"])
        .arg(&fix_err)
        .output()
        .expect("check --json err");
    assert!(!json_err.status.success());
    let json_text = String::from_utf8(json_err.stdout).expect("utf8");
    assert!(json_text.starts_with(r#"{"errors":[{"#), "{json_text}");
    assert!(json_text.contains(r#""code":"E_PARSE""#), "{json_text}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn json_diagnostics_include_file_and_fixes_resolve_common_errors() {
    let dir = scratch("check-json-fixes");
    let file = dir.join("main.kr");
    let cases: [FixCase; 9] = [
        (
            "fn main()\n  prnt(1)\n",
            "print",
            2,
            3,
            |src: &str, fix: &str| src.replace("prnt", fix),
        ),
        (
            "fn bad() -> int\n  1\n",
            "omit ->",
            1,
            10,
            |src: &str, _fix: &str| src.replace(" ->", ""),
        ),
        (
            "fn f(x r int) int\n  x\nfn main()\n  let x = 1\n  print(f(&x))\n",
            "remove &",
            5,
            11,
            |src: &str, _fix: &str| src.replace("(&x)", "(x)"),
        ),
        (
            "fn main()\n  let x = 1\n  x = 2\n",
            "mut",
            3,
            3,
            |src: &str, fix: &str| src.replace("let x", &format!("let {fix} x")),
        ),
        (
            "fn consume(s own String) int\n  s.len()\nfn caller(s r String) int\n  consume(s)\n",
            "r",
            4,
            11,
            |src: &str, fix: &str| src.replace("s own String", &format!("s {fix} String")),
        ),
        (
            "fn main()\n  let x: int = 1\n",
            "remove ':' before the type",
            2,
            8,
            |src: &str, _fix: &str| src.replace(": int", " int"),
        ),
        (
            "fn main()\n  var x = 1\n",
            "replace with `let` or `let mut`",
            2,
            3,
            |src: &str, _fix: &str| src.replace("var x", "let x"),
        ),
        (
            "def add(a r int) int\n  a\n",
            "replace with `fn`",
            1,
            1,
            |src: &str, _fix: &str| src.replacen("def", "fn", 1),
        ),
        (
            "function add(a r int) int\n  a\n",
            "replace with `fn`",
            1,
            1,
            |src: &str, _fix: &str| src.replacen("function", "fn", 1),
        ),
    ];

    let json_file = file.to_string_lossy().replace('\\', "\\\\");
    for (index, (source, expected_fix, line, col, apply_fix)) in cases.into_iter().enumerate() {
        fs::write(&file, source).expect("write diagnostic source");
        let (status, json) = check_json(&file);
        assert!(
            !status.success(),
            "expected diagnostic for case {index}: {json}"
        );
        assert!(
            json.contains(&format!(r#""file":"{json_file}""#)),
            "missing source file in case {index}: {json}"
        );
        assert!(
            json.contains(&format!(r#""line":{line},"col":{col}"#)),
            "incorrect 1-based location in case {index}: {json}"
        );
        let fix = json_string_field(&json, "fix");
        assert_eq!(fix, expected_fix, "case {index}: {json}");

        let fixed_source = apply_fix(source, &fix);
        fs::write(&file, fixed_source).expect("write fixed source");
        let (fixed_status, fixed_json) = check_json(&file);
        assert!(
            fixed_status.success(),
            "suggested fix failed in case {index}: {fixed_json}"
        );
        assert_eq!(fixed_json.trim(), r#"{"errors":[]}"#);
    }

    fs::write(&file, "fn bad(a r int) int\n  a + true\n").expect("write type error source");
    let (type_status, type_json) = check_json(&file);
    assert!(!type_status.success(), "{type_json}");
    assert!(
        type_json.contains(&format!(r#""file":"{json_file}""#)),
        "{type_json}"
    );
    assert!(
        type_json.contains(r#""code":"E_TYPE","file":"#)
            && type_json.contains(r#""line":2,"col":7"#),
        "incorrect type diagnostic location: {type_json}"
    );

    fs::write(
        dir.join("main.kr"),
        "mod helper\nfn main()\n  helper::bad()\n",
    )
    .expect("write project entry");
    fs::write(dir.join("helper.kr"), "pub fn bad() int\n  true\n").expect("write project module");
    let (project_status, project_json) = check_json(&dir);
    assert!(!project_status.success(), "{project_json}");
    let helper_json_path = dir
        .join("helper.kr")
        .to_string_lossy()
        .replace('\\', "\\\\");
    assert!(
        project_json.contains(&format!(r#""file":"{helper_json_path}""#)),
        "module diagnostic has incorrect file: {project_json}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bindgen_scaffolds_valid_extern_rust_for_crate_and_single_file() {
    let dir = scratch("bindgen-crate");
    fs::create_dir_all(dir.join("src")).expect("mkdir src");
    fs::create_dir_all(dir.join("tests")).expect("mkdir tests");

    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"my-crate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write Cargo.toml");

    fs::write(
        dir.join("src/lib.rs"),
        r#"
pub fn add_ten(x: i32) -> i32 {
    x + 10
}

pub fn greet(name: &str) -> String {
    format!("hi {name}")
}

pub fn parse_num(s: &str) -> Result<i32, String> {
    s.parse().map_err(|e| format!("{e}"))
}

pub fn mutate(xs: &mut Vec<u64>, flag: bool, opt: Option<u8>, bytes: &[u8]) {
    let _ = (xs, flag, opt, bytes);
}

pub fn generic_skip<T>(x: T) -> T {
    x
}

pub async fn async_skip() -> i32 {
    1
}

fn private_fn() {}

#[cfg(test)]
mod tests {
    pub fn should_skip_in_cfg_test() -> i32 {
        0
    }
}
"#,
    )
    .expect("write src/lib.rs");

    fs::write(
        dir.join("tests/integration.rs"),
        "pub fn should_skip_in_tests_dir() -> i32 { 0 }\n",
    )
    .expect("write tests/integration.rs");

    let out = korr()
        .arg("bindgen")
        .arg(&dir)
        .output()
        .expect("korr bindgen");
    assert!(
        out.status.success(),
        "stderr {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let generated = String::from_utf8(out.stdout).expect("utf8 bindgen output");
    assert!(generated.starts_with("extern \"Rust\"\n"), "{generated}");
    assert!(
        generated.contains("  fn my_crate::add_ten(x r int) int\n"),
        "{generated}"
    );
    assert!(
        generated.contains("  fn my_crate::greet(name r String) String\n"),
        "{generated}"
    );
    assert!(
        generated.contains("  fn my_crate::parse_num(s r String) int!Error\n"),
        "{generated}"
    );
    assert!(
        generated.contains(
            "  fn my_crate::mutate(xs w Vec<ulong>, flag r bool, opt own Option<byte>, bytes r Vec<byte>)\n"
        ),
        "{generated}"
    );
    assert!(
        generated.contains("// skipped: generic fn my_crate::generic_skip"),
        "{generated}"
    );
    assert!(
        generated.contains("// skipped: async fn my_crate::async_skip"),
        "{generated}"
    );
    assert!(!generated.contains("private_fn"), "{generated}");
    assert!(
        !generated.contains("should_skip_in_cfg_test"),
        "{generated}"
    );
    assert!(
        !generated.contains("should_skip_in_tests_dir"),
        "{generated}"
    );

    // Generated Korr extern "Rust" block must pass `korr check`.
    let kr_file = dir.join("bindings.kr");
    let full_kr =
        format!("{generated}\nfn main()\n  let n = add_ten(5)\n  print(greet(\"korr\"))\n");
    fs::write(&kr_file, full_kr).expect("write bindings.kr");

    let chk = korr()
        .arg("check")
        .arg(&kr_file)
        .output()
        .expect("korr check");
    assert!(
        chk.status.success(),
        "korr check failed: {}",
        String::from_utf8_lossy(&chk.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&chk.stdout).trim(),
        r#"{"errors":[]}"#
    );

    // Single .rs file mode uses file stem
    let single_rs = dir.join("helper-mod.rs");
    fs::write(&single_rs, "pub fn double_long(v: i64) -> i64 { v * 2 }\n")
        .expect("write single rs");
    let single_out = korr()
        .arg("bindgen")
        .arg(&single_rs)
        .output()
        .expect("korr bindgen single file");
    assert!(single_out.status.success());
    let single_gen = String::from_utf8(single_out.stdout).expect("utf8");
    assert!(
        single_gen.contains("  fn helper_mod::double_long(v r long) long\n"),
        "{single_gen}"
    );

    let _ = fs::remove_dir_all(&dir);
}

fn rustc_host_triple() -> String {
    let out = Command::new("rustc")
        .arg("-vV")
        .output()
        .expect("run rustc -vV");
    assert!(out.status.success(), "rustc -vV failed");
    let text = String::from_utf8(out.stdout).expect("utf8 rustc -vV");
    text.lines()
        .find_map(|line| line.strip_prefix("host: "))
        .expect("host triple in rustc -vV")
        .trim()
        .to_string()
}

#[test]
fn help_mentions_production_build_and_watch_flags() {
    let out = korr().arg("--help").output().expect("korr --help");
    assert!(out.status.success());
    let help = String::from_utf8(out.stdout).expect("utf8 help");
    for flag in ["--native", "--strip", "--target", "--watch"] {
        assert!(help.contains(flag), "help missing {flag}:\n{help}");
    }
}

#[test]
fn build_release_native_strip_builds_and_executes() {
    let dir = scratch("build-rel-native-strip");
    let cache = scratch("build-rel-native-strip-cache");
    let file = dir.join("app.kr");
    fs::write(&file, "fn main()\n  print(\"built-native-strip\")\n").expect("write app.kr");

    let out = korr()
        .env("XDG_CACHE_HOME", &cache)
        .env_remove("CARGO_TARGET_DIR")
        .args(["build", "--release", "--native", "--strip"])
        .arg(&file)
        .output()
        .expect("korr build --release --native --strip");
    assert!(
        out.status.success(),
        "status {:?} stdout {} stderr {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let bin_path = PathBuf::from(String::from_utf8(out.stdout).expect("utf8").trim());
    assert!(
        bin_path.is_file(),
        "expected built binary at {}",
        bin_path.display()
    );
    assert!(
        bin_path.to_string_lossy().contains("release"),
        "expected release binary path, got {}",
        bin_path.display()
    );

    let exec_out = Command::new(&bin_path).output().expect("run built binary");
    assert!(exec_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&exec_out.stdout).trim(),
        "built-native-strip"
    );

    let missing_target = korr()
        .args(["build", "--target"])
        .output()
        .expect("korr build --target");
    assert_eq!(missing_target.status.code(), Some(2));

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&cache);
}

#[test]
fn build_with_target_triple_resolves_target_binary() {
    let dir = scratch("build-target");
    let cache = scratch("build-target-cache");
    let file = dir.join("app.kr");
    fs::write(&file, "fn main()\n  print(\"target-ok\")\n").expect("write app.kr");

    let triple = rustc_host_triple();
    let out = korr()
        .env("XDG_CACHE_HOME", &cache)
        .env_remove("CARGO_TARGET_DIR")
        .args(["build", "--target", &triple])
        .arg(&file)
        .output()
        .expect("korr build --target");
    assert!(
        out.status.success(),
        "status {:?} stdout {} stderr {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let bin_path = PathBuf::from(String::from_utf8(out.stdout).expect("utf8").trim());
    let expected_suffix = Path::new(&triple).join("debug");
    assert!(
        bin_path
            .parent()
            .is_some_and(|p| p.ends_with(&expected_suffix)),
        "expected binary under {}, got {}",
        expected_suffix.display(),
        bin_path.display()
    );
    assert!(
        bin_path.is_file(),
        "expected target binary at {}",
        bin_path.display()
    );

    let exec_out = Command::new(&bin_path).output().expect("run target binary");
    assert!(exec_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&exec_out.stdout).trim(),
        "target-ok"
    );

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&cache);
}

#[test]
fn run_release_native_executes_and_prints_output() {
    let dir = scratch("run-rel-native");
    let cache = scratch("run-rel-native-cache");
    let file = dir.join("app.kr");
    fs::write(
        &file,
        "fn main()\n  let a = args()\n  print(\"native-run:{a.len()}\")\n",
    )
    .expect("write app.kr");

    let out = korr()
        .env("XDG_CACHE_HOME", &cache)
        .env("RUSTFLAGS", "-C opt-level=2")
        .env_remove("CARGO_TARGET_DIR")
        .args(["run", "--release", "--native"])
        .arg(&file)
        .args(["--", "one", "two"])
        .output()
        .expect("korr run --release --native");
    assert!(
        out.status.success(),
        "status {:?} stdout {} stderr {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "native-run:2");

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&cache);
}

#[test]
fn test_watch_max_runs_exits_and_reruns_on_change() {
    use std::io::{BufRead, BufReader};
    use std::time::Duration;

    let dir = scratch("test-watch");
    let file = dir.join("app.kr");
    fs::write(
        &file,
        "@test\nfn math_ok()\n  assert(1 + 1 == 2)\n  print(\"math_ok_ran\")\n",
    )
    .expect("write app.kr");

    let single = korr()
        .env("KORR_WATCH_MAX_RUNS", "1")
        .args(["test", "--watch"])
        .arg(&file)
        .output()
        .expect("korr test --watch");
    assert!(
        single.status.success(),
        "status {:?} stdout {} stderr {}",
        single.status,
        String::from_utf8_lossy(&single.stdout),
        String::from_utf8_lossy(&single.stderr)
    );
    let stdout = String::from_utf8(single.stdout).expect("utf8");
    let expected_banner = format!(
        "watching {} for changes (Ctrl-C to stop)...",
        file.display()
    );
    assert!(stdout.contains(&expected_banner), "stdout:\n{stdout}");
    assert!(stdout.contains("math_ok_ran"), "stdout:\n{stdout}");

    let bad_env = korr()
        .env("KORR_WATCH_MAX_RUNS", "0")
        .args(["test", "--watch"])
        .arg(&file)
        .output()
        .expect("korr test --watch bad env");
    assert_eq!(bad_env.status.code(), Some(2));

    let mut child = korr()
        .args(["test", "-w", "--max-runs", "2"])
        .arg(&file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn korr test -w --max-runs 2");

    let child_stdout = child.stdout.take().expect("piped stdout");
    let mut reader = BufReader::new(child_stdout);
    let mut collected = String::new();
    let mut saw_banner = false;
    let mut line = String::new();
    while reader.read_line(&mut line).expect("read line") > 0 {
        collected.push_str(&line);
        if line.contains("watching ") {
            saw_banner = true;
            break;
        }
        line.clear();
    }
    assert!(saw_banner, "never saw watch banner: {collected}");

    std::thread::sleep(Duration::from_millis(50));
    fs::write(
        &file,
        "@test\nfn math_ok_two()\n  assert(2 + 2 == 4)\n  print(\"math_ok_two_ran\")\n",
    )
    .expect("modify app.kr");

    let mut rest = String::new();
    std::io::Read::read_to_string(&mut reader, &mut rest).expect("read rest");
    collected.push_str(&rest);

    let status = child.wait().expect("wait watch child");
    assert!(status.success(), "watch rerun failed: {collected}");
    assert!(collected.contains("---"), "expected separator: {collected}");
    assert!(
        collected.contains("math_ok_two_ran"),
        "expected rerun test output: {collected}"
    );

    let _ = fs::remove_dir_all(&dir);
}
