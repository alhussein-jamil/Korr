use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use korr_compiler::{diagnostics_json, emit_rust};

fn ok(src: &str) {
    let json = diagnostics_json(src);
    assert_eq!(json, r#"{"errors":[]}"#, "{json}\n{src}");
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn run_emitted(dir_name: &str, src: &str, env: &[(&str, &str)]) {
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("emit failed: {e}"));
    let root = repo_root().join("target").join(dir_name);
    let src_dir = root.join("src");
    fs::create_dir_all(&src_dir).expect("mkdir");
    let crate_name = dir_name.replace('-', "_");
    let cargo_toml = format!(
        "[package]\nname = \"{crate_name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"
    );
    write_if_changed(&root.join("Cargo.toml"), &cargo_toml);
    write_if_changed(&src_dir.join("lib.rs"), &rs);
    let mut cmd = Command::new("cargo");
    cmd.args(["test", "--offline", "--manifest-path"])
        .arg(root.join("Cargo.toml"));
    for (key, val) in env {
        cmd.env(key, val);
    }
    let out = cmd.output().expect("cargo test");
    assert!(
        out.status.success(),
        "cargo test failed\n--- rust ---\n{rs}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn rustc_lib(name: &str, src: &str) {
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit: {e}"));
    let path = std::env::temp_dir().join(format!("korr_interop_{name}.rs"));
    let out = std::env::temp_dir().join(format!("korr_interop_{name}.rlib"));
    fs::write(&path, &rs).expect("write emit");
    let status = Command::new("rustc")
        .args([
            "--edition",
            "2021",
            "--crate-type",
            "lib",
            "--crate-name",
            &format!("korr_interop_{name}"),
        ])
        .arg(&path)
        .arg("-o")
        .arg(&out)
        .output()
        .expect("rustc");
    assert!(
        status.status.success(),
        "{name} rustc failed\n{rs}\n{}",
        String::from_utf8_lossy(&status.stderr)
    );
}

fn write_if_changed(path: &Path, content: &str) {
    if fs::read_to_string(path).ok().as_deref() != Some(content) {
        fs::write(path, content).expect("write");
    }
}

#[test]
fn extern_rust_env_var() {
    let src = "\
extern \"Rust\" \"std\"
  fn env::var(key own String) String!String

@test
fn t_env()
  let key = \"KORR_PROBE\"
  match var(key)
    Ok(v) => assert(v == \"hello\")
    Err(_) => assert(false)
";
    ok(src);
    let rust = emit_rust(src).expect("emit");
    assert!(rust.contains("std::env::var"), "{rust}");
    assert!(
        rust.contains("fn var(key: String) -> Result<String, String>"),
        "{rust}"
    );
    assert!(rust.contains("var(key)"), "{rust}");
    assert!(!rust.contains("unsafe"), "{rust}");
    assert!(!rust.contains('&'), "{rust}");
    run_emitted("korr-interop-env", src, &[("KORR_PROBE", "hello")]);
}

#[test]
fn extern_rust_bare_name() {
    let src = "\
extern \"Rust\"
  fn helper(x own int) int

fn use_helper(n own int) int
  helper(n)
";
    ok(src);
    let rust = emit_rust(src).expect("emit");
    assert!(rust.contains("fn helper(x: i32) -> i32 {"), "{rust}");
    assert!(rust.contains("helper(x)"), "{rust}");
    assert!(rust.contains("helper(n)"), "{rust}");
    assert!(!rust.contains("unsafe"), "{rust}");
    rustc_lib("bare", src);
}

#[test]
fn spawn_channel_join() {
    let src = "\
fn send7(tx own Sender<int>) bool
  tx.send(7)

fn launch(tx own Sender<int>) Handle<bool>
  spawn(move || send7(tx))

struct Ends
  pair (Sender<int>, Receiver<int>)

fn make() Ends
  Ends{pair: channel()}

fn check(tx own Sender<int>, rx own Receiver<int>)
  let h = launch(tx)
  match rx.recv()
    Some(n) => assert(n == 7)
    None => assert(false)
  assert(h.join())

@test
fn t_spawn()
  let (tx, rx) = channel<int>()
  check(tx, rx)
  let _ = make()
";
    ok(src);
    let rust = emit_rust(src).expect("emit");
    assert!(
        rust.contains("std::thread::spawn(move || {move || send7(tx)}())"),
        "{rust}"
    );
    assert!(rust.contains("korr_channel::<i32>()"), "{rust}");
    assert!(rust.contains("std::thread::JoinHandle<bool>"), "{rust}");
    assert!(
        rust.contains(".join().unwrap_or_else(|_| panic!(\"thread panicked\"))"),
        "{rust}"
    );
    assert!(rust.contains(".send(7).is_ok()"), "{rust}");
    assert!(rust.contains(".recv().ok()"), "{rust}");
    assert!(rust.contains("std::sync::mpsc::Sender<i32>"), "{rust}");
    assert!(rust.contains("std::sync::mpsc::Receiver<i32>"), "{rust}");
    run_emitted("korr-interop-spawn", src, &[]);
}
