use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "korr-import-cli-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn import(source: &str, args: &[&str]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_korr"))
        .arg("import-rust")
        .args(args)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn converts_stdin_and_reports_errors_without_partial_source() {
    let valid = import("fn twice(x: i32) -> i32 { x * 2 }", &[]);
    assert!(
        valid.status.success(),
        "{}",
        String::from_utf8_lossy(&valid.stderr)
    );
    let target = String::from_utf8(valid.stdout).unwrap();
    assert!(target.contains("fn twice("), "{target}");
    assert_eq!(korr_compiler::diagnostics_json(&target), r#"{"errors":[]}"#);
    assert!(valid.stderr.is_empty());

    for source in [
        "fn valid() {} async fn unsupported() {}",
        "fn width(x: usize) -> usize { x }",
        "fn broken(",
        "#[cfg(any())] fn hidden() {}",
    ] {
        let output = import(source, &["--json"]);
        assert_eq!(output.status.code(), Some(1), "{source}");
        assert!(output.stdout.is_empty(), "partial target for {source}");
        let diagnostics = String::from_utf8(output.stderr).unwrap();
        assert!(diagnostics.contains("\"file\":\"-\""), "{diagnostics}");
        assert!(diagnostics.contains("\"line\":"), "{diagnostics}");
        assert!(diagnostics.contains("\"code\":\"E_"), "{diagnostics}");
    }
}

#[test]
fn import_argument_and_io_failures_are_distinct() {
    for args in [
        vec!["import-rust"],
        vec!["import-rust", "--unknown"],
        vec!["import-rust", "one.rs", "two.rs"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_korr"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
    let scratch = Scratch::new();
    let missing = scratch.0.join("missing.rs");
    let output = Command::new(env!("CARGO_BIN_EXE_korr"))
        .args(["import-rust", "--json"])
        .arg(missing)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("\"code\":\"E_IO\""));
    assert!(output.stdout.is_empty());
}

#[test]
fn parallel_corpus_compiles_and_executes_identically() {
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/rust-corpus");
    let mut paths: Vec<_> = fs::read_dir(corpus)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    assert!(paths.len() >= 4);
    for path in paths {
        let scratch = Scratch::new();
        let output = Command::new(env!("CARGO_BIN_EXE_korr"))
            .arg("import-rust")
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        let target = String::from_utf8(output.stdout).unwrap();
        assert_eq!(korr_compiler::format_source(&target), target);
        let rust = korr_compiler::emit_rust(&target).unwrap();
        let translated = scratch.0.join("translated.rs");
        fs::write(&translated, rust).unwrap();
        let mut results = Vec::new();
        for (index, source) in [&path, &translated].iter().enumerate() {
            let binary = scratch
                .0
                .join(format!("program_{index}{}", std::env::consts::EXE_SUFFIX));
            let build = Command::new("rustc")
                .arg("--edition=2021")
                .arg(source)
                .arg("-o")
                .arg(&binary)
                .output()
                .unwrap();
            assert!(
                build.status.success(),
                "{}: {}",
                source.display(),
                String::from_utf8_lossy(&build.stderr)
            );
            let run = Command::new(binary).output().unwrap();
            assert!(
                run.status.success(),
                "{}: {}",
                source.display(),
                String::from_utf8_lossy(&run.stderr)
            );
            results.push((run.status.code(), run.stdout, run.stderr));
        }
        assert_eq!(results[0], results[1], "{}", path.display());
    }
}
