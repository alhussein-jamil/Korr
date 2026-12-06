use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use korr_compiler::{diagnostics_json, emit_project, jit_project, jit_tests};

fn main() {
    let mut args = env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    let status = match cmd.as_str() {
        "check" => {
            let path = need_path(args.next());
            check(&path)
        }
        "test" => {
            let path = need_path(args.next());
            test(&path)
        }
        "build" => {
            let flag = args.next().unwrap_or_default();
            if flag != "--release" {
                usage();
                2
            } else {
                let path = need_path(args.next());
                build_release(&path)
            }
        }
        _ => {
            usage();
            2
        }
    };
    std::process::exit(status);
}

fn usage() {
    eprintln!("usage: korr check <path> | korr test <path> | korr build --release <path>");
}

fn need_path(arg: Option<String>) -> PathBuf {
    match arg {
        Some(p) => PathBuf::from(p),
        None => {
            usage();
            std::process::exit(2);
        }
    }
}

fn check(path: &Path) -> i32 {
    match load(path) {
        Ok(Project::File(src)) => {
            let json = diagnostics_json(&src);
            println!("{json}");
            i32::from(json != r#"{"errors":[]}"#)
        }
        Ok(Project::Dir { entry, files }) => {
            let refs: Vec<(&str, &str)> = files.iter().map(|(n, s)| (n.as_str(), s.as_str())).collect();
            let json = korr_compiler::diagnostics_project(&entry, &refs);
            println!("{json}");
            i32::from(json != r#"{"errors":[]}"#)
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn test(path: &Path) -> i32 {
    match load(path) {
        Ok(Project::File(src)) => match jit_tests(&src) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        Ok(Project::Dir { entry, files }) => {
            let refs: Vec<(&str, &str)> = files.iter().map(|(n, s)| (n.as_str(), s.as_str())).collect();
            match jit_project(&entry, &refs) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn build_release(path: &Path) -> i32 {
    let dir = if path.is_dir() { path.to_path_buf() } else { path.parent().unwrap_or(Path::new(".")).to_path_buf() };
    let name = package_name(&dir);
    let deps = package_deps(&dir);
    let rendered = match load(path) {
        Ok(Project::File(src)) => emit_project(&src, &[]),
        Ok(Project::Dir { entry, files }) => {
            let refs: Vec<(&str, &str)> = files.iter().map(|(n, s)| (n.as_str(), s.as_str())).collect();
            emit_project(&entry, &refs)
        }
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let mut rust = match rendered {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    if deps.iter().any(|(n, _)| n == "libc") {
        rust.push_str("#[allow(dead_code)]\nfn korr_link_libc() -> usize { core::mem::size_of::<libc::c_int>() }\n");
    }
    let out = PathBuf::from("target/korr-out").join(&name);
    if let Err(e) = fs::create_dir_all(out.join("src")) {
        eprintln!("{e}");
        return 1;
    }
    if fs::write(out.join("src/main.rs"), rust).is_err() || fs::write(out.join("Cargo.toml"), cargo_toml(&name, &deps)).is_err() {
        eprintln!("failed to write {out:?}");
        return 1;
    }
    let status = Command::new("cargo")
        .arg("build")
        .arg("--release")
        .arg("--manifest-path")
        .arg(out.join("Cargo.toml"))
        .status();
    match status {
        Ok(s) if s.success() => {
            let bin = out.join("target/release").join(&name);
            println!("{}", bin.display());
            0
        }
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

enum Project {
    File(String),
    Dir { entry: String, files: Vec<(String, String)> },
}

fn load(path: &Path) -> Result<Project, String> {
    if path.is_dir() {
        let entry = fs::read_to_string(path.join("main.kr")).map_err(|e| e.to_string())?;
        let mut files = Vec::new();
        for ent in fs::read_dir(path).map_err(|e| e.to_string())? {
            let ent = ent.map_err(|e| e.to_string())?;
            let p = ent.path();
            if p.extension().is_some_and(|e| e == "kr") && p.file_stem().is_some_and(|s| s != "main") {
                let name = p.file_stem().unwrap().to_string_lossy().to_string();
                let src = fs::read_to_string(&p).map_err(|e| e.to_string())?;
                files.push((name, src));
            }
        }
        Ok(Project::Dir { entry, files })
    } else {
        let src = fs::read_to_string(path).map_err(|e| e.to_string())?;
        Ok(Project::File(src))
    }
}

fn package_name(dir: &Path) -> String {
    let text = fs::read_to_string(dir.join("korr.toml")).unwrap_or_default();
    let mut in_pkg = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_pkg = line == "[package]";
        } else if in_pkg {
            if let Some(rest) = line.strip_prefix("name") {
                let rest = rest.trim().trim_start_matches('=').trim().trim_matches('"');
                if !rest.is_empty() {
                    return rest.to_string();
                }
            }
        }
    }
    dir.file_name().and_then(|s| s.to_str()).unwrap_or("korr_bin").to_string()
}

fn package_deps(dir: &Path) -> Vec<(String, String)> {
    let text = fs::read_to_string(dir.join("korr.toml")).unwrap_or_default();
    let mut deps = Vec::new();
    let mut in_deps = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_deps = line == "[dependencies]";
            continue;
        }
        if in_deps {
            if let Some((name, ver)) = line.split_once('=') {
                deps.push((name.trim().to_string(), ver.trim().trim_matches('"').to_string()));
            }
        }
    }
    deps
}

fn cargo_toml(name: &str, deps: &[(String, String)]) -> String {
    let mut out = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n"
    );
    for (n, v) in deps {
        out.push_str(&format!("{n} = \"{v}\"\n"));
    }
    out.push_str("\n[profile.release]\nlto = true\ncodegen-units = 1\n\n[workspace]\n");
    out
}
