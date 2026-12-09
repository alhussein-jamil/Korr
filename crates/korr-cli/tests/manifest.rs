use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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

fn write_addlib(dir: &Path, delta: i32) {
    fs::create_dir_all(dir.join("src")).expect("create addlib/src");
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"addlib\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write addlib Cargo.toml");
    fs::write(
        dir.join("src/lib.rs"),
        format!("pub fn add_ten(x: i32) -> i32 {{\n    x + {delta}\n}}\n"),
    )
    .expect("write addlib src/lib.rs");
}

#[test]
fn korr_toml_path_dep_run_and_release_build() {
    let dir = scratch("manifest-bridge");
    write_addlib(&dir.join("addlib"), 10);

    fs::write(
        dir.join("korr.toml"),
        "[package]\nname = \"manifest_demo\"\nversion = \"0.1.0\"\n\n[deps]\naddlib = { path = \"./addlib\" }\n",
    )
    .expect("write korr.toml");
    fs::write(
        dir.join("main.kr"),
        "extern \"Rust\"\n  fn addlib::add_ten(x r int) int\n\nfn main()\n  print(add_ten(32))\n",
    )
    .expect("write main.kr");

    let run_out = korr()
        .current_dir(&dir)
        .env_remove("CARGO_TARGET_DIR")
        .arg("run")
        .output()
        .expect("spawn korr run");
    assert!(
        run_out.status.success(),
        "korr run failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&run_out.stdout),
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout), "42\n");

    let build_out = korr()
        .current_dir(&dir)
        .env_remove("CARGO_TARGET_DIR")
        .args(["build", "--release"])
        .output()
        .expect("spawn korr build --release");
    assert!(
        build_out.status.success(),
        "korr build --release failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&build_out.stdout),
        String::from_utf8_lossy(&build_out.stderr)
    );
    let raw_bin = String::from_utf8(build_out.stdout)
        .expect("utf8 bin path")
        .trim()
        .to_string();
    let bin_path = {
        let p = PathBuf::from(&raw_bin);
        if p.is_absolute() {
            p
        } else {
            dir.join(p)
        }
    };
    let bin_out = Command::new(&bin_path)
        .output()
        .expect("execute release binary");
    assert!(
        bin_out.status.success(),
        "release binary failed: {}",
        String::from_utf8_lossy(&bin_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&bin_out.stdout), "42\n");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn korr_toml_subfile_and_manifest_change_invalidates_build() {
    let dir = scratch("manifest-subfile");
    write_addlib(&dir.join("addlib"), 10);
    write_addlib(&dir.join("addlib_v2"), 20);

    fs::write(
        dir.join("korr.toml"),
        "[deps]\naddlib = { path = \"./addlib\" }\n",
    )
    .expect("write korr.toml");
    fs::create_dir_all(dir.join("sub")).expect("create sub dir");
    let entry = dir.join("sub/entry.kr");
    fs::write(
        &entry,
        "extern \"Rust\"\n  fn addlib::add_ten(x r int) int\n\nfn main()\n  print(add_ten(32))\n",
    )
    .expect("write sub/entry.kr");

    let first = korr()
        .current_dir(&dir)
        .env_remove("CARGO_TARGET_DIR")
        .arg("run")
        .arg(&entry)
        .output()
        .expect("spawn first run");
    assert!(
        first.status.success(),
        "first run failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&first.stdout),
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&first.stdout), "42\n");

    fs::write(
        dir.join("korr.toml"),
        "[deps]\naddlib = { path = \"./addlib_v2\" }\n",
    )
    .expect("update korr.toml");

    let second = korr()
        .current_dir(&dir)
        .env_remove("CARGO_TARGET_DIR")
        .arg("run")
        .arg(&entry)
        .output()
        .expect("spawn second run");
    assert!(
        second.status.success(),
        "second run failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&second.stdout),
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&second.stdout), "52\n");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn new_and_init_create_korr_toml_with_deps_section() {
    let parent = scratch("manifest-new-init");

    let new_out = korr()
        .current_dir(&parent)
        .args(["new", "sample_app"])
        .output()
        .expect("korr new");
    assert!(
        new_out.status.success(),
        "{}",
        String::from_utf8_lossy(&new_out.stderr)
    );
    let new_toml = fs::read_to_string(parent.join("sample_app/korr.toml")).expect("read new toml");
    assert_eq!(
        new_toml,
        "[package]\nname = \"sample_app\"\nversion = \"0.1.0\"\n\n[deps]\n"
    );

    let init_dir = parent.join("inited_app");
    fs::create_dir_all(&init_dir).expect("mkdir inited_app");
    let init_out = korr()
        .current_dir(&init_dir)
        .arg("init")
        .output()
        .expect("korr init");
    assert!(
        init_out.status.success(),
        "{}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    let init_toml = fs::read_to_string(init_dir.join("korr.toml")).expect("read init toml");
    assert_eq!(
        init_toml,
        "[package]\nname = \"inited_app\"\nversion = \"0.1.0\"\n\n[deps]\n"
    );

    let _ = fs::remove_dir_all(&parent);
}

#[test]
fn add_update_and_remove_deps_in_korr_toml() {
    let dir = scratch("manifest-add-remove");

    // 1. Creates korr.toml when missing and adds path dep.
    let add_mylib = korr()
        .current_dir(&dir)
        .args(["add", "mylib", "--path", "./mylib"])
        .output()
        .expect("korr add mylib");
    assert!(
        add_mylib.status.success(),
        "{}",
        String::from_utf8_lossy(&add_mylib.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&add_mylib.stdout),
        "added mylib to korr.toml\n"
    );

    // 2. Adds versioned dep with features without clobbering [package] or mylib.
    let add_serde = korr()
        .current_dir(&dir)
        .args(["add", "serde", "--version", "1.0", "--features", "derive"])
        .output()
        .expect("korr add serde");
    assert!(
        add_serde.status.success(),
        "{}",
        String::from_utf8_lossy(&add_serde.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&add_serde.stdout),
        "added serde to korr.toml\n"
    );

    // 3. Idempotent update of existing dep preserves position and other entries.
    let update_serde = korr()
        .current_dir(&dir)
        .args([
            "add",
            "serde",
            "--version",
            "1.0.210",
            "--features",
            "derive,std",
        ])
        .output()
        .expect("korr add serde update");
    assert!(
        update_serde.status.success(),
        "{}",
        String::from_utf8_lossy(&update_serde.stderr)
    );

    let toml_after_update = fs::read_to_string(dir.join("korr.toml")).expect("read korr.toml");
    assert!(
        toml_after_update.contains("[package]\nname = "),
        "{toml_after_update}"
    );
    assert!(
        toml_after_update.contains("mylib = { path = \"./mylib\" }\n"),
        "{toml_after_update}"
    );
    assert!(
        toml_after_update
            .contains("serde = { version = \"1.0.210\", features = [\"derive\", \"std\"] }\n"),
        "{toml_after_update}"
    );
    assert_eq!(toml_after_update.matches("serde = ").count(), 1);

    // 4. Positional version shorthand `korr add foo 1.0`.
    let add_foo = korr()
        .current_dir(&dir)
        .args(["add", "foo", "1.0"])
        .output()
        .expect("korr add foo");
    assert!(add_foo.status.success());

    // 5. Remove existing dep.
    let rm_serde = korr()
        .current_dir(&dir)
        .args(["remove", "serde"])
        .output()
        .expect("korr remove serde");
    assert!(
        rm_serde.status.success(),
        "{}",
        String::from_utf8_lossy(&rm_serde.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&rm_serde.stdout),
        "removed serde from korr.toml\n"
    );
    let toml_after_rm = fs::read_to_string(dir.join("korr.toml")).expect("read korr.toml");
    assert!(!toml_after_rm.contains("serde"), "{toml_after_rm}");
    assert!(
        toml_after_rm.contains("mylib = { path = \"./mylib\" }\n"),
        "{toml_after_rm}"
    );
    assert!(toml_after_rm.contains("foo = \"1.0\"\n"), "{toml_after_rm}");

    // 6. Removing missing dep exits with code 1.
    let rm_missing = korr()
        .current_dir(&dir)
        .args(["remove", "serde"])
        .output()
        .expect("korr remove missing");
    assert_eq!(rm_missing.status.code(), Some(1));

    // 7. Help mentions add and remove.
    let help = korr().arg("--help").output().expect("korr --help");
    let help_text = String::from_utf8_lossy(&help.stdout);
    assert!(help_text.contains("add <crate>"));
    assert!(help_text.contains("remove <crate>"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn inline_module_with_external_child_checks_and_runs() {
    let dir = scratch("nested-net-mod");
    let cache = scratch("nested-net-cache");
    fs::create_dir_all(dir.join("net/tcp")).expect("create net/tcp dir");
    fs::write(
        dir.join("main.kr"),
        "mod net\n  pub mod tcp\n\nfn main()\n  print(net::tcp::port())\n",
    )
    .expect("write main.kr");
    fs::write(dir.join("net/tcp/mod.kr"), "pub fn port() int\n  8080\n")
        .expect("write net/tcp/mod.kr");

    let chk = korr().arg("check").arg(&dir).output().expect("korr check");
    assert!(
        chk.status.success(),
        "check failed: {} {}",
        String::from_utf8_lossy(&chk.stdout),
        String::from_utf8_lossy(&chk.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&chk.stdout).trim(),
        r#"{"errors":[]}"#
    );

    let run = korr()
        .env("XDG_CACHE_HOME", &cache)
        .arg("run")
        .arg(&dir)
        .output()
        .expect("korr run");
    assert!(
        run.status.success(),
        "run failed: {} {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "8080\n");

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&cache);
}
