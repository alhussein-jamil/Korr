use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use korr_compiler::{diagnostics_json, emit_units, jit_project, jit_tests};

mod lsp;

const SPEC: &str = "\
# Korr (.kr) — Compact LLM Language Card
Blocks: 2-space indent (no braces, no semicolons). Comments: //
Modes in fn params ONLY: r (shared loan), w (exclusive), own (move). Never write & or &mut at call sites.
Types: bool byte int long uint ulong float String Json Vec<T> HashMap<K,V> HashSet<T> Option<T> (A,B,...) n-ary tuples (2+; (A) groups) fn(A) B T!E Error Handle<T> Sender<T> Receiver<T>
Errors: return Ok(v) / Err(e), propagate with ?. Unused T!E is an error.
Decls: fn f<T>(x r T) int | struct S | enum E (recursive fields auto-boxed) | impl S | extern \"C\" / \"Rust\" | mod m | use p
Control: if / if let / else if / else (also exprs), while / while let, for i in a..b / a..=b, for x in xs, match e (Pat [if guard] => expr | indented block), break, continue, return e
Literals & bindings: let [mut] x = e, let [mut] (a,b,c) = tuple, [1,2,3], [0;n], {\"k\":v} HashMap<String,V> string keys (Name{f:e} is struct), [] / HashMap::new() / HashSet::new() (inferred), \"hi {x}\" (escape {{}})
Ops: + - * / % << >> ^ == != < > <= >= && || ?? ! as, assign = += -= *= /= %=; ?? lazy, looser than ||, Option<T> or T!E yields T; bit_and bit_or bit_not
Closures & iter: |x| expr, move |x| expr; .iter() .map .filter .sum .count .collect .any .all .enumerate .zip .fold .rev
String: len is_empty is_digit is_alpha trim split lines chars contains starts_with ends_with replace to_upper to_lower parse_int parse_float push_str
Vec: push pop len is_empty get insert remove contains sort sort_by reverse extend join iter
HashMap/HashSet: get insert remove contains_key contains len is_empty keys values iter
Json: json_parse(s) json_stringify(j) .get(k) .at(i) .as_str() .as_int() .as_float() .as_bool() .is_null() .len()
Option/T!E: unwrap_or is_some is_none ok_or map_err | Numeric: abs min max pow
Prelude & OS: print/println/eprintln(a, b, ...) to_string(x) arg(i) args() env(k) read_string/write_string read_bytes/write_bytes read_line exists list_dir mkdir time_ms words keys spawn(f) channel() exec(cmd, args) String!Error (args Vec<String>; non-zero exit is Err of stderr) exit assert assert_eq
Tests: @test fn name() (Cranelift JIT in ms; auto-fallback to incremental dev build for full stdlib)
CLI: korr check <path|-> | korr test <path> | korr run <path> [args] | korr build [--release] <path> | korr fmt [--check] <path> | korr lsp | korr --spec | korr --version
";

const USAGE: &str = "usage: korr check <path|-> | korr test <path> | korr run <path> [args...] | korr build [--release] <path> | korr fmt [--check] <path> | korr lsp | korr --spec | korr --version | korr --help";

fn main() {
    let mut args = env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    let status = match cmd.as_str() {
        "--version" | "-V" => {
            println!("korr {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "--help" | "-h" => {
            println!("{USAGE}");
            0
        }
        "check" => {
            let path = need_path(args.next());
            if path == Path::new("-") {
                check_stdin()
            } else {
                check(&path)
            }
        }
        "test" => {
            let path = need_path(args.next());
            test(&path)
        }
        "run" => {
            let path = need_path(args.next());
            let mut rest: Vec<String> = args.collect();
            if rest.first().map(String::as_str) == Some("--") {
                rest.remove(0);
            }
            run(&path, &rest)
        }
        "fmt" => fmt_cmd(args),
        "lsp" => lsp::serve(),
        "--spec" | "spec" => {
            print!("{SPEC}");
            0
        }
        "build" => {
            let rest: Vec<String> = args.collect();
            let release = rest.iter().any(|a| a == "--release");
            let paths: Vec<&String> = rest.iter().filter(|a| *a != "--release").collect();
            if paths.len() != 1 {
                usage();
                2
            } else {
                build(Path::new(paths[0]), release)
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
    eprintln!("{USAGE}");
}

fn fmt_cmd(args: impl Iterator<Item = String>) -> i32 {
    let mut check = false;
    let mut path = None;
    for arg in args {
        if arg == "--check" {
            check = true;
            continue;
        }
        if path.is_some() {
            usage();
            return 2;
        }
        path = Some(PathBuf::from(arg));
    }
    let Some(path) = path else {
        usage();
        return 2;
    };
    fmt_path(&path, check)
}

fn check_stdin() -> i32 {
    let mut src = String::new();
    if io::stdin().read_to_string(&mut src).is_err() {
        eprintln!("failed to read stdin");
        return 1;
    }
    let json = diagnostics_json(&src);
    println!("{json}");
    i32::from(json != r#"{"errors":[]}"#)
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
            let refs: Vec<(&str, &str)> = files
                .iter()
                .map(|(n, s)| (n.as_str(), s.as_str()))
                .collect();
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
    // Tier 1 fast path: Cranelift JIT in-process (<10 ms).
    let jit_res = match load(path) {
        Ok(Project::File(src)) => jit_tests(&src),
        Ok(Project::Dir { entry, files }) => {
            let refs: Vec<(&str, &str)> = files
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            jit_project(&entry, &refs)
        }
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    match jit_res {
        Ok(()) => return 0,
        Err(e) if e == "JIT_FALLBACK" => {}
        Err(e) => {
            if e.starts_with('{') {
                println!("{e}");
            } else {
                eprintln!("{e}");
            }
            return 1;
        }
    }
    // Tier 1 fallback for full stdlib / external crates: incremental dev cargo test.
    let dir = parent_dir(path);
    if prepare_crate(path, &dir) != 0 {
        return 1;
    }
    let (crate_dir, _) = crate_layout(&dir, path);
    let manifest = crate_dir.join("Cargo.toml");
    let cmd = cargo_cmd("test", &manifest, &crate_dir.join("target"));
    cargo_finish(cmd, &crate_dir, None)
}

fn fmt_path(path: &Path, check: bool) -> i32 {
    let mut files = Vec::new();
    if path.is_dir() {
        let Ok(rd) = fs::read_dir(path) else {
            eprintln!("cannot read {}", path.display());
            return 1;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) == Some("kr") {
                files.push(p);
            }
        }
    } else {
        files.push(path.to_path_buf());
    }
    let mut status = 0;
    for p in files {
        let Ok(raw) = fs::read_to_string(&p) else {
            eprintln!("cannot read {}", p.display());
            return 1;
        };
        let out = normalize_source(&raw);
        if diagnostics_json(&out).contains("E_PARSE") {
            eprintln!("parse error: {}", p.display());
            status = 1;
            continue;
        }
        if out == raw {
            continue;
        }
        if check {
            status = 1;
            continue;
        }
        if fs::write(&p, &out).is_err() {
            eprintln!("cannot write {}", p.display());
            return 1;
        }
    }
    status
}

fn normalize_source(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut blank = false;
    for line in raw.replace("\r\n", "\n").lines() {
        let expanded = line.replace('\t', "  ");
        let trimmed = expanded.trim_end();
        if trimmed.is_empty() {
            if !blank && !out.is_empty() {
                out.push('\n');
                blank = true;
            }
        } else {
            out.push_str(trimmed);
            out.push('\n');
            blank = false;
        }
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    out
}

fn run(path: &Path, run_args: &[String]) -> i32 {
    let dir = parent_dir(path);
    if prepare_crate(path, &dir) != 0 {
        return 1;
    }
    let (crate_dir, name) = crate_layout(&dir, path);
    let manifest = crate_dir.join("Cargo.toml");
    let mut cmd = cargo_cmd("build", &manifest, &crate_dir.join("target"));
    cmd.arg("--message-format=json");
    match cmd.output() {
        Ok(out) if out.status.success() => {
            let bin = crate_dir.join("target").join("debug").join(&name);
            match Command::new(&bin).args(run_args).status() {
                Ok(st) => st.code().unwrap_or(1),
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            println!("{}", rustc_json(&text, &crate_dir));
            out.status.code().unwrap_or(1)
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn build(path: &Path, release: bool) -> i32 {
    let dir = parent_dir(path);
    if prepare_crate(path, &dir) != 0 {
        return 1;
    }
    let (crate_dir, name) = crate_layout(&dir, path);
    let manifest = crate_dir.join("Cargo.toml");
    let mut cmd = cargo_cmd("build", &manifest, &crate_dir.join("target"));
    if release {
        cmd.arg("--release");
    }
    let profile = if release { "release" } else { "debug" };
    let bin = crate_dir.join("target").join(profile).join(&name);
    cargo_finish(cmd, &crate_dir, Some(bin))
}

fn cargo_finish(mut cmd: Command, src: &Path, bin: Option<PathBuf>) -> i32 {
    cmd.arg("--message-format=json");
    match cmd.output() {
        Ok(out) if out.status.success() => {
            if let Some(bin) = bin {
                println!("{}", bin.display());
            }
            0
        }
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            println!("{}", rustc_json(&text, src));
            let err = String::from_utf8_lossy(&out.stderr);
            if !err.is_empty() {
                eprint!("{err}");
            }
            out.status.code().unwrap_or(1)
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn rustc_json(stdout: &str, src: &Path) -> String {
    let mut body = String::from("{\"errors\":[");
    let mut n = 0;
    for line in stdout.lines() {
        if !line.contains("\"compiler-message\"") || !line.contains("\"level\":\"error\"") {
            continue;
        }
        let Some(file) = json_str(line, "file_name") else {
            continue;
        };
        let Some(line_no) = json_num(line, "line_start") else {
            continue;
        };
        let msg = json_str(line, "message").unwrap_or_else(|| "rustc error".into());
        let rs = fs::read_to_string(src.join(&file)).unwrap_or_default();
        let (kl, kc) = korr_compiler::span_before(&rs, line_no).unwrap_or((line_no, 1));
        if n > 0 {
            body.push(',');
        }
        n += 1;
        body.push_str(&format!(
            "{{\"code\":\"E_RUST\",\"line\":{kl},\"col\":{kc},\"message\":\"{}\"}}",
            escape_json(&msg)
        ));
    }
    body.push_str("]}");
    body
}

fn json_str(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else if c == '"' {
            break;
        } else {
            out.push(c);
        }
    }
    Some(out)
}

fn json_num(line: &str, key: &str) -> Option<u32> {
    let pat = format!("\"{key}\":");
    let i = line.find(&pat)? + pat.len();
    let rest = line[i..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn cargo_cmd(sub: &str, manifest: &Path, target_dir: &Path) -> Command {
    let mut cmd = Command::new("cargo");
    cmd.arg(sub)
        .arg("--manifest-path")
        .arg(manifest)
        .arg("--target-dir")
        .arg(target_dir);
    cmd
}

fn parent_dir(path: &Path) -> PathBuf {
    if path.is_dir() {
        path.to_path_buf()
    } else {
        match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        }
    }
}

fn crate_layout(dir: &Path, src: &Path) -> (PathBuf, String) {
    let name = package_name(dir);
    if dir.join("korr.toml").is_file() {
        if Path::new("Cargo.toml").is_file() {
            return (PathBuf::from("target/korr-out").join(&name), name);
        }
        return (dir.join("target/korr-out").join(&name), name);
    }
    let key = if src.is_file() { src } else { dir };
    let pkg = format!("{}_{:08x}", sanitize_pkg(&name), path_hash(key));
    (cache_root().join(&pkg), pkg)
}

fn cache_root() -> PathBuf {
    match env::var("XDG_CACHE_HOME") {
        Ok(dir) if !dir.is_empty() => PathBuf::from(dir).join("korr"),
        _ => env::temp_dir().join("korr-cache"),
    }
}

fn sanitize_pkg(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    match cleaned.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => cleaned,
        _ => "korr_bin".to_string(),
    }
}

fn path_hash(dir: &Path) -> u32 {
    let joined = match env::current_dir() {
        Ok(cwd) => cwd.join(dir),
        Err(_) => dir.to_path_buf(),
    };
    let abs = match fs::canonicalize(&joined) {
        Ok(path) => path,
        Err(_) => joined,
    };
    let text = abs.to_string_lossy();
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash as u32
}

fn prepare_crate(path: &Path, dir: &Path) -> i32 {
    let (out, name) = crate_layout(dir, path);
    let deps = package_deps(dir);
    let rendered = match load(path) {
        Ok(Project::File(src)) => emit_units(&src, &[]),
        Ok(Project::Dir { entry, files }) => {
            let refs: Vec<(&str, &str)> = files
                .iter()
                .map(|(n, s)| (n.as_str(), s.as_str()))
                .collect();
            emit_units(&entry, &refs)
        }
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let mut units = match rendered {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    if deps.iter().any(|(n, _)| n == "libc") {
        if let Some((_, body)) = units.iter_mut().find(|(p, _)| p == "main.rs") {
            body.push_str("#[allow(dead_code)]\nfn korr_link_libc() -> usize { core::mem::size_of::<libc::c_int>() }\n");
        }
    }
    let src = out.join("src");
    if let Err(e) = fs::create_dir_all(&src) {
        eprintln!("{e}");
        return 1;
    }
    let mut keep = HashSet::new();
    for (rel, body) in &units {
        let path = src.join(rel);
        if let Some(parent) = path.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                eprintln!("{e}");
                return 1;
            }
        }
        keep.insert(path.clone());
        if write_if_changed(&path, body).is_err() {
            eprintln!("failed to write {path:?}");
            return 1;
        }
    }
    if remove_stale(&src, &keep).is_err()
        || write_if_changed(&out.join("Cargo.toml"), &cargo_toml(&name, &deps)).is_err()
    {
        eprintln!("failed to write {out:?}");
        return 1;
    }
    0
}

fn write_if_changed(path: &Path, body: &str) -> Result<(), std::io::Error> {
    if let Ok(old) = fs::read_to_string(path) {
        if old == body {
            return Ok(());
        }
    }
    fs::write(path, body)
}

fn remove_stale(dir: &Path, keep: &HashSet<PathBuf>) -> Result<(), std::io::Error> {
    for ent in fs::read_dir(dir)? {
        let ent = ent?;
        let path = ent.path();
        if path.is_dir() {
            remove_stale(&path, keep)?;
        } else if path.extension().is_some_and(|e| e == "rs") && !keep.contains(&path) {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

enum Project {
    File(String),
    Dir {
        entry: String,
        files: Vec<(String, String)>,
    },
}

fn load(path: &Path) -> Result<Project, String> {
    if path.is_dir() {
        let entry = fs::read_to_string(path.join("main.kr")).map_err(|e| e.to_string())?;
        let mut files = Vec::new();
        for ent in fs::read_dir(path).map_err(|e| e.to_string())? {
            let ent = ent.map_err(|e| e.to_string())?;
            let p = ent.path();
            if !p.extension().is_some_and(|e| e == "kr") {
                continue;
            }
            let Some(stem) = p.file_stem() else { continue };
            if stem == "main" {
                continue;
            }
            let name = stem.to_string_lossy().to_string();
            let src = fs::read_to_string(&p).map_err(|e| e.to_string())?;
            files.push((name, src));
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
    dir.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("korr_bin")
        .to_string()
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
                deps.push((
                    name.trim().to_string(),
                    ver.trim().trim_matches('"').to_string(),
                ));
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
    out.push_str("\n[profile.dev]\nincremental = true\n\n[profile.release]\nlto = true\ncodegen-units = 1\nincremental = false\n\n[workspace]\n");
    out
}
