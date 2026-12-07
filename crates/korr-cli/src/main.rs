use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use korr_compiler::{
    diagnostics_json, emit_units, format_source, jit_project_only, jit_tests_only,
};

mod lsp;

// ============================================================================
//  LANGUAGE CARD & CLI USAGE — the one-page cheat sheet
// ============================================================================

// Printed verbatim by `korr --spec` and `:spec` in the REPL; compact enough
// that both humans and LLMs can swallow the whole syntax in one gulp.
const SPEC: &str = "\
# Korr (.kr) — Language card
Blocks: 2-space indent (no braces/semicolons). Comments: //
Manifest: korr.toml ([package]+[deps] -> Cargo.toml for extern \"Rust\": version/features/path)
Modes (fn params ONLY): r (shared loan; r String->&str, r Vec<T>->&[T] zero-copy), w (exclusive), own (move). Never & or &mut at call sites.
Types: bool byte int long uint ulong float String Json Vec<T> HashMap<K,V> HashSet<T> Option<T> [T;N] (A,B,...) tuples(2+) fn(A) B T!E T!(E1|E2) Error Handle<T> Sender<T> Receiver<T> TcpListener TcpStream UdpSocket HttpResponse dyn Trait *const T *mut T
Errors: Ok(v)/Err(e); ? auto-lifts into T!(E1|E2) or T!Error. Unused T!E is an error.
Decls: [pub] fn f<T:B+C>(x r T = def) int | call(x:val) | [@repr(C)] [pub] struct S | [pub] enum E | [pub] trait Tr | [pub] const C [T]=e | [pub] static S [T]=e | impl [Tr|Drop for] S | extern \"C\"/\"Rust\" | [pub] mod m | use p
Control: if/elif/else/if let (exprs too), loop, while/while let, for x in a..b/a..=b/xs, match e (Pat|Pat, a..b, S{f,..}, [if g] => expr|block), select (x=rx.recv()=>...; timeout(ms)=>...), defer e (LIFO), unsafe, break, continue, return e
Literals: let [mut] x=e, const C=e, let [mut] (a,b)=t, [1,2], [0;N], {\"k\":v} HashMap<String,V> (Name{f:e} struct), []/HashMap::new()/HashSet::new(), \"hi {x}\" (escape {{}}), r\"raw\", \"\"\"multi\"\"\"
Ops: + - * / % << >> ^ == != < > <= >= && || ?? ! as, = += -= *= /= %=; ?? lazy, Option<T>/T!E->T; bit_and/bit_or/bit_not
Closures/iter: |x| expr, move |x| expr; .iter() .map .filter .sum .count .collect .any .all .enumerate .zip .fold .rev
String: len is_empty is_digit is_alpha trim split lines chars bytes slice index_of repeat contains starts_with ends_with replace to_upper to_lower parse_int parse_float push_str
Vec: push pop len is_empty get first last clear slice insert remove contains sort sort_by reverse extend join iter dedup retain chunk as_ptr as_mut_ptr
HashMap/HashSet: get insert remove contains_key contains len is_empty keys values get_or_insert iter
Json: json_parse(s) json_stringify(j) Json::obj()/arr/str/int/float/bool/null .get(k) .at(i) .set(k,v) .push(v) .as_str/int/float/bool .is_null .len
Option/T!E: unwrap_or is_some is_none is_ok is_err ok_or map_err | Math: abs min max pow clamp sqrt floor ceil round sin cos tan log exp
Net/Conc: spawn(f) channel() Sender.send Receiver(.recv .try_recv .recv_timeout) tcp_listen(a) TcpListener(.accept .local_addr) tcp_connect(a) TcpStream(.write .read_line .read_all .peer_addr .set_read_timeout .set_write_timeout) udp_bind(a) UdpSocket(.local_addr .send_to .recv_from) http_get/post http_request(m,u,b,h)->HttpResponse(.status .body .header)
Prelude/OS: print/println/eprintln to_string arg/args env/env_set/env_vars read_string/write_string read_bytes/write_bytes read_line stdin_read_all exists is_dir is_file list_dir walk_dir mkdir remove_file remove_dir_all copy_file rename_file temp_dir cwd path_join/parent/basename/ext time_ms now_iso sleep_ms words keys sha256 hex_encode base64_encode/decode rand_int glob_match regex_find size_of<T> ptr_read ptr_write exec(c,a) exit assert assert_eq
Tests: @test fn name() (Cranelift JIT; auto-fallback to dev build)
CLI: korr new <n> | init | add/remove <c> | completions <bash|zsh|fish> | check [p|-] | test [p] | run [--release] [p] [args] | build [--release] [p] | fmt [--check] [p] | doc [p] | repl | clean [p] | doctor | lsp | --spec
Example (NO braces, 2-space indent, NO & at calls):
struct Counter
  n int
fn bump(c w Counter, d r int = 1) int!Error
  if d<0
    return Err(\"neg\")
  c.n+=d
  Ok(c.n)
@test
fn ok()
  let mut c = Counter{n:1}
  assert(bump(c, d: 2) ?? 0 == 3)
fn main()
  let m = {\"a\": 1}
  print(\"val={m.get(\"a\") ?? 0}\")
";

const USAGE: &str = "\
usage: korr <command> [args]

Commands:
  new <name>                 Create a new Korr project
  init                       Initialize a Korr project in the current directory
  add <crate> [options]      Add or update a dependency in korr.toml
  remove <crate>             Remove a dependency from korr.toml
  completions <bash|zsh|fish>  Print shell completions
  check [path|-]             Typecheck and print compact JSON diagnostics (default: .)
  test [path] [name]         Run @test functions via Tier 1 Cranelift JIT (default: .)
  run [--release] [path] [-- args...]  Build and execute a Korr program (default: .)
  build [--release] [path]   Compile a binary (dev incremental or --release LLVM/LTO)
  fmt [--check] [path]       Format .kr files in place or verify formatting (default: .)
  doc [path]                 Generate Markdown API documentation (default: .)
  repl                       Start an interactive Korr REPL
  clean [path]               Remove cached build artifacts
  doctor                     Verify korr, Rust toolchain, cache, and editor setup
  lsp                        Start the stdio Language Server Protocol server
  --spec                     Print the language card
  --version, -V              Print version
  --help, -h                 Print this help";

// ============================================================================
//  CLI ENTRYPOINT & ARG PARSING — no clap, just a match and a dream
// ============================================================================

fn main() {
    let mut args = env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    let status = match cmd.as_str() {
        "--version" | "-V" => {
            println!("korr {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "--help" | "-h" | "" => {
            println!("{USAGE}");
            0
        }
        "new" => match args.next() {
            Some(name) => new_project(&name),
            None => {
                eprintln!("usage: korr new <name>");
                2
            }
        },
        "init" => init_project(Path::new(".")),
        "add" => add_cmd(args),
        "remove" => remove_cmd(args),
        "completions" => completions(args),
        "check" => {
            let path = opt_path(args.next());
            if path == Path::new("-") {
                check_stdin()
            } else {
                check(&path)
            }
        }
        "test" => {
            let path = opt_path(args.next());
            let only = args.next();
            test(&path, only.as_deref())
        }
        "run" => run_cmd(args),
        "fmt" => fmt_cmd(args),
        "doc" => doc_cmd(args),
        "repl" => repl(),
        "clean" => clean(&opt_path(args.next())),
        "doctor" => doctor(),
        "lsp" => lsp::serve(),
        "--spec" | "spec" => {
            print!("{SPEC}");
            0
        }
        "build" => {
            let rest: Vec<String> = args.collect();
            let release = rest.iter().any(|a| a == "--release");
            let paths: Vec<&String> = rest.iter().filter(|a| *a != "--release").collect();
            if paths.len() > 1 {
                usage();
                2
            } else {
                let p = paths
                    .first()
                    .map(|s| Path::new(s.as_str()))
                    .unwrap_or(Path::new("."));
                build(p, release)
            }
        }
        _ => {
            eprintln!("unknown command: {cmd}\n");
            usage();
            2
        }
    };
    std::process::exit(status);
}

fn usage() {
    eprintln!("{USAGE}");
}

fn completions(mut args: impl Iterator<Item = String>) -> i32 {
    let shell = args.next();
    if args.next().is_some() {
        eprintln!("usage: korr completions <bash|zsh|fish>");
        return 2;
    }
    match shell.as_deref() {
        Some("bash") => {
            print!("{}", include_str!("../../../completions/korr.bash"));
            0
        }
        Some("zsh") => {
            print!("{}", include_str!("../../../completions/korr.zsh"));
            0
        }
        Some("fish") => {
            print!("{}", include_str!("../../../completions/korr.fish"));
            0
        }
        _ => {
            eprintln!("usage: korr completions <bash|zsh|fish>");
            2
        }
    }
}

fn opt_path(arg: Option<String>) -> PathBuf {
    arg.map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

// Hand-rolled `korr run [--release] [path] [-- args...]`. Anything after `--`
// goes straight to the compiled binary so flags don't collide with ours.
fn run_cmd(args: impl Iterator<Item = String>) -> i32 {
    let mut release = false;
    let mut path: Option<PathBuf> = None;
    let mut run_args = Vec::new();
    let mut after_sep = false;
    for arg in args {
        if after_sep {
            run_args.push(arg);
            continue;
        }
        if arg == "--" {
            after_sep = true;
            continue;
        }
        if arg == "--release" && path.is_none() {
            release = true;
            continue;
        }
        if path.is_none() {
            path = Some(PathBuf::from(arg));
        } else {
            run_args.push(arg);
        }
    }
    let path = path.unwrap_or_else(|| PathBuf::from("."));
    run(&path, release, &run_args)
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
    let path = path.unwrap_or_else(|| PathBuf::from("."));
    fmt_path(&path, check)
}

fn doc_cmd(args: impl Iterator<Item = String>) -> i32 {
    let mut path = None;
    for arg in args {
        if arg == "--help" || arg == "-h" {
            println!("usage: korr doc [path]");
            return 0;
        }
        if arg.starts_with('-') || path.is_some() {
            usage();
            return 2;
        }
        path = Some(PathBuf::from(arg));
    }
    let path = path.unwrap_or_else(|| PathBuf::from("."));
    doc(&path)
}

fn add_cmd(args: impl Iterator<Item = String>) -> i32 {
    let mut crate_name: Option<String> = None;
    let mut path: Option<String> = None;
    let mut version: Option<String> = None;
    let mut features: Vec<String> = Vec::new();
    let mut iter = args.peekable();
    while let Some(arg) = iter.next() {
        if arg == "--help" || arg == "-h" {
            println!(
                "usage: korr add <crate> [--path <dir>] [--version <ver>] [--features <f1,f2>]"
            );
            return 0;
        } else if let Some(val) = arg.strip_prefix("--path=") {
            path = Some(val.to_string());
        } else if arg == "--path" {
            let Some(val) = iter.next() else {
                eprintln!("missing value for --path");
                return 2;
            };
            path = Some(val);
        } else if let Some(val) = arg.strip_prefix("--version=") {
            version = Some(val.to_string());
        } else if arg == "--version" || arg == "-v" {
            let Some(val) = iter.next() else {
                eprintln!("missing value for --version");
                return 2;
            };
            version = Some(val);
        } else if let Some(val) = arg.strip_prefix("--features=") {
            push_features(&mut features, val);
        } else if arg == "--features" || arg == "-F" {
            let Some(val) = iter.next() else {
                eprintln!("missing value for --features");
                return 2;
            };
            push_features(&mut features, &val);
        } else if arg.starts_with('-') {
            eprintln!("unknown option: {arg}");
            return 2;
        } else if crate_name.is_none() {
            crate_name = Some(arg);
        } else if version.is_none() {
            version = Some(arg);
        } else {
            eprintln!("unexpected argument: {arg}");
            return 2;
        }
    }
    let Some(name) = crate_name else {
        eprintln!("usage: korr add <crate> [--path <dir>] [--version <ver>] [--features <f1,f2>]");
        return 2;
    };
    if !is_valid_dep_key(&name) {
        eprintln!("invalid crate name: {name}");
        return 2;
    }
    let spec = format_added_dep_spec(version.as_deref(), path.as_deref(), &features);
    add_dep_to_manifest(Path::new("korr.toml"), &name, &spec)
}

fn remove_cmd(args: impl Iterator<Item = String>) -> i32 {
    let mut crate_name: Option<String> = None;
    for arg in args {
        if arg == "--help" || arg == "-h" {
            println!("usage: korr remove <crate>");
            return 0;
        } else if arg.starts_with('-') {
            eprintln!("unknown option: {arg}");
            return 2;
        } else if crate_name.is_none() {
            crate_name = Some(arg);
        } else {
            eprintln!("unexpected argument: {arg}");
            return 2;
        }
    }
    let Some(name) = crate_name else {
        eprintln!("usage: korr remove <crate>");
        return 2;
    };
    remove_dep_from_manifest(Path::new("korr.toml"), &name)
}

fn push_features(out: &mut Vec<String>, raw: &str) {
    for feat in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !out.iter().any(|existing| existing == feat) {
            out.push(feat.to_string());
        }
    }
}

fn is_valid_dep_key(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn format_added_dep_spec(version: Option<&str>, path: Option<&str>, features: &[String]) -> String {
    let version = if version.is_none() && path.is_none() {
        Some("*")
    } else {
        version
    };
    if let (Some(ver), None, true) = (version, path, features.is_empty()) {
        return quote_toml(ver);
    }
    let mut parts = Vec::new();
    if let Some(ver) = version {
        parts.push(format!("version = {}", quote_toml(ver)));
    }
    if let Some(dir) = path {
        parts.push(format!("path = {}", quote_toml(dir)));
    }
    if !features.is_empty() {
        let items: Vec<String> = features.iter().map(|f| quote_toml(f)).collect();
        parts.push(format!("features = [{}]", items.join(", ")));
    }
    format!("{{ {} }}", parts.join(", "))
}

fn add_dep_to_manifest(manifest_path: &Path, name: &str, spec: &str) -> i32 {
    let text = if manifest_path.is_file() {
        match fs::read_to_string(manifest_path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("cannot read {}: {e}", manifest_path.display());
                return 1;
            }
        }
    } else {
        let dir = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let pkg = sanitize_pkg(
            dir.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("korr_app"),
        );
        format!("[package]\nname = \"{pkg}\"\nversion = \"0.1.0\"\n\n[deps]\n")
    };
    let updated = upsert_manifest_dep(&text, name, spec);
    if let Err(e) = fs::write(manifest_path, updated) {
        eprintln!("cannot write {}: {e}", manifest_path.display());
        return 1;
    }
    println!("added {name} to korr.toml");
    0
}

fn remove_dep_from_manifest(manifest_path: &Path, name: &str) -> i32 {
    if !manifest_path.is_file() {
        eprintln!("korr.toml not found");
        return 1;
    }
    let text = match fs::read_to_string(manifest_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot read {}: {e}", manifest_path.display());
            return 1;
        }
    };
    let Some(updated) = remove_manifest_dep(&text, name) else {
        eprintln!("{name} not found in korr.toml");
        return 1;
    };
    if let Err(e) = fs::write(manifest_path, updated) {
        eprintln!("cannot write {}: {e}", manifest_path.display());
        return 1;
    }
    println!("removed {name} from korr.toml");
    0
}

fn upsert_manifest_dep(text: &str, name: &str, spec: &str) -> String {
    let entry = format!("{name} = {spec}");
    let mut out_lines: Vec<String> = Vec::new();
    let mut in_deps = false;
    let mut in_target_subtable = false;
    let mut saw_deps = false;
    let mut replaced = false;
    let mut skip_depth: i32 = 0;
    let mut entry_depth: i32 = 0;
    let mut insert_at: Option<usize> = None;

    for raw in text.lines() {
        let stripped = strip_toml_comment(raw).trim();
        if skip_depth > 0 {
            skip_depth = (skip_depth + bracket_delta(stripped)).max(0);
            continue;
        }
        if entry_depth == 0 && stripped.starts_with('[') && stripped.ends_with(']') {
            let header = stripped[1..stripped.len() - 1].trim();
            let is_deps = header == "deps" || header == "dependencies";
            let is_target_sub = header
                .strip_prefix("deps.")
                .or_else(|| header.strip_prefix("dependencies."))
                .is_some_and(|sub| sub.trim() == name);
            if is_target_sub {
                in_deps = false;
                in_target_subtable = true;
                continue;
            }
            in_target_subtable = false;
            in_deps = is_deps;
            out_lines.push(raw.to_string());
            if is_deps && !saw_deps {
                saw_deps = true;
                insert_at = Some(out_lines.len());
            }
            continue;
        }
        if in_target_subtable {
            continue;
        }
        if in_deps && entry_depth == 0 {
            if let Some((k, _)) = split_kv(stripped) {
                if k == name {
                    if !replaced {
                        out_lines.push(entry.clone());
                        replaced = true;
                    }
                    skip_depth = bracket_delta(stripped).max(0);
                    insert_at = Some(out_lines.len());
                    continue;
                }
            }
        }
        out_lines.push(raw.to_string());
        if in_deps {
            entry_depth = (entry_depth + bracket_delta(stripped)).max(0);
            if !stripped.is_empty() {
                insert_at = Some(out_lines.len());
            }
        }
    }

    if replaced {
        let mut res = out_lines.join("\n");
        if !res.is_empty() {
            res.push('\n');
        }
        return res;
    }

    if let Some(idx) = insert_at {
        out_lines.insert(idx, entry);
        let mut res = out_lines.join("\n");
        res.push('\n');
        res
    } else {
        let mut res = out_lines.join("\n");
        if !res.is_empty() {
            res.push('\n');
        }
        if !res.is_empty() && !res.ends_with("\n\n") {
            res.push('\n');
        }
        res.push_str("[deps]\n");
        res.push_str(&entry);
        res.push('\n');
        res
    }
}

fn remove_manifest_dep(text: &str, name: &str) -> Option<String> {
    let mut out_lines: Vec<String> = Vec::new();
    let mut in_deps = false;
    let mut in_target_subtable = false;
    let mut skip_depth: i32 = 0;
    let mut entry_depth: i32 = 0;
    let mut removed = false;

    for raw in text.lines() {
        let stripped = strip_toml_comment(raw).trim();
        if skip_depth > 0 {
            skip_depth = (skip_depth + bracket_delta(stripped)).max(0);
            continue;
        }
        if entry_depth == 0 && stripped.starts_with('[') && stripped.ends_with(']') {
            let header = stripped[1..stripped.len() - 1].trim();
            in_deps = header == "deps" || header == "dependencies";
            let is_target_sub = header
                .strip_prefix("deps.")
                .or_else(|| header.strip_prefix("dependencies."))
                .is_some_and(|sub| sub.trim() == name);
            if is_target_sub {
                in_target_subtable = true;
                removed = true;
                continue;
            }
            in_target_subtable = false;
            out_lines.push(raw.to_string());
            continue;
        }
        if in_target_subtable {
            continue;
        }
        if in_deps && entry_depth == 0 {
            if let Some((k, _)) = split_kv(stripped) {
                if k == name {
                    removed = true;
                    skip_depth = bracket_delta(stripped).max(0);
                    continue;
                }
            }
        }
        if in_deps {
            entry_depth = (entry_depth + bracket_delta(stripped)).max(0);
        }
        out_lines.push(raw.to_string());
    }

    if !removed {
        return None;
    }
    let mut res = out_lines.join("\n");
    if text.ends_with('\n') || !res.is_empty() {
        res.push('\n');
    }
    Some(res)
}

// ============================================================================
//  PROJECT SCAFFOLDING & HOUSEKEEPING — new, init, clean, doctor
// ============================================================================

fn new_project(name: &str) -> i32 {
    let clean = sanitize_pkg(name);
    if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        eprintln!("invalid project name: {name}");
        return 1;
    }
    let dir = Path::new(name);
    if dir.exists() {
        eprintln!("directory already exists: {}", dir.display());
        return 1;
    }
    if let Err(e) = fs::create_dir_all(dir) {
        eprintln!("cannot create {}: {e}", dir.display());
        return 1;
    }
    let rc = write_starter_files(dir, &clean);
    if rc == 0 {
        println!("Created Korr project `{clean}` in {}/", dir.display());
        println!("Next:");
        println!("  cd {name}");
        println!("  korr test");
        println!("  korr run");
    }
    rc
}

fn init_project(dir: &Path) -> i32 {
    let abs = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let name = sanitize_pkg(
        abs.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("korr_app"),
    );
    let rc = write_starter_files(dir, &name);
    if rc == 0 {
        println!("Initialized Korr project `{name}` in {}", dir.display());
    }
    rc
}

fn write_starter_files(dir: &Path, name: &str) -> i32 {
    let toml_path = dir.join("korr.toml");
    if !toml_path.exists() {
        let toml = format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n\n[deps]\n");
        if let Err(e) = fs::write(&toml_path, toml) {
            eprintln!("cannot write {}: {e}", toml_path.display());
            return 1;
        }
    }
    let main_path = dir.join("main.kr");
    if !main_path.exists() {
        let starter = "\
fn greet(name r String) String
  \"hello, {name}!\"

@test
fn greet_works()
  assert(greet(\"korr\")==\"hello, korr!\")

fn main()
  print(greet(\"world\"))
";
        if let Err(e) = fs::write(&main_path, starter) {
            eprintln!("cannot write {}: {e}", main_path.display());
            return 1;
        }
    }
    let gi_path = dir.join(".gitignore");
    if !gi_path.exists() {
        let _ = fs::write(&gi_path, "target/\n");
    }
    0
}

fn clean(path: &Path) -> i32 {
    let dir = parent_dir(path);
    let (crate_dir, _) = crate_layout(&dir, path);
    if crate_dir.exists() {
        if let Err(e) = fs::remove_dir_all(&crate_dir) {
            eprintln!("cannot remove {}: {e}", crate_dir.display());
            return 1;
        }
        println!("removed {}", crate_dir.display());
    } else {
        println!("nothing to clean ({})", crate_dir.display());
    }
    0
}

// Sanity-checks the local toolchain, cache dir, and editor plugin so bug
// reports start with something more useful than "it doesn't work".
fn doctor() -> i32 {
    let mut ok = true;
    println!("korr {}", env!("CARGO_PKG_VERSION"));
    for tool in ["rustc", "cargo"] {
        match Command::new(tool).arg("--version").output() {
            Ok(out) if out.status.success() => {
                println!("  [ok] {}", String::from_utf8_lossy(&out.stdout).trim());
            }
            _ => {
                println!(
                    "  [missing] {tool} (required for Tier 2 builds and full-stdlib fallback)"
                );
                ok = false;
            }
        }
    }
    let cache = cache_root();
    match fs::create_dir_all(&cache) {
        Ok(()) => println!("  [ok] cache dir: {}", cache.display()),
        Err(e) => {
            println!("  [error] cache dir {}: {e}", cache.display());
            ok = false;
        }
    }
    if let Ok(home) = env::var("HOME") {
        let has_ext = [".vscode/extensions", ".cursor/extensions"]
            .iter()
            .any(|rel| {
                fs::read_dir(PathBuf::from(&home).join(rel))
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|e| {
                        let name = e.file_name().to_string_lossy().to_string();
                        (name.starts_with("korr.korr-") || name.starts_with("alhusseinjamil.korr-"))
                            && e.path().is_dir()
                    })
            });
        if has_ext {
            println!("  [ok] editor extension installed");
        } else {
            println!("  [info] editor extension not installed (run ./editors/install.sh)");
        }
    }
    i32::from(!ok)
}

// ============================================================================
//  INTERACTIVE REPL — wraps each line in a synthetic `main.kr`
// ============================================================================

// Keeps a running list of top-level decls and prior statements, typechecks
// the synthesized file, and only commits the line if it actually compiles.
fn repl() -> i32 {
    println!(
        "Korr {} REPL — type expressions or statements (:help, :spec, :clear, :quit)",
        env!("CARGO_PKG_VERSION")
    );
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    let mut decls: Vec<String> = Vec::new();
    let mut stmts: Vec<String> = Vec::new();
    let repl_dir = cache_root().join("repl_session");
    let _ = fs::create_dir_all(&repl_dir);
    let repl_file = repl_dir.join("main.kr");

    for line in stdin.lock().lines() {
        let Ok(raw) = line else { break };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        match trimmed {
            ":quit" | ":q" | "exit" => break,
            ":help" | ":h" => {
                println!("  :spec   print language card");
                println!("  :clear  reset session bindings");
                println!("  :quit   exit REPL");
                continue;
            }
            ":spec" => {
                print!("{SPEC}");
                continue;
            }
            ":clear" => {
                decls.clear();
                stmts.clear();
                println!("session cleared");
                continue;
            }
            _ => {}
        }
        if trimmed.starts_with("fn ")
            || trimmed.starts_with("struct ")
            || trimmed.starts_with("enum ")
        {
            decls.push(raw);
            continue;
        }
        let is_let = trimmed.starts_with("let ");
        let mut src = String::new();
        for d in &decls {
            src.push_str(d);
            src.push('\n');
        }
        src.push_str("fn main()\n");
        for s in &stmts {
            src.push_str("  ");
            src.push_str(s);
            src.push('\n');
        }
        if is_let {
            src.push_str("  ");
            src.push_str(trimmed);
            src.push('\n');
        } else {
            src.push_str(&format!("  print({trimmed})\n"));
        }
        let diag = diagnostics_json(&src);
        if diag != r#"{"errors":[]}"# {
            // Try as a statement (e.g. assignment or void call) if print(expr) failed.
            if !is_let {
                let mut stmt_src = String::new();
                for d in &decls {
                    stmt_src.push_str(d);
                    stmt_src.push('\n');
                }
                stmt_src.push_str("fn main()\n");
                for s in &stmts {
                    stmt_src.push_str("  ");
                    stmt_src.push_str(s);
                    stmt_src.push('\n');
                }
                stmt_src.push_str("  ");
                stmt_src.push_str(trimmed);
                stmt_src.push('\n');
                if diagnostics_json(&stmt_src) == r#"{"errors":[]}"# {
                    if fs::write(&repl_file, &stmt_src).is_ok() && run(&repl_file, false, &[]) == 0
                    {
                        stmts.push(trimmed.to_string());
                    }
                    let _ = stdout.flush();
                    continue;
                }
            }
            println!("{diag}");
            continue;
        }
        if fs::write(&repl_file, &src).is_ok() {
            if is_let {
                stmts.push(trimmed.to_string());
            } else {
                let _ = run(&repl_file, false, &[]);
            }
        }
        let _ = stdout.flush();
    }
    0
}

// ============================================================================
//  CHECK, TEST, FORMAT & BUILD COMMANDS — the daily driver verbs
// ============================================================================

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

fn test(path: &Path, only: Option<&str>) -> i32 {
    // Tier 1 fast path: Cranelift JIT in-process (<10 ms).
    let jit_res = match load(path) {
        Ok(Project::File(src)) => jit_tests_only(&src, only),
        Ok(Project::Dir { entry, files }) => {
            let refs: Vec<(&str, &str)> = files
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            jit_project_only(&entry, &refs, only)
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
    let mut cmd = cargo_cmd("test", &manifest, &crate_dir.join("target"));
    if let Some(name) = only {
        cmd.arg(name);
    }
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
        let out = format_source(&raw);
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct DocItem {
    kind: &'static str,
    name: String,
    impl_target: Option<String>,
    signature: String,
    docs: Vec<String>,
}

fn doc(path: &Path) -> i32 {
    let project = match load(path) {
        Ok(project) => project,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let entry_label = if path.is_dir() {
        "main.kr".to_string()
    } else {
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("main.kr")
            .to_string()
    };
    print!("{}", render_project_docs(&entry_label, &project));
    0
}

fn render_project_docs(entry_label: &str, project: &Project) -> String {
    let mut sections: Vec<(String, Vec<DocItem>)> = Vec::new();
    match project {
        Project::File(src) => {
            let items = extract_doc_items(src);
            if !items.is_empty() {
                sections.push((entry_label.to_string(), items));
            }
        }
        Project::Dir { entry, files } => {
            let entry_items = extract_doc_items(entry);
            if !entry_items.is_empty() {
                sections.push((entry_label.to_string(), entry_items));
            }
            for (name, src) in files {
                let items = extract_doc_items(src);
                if !items.is_empty() {
                    sections.push((name.clone(), items));
                }
            }
        }
    }

    let mut out = String::from("# API Documentation\n");
    if sections.is_empty() {
        out.push_str("\n_No public declarations found._\n");
        return out;
    }

    for (module_name, items) in sections {
        out.push_str(&format!("\n## `{module_name}`\n"));
        for item in items {
            let heading = match &item.impl_target {
                Some(target) => format!("{} {target}::{}", item.kind, item.name),
                None => format!("{} {}", item.kind, item.name),
            };
            out.push_str(&format!(
                "\n### `{heading}`\n\n```korr\n{}\n```\n",
                item.signature
            ));
            if !item.docs.is_empty() {
                out.push('\n');
                for line in &item.docs {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
    }
    out
}

fn extract_doc_items(src: &str) -> Vec<DocItem> {
    let lines: Vec<&str> = src.lines().collect();
    let mut items = Vec::new();
    let mut current_impl: Option<String> = None;
    let mut impl_body_indent: Option<String> = None;
    let mut i = 0;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            i += 1;
            continue;
        }
        let indent = leading_ws(raw);

        if indent.is_empty() {
            if let Some((kind, name)) = parse_pub_decl_header(trimmed) {
                current_impl = None;
                impl_body_indent = None;
                let (docs, attrs) = collect_doc_and_attrs(&lines, i, indent);
                let mut sig_lines: Vec<String> = attrs;
                sig_lines.push(raw.trim_end().to_string());
                if matches!(kind, "struct" | "enum" | "trait") {
                    i = collect_indented_block(&lines, i, indent, &mut sig_lines);
                } else if kind == "fn" {
                    i = collect_fn_sig_continuations(&lines, i, &mut sig_lines);
                }
                items.push(DocItem {
                    kind,
                    name,
                    impl_target: None,
                    signature: sig_lines.join("\n"),
                    docs,
                });
            } else if trimmed.starts_with("impl ") || trimmed.starts_with("impl\t") {
                current_impl = Some(trimmed.to_string());
                impl_body_indent = None;
            } else if !trimmed.starts_with('@') {
                current_impl = None;
                impl_body_indent = None;
            }
        } else if let Some(ref impl_header) = current_impl {
            let body_indent = impl_body_indent
                .get_or_insert_with(|| indent.to_string())
                .clone();
            if indent == body_indent {
                if let Some(("fn", name)) = parse_pub_decl_header(trimmed) {
                    let (docs, attrs) = collect_doc_and_attrs(&lines, i, indent);
                    let mut sig_lines = vec![impl_header.clone()];
                    for attr in attrs {
                        sig_lines.push(format!("  {attr}"));
                    }
                    let mut fn_lines = vec![trimmed.to_string()];
                    i = collect_fn_sig_continuations(&lines, i, &mut fn_lines);
                    for fl in fn_lines {
                        sig_lines.push(format!("  {fl}"));
                    }
                    items.push(DocItem {
                        kind: "fn",
                        name,
                        impl_target: Some(parse_impl_target(impl_header)),
                        signature: sig_lines.join("\n"),
                        docs,
                    });
                }
            }
        }
        i += 1;
    }

    items
}

fn leading_ws(line: &str) -> &str {
    let non_ws = line.trim_start_matches([' ', '\t']);
    &line[..line.len() - non_ws.len()]
}

fn parse_pub_decl_header(trimmed: &str) -> Option<(&'static str, String)> {
    let after_pub = trimmed.strip_prefix("pub")?;
    if !after_pub.starts_with(char::is_whitespace) {
        return None;
    }
    let mut rest = after_pub.trim_start();
    if rest.starts_with('@') {
        rest = skip_inline_attr(rest).trim_start();
    }
    for (kw, kind) in [
        ("fn", "fn"),
        ("struct", "struct"),
        ("enum", "enum"),
        ("trait", "trait"),
        ("const", "const"),
        ("static", "static"),
    ] {
        if let Some(after_kw) = rest.strip_prefix(kw) {
            if after_kw.starts_with(char::is_whitespace) {
                let name: String = after_kw
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() {
                    return Some((kind, name));
                }
            }
        }
    }
    None
}

fn skip_inline_attr(s: &str) -> &str {
    let mut paren_depth = 0usize;
    let mut saw_paren = false;
    for (idx, ch) in s.char_indices() {
        if ch == '(' {
            paren_depth += 1;
            saw_paren = true;
        } else if ch == ')' && paren_depth > 0 {
            paren_depth -= 1;
            if paren_depth == 0 {
                return &s[idx + ch.len_utf8()..];
            }
        } else if !saw_paren && ch.is_whitespace() {
            return &s[idx..];
        }
    }
    ""
}

fn parse_impl_target(impl_header: &str) -> String {
    let rest = impl_header
        .strip_prefix("impl")
        .unwrap_or(impl_header)
        .trim();
    rest.rsplit(" for ")
        .next()
        .unwrap_or(rest)
        .trim()
        .to_string()
}

fn collect_doc_and_attrs(
    lines: &[&str],
    decl_idx: usize,
    indent: &str,
) -> (Vec<String>, Vec<String>) {
    let mut attrs = Vec::new();
    let mut docs = Vec::new();
    let mut k = decl_idx;

    while k > 0 {
        let prev = lines[k - 1];
        if leading_ws(prev) == indent && prev.trim_start().starts_with('@') {
            attrs.push(prev.trim().to_string());
            k -= 1;
        } else {
            break;
        }
    }

    while k > 0 {
        let prev = lines[k - 1];
        if leading_ws(prev) == indent && prev.trim_start().starts_with("//") {
            let comment = prev.trim_start();
            let body = comment
                .strip_prefix("///")
                .or_else(|| comment.strip_prefix("//"))
                .unwrap_or(comment);
            let cleaned = body.strip_prefix(' ').unwrap_or(body).trim_end();
            docs.push(cleaned.to_string());
            k -= 1;
        } else {
            break;
        }
    }

    attrs.reverse();
    docs.reverse();
    (docs, attrs)
}

fn collect_indented_block(
    lines: &[&str],
    start_idx: usize,
    base_indent: &str,
    out: &mut Vec<String>,
) -> usize {
    let mut last_idx = start_idx;
    let mut pending_blanks: Vec<String> = Vec::new();
    let mut j = start_idx + 1;
    while j < lines.len() {
        let line = lines[j];
        if line.trim().is_empty() {
            pending_blanks.push(String::new());
            j += 1;
            continue;
        }
        let ind = leading_ws(line);
        if ind.len() > base_indent.len() && ind.starts_with(base_indent) {
            out.append(&mut pending_blanks);
            out.push(line.trim_end().to_string());
            last_idx = j;
            j += 1;
        } else {
            break;
        }
    }
    last_idx
}

fn collect_fn_sig_continuations(lines: &[&str], start_idx: usize, out: &mut Vec<String>) -> usize {
    let mut idx = start_idx;
    let mut balance = paren_balance(lines[idx]);
    while balance > 0 && idx + 1 < lines.len() {
        idx += 1;
        let line = lines[idx];
        out.push(line.trim_end().to_string());
        balance += paren_balance(line);
    }
    idx
}

fn paren_balance(line: &str) -> i32 {
    let mut balance = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch == '/' && chars.peek() == Some(&'/') {
            break;
        }
        match ch {
            '"' => in_string = true,
            '(' => balance += 1,
            ')' => balance -= 1,
            _ => {}
        }
    }
    balance
}

fn run(path: &Path, release: bool, run_args: &[String]) -> i32 {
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
    cmd.arg("--message-format=json");
    let profile = if release { "release" } else { "debug" };
    match cmd.output() {
        Ok(out) if out.status.success() => {
            let bin = crate_dir.join("target").join(profile).join(&name);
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

// ============================================================================
//  CARGO INVOCATION & RUSTC DIAGNOSTIC MAPPING
// ============================================================================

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

// Translates `cargo --message-format=json` errors back into Korr line/col
// via the `// korr:` line markers emitted into the generated Rust source.
// Because nobody wants to debug generated `main.rs` line 412 when they wrote 20 lines of `.kr`.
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
        let (kr_file, kl, kc) = map_rust_span(&rs, line_no);
        if n > 0 {
            body.push(',');
        }
        n += 1;
        if let Some(f) = kr_file {
            body.push_str(&format!(
                "{{\"code\":\"E_RUST\",\"file\":\"{}\",\"line\":{kl},\"col\":{kc},\"message\":\"{}\"}}",
                escape_json(&f),
                escape_json(&msg)
            ));
        } else {
            body.push_str(&format!(
                "{{\"code\":\"E_RUST\",\"line\":{kl},\"col\":{kc},\"message\":\"{}\"}}",
                escape_json(&msg)
            ));
        }
    }
    body.push_str("]}");
    body
}

fn map_rust_span(rs: &str, line_no: u32) -> (Option<String>, u32, u32) {
    let lines: Vec<&str> = rs.lines().collect();
    let start = (line_no as usize).min(lines.len());
    for raw in lines[..start].iter().rev() {
        if let Some(rest) = raw.trim().strip_prefix("// korr:") {
            if let Some(mapped) = parse_korr_marker(rest.trim()) {
                return mapped;
            }
        }
    }
    if let Some((kl, kc)) = korr_compiler::span_before(rs, line_no) {
        return (None, kl, kc);
    }
    (None, line_no, 1)
}

fn parse_korr_marker(rest: &str) -> Option<(Option<String>, u32, u32)> {
    let parts: Vec<&str> = rest.split(':').collect();
    match parts.as_slice() {
        [l, c] => {
            if let (Ok(line), Ok(col)) = (l.parse::<u32>(), c.parse::<u32>()) {
                return Some((None, line, col));
            }
            if !l.is_empty() {
                if let Ok(line) = c.parse::<u32>() {
                    return Some((Some(l.to_string()), line, 1));
                }
            }
            None
        }
        [prefix @ .., l, c] if !prefix.is_empty() => {
            let file = prefix.join(":");
            if file.is_empty() {
                return None;
            }
            if let (Ok(line), Ok(col)) = (l.parse::<u32>(), c.parse::<u32>()) {
                return Some((Some(file), line, col));
            }
            if let Ok(line) = c.parse::<u32>() {
                return Some((Some(format!("{file}:{l}")), line, 1));
            }
            None
        }
        _ => None,
    }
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

// ============================================================================
//  CACHE LAYOUT & HASHING — where generated Rust crates go to live
// ============================================================================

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

// Manifest projects build under `target/korr-out/<name>` so Cargo shares
// dependency artifacts; standalone `.kr` files get a hashed scratch crate in cache.
fn crate_layout(dir: &Path, src: &Path) -> (PathBuf, String) {
    if let Some((manifest_dir, manifest)) = load_manifest(dir) {
        let name = sanitize_pkg(&manifest.name);
        if Path::new("Cargo.toml").is_file() {
            return (PathBuf::from("target/korr-out").join(&name), name);
        }
        return (manifest_dir.join("target/korr-out").join(&name), name);
    }
    let name = dir_pkg_name(dir);
    let key = if src.is_file() { src } else { dir };
    let pkg = format!("{}_{:08x}", sanitize_pkg(&name), path_hash(key, None));
    (cache_root().join(&pkg), pkg)
}

fn cache_root() -> PathBuf {
    match env::var("XDG_CACHE_HOME") {
        Ok(dir) if !dir.is_empty() => PathBuf::from(dir).join("korr"),
        _ => env::temp_dir().join("korr-cache"),
    }
}

fn dir_pkg_name(dir: &Path) -> String {
    dir.file_name()
        .and_then(|s| s.to_str())
        .map(str::to_string)
        .or_else(|| {
            fs::canonicalize(dir)
                .ok()
                .and_then(|p| p.file_name().and_then(|s| s.to_str()).map(str::to_string))
        })
        .unwrap_or_else(|| "korr_bin".to_string())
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

// FNV-1a 64-bit: tiny, zero-dependency, good enough for cache keys.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn path_hash(dir: &Path, manifest_raw: Option<&str>) -> u32 {
    let joined = match env::current_dir() {
        Ok(cwd) => cwd.join(dir),
        Err(_) => dir.to_path_buf(),
    };
    let abs = match fs::canonicalize(&joined) {
        Ok(path) => path,
        Err(_) => joined,
    };
    let text = abs.to_string_lossy();
    let mut hash = fnv1a64(text.as_bytes());
    if let Some(raw) = manifest_raw {
        for b in raw.as_bytes() {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash as u32
}

// ============================================================================
//  EMITTER STAGING & MODULE LOADING — .kr -> generated Cargo crate
// ============================================================================

fn prepare_crate(path: &Path, dir: &Path) -> i32 {
    let (out, name) = crate_layout(dir, path);
    let manifest = load_manifest(dir);
    let version = manifest
        .as_ref()
        .map(|(_, m)| m.version.as_str())
        .unwrap_or("0.1.0");
    let deps: &[ManifestDep] = manifest
        .as_ref()
        .map(|(_, m)| m.deps.as_slice())
        .unwrap_or(&[]);
    let manifest_hash = manifest.as_ref().map(|(_, m)| m.hash);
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
    // Force the linker to keep `libc` around if the manifest asked for it,
    // even when only extern "C" symbols reference it indirectly.
    if deps.iter().any(|d| d.name == "libc") {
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
    let rendered_toml = cargo_toml(&name, version, deps, manifest_hash);
    if remove_stale(&src, &keep).is_err()
        || write_if_changed(&out.join("Cargo.toml"), &rendered_toml).is_err()
    {
        eprintln!("failed to write {out:?}");
        return 1;
    }
    0
}

// Only touch disk if contents actually changed, otherwise Cargo sees a fresh
// mtime and helpfully recompiles the world.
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

// Scans `mod foo` / `pub mod foo` declarations so we only pull in modules the
// entry file actually reaches, not every stray `.kr` file in the folder.
fn referenced_mod_names(src: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in src.lines() {
        let trimmed = line.split("//").next().unwrap_or("").trim();
        let rest = trimmed.strip_prefix("pub ").unwrap_or(trimmed).trim_start();
        if let Some(after) = rest.strip_prefix("mod ") {
            let ident = after.trim();
            if !ident.is_empty() && ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                names.push(ident.to_string());
            }
        }
    }
    names
}

// BFS over `mod` edges starting from the entry file; sorted for deterministic
// codegen and diagnostics regardless of filesystem traversal order.
fn load_referenced_modules(dir: &Path, entry_src: &str, skip_stem: &str) -> Vec<(String, String)> {
    let mut seen = HashSet::new();
    seen.insert(skip_stem.to_string());
    let mut queue: Vec<(PathBuf, String, String)> = referenced_mod_names(entry_src)
        .into_iter()
        .map(|name| (dir.to_path_buf(), String::new(), name))
        .collect();
    let mut files = Vec::new();
    while let Some((mod_dir, prefix, name)) = queue.pop() {
        let key = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if !seen.insert(key.clone()) {
            continue;
        }
        let file_path = mod_dir.join(format!("{name}.kr"));
        let mod_path = mod_dir.join(&name).join("mod.kr");
        let src = fs::read_to_string(&file_path).or_else(|_| fs::read_to_string(&mod_path));
        if let Ok(src) = src {
            let child_dir = mod_dir.join(&name);
            for child in referenced_mod_names(&src) {
                queue.push((child_dir.clone(), key.clone(), child));
            }
            files.push((key, src));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

fn load(path: &Path) -> Result<Project, String> {
    if path.is_dir() {
        let entry = fs::read_to_string(path.join("main.kr")).map_err(|e| e.to_string())?;
        let files = load_referenced_modules(path, &entry, "main");
        Ok(Project::Dir { entry, files })
    } else {
        let src = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let files = load_referenced_modules(parent, &src, &stem);
        if files.is_empty() {
            Ok(Project::File(src))
        } else {
            Ok(Project::Dir { entry: src, files })
        }
    }
}

// ============================================================================
//  MANIFEST PARSING (korr.toml -> Cargo.toml) — zero-dep TOML subset
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
struct KorrManifest {
    name: String,
    version: String,
    deps: Vec<ManifestDep>,
    hash: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ManifestDep {
    name: String,
    spec: String,
}

fn find_manifest(dir: &Path) -> Option<PathBuf> {
    let direct = dir.join("korr.toml");
    if direct.is_file() {
        return Some(direct);
    }
    let abs = fs::canonicalize(dir).unwrap_or_else(|_| {
        env::current_dir()
            .map(|cwd| cwd.join(dir))
            .unwrap_or_else(|_| dir.to_path_buf())
    });
    for anc in abs.ancestors().skip(1) {
        let candidate = anc.join("korr.toml");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn load_manifest(dir: &Path) -> Option<(PathBuf, KorrManifest)> {
    let manifest_path = find_manifest(dir)?;
    let text = fs::read_to_string(&manifest_path).ok()?;
    let manifest_dir = manifest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let fallback = dir_pkg_name(&manifest_dir);
    let parsed = parse_korr_manifest(&text, &manifest_dir, &fallback);
    Some((manifest_dir, parsed))
}

fn parse_korr_manifest(text: &str, manifest_dir: &Path, fallback_name: &str) -> KorrManifest {
    enum Section {
        None,
        Package,
        Deps,
        DepTable(String),
        Other,
    }

    let mut name = fallback_name.to_string();
    let mut version = String::from("0.1.0");
    let mut deps: Vec<ManifestDep> = Vec::new();
    let mut subtables: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut section = Section::None;

    for line in join_logical_lines(text) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let header = trimmed[1..trimmed.len() - 1].trim();
            section = if header == "package" {
                Section::Package
            } else if header == "deps" || header == "dependencies" {
                Section::Deps
            } else if let Some(dep_name) = header
                .strip_prefix("deps.")
                .or_else(|| header.strip_prefix("dependencies."))
            {
                let dep_name = dep_name.trim().to_string();
                if !subtables.iter().any(|(n, _)| n == &dep_name) {
                    subtables.push((dep_name.clone(), Vec::new()));
                }
                Section::DepTable(dep_name)
            } else {
                Section::Other
            };
            continue;
        }
        let Some((k, v)) = split_kv(trimmed) else {
            continue;
        };
        match &section {
            Section::Package => match k {
                "name" => {
                    if let Some(val) = unquote_toml(v) {
                        if !val.is_empty() {
                            name = val;
                        }
                    }
                }
                "version" => {
                    if let Some(val) = unquote_toml(v) {
                        if !val.is_empty() {
                            version = val;
                        }
                    }
                }
                _ => {}
            },
            Section::Deps => {
                let spec = format_dep_value(v, manifest_dir);
                upsert_dep(&mut deps, k, spec);
            }
            Section::DepTable(dep_name) => {
                let formatted = if k == "path" {
                    unquote_toml(v)
                        .map(|raw| quote_toml(&resolve_dep_path(manifest_dir, &raw)))
                        .unwrap_or_else(|| v.to_string())
                } else {
                    v.to_string()
                };
                if let Some((_, pairs)) = subtables.iter_mut().find(|(n, _)| n == dep_name) {
                    pairs.push((k.to_string(), formatted));
                }
            }
            Section::None | Section::Other => {}
        }
    }

    for (dep_name, pairs) in subtables {
        if !pairs.is_empty() {
            let body = pairs
                .into_iter()
                .map(|(k, v)| format!("{k} = {v}"))
                .collect::<Vec<_>>()
                .join(", ");
            upsert_dep(&mut deps, &dep_name, format!("{{ {body} }}"));
        }
    }

    KorrManifest {
        name,
        version,
        deps,
        hash: fnv1a64(text.as_bytes()),
    }
}

fn upsert_dep(deps: &mut Vec<ManifestDep>, name: &str, spec: String) {
    if let Some(existing) = deps.iter_mut().find(|d| d.name == name) {
        existing.spec = spec;
    } else {
        deps.push(ManifestDep {
            name: name.to_string(),
            spec,
        });
    }
}

// Joins multi-line `{ ... }` and `[ ... ]` dep specs onto one logical line
// so the rest of the parser can stay blissfully line-oriented.
fn join_logical_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut buf = String::new();
    let mut depth: i32 = 0;

    for raw in text.lines() {
        let stripped = strip_toml_comment(raw).trim();
        if stripped.is_empty() {
            continue;
        }
        if !buf.is_empty() {
            buf.push(' ');
        }
        buf.push_str(stripped);
        depth += bracket_delta(stripped);
        if depth <= 0 {
            lines.push(std::mem::take(&mut buf));
            depth = 0;
        }
    }
    if !buf.is_empty() {
        lines.push(buf);
    }
    lines
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' => return &line[..idx],
                _ => {}
            }
        }
    }
    line
}

fn bracket_delta(s: &str) -> i32 {
    let mut depth = 0;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for ch in s.chars() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '{' | '[' => depth += 1,
                '}' | ']' => depth -= 1,
                _ => {}
            }
        }
    }
    depth
}

fn split_kv(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.split_once('=')?;
    let key = k.trim();
    let val = v.trim();
    if key.is_empty() || val.is_empty() {
        return None;
    }
    Some((key, val))
}

fn format_dep_value(val: &str, manifest_dir: &Path) -> String {
    let trimmed = val.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        format_inline_table(trimmed, manifest_dir)
    } else if let Some(ver) = unquote_toml(trimmed) {
        quote_toml(&ver)
    } else {
        trimmed.to_string()
    }
}

fn format_inline_table(raw: &str, manifest_dir: &Path) -> String {
    let inner = raw[1..raw.len() - 1].trim();
    if inner.is_empty() {
        return "{}".to_string();
    }
    let mut entries = Vec::new();
    for item in split_top_level_commas(inner) {
        let Some((k, v)) = split_kv(item) else {
            continue;
        };
        if k == "path" {
            if let Some(raw_path) = unquote_toml(v) {
                let resolved = resolve_dep_path(manifest_dir, &raw_path);
                entries.push(format!("path = {}", quote_toml(&resolved)));
                continue;
            }
        }
        entries.push(format!("{k} = {v}"));
    }
    format!("{{ {} }}", entries.join(", "))
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth: i32 = 0;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;

    for (idx, ch) in s.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '{' | '[' => depth += 1,
                '}' | ']' => depth = depth.saturating_sub(1),
                ',' if depth == 0 => {
                    let piece = s[start..idx].trim();
                    if !piece.is_empty() {
                        parts.push(piece);
                    }
                    start = idx + 1;
                }
                _ => {}
            }
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn unquote_toml(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        Some(out)
    } else if s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2 {
        Some(s[1..s.len() - 1].to_string())
    } else {
        None
    }
}

fn escape_toml_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

fn quote_toml(s: &str) -> String {
    format!("\"{}\"", escape_toml_str(s))
}

// Resolves relative `path = "..."` deps against `korr.toml`'s directory so
// the generated Cargo.toml in `target/korr-out/` doesn't lose its bearings.
fn resolve_dep_path(manifest_dir: &Path, raw: &str) -> String {
    let p = Path::new(raw);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        let base = if manifest_dir.is_absolute() {
            manifest_dir.to_path_buf()
        } else {
            env::current_dir()
                .map(|cwd| cwd.join(manifest_dir))
                .unwrap_or_else(|_| manifest_dir.to_path_buf())
        };
        base.join(p)
    };
    let resolved = fs::canonicalize(&joined).unwrap_or_else(|_| normalize_path(&joined));
    resolved.to_string_lossy().into_owned()
}

fn normalize_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    out
}

// Emits the generated `Cargo.toml` with an empty `[workspace]` table so Cargo
// never walks up and tries to adopt the user's outer workspace.
fn cargo_toml(
    name: &str,
    version: &str,
    deps: &[ManifestDep],
    manifest_hash: Option<u64>,
) -> String {
    let mut out = String::new();
    if let Some(h) = manifest_hash {
        out.push_str(&format!("# korr-manifest: {h:016x}\n"));
    }
    out.push_str(&format!(
        "[package]\nname = \"{}\"\nversion = \"{}\"\nedition = \"2021\"\n\n[dependencies]\n",
        escape_toml_str(name),
        escape_toml_str(version),
    ));
    for dep in deps {
        out.push_str(&format!("{} = {}\n", dep.name, dep.spec));
    }
    out.push_str("\n[profile.dev]\nincremental = true\n\n[profile.release]\nlto = true\ncodegen-units = 1\nincremental = false\n\n[workspace]\n");
    out
}

// ============================================================================
//  UNIT TESTS — manifest parsing & cache key sanity checks
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_package_deps_and_inline_tables() {
        let dir = Path::new("/tmp/korr_test_proj");
        let toml = r#"
# manifest comment
[package]
name = "demo_app"
version = "0.2.3" # inline comment

[deps]
serde = "1.0"
mylib = { path = "./mylib" }
tokio = { version = "1.0", features = ["full", "rt#1"] }
"#;
        let parsed = parse_korr_manifest(toml, dir, "fallback");
        assert_eq!(parsed.name, "demo_app");
        assert_eq!(parsed.version, "0.2.3");
        assert_eq!(
            parsed.deps,
            vec![
                ManifestDep {
                    name: "serde".into(),
                    spec: "\"1.0\"".into(),
                },
                ManifestDep {
                    name: "mylib".into(),
                    spec: "{ path = \"/tmp/korr_test_proj/mylib\" }".into(),
                },
                ManifestDep {
                    name: "tokio".into(),
                    spec: "{ version = \"1.0\", features = [\"full\", \"rt#1\"] }".into(),
                },
            ]
        );
        let cargo = cargo_toml(
            &parsed.name,
            &parsed.version,
            &parsed.deps,
            Some(parsed.hash),
        );
        assert!(cargo.contains("version = \"0.2.3\""));
        assert!(cargo.contains("serde = \"1.0\""));
        assert!(cargo.contains("mylib = { path = \"/tmp/korr_test_proj/mylib\" }"));
        assert!(cargo.contains("tokio = { version = \"1.0\", features = [\"full\", \"rt#1\"] }"));
        assert!(cargo.contains("# korr-manifest:"));
    }

    #[test]
    fn supports_dependencies_alias_and_cache_hash_invalidation() {
        let dir = Path::new("/tmp/korr_test_proj");
        let a = parse_korr_manifest("[dependencies]\nlibc = \"0.2\"\n", dir, "app");
        let b = parse_korr_manifest("[dependencies]\nlibc = \"0.2.1\"\n", dir, "app");
        assert_eq!(a.name, "app");
        assert_eq!(a.version, "0.1.0");
        assert_ne!(a.hash, b.hash);
        assert_ne!(
            path_hash(dir, Some("[deps]\na = \"1\"\n")),
            path_hash(dir, Some("[deps]\na = \"2\"\n"))
        );
    }

    #[test]
    fn loads_nested_mod_directories_and_flat_siblings() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = env::temp_dir().join(format!("korr-nested-mod-{}-{nanos}", std::process::id()));
        fs::create_dir_all(dir.join("net/sub")).expect("mkdir net/sub");
        fs::write(dir.join("helper.kr"), "pub fn h() int\n  1\n").expect("write helper");
        fs::write(
            dir.join("net/mod.kr"),
            "pub mod tcp\npub mod sub\npub fn up() int\n  2\n",
        )
        .expect("write net/mod.kr");
        fs::write(dir.join("net/tcp.kr"), "pub fn ping() int\n  3\n").expect("write net/tcp.kr");
        fs::write(dir.join("net/sub/mod.kr"), "pub fn deep() int\n  4\n")
            .expect("write net/sub/mod.kr");

        let entry = "mod helper\nmod net\nfn main()\n  print(helper::h())\n";
        let loaded = load_referenced_modules(&dir, entry, "main");
        let keys: Vec<&str> = loaded.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, vec!["helper", "net", "net/sub", "net/tcp"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rustc_json_maps_korr_file_and_line_markers() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = env::temp_dir().join(format!("korr-erust-map-{}-{nanos}", std::process::id()));
        fs::create_dir_all(dir.join("src")).expect("mkdir src");
        fs::write(
            dir.join("src/main.rs"),
            "fn ok() {}\n// korr:main.kr:12\nfn broken() { let x: i32 = \"bad\"; }\n// korr:8:4\nfn also_broken() { let y: i32 = \"bad\"; }\n",
        )
        .expect("write main.rs");

        let cargo_out = concat!(
            "{\"reason\":\"compiler-message\",\"message\":{\"level\":\"error\",\"message\":\"mismatched types\",\"spans\":[{\"file_name\":\"src/main.rs\",\"line_start\":3}]}}\n",
            "{\"reason\":\"compiler-message\",\"message\":{\"level\":\"error\",\"message\":\"plain error\",\"spans\":[{\"file_name\":\"src/main.rs\",\"line_start\":5}]}}\n"
        );
        let mapped = rustc_json(cargo_out, &dir);
        assert_eq!(
            mapped,
            "{\"errors\":[{\"code\":\"E_RUST\",\"file\":\"main.kr\",\"line\":12,\"col\":1,\"message\":\"mismatched types\"},{\"code\":\"E_RUST\",\"line\":8,\"col\":4,\"message\":\"plain error\"}]}"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
