use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct Scratch {
    root: PathBuf,
    cache: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let sequence = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "korr-parity-{}-{nanos}-{sequence}",
            std::process::id()
        ));
        let root = path.join("project");
        let cache = path.join("cache");
        fs::create_dir_all(&root).expect("create project");
        fs::create_dir_all(&cache).expect("create cache");
        Self { root, cache }
    }

    fn run_tiers(&self, source: &str) -> (Output, Output) {
        let file = self.root.join("main.kr");
        fs::write(&file, source).expect("write main.kr");

        let tier1 = korr()
            .args(["test", "--jit-only"])
            .arg(&file)
            .output()
            .expect("run Tier 1 JIT");

        let build = korr()
            .env("XDG_CACHE_HOME", &self.cache)
            .env_remove("CARGO_TARGET_DIR")
            .args(["build", "--release"])
            .arg(&file)
            .output()
            .expect("build Tier 2 native binary");
        assert!(
            build.status.success(),
            "Tier 2 build failed: stdout={} stderr={}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        let bin = PathBuf::from(
            String::from_utf8(build.stdout)
                .expect("UTF-8 build output")
                .trim(),
        );
        assert!(bin.is_file(), "native binary missing: {}", bin.display());
        let tier2 = Command::new(bin).output().expect("run Tier 2 binary");
        (tier1, tier2)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(parent) = self.root.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }
}

fn korr() -> Command {
    Command::new(env!("CARGO_BIN_EXE_korr"))
}

#[test]
fn jit_only_rejects_native_fallback_in_normal_and_watch_mode() {
    let scratch = Scratch::new();
    let file = scratch.root.join("main.kr");
    fs::write(
        &file,
        "@test\nfn t_pair()\n  let (a, b) = (20, 22)\n  assert_eq(a + b, 42)\n",
    )
    .expect("write main.kr");
    for args in [
        &["test", "--jit-only"][..],
        &["test", "--jit-only", "--watch", "--max-runs", "1"][..],
    ] {
        let out = korr()
            .args(args)
            .arg(&file)
            .output()
            .expect("JIT-only test");
        assert_eq!(out.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("requires native test compilation"),
            "{stderr}"
        );
    }
    for (want, success, message) in [(42, true, "1 passed"), (43, false, "t_pair ... FAILED")] {
        fs::write(
            &file,
            format!("@test\nfn t_pair()\n  let (a, b) = (20, 22)\n  assert_eq(a + b, {want})\n"),
        )
        .expect("write main.kr");
        let out = korr()
            .env("XDG_CACHE_HOME", &scratch.cache)
            .env_remove("CARGO_TARGET_DIR")
            .arg("test")
            .arg(&file)
            .output()
            .expect("fallback test");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.success(), success, "{out:?}");
        assert!(stdout.contains(message), "{stdout}");
        assert!(!stdout.contains(r#"{"errors":[]}"#), "{stdout}");
    }
}

#[test]
fn jit_and_release_match_core_program_output_and_exit_code() {
    let scratch = Scratch::new();
    let source = "\
fn calculate() int
  let mut total = 0
  for i in 0..4
    total += i
  println(total)
  print(true)
  println()
  total

@test
fn t_calculate()
  assert_eq(calculate(), 6)

fn main()
  calculate()
";

    let (tier1, tier2) = scratch.run_tiers(source);
    assert_eq!(tier1.status.code(), tier2.status.code());
    assert_eq!(tier1.stdout, tier2.stdout);
    assert_eq!(tier1.stderr, tier2.stderr);
    assert_eq!(tier1.stdout, b"6\ntrue\n\n");
}

#[test]
fn jit_and_release_both_fail_on_vector_bounds_trap() {
    let scratch = Scratch::new();
    let source = "\
fn value() int
  let values = [42]
  values[1]

@test
fn t_bounds()
  assert_eq(value(), 0)

fn main()
  print(value())
";

    let (tier1, tier2) = scratch.run_tiers(source);
    assert!(!tier1.status.success(), "Tier 1 unexpectedly succeeded");
    assert!(!tier2.status.success(), "Tier 2 unexpectedly succeeded");
    assert_eq!(tier1.status.code(), tier2.status.code());
    assert!(
        tier1.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&tier1.stdout)
    );
    assert!(
        tier2.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&tier2.stdout)
    );
    assert!(
        String::from_utf8_lossy(&tier1.stderr).contains("assert failed in t_bounds"),
        "{}",
        String::from_utf8_lossy(&tier1.stderr)
    );
    assert!(
        String::from_utf8_lossy(&tier2.stderr).contains("index out of bounds"),
        "{}",
        String::from_utf8_lossy(&tier2.stderr)
    );
}

#[test]
fn jit_and_release_both_fail_on_division_by_zero() {
    let scratch = Scratch::new();
    let source = "\
fn quotient() int
  let zero = 0
  1 / zero

@test
fn t_division()
  assert_eq(quotient(), 0)

fn main()
  print(quotient())
";

    let (tier1, tier2) = scratch.run_tiers(source);
    assert!(!tier1.status.success(), "Tier 1 unexpectedly succeeded");
    assert!(!tier2.status.success(), "Tier 2 unexpectedly succeeded");
    assert_eq!(tier1.status.code(), tier2.status.code());
    assert!(
        tier1.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&tier1.stdout)
    );
    assert!(
        tier2.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&tier2.stdout)
    );
    assert!(
        String::from_utf8_lossy(&tier1.stderr).contains("division by zero"),
        "{}",
        String::from_utf8_lossy(&tier1.stderr)
    );
    assert!(
        String::from_utf8_lossy(&tier2.stderr).contains("division by zero"),
        "{}",
        String::from_utf8_lossy(&tier2.stderr)
    );
}
