use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, SystemTime};

use korr_compiler::{
    diagnostics_json, emit_units, format_source, jit_project_only, jit_tests_only,
    module_dependencies, IdeSession, MAX_MODULE_DEPTH,
};

mod import;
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
Modes (fn params ONLY): r (shared loan; r String->&str, r Vec<T>->&[T] zero-copy), w (exclusive), own (move, default when omitted). Never & or &mut at call sites.
Types: bool byte int long uint ulong float String Json Vec<T> HashMap<K,V> HashSet<T> Option<T> [T;N] (A,B,...) tuples(2+) fn(A) B T!E T!(E1|E2) Error Handle<T> Sender<T> Receiver<T> TcpListener TcpStream UdpSocket HttpResponse HttpRequest Child Mutex<T> AtomicInt dyn Trait *const T *mut T
Errors: Ok(v)/Err(e); ? auto-lifts into T!(E1|E2) or T!Error. Unused T!E is an error.
Decls: [pub] fn f<T:B+C>(x r T = def) int | call(x:val) | [@repr(C)] [pub] struct S | [pub] enum E | [pub] trait Tr | [pub] const C [T]=e | [pub] static S [T]=e | impl [Tr|Drop for] S | extern \"C\"/\"Rust\" | [pub] mod m | use p
Control: if/elif/else/if let (exprs too), loop, while/while let, [@parallel[(n)]] for x in a..b/a..=b/xs, match e (Pat|Pat, a..b/a..=b, S{f,..}, [if g] => expr|block), select (x=rx.recv()=>...; timeout(ms)=>...), defer e (LIFO), unsafe, break, continue, return e
Literals: let [mut] x [T]=e, const C=e, let [mut] (a,b)=t, [1,2], [0;N], [e for x in xs [if c]], {\"k\":v} HashMap<String,V> (Name{f:e,..b} struct), []/HashMap::new()/HashSet::new(), \"hi {x}\" (escape {{}}), r\"raw\", \"\"\"multi\"\"\"
Ops: + - * / % << >> ^ == != < > <= >= && || ?? |> ! as, = += -= *= /= %=; ?? lazy, Option<T>/T!E->T; |> pipes lhs as 1st arg; [T;N] + - * / & scalar *; bit_and/bit_or/bit_not
Closures/iter: |x| expr, move |x| expr; .iter() .map .filter .sum .count .collect .any .all .enumerate .zip .fold .rev
String: len is_empty is_digit is_alpha trim split lines chars bytes slice index_of repeat contains starts_with ends_with replace to_upper to_lower parse_int parse_float push_str
Vec: push pop len is_empty get first last clear slice insert remove contains sort sort_by reverse extend join iter dedup retain chunk as_ptr as_mut_ptr
HashMap/HashSet: get insert remove contains_key contains len is_empty keys values get_or_insert iter
Json: json_parse(s) json_stringify(j) Json::obj()/arr/str/int/float/bool/null .get(k) .at(i) .set(k,v) .push(v) .as_str/int/float/bool .is_null .len
Option/T!E: unwrap_or is_some is_none is_ok is_err ok_or map_err | Math: abs min max pow clamp sqrt floor ceil round sin cos tan log exp
Net/Conc: spawn(f)(Handle.join) channel() cpu_count() par_map(xs,f) Mutex::new(v)(.lock_get .lock_set) AtomicInt::new(n)(.load .store .fetch_add) Sender.send Receiver(.recv .try_recv .recv_timeout) tcp_listen(a) TcpListener(.accept .local_addr) tcp_connect(a) TcpStream(.write .read_line .read_all .peer_addr .set_read_timeout .set_write_timeout) udp_bind(a) UdpSocket(.local_addr .send_to .recv_from) http_get/post http_request(m,u,b,h) HttpResponse!Error(.status .body .header) http_serve(a,fn(HttpRequest) HttpResponse) HttpRequest(.method .path .query .header .body) HttpResponse::ok/json/with_status
Prelude/OS: print/println/eprintln to_string arg/args env/env_set/env_vars read_string/write_string read_bytes/write_bytes read_line stdin_read_all exists is_dir is_file list_dir walk_dir mkdir remove_file remove_dir_all copy_file rename_file temp_dir cwd path_join/parent/basename/ext time_ms now_iso sleep_ms words keys sha256 hex_encode base64_encode/decode rand_int glob_match regex_find size_of<T> ptr_read ptr_write exec(c,a) spawn_process(c,a) Child!Error(.pid .wait .kill .stdout_read .stdin_write) flag_str/int/bool log_info/warn/err exit assert assert_eq
Tests: @test fn name() (Cranelift JIT; auto-fallback to dev build unless --jit-only)
CLI: korr new <n> | init | add/remove <c> | completions <bash|zsh|fish> | check [--pretty|--json] [p|-] | bindgen <p> | import-rust [--json] <p|-> | test [--jit-only] [--watch|-w] [p] [name] | run [--release] [--native] [p] [args] | build [--release] [--native] [--strip] [--target <t>] [p] | fmt [--check] [p] | doc [p] | repl | clean [p] | doctor | lsp | --spec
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
  check [--pretty|--json] [path|-]  Typecheck and print diagnostics (default: .)
  bindgen <path>             Generate Korr extern \"Rust\" bindings from a Rust crate or file
  import-rust [--json] <path|->  Convert supported Rust source to Korr on stdout
  test [--jit-only] [--watch|-w] [path] [name]  Run @test functions, using JIT when supported
  run [--release] [--native] [path] [-- args...]  Build and execute a Korr program (default: .)
  build [--release] [--native] [--strip] [--target <triple>] [path]  Compile a binary (dev or --release)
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
        "check" => check_cmd(args),
        "bindgen" => bindgen_cmd(args),
        "import-rust" => import::run(args),
        "test" => test_cmd(args),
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
        "build" => build_cmd(args),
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct BuildOptions {
    release: bool,
    native: bool,
    strip: bool,
    target: Option<String>,
}

// Hand-rolled `korr run [--release] [--native] [path] [-- args...]`. Anything after `--`
// goes straight to the compiled binary so flags don't collide with ours.
fn run_cmd(args: impl Iterator<Item = String>) -> i32 {
    let mut opts = BuildOptions::default();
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
        if path.is_none() {
            match arg.as_str() {
                "--release" => {
                    opts.release = true;
                    continue;
                }
                "--native" => {
                    opts.native = true;
                    continue;
                }
                _ => {}
            }
        }
        if path.is_none() {
            path = Some(PathBuf::from(arg));
        } else {
            run_args.push(arg);
        }
    }
    let path = path.unwrap_or_else(|| PathBuf::from("."));
    run(&path, &opts, &run_args)
}

fn build_cmd(args: impl Iterator<Item = String>) -> i32 {
    let mut opts = BuildOptions::default();
    let mut path: Option<PathBuf> = None;
    let mut iter = args;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!(
                    "usage: korr build [--release] [--native] [--strip] [--target <triple>] [path]"
                );
                return 0;
            }
            "--release" => opts.release = true,
            "--native" => opts.native = true,
            "--strip" => opts.strip = true,
            "--target" => {
                let Some(val) = iter.next() else {
                    eprintln!("missing value for --target");
                    return 2;
                };
                if val.is_empty() {
                    eprintln!("empty value for --target");
                    return 2;
                }
                opts.target = Some(val);
            }
            _ if arg.starts_with("--target=") => {
                let val = &arg["--target=".len()..];
                if val.is_empty() {
                    eprintln!("empty value for --target");
                    return 2;
                }
                opts.target = Some(val.to_string());
            }
            _ if arg.starts_with('-') => {
                eprintln!("unknown option: {arg}");
                return 2;
            }
            _ => {
                if path.is_some() {
                    usage();
                    return 2;
                }
                path = Some(PathBuf::from(arg));
            }
        }
    }
    let path = path.unwrap_or_else(|| PathBuf::from("."));
    build(&path, &opts)
}

fn parse_max_runs(raw: &str, source: &str) -> Result<usize, String> {
    match raw.trim().parse::<usize>() {
        Ok(n) if n >= 1 => Ok(n),
        _ => Err(format!("invalid {source}: {raw}")),
    }
}

fn test_cmd(args: impl Iterator<Item = String>) -> i32 {
    const USAGE: &str = "usage: korr test [--jit-only] [--watch|-w] [path] [name]";
    let mut watch = false;
    let mut jit_only = false;
    let mut max_runs: Option<usize> = None;
    let mut path: Option<PathBuf> = None;
    let mut only: Option<String> = None;
    let mut iter = args;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}\n--jit-only fails if tests require the native fallback.");
                return 0;
            }
            "--watch" | "-w" => watch = true,
            "--jit-only" => jit_only = true,
            "--max-runs" => {
                let Some(val) = iter.next() else {
                    eprintln!("missing value for --max-runs");
                    return 2;
                };
                match parse_max_runs(&val, "--max-runs") {
                    Ok(n) => max_runs = Some(n),
                    Err(msg) => {
                        eprintln!("{msg}");
                        return 2;
                    }
                }
            }
            _ if arg.starts_with("--max-runs=") => {
                let val = &arg["--max-runs=".len()..];
                match parse_max_runs(val, "--max-runs") {
                    Ok(n) => max_runs = Some(n),
                    Err(msg) => {
                        eprintln!("{msg}");
                        return 2;
                    }
                }
            }
            _ if arg.starts_with('-') => {
                eprintln!("unknown option: {arg}");
                return 2;
            }
            _ => {
                if path.is_none() {
                    path = Some(PathBuf::from(arg));
                } else if only.is_none() {
                    only = Some(arg);
                } else {
                    eprintln!("{USAGE}");
                    return 2;
                }
            }
        }
    }
    if max_runs.is_none() {
        if let Ok(val) = env::var("KORR_WATCH_MAX_RUNS") {
            if !val.trim().is_empty() {
                match parse_max_runs(&val, "KORR_WATCH_MAX_RUNS") {
                    Ok(n) => max_runs = Some(n),
                    Err(msg) => {
                        eprintln!("{msg}");
                        return 2;
                    }
                }
            }
        }
    }
    let path = path.unwrap_or_else(|| PathBuf::from("."));
    if watch {
        test_watch(&path, only.as_deref(), max_runs, jit_only)
    } else {
        test(&path, only.as_deref(), jit_only)
    }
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckFormat {
    Auto,
    Json,
    Pretty,
}

fn check_cmd(args: impl Iterator<Item = String>) -> i32 {
    let mut format = CheckFormat::Auto;
    let mut path: Option<PathBuf> = None;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("usage: korr check [--pretty|--json] [path|-]");
                return 0;
            }
            "--pretty" => format = CheckFormat::Pretty,
            "--json" => format = CheckFormat::Json,
            _ if arg != "-" && arg.starts_with('-') => {
                eprintln!("unknown option: {arg}");
                return 2;
            }
            _ => {
                if path.is_some() {
                    usage();
                    return 2;
                }
                path = Some(PathBuf::from(arg));
            }
        }
    }
    let path = path.unwrap_or_else(|| PathBuf::from("."));
    let pretty = match format {
        CheckFormat::Pretty => true,
        CheckFormat::Json => false,
        CheckFormat::Auto => io::stdout().is_terminal(),
    };
    if path == Path::new("-") {
        check_stdin(pretty)
    } else {
        check(&path, pretty)
    }
}

fn bindgen_cmd(args: impl Iterator<Item = String>) -> i32 {
    let mut path: Option<PathBuf> = None;
    for arg in args {
        if arg == "--help" || arg == "-h" {
            println!("usage: korr bindgen <path>");
            return 0;
        }
        if arg.starts_with('-') || path.is_some() {
            eprintln!("usage: korr bindgen <path>");
            return 2;
        }
        path = Some(PathBuf::from(arg));
    }
    let Some(path) = path else {
        eprintln!("usage: korr bindgen <path>");
        return 2;
    };
    bindgen(&path)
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
    let target_dir = crate_target_dir(&dir, path);
    let mut removed = false;
    for path in [&crate_dir, &target_dir] {
        if path.exists() {
            if let Err(e) = fs::remove_dir_all(path) {
                eprintln!("cannot remove {}: {e}", path.display());
                return 1;
            }
            println!("removed {}", path.display());
            removed = true;
        }
    }
    if !removed {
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
                    if fs::write(&repl_file, &stmt_src).is_ok()
                        && run(&repl_file, &BuildOptions::default(), &[]) == 0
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
                let _ = run(&repl_file, &BuildOptions::default(), &[]);
            }
        }
        let _ = stdout.flush();
    }
    0
}

// ============================================================================
//  CHECK, TEST, FORMAT & BUILD COMMANDS — the daily driver verbs
// ============================================================================

fn use_ansi_color(is_tty: bool) -> bool {
    if env::var("CLICOLOR_FORCE").is_ok_and(|v| !v.is_empty() && v != "0")
        || env::var("FORCE_COLOR").is_ok_and(|v| !v.is_empty() && v != "0")
    {
        return true;
    }
    is_tty && env::var_os("NO_COLOR").is_none()
}

fn eprint_err(msg: &str) {
    if use_ansi_color(io::stderr().is_terminal()) {
        eprintln!("\x1b[1;31merror:\x1b[0m {msg}");
    } else {
        eprintln!("{msg}");
    }
}

fn check_stdin(pretty: bool) -> i32 {
    let mut src = String::new();
    if io::stdin().read_to_string(&mut src).is_err() {
        eprint_err("failed to read stdin");
        return 1;
    }
    emit_check_output(&src, &[], "<stdin>", None, pretty)
}

fn check(path: &Path, pretty: bool) -> i32 {
    match load(path) {
        Ok(Project::File(src)) => {
            let entry_display = path.display().to_string();
            let base_dir = path.parent().filter(|p| !p.as_os_str().is_empty());
            emit_check_output(&src, &[], &entry_display, base_dir, pretty)
        }
        Ok(Project::Dir { entry, files }) => {
            let refs: Vec<(&str, &str)> = files
                .iter()
                .map(|(n, s)| (n.as_str(), s.as_str()))
                .collect();
            let (entry_display, base_dir) = if path.is_dir() {
                let disp = if path == Path::new(".") {
                    "main.kr".to_string()
                } else {
                    path.join("main.kr").display().to_string()
                };
                (disp, Some(path))
            } else {
                (
                    path.display().to_string(),
                    path.parent().filter(|p| !p.as_os_str().is_empty()),
                )
            };
            emit_check_output(&entry, &refs, &entry_display, base_dir, pretty)
        }
        Err(e) => {
            eprint_err(&e);
            1
        }
    }
}

fn emit_check_output(
    entry: &str,
    files: &[(&str, &str)],
    entry_display: &str,
    base_dir: Option<&Path>,
    pretty: bool,
) -> i32 {
    let session = IdeSession::from_project(entry, files);
    let errors = session.errors();
    if !pretty {
        let json = diagnostics_json_output(&errors, entry_display, base_dir);
        println!("{json}");
        return i32::from(!errors.is_empty());
    }

    let color = use_ansi_color(io::stdout().is_terminal());
    let rendered = render_pretty_diagnostics(&errors, entry, files, entry_display, base_dir, color);
    print!("{rendered}");
    i32::from(!errors.is_empty())
}

fn diagnostics_json_output(
    errors: &[korr_compiler::IdeError],
    entry_display: &str,
    base_dir: Option<&Path>,
) -> String {
    let mut out = String::from("{\"errors\":[");
    for (index, error) in errors.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let file = resolve_diag_file_label(&error.file, entry_display, base_dir);
        out.push_str("{\"code\":\"");
        out.push_str(&escape_json(&error.code));
        out.push_str("\",\"file\":\"");
        out.push_str(&escape_json(&file));
        out.push_str("\",\"line\":");
        out.push_str(&error.line.to_string());
        out.push_str(",\"col\":");
        out.push_str(&error.col.to_string());
        out.push_str(",\"message\":\"");
        out.push_str(&escape_json(&error.message));
        out.push('"');
        if let Some(fix) = &error.fix {
            out.push_str(",\"fix\":\"");
            out.push_str(&escape_json(fix));
            out.push('"');
        }
        out.push('}');
    }
    out.push_str("]}");
    out
}

fn render_pretty_diagnostics(
    errors: &[korr_compiler::IdeError],
    entry: &str,
    files: &[(&str, &str)],
    entry_display: &str,
    base_dir: Option<&Path>,
    color: bool,
) -> String {
    if errors.is_empty() {
        return if color {
            "\x1b[1;32mok\x1b[0m (0 errors)\n".to_string()
        } else {
            "ok (0 errors)\n".to_string()
        };
    }

    let mut out = String::new();
    for (idx, err) in errors.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let file_label = resolve_diag_file_label(&err.file, entry_display, base_dir);
        let src = if err.file.is_empty() {
            Some(entry)
        } else {
            files.iter().find(|(k, _)| *k == err.file).map(|(_, s)| *s)
        };
        let width = if err.line > 0 {
            err.line.to_string().len()
        } else {
            1
        };
        let pad = " ".repeat(width + 1);

        if color {
            out.push_str(&format!(
                "\x1b[1;31merror[{}]\x1b[0m\x1b[1m: {}\x1b[0m\n",
                err.code, err.message
            ));
            out.push_str(&format!(
                "{pad}\x1b[1;34m-->\x1b[0m {file_label}:{}:{}\n",
                err.line, err.col
            ));
        } else {
            out.push_str(&format!("error[{}]: {}\n", err.code, err.message));
            out.push_str(&format!("{pad}--> {file_label}:{}:{}\n", err.line, err.col));
        }

        if err.line > 0 {
            if let Some(src_line) = src.and_then(|s| s.lines().nth((err.line - 1) as usize)) {
                let start_col = err.col.saturating_sub(1) as usize;
                let mut caret_pad = String::new();
                let mut char_count = 0usize;
                for ch in src_line.chars().take(start_col) {
                    caret_pad.push(if ch == '\t' { '\t' } else { ' ' });
                    char_count += 1;
                }
                while char_count < start_col {
                    caret_pad.push(' ');
                    char_count += 1;
                }
                let caret_len = err.end_col.saturating_sub(err.col).max(1) as usize;
                let carets = "^".repeat(caret_len);
                let line_num = format!("{:>width$}", err.line);

                if color {
                    out.push_str(&format!("{pad} \x1b[1;34m|\x1b[0m\n"));
                    out.push_str(&format!(" \x1b[1;34m{line_num} |\x1b[0m {src_line}\n"));
                    out.push_str(&format!(
                        "{pad} \x1b[1;34m|\x1b[0m {caret_pad}\x1b[1;31m{carets}\x1b[0m\n"
                    ));
                } else {
                    out.push_str(&format!("{pad} |\n"));
                    out.push_str(&format!(" {line_num} | {src_line}\n"));
                    out.push_str(&format!("{pad} | {caret_pad}{carets}\n"));
                }
            }
        }

        if let Some(fix) = &err.fix {
            if color {
                out.push_str(&format!(
                    "{pad} \x1b[1;34m=\x1b[0m \x1b[1;36mhelp:\x1b[0m {fix}\n"
                ));
            } else {
                out.push_str(&format!("{pad} = help: {fix}\n"));
            }
        }
    }
    out
}

fn resolve_diag_file_label(err_file: &str, entry_display: &str, base_dir: Option<&Path>) -> String {
    if err_file.is_empty() {
        return entry_display.to_string();
    }
    if let Some(dir) = base_dir {
        let direct = dir.join(format!("{err_file}.kr"));
        if direct.is_file() {
            return if dir == Path::new(".") {
                format!("{err_file}.kr")
            } else {
                direct.display().to_string()
            };
        }
        let mod_kr = dir.join(err_file).join("mod.kr");
        if mod_kr.is_file() {
            return if dir == Path::new(".") {
                format!("{err_file}/mod.kr")
            } else {
                mod_kr.display().to_string()
            };
        }
    }
    format!("{err_file}.kr")
}

fn test(path: &Path, only: Option<&str>, jit_only: bool) -> i32 {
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
        Err(e) if e == "JIT_FALLBACK" => {
            if jit_only {
                eprintln!("project requires native test compilation; rerun without --jit-only");
                return 1;
            }
        }
        Err(e) => {
            if let Some(message) = e.strip_prefix("RUNTIME_TRAP: ") {
                eprintln!("{message}");
                return 101;
            }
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
    let mut cmd = cargo_cmd("test", &manifest, &crate_target_dir(&dir, path));
    if let Some(name) = only {
        cmd.arg(name);
    }
    cargo_finish(cmd, &crate_dir, None)
}

fn collect_kr_mtimes(root: &Path) -> BTreeMap<PathBuf, Option<SystemTime>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir() {
                if name != "target" && name != ".git" {
                    stack.push(path);
                }
            } else if path.extension().and_then(|s| s.to_str()) == Some("kr") {
                let mtime = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
                out.insert(path, mtime);
            }
        }
    }
    out
}

fn test_watch(path: &Path, only: Option<&str>, max_runs: Option<usize>, jit_only: bool) -> i32 {
    let watch_dir = parent_dir(path);
    let mut snapshot = collect_kr_mtimes(&watch_dir);
    let mut runs = 1usize;
    let mut last_status = test(path, only, jit_only);
    println!(
        "watching {} for changes (Ctrl-C to stop)...",
        path.display()
    );
    let _ = io::stdout().flush();
    if max_runs.is_some_and(|limit| runs >= limit) {
        return last_status;
    }
    loop {
        thread::sleep(Duration::from_millis(250));
        let current = collect_kr_mtimes(&watch_dir);
        if current != snapshot {
            snapshot = current;
            runs += 1;
            println!("\n---");
            let _ = io::stdout().flush();
            last_status = test(path, only, jit_only);
            if max_runs.is_some_and(|limit| runs >= limit) {
                return last_status;
            }
        }
    }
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
        if diagnostics_json(&out).contains("\"code\":\"E_PARSE\"") {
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

fn merged_rustflags(existing: Option<&str>, opts: &BuildOptions) -> Option<String> {
    if !opts.native && !opts.strip {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    if let Some(base) = existing.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(base);
    }
    if opts.native {
        parts.push("-C target-cpu=native");
    }
    if opts.strip {
        parts.push("-C strip=symbols");
    }
    Some(parts.join(" "))
}

fn target_exe_suffix(target: Option<&str>) -> &'static str {
    match target {
        Some(t) if t.contains("-windows-") || t.ends_with("-windows") => ".exe",
        Some(t) if t.starts_with("wasm32") || t.starts_with("wasm64") => ".wasm",
        Some(_) => "",
        None => env::consts::EXE_SUFFIX,
    }
}

fn target_binary_path(target_dir: &Path, name: &str, opts: &BuildOptions) -> PathBuf {
    let profile = if opts.release { "release" } else { "debug" };
    let mut dir = target_dir.to_path_buf();
    if let Some(triple) = &opts.target {
        dir = dir.join(triple);
    }
    let suffix = target_exe_suffix(opts.target.as_deref());
    dir.join(profile).join(format!("{name}{suffix}"))
}

fn prepare_cargo_build(
    path: &Path,
    opts: &BuildOptions,
) -> Result<(Command, PathBuf, PathBuf), i32> {
    let dir = parent_dir(path);
    if prepare_crate(path, &dir) != 0 {
        return Err(1);
    }
    let (crate_dir, name) = crate_layout(&dir, path);
    let manifest = crate_dir.join("Cargo.toml");
    let target_dir = crate_target_dir(&dir, path);
    let mut cmd = cargo_cmd("build", &manifest, &target_dir);
    if opts.release {
        cmd.arg("--release");
    }
    if let Some(triple) = &opts.target {
        cmd.arg("--target").arg(triple);
    }
    if let Some(flags) = merged_rustflags(env::var("RUSTFLAGS").ok().as_deref(), opts) {
        cmd.env("RUSTFLAGS", flags);
    }
    let bin = target_binary_path(&target_dir, &name, opts);
    Ok((cmd, crate_dir, bin))
}

fn run(path: &Path, opts: &BuildOptions, run_args: &[String]) -> i32 {
    let (mut cmd, crate_dir, bin) = match prepare_cargo_build(path, opts) {
        Ok(prepared) => prepared,
        Err(code) => return code,
    };
    cmd.arg("--message-format=json");
    match cmd.output() {
        Ok(out) if out.status.success() => match Command::new(&bin).args(run_args).status() {
            Ok(st) => st.code().unwrap_or(1),
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            let json = rustc_json(&text, &crate_dir);
            println!("{json}");
            if json == r#"{"errors":[]}"# {
                let err = String::from_utf8_lossy(&out.stderr);
                if !err.trim().is_empty() {
                    eprint!("{err}");
                }
            }
            out.status.code().unwrap_or(1)
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn build(path: &Path, opts: &BuildOptions) -> i32 {
    let (cmd, crate_dir, bin) = match prepare_cargo_build(path, opts) {
        Ok(prepared) => prepared,
        Err(code) => return code,
    };
    cargo_finish(cmd, &crate_dir, Some(bin))
}

// ============================================================================
//  CARGO INVOCATION & RUSTC DIAGNOSTIC MAPPING
// ============================================================================

fn cargo_finish(mut cmd: Command, src: &Path, bin: Option<PathBuf>) -> i32 {
    cmd.arg("--message-format=json");
    match cmd.output() {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            let test_stdout = if bin.is_none() {
                native_test_stdout(&text)
            } else {
                None
            };
            if let Some(stdout) = test_stdout {
                print!("{stdout}");
            }
            if out.status.success() {
                if let Some(bin) = bin {
                    println!("{}", bin.display());
                }
                return 0;
            }
            if test_stdout.is_none() {
                println!("{}", rustc_json(&text, src));
            }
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

fn native_test_stdout(stdout: &str) -> Option<&str> {
    let mut offset = 0;
    for line in stdout.split_inclusive('\n') {
        offset += line.len();
        if json_str(line, "reason").as_deref() == Some("build-finished") {
            return line.contains("\"success\":true").then(|| &stdout[offset..]);
        }
    }
    None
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
        let msg = json_str(line, "message").unwrap_or_else(|| "rustc error".into());
        let (Some(file), Some(line_no)) =
            (json_str(line, "file_name"), json_num(line, "line_start"))
        else {
            let msg = json_str(line, "rendered").unwrap_or(msg);
            if n > 0 {
                body.push(',');
            }
            n += 1;
            body.push_str(&format!(
                "{{\"code\":\"E_RUST\",\"message\":\"{}\"}}",
                escape_json(&msg)
            ));
            continue;
        };
        let column_no = json_num(line, "column_start");
        let generated_path = src.join(&file);
        let rs = fs::read_to_string(&generated_path).ok();
        let mapped = rs.as_deref().and_then(|rs| map_rust_span(rs, line_no));
        let (diag_file, kl, kc) = match mapped {
            Some((Some(kr_file), kl, kc)) => (kr_file, kl, Some(kc)),
            Some((None, kl, kc)) => (
                rust_source_to_korr_file(&file).unwrap_or_else(|| file.clone()),
                kl,
                Some(kc),
            ),
            None => (file.clone(), line_no, column_no),
        };
        if n > 0 {
            body.push(',');
        }
        n += 1;
        body.push_str(&format!(
            "{{\"code\":\"E_RUST\",\"file\":\"{}\",\"line\":{kl}",
            escape_json(&diag_file)
        ));
        if let Some(kc) = kc {
            body.push_str(&format!(",\"col\":{kc}"));
        }
        body.push_str(&format!(",\"message\":\"{}\"}}", escape_json(&msg)));
    }
    body.push_str("]}");
    body
}

fn map_rust_span(rs: &str, line_no: u32) -> Option<(Option<String>, u32, u32)> {
    let lines: Vec<&str> = rs.lines().collect();
    let start = (line_no as usize).min(lines.len());
    for raw in lines[..start].iter().rev() {
        if let Some(rest) = raw.trim().strip_prefix("// korr:") {
            if let Some(mapped) = parse_korr_marker(rest.trim()) {
                return Some(mapped);
            }
        }
    }
    if let Some((kl, kc)) = korr_compiler::span_before(rs, line_no) {
        return Some((None, kl, kc));
    }
    None
}

fn rust_source_to_korr_file(file: &str) -> Option<String> {
    let path = Path::new(file);
    let components: Vec<_> = path.components().collect();
    let source_dir = components
        .iter()
        .rposition(|part| part.as_os_str() == std::ffi::OsStr::new("src"));
    let relative = source_dir
        .map(|index| components[index + 1..].iter().collect::<PathBuf>())
        .unwrap_or_else(|| path.to_path_buf());
    if relative.extension()? != "rs" {
        return None;
    }
    let mut korr_file = relative.to_path_buf();
    korr_file.set_extension("kr");
    Some(korr_file.to_string_lossy().replace('\\', "/"))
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
            match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let high = json_u16(&mut chars)?;
                    let code = if (0xd800..=0xdbff).contains(&high) {
                        if chars.next()? != '\\' || chars.next()? != 'u' {
                            return None;
                        }
                        let low = json_u16(&mut chars)?;
                        if !(0xdc00..=0xdfff).contains(&low) {
                            return None;
                        }
                        0x1_0000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(low) - 0xdc00)
                    } else if (0xdc00..=0xdfff).contains(&high) {
                        return None;
                    } else {
                        u32::from(high)
                    };
                    out.push(char::from_u32(code)?);
                }
                _ => return None,
            }
        } else if c == '"' {
            break;
        } else {
            out.push(c);
        }
    }
    Some(out)
}

fn json_u16(chars: &mut std::str::Chars<'_>) -> Option<u16> {
    let mut value = 0u16;
    for _ in 0..4 {
        value = (value << 4) | u16::try_from(chars.next()?.to_digit(16)?).ok()?;
    }
    Some(value)
}

fn json_num(line: &str, key: &str) -> Option<u32> {
    let pat = format!("\"{key}\":");
    let i = line.find(&pat)? + pat.len();
    let rest = line[i..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c <= '\u{1f}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            _ => out.push(c),
        }
    }
    out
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

// Manifest sources share a generated crate and isolated target directory per project.
// Standalone `.kr` files get hashed crate and target directories in the cache.
fn crate_layout(dir: &Path, src: &Path) -> (PathBuf, String) {
    if let Some((manifest_dir, manifest)) = load_manifest(dir) {
        let mut name = sanitize_pkg(&manifest.name);
        if name.len() > MAX_GENERATED_PACKAGE_NAME_LEN {
            name = hashed_package_name(&name, dir);
        }
        if Path::new("Cargo.toml").is_file() {
            return (PathBuf::from("target/korr-out").join(&name), name);
        }
        return (manifest_dir.join("target/korr-out").join(&name), name);
    }
    let name = dir_pkg_name(dir);
    let key = if src.is_file() { src } else { dir };
    let pkg = hashed_package_name(&name, key);
    (cache_root().join(&pkg), pkg)
}

fn crate_target_dir(dir: &Path, src: &Path) -> PathBuf {
    if let Some((manifest_dir, _)) = load_manifest(dir) {
        let target_root = if Path::new("Cargo.toml").is_file() {
            PathBuf::from("target")
        } else {
            manifest_dir.join("target")
        };
        return target_root
            .join("korr-build")
            .join(format!("{:08x}", path_hash(&manifest_dir, None)));
    }
    let key = if src.is_file() { src } else { dir };
    cache_root()
        .join("build")
        .join(format!("{:08x}", path_hash(key, None)))
}

const PACKAGE_NAME_PREFIX_LEN: usize = 12;
const MAX_GENERATED_PACKAGE_NAME_LEN: usize = PACKAGE_NAME_PREFIX_LEN + 9;

fn hashed_package_name(name: &str, key: &Path) -> String {
    let prefix: String = sanitize_pkg(name)
        .chars()
        .take(PACKAGE_NAME_PREFIX_LEN)
        .collect();
    format!("{prefix}_{:08x}", path_hash(key, None))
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

fn read_module(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(src) => Ok(Some(src)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn load_referenced_modules(
    dir: &Path,
    entry_src: &str,
    skip_stem: &str,
) -> Result<Vec<(String, String)>, String> {
    let mut seen = HashSet::from([skip_stem.to_string()]);
    let mut pending = module_dependencies(entry_src);
    let mut files = Vec::new();
    while let Some(key) = pending.pop() {
        if key.split('/').count() > MAX_MODULE_DEPTH || !seen.insert(key.clone()) {
            continue;
        }
        let src = match read_module(&dir.join(format!("{key}.kr")))? {
            Some(src) => Some(src),
            None => read_module(&dir.join(&key).join("mod.kr"))?,
        };
        if let Some(src) = src {
            pending.extend(
                module_dependencies(&src)
                    .into_iter()
                    .map(|child| format!("{key}/{child}")),
            );
            files.push((key, src));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

fn load(path: &Path) -> Result<Project, String> {
    if path.is_dir() {
        let entry = fs::read_to_string(path.join("main.kr")).map_err(|e| e.to_string())?;
        let files = load_referenced_modules(path, &entry, "main")?;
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
        let files = load_referenced_modules(parent, &src, &stem)?;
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
    let s = resolved.to_string_lossy().replace('\\', "/");
    s.strip_prefix("//?/").unwrap_or(&s).to_string()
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
//  RUST BINDGEN — scaffold `extern "Rust"` signatures from a crate or .rs file
// ============================================================================

fn bindgen(path: &Path) -> i32 {
    match generate_rust_bindings(path) {
        Ok(rendered) => {
            print!("{rendered}");
            0
        }
        Err(e) => {
            eprint_err(&e);
            1
        }
    }
}

fn generate_rust_bindings(path: &Path) -> Result<String, String> {
    let (_crate_name, sources) = collect_rust_sources(path)?;
    let mut fns = Vec::new();
    let mut skipped = Vec::new();
    for (mod_prefix, file_path) in sources {
        let src = fs::read_to_string(&file_path)
            .map_err(|e| format!("cannot read {}: {e}", file_path.display()))?;
        extract_rust_pub_fns(&src, &mod_prefix, &mut fns, &mut skipped);
    }

    let mut out = String::new();
    if !fns.is_empty() {
        out.push_str("extern \"Rust\"\n");
        for sig in &fns {
            out.push_str("  ");
            out.push_str(sig);
            out.push('\n');
        }
        for note in &skipped {
            out.push_str("// skipped: ");
            out.push_str(note);
            out.push('\n');
        }
    } else if !skipped.is_empty() {
        for note in &skipped {
            out.push_str("// skipped: ");
            out.push_str(note);
            out.push('\n');
        }
    } else {
        out.push_str("// no pub fn declarations found\n");
    }
    Ok(out)
}

fn collect_rust_sources(path: &Path) -> Result<(String, Vec<(String, PathBuf)>), String> {
    if !path.exists() {
        return Err(format!("path not found: {}", path.display()));
    }
    if path.is_file() {
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            return Err(format!(
                "expected a .rs file or Rust crate directory: {}",
                path.display()
            ));
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("rust_mod")
            .replace('-', "_");
        return Ok((stem.clone(), vec![(stem, path.to_path_buf())]));
    }
    if !path.is_dir() {
        return Err(format!("unsupported path: {}", path.display()));
    }

    let crate_name = infer_rust_crate_name(path);
    let src_root = if path.join("src").is_dir() {
        path.join("src")
    } else {
        path.to_path_buf()
    };

    let mut raw_files = Vec::new();
    walk_rust_files(&src_root, &src_root, &mut raw_files)?;
    raw_files.sort_by(|a, b| {
        let a_root = matches!(a.0.as_str(), "lib.rs" | "main.rs");
        let b_root = matches!(b.0.as_str(), "lib.rs" | "main.rs");
        b_root.cmp(&a_root).then_with(|| a.0.cmp(&b.0))
    });

    let sources = raw_files
        .into_iter()
        .map(|(rel, full)| {
            let prefix = rust_module_prefix(&crate_name, &rel);
            (prefix, full)
        })
        .collect();
    Ok((crate_name, sources))
}

fn infer_rust_crate_name(dir: &Path) -> String {
    let direct = dir.join("Cargo.toml");
    let toml_path = if direct.is_file() {
        Some(direct)
    } else if dir.file_name().and_then(|s| s.to_str()) == Some("src") {
        dir.parent()
            .map(|p| p.join("Cargo.toml"))
            .filter(|p| p.is_file())
    } else {
        None
    };

    if let Some(toml) = toml_path {
        if let Ok(text) = fs::read_to_string(&toml) {
            if let Some(name) = parse_cargo_package_name(&text) {
                return name.replace('-', "_");
            }
        }
    }
    dir_pkg_name(dir).replace('-', "_")
}

fn parse_cargo_package_name(text: &str) -> Option<String> {
    let mut in_package = false;
    for line in join_logical_lines(text) {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let header = trimmed[1..trimmed.len() - 1].trim();
            in_package = header == "package";
            continue;
        }
        if in_package {
            if let Some(("name", v)) = split_kv(trimmed) {
                if let Some(name) = unquote_toml(v) {
                    if !name.is_empty() {
                        return Some(name);
                    }
                }
            }
        }
    }
    None
}

fn walk_rust_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), String> {
    let rd = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in rd.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if matches!(
                name.as_str(),
                "tests" | "target" | "benches" | "examples" | ".git"
            ) {
                continue;
            }
            walk_rust_files(root, &p, out)?;
        } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, p));
        }
    }
    Ok(())
}

fn rust_module_prefix(crate_name: &str, rel_path: &str) -> String {
    if rel_path == "lib.rs" || rel_path == "main.rs" {
        return crate_name.to_string();
    }
    let no_ext = rel_path.strip_suffix(".rs").unwrap_or(rel_path);
    let mod_rel = no_ext.strip_suffix("/mod").unwrap_or(no_ext);
    if mod_rel.is_empty() || mod_rel == "mod" {
        crate_name.to_string()
    } else {
        format!("{crate_name}::{}", mod_rel.replace('/', "::"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RsTok {
    Ident(String),
    Lifetime,
    Str,
    Char,
    Num(String),
    Pound,
    Bang,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    LParen,
    RParen,
    Lt,
    Gt,
    Colon,
    ColonColon,
    Comma,
    Semi,
    Arrow,
    Amp,
    Star,
    Other(char),
}

fn tokenize_rust(src: &str) -> Vec<RsTok> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut toks = Vec::new();

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comments
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comments
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        // Raw strings: r"...", r#"..."#, br#"..."#, cr#"..."#
        if let Some(after_raw) = skip_raw_string(bytes, i) {
            toks.push(RsTok::Str);
            i = after_raw;
            continue;
        }
        // Raw identifier: r#ident
        if b == b'r'
            && i + 2 < len
            && bytes[i + 1] == b'#'
            && (bytes[i + 2].is_ascii_alphabetic() || bytes[i + 2] == b'_')
        {
            i += 2;
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            toks.push(RsTok::Ident(src[start..i].to_string()));
            continue;
        }
        // Normal / byte / c-string literals
        if b == b'"' || ((b == b'b' || b == b'c') && i + 1 < len && bytes[i + 1] == b'"') {
            i += if b == b'"' { 1 } else { 2 };
            while i < len {
                if bytes[i] == b'\\' {
                    i += 2;
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            toks.push(RsTok::Str);
            continue;
        }
        // Byte char literal b'...'
        if b == b'b' && i + 1 < len && bytes[i + 1] == b'\'' {
            i += 2;
            if i < len && bytes[i] == b'\\' {
                i += 2;
            }
            while i < len && bytes[i] != b'\'' {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            toks.push(RsTok::Char);
            continue;
        }
        // Char literal '...' vs lifetime 'a
        if b == b'\'' {
            let after_quote = i + 1;
            if after_quote < len && bytes[after_quote] == b'\\' {
                i = after_quote + 2;
                while i < len && bytes[i] != b'\'' {
                    i += 1;
                }
                if i < len {
                    i += 1;
                }
                toks.push(RsTok::Char);
                continue;
            }
            if let Some(ch) = src[after_quote..].chars().next() {
                let next_idx = after_quote + ch.len_utf8();
                if next_idx < len && bytes[next_idx] == b'\'' {
                    i = next_idx + 1;
                    toks.push(RsTok::Char);
                    continue;
                }
                if ch.is_ascii_alphabetic() || ch == '_' {
                    i = next_idx;
                    while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                        i += 1;
                    }
                    toks.push(RsTok::Lifetime);
                    continue;
                }
            }
            i += 1;
            toks.push(RsTok::Other('\''));
            continue;
        }
        // Multi-char punctuation
        if b == b':' && i + 1 < len && bytes[i + 1] == b':' {
            toks.push(RsTok::ColonColon);
            i += 2;
            continue;
        }
        if b == b'-' && i + 1 < len && bytes[i + 1] == b'>' {
            toks.push(RsTok::Arrow);
            i += 2;
            continue;
        }
        // Identifiers
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            toks.push(RsTok::Ident(src[start..i].to_string()));
            continue;
        }
        // Numbers
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            toks.push(RsTok::Num(src[start..i].to_string()));
            continue;
        }
        let tok = match b {
            b'#' => RsTok::Pound,
            b'!' => RsTok::Bang,
            b'[' => RsTok::LBracket,
            b']' => RsTok::RBracket,
            b'{' => RsTok::LBrace,
            b'}' => RsTok::RBrace,
            b'(' => RsTok::LParen,
            b')' => RsTok::RParen,
            b'<' => RsTok::Lt,
            b'>' => RsTok::Gt,
            b':' => RsTok::Colon,
            b',' => RsTok::Comma,
            b';' => RsTok::Semi,
            b'&' => RsTok::Amp,
            b'*' => RsTok::Star,
            other => RsTok::Other(other as char),
        };
        toks.push(tok);
        i += 1;
    }
    toks
}

fn skip_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
    let mut pos = start;
    if matches!(bytes.get(pos), Some(b'b' | b'c')) {
        pos += 1;
    }
    if bytes.get(pos) != Some(&b'r') {
        return None;
    }
    pos += 1;
    let mut hashes = 0usize;
    while bytes.get(pos) == Some(&b'#') {
        hashes += 1;
        pos += 1;
    }
    if bytes.get(pos) != Some(&b'"') {
        return None;
    }
    pos += 1;
    while pos < bytes.len() {
        if bytes[pos] == b'"' {
            let mut matched = 0usize;
            while matched < hashes && bytes.get(pos + 1 + matched) == Some(&b'#') {
                matched += 1;
            }
            if matched == hashes {
                return Some(pos + 1 + hashes);
            }
        }
        pos += 1;
    }
    Some(bytes.len())
}

fn extract_rust_pub_fns(
    src: &str,
    mod_prefix: &str,
    fns: &mut Vec<String>,
    skipped: &mut Vec<String>,
) {
    let toks = tokenize_rust(src);
    let mut i = 0usize;
    let mut skip_next_item = false;

    while i < toks.len() {
        if toks[i] == RsTok::Pound {
            if toks.get(i + 1) == Some(&RsTok::Bang) && toks.get(i + 2) == Some(&RsTok::LBracket) {
                i = skip_balanced(&toks, i + 2, &RsTok::LBracket, &RsTok::RBracket);
                continue;
            }
            if toks.get(i + 1) == Some(&RsTok::LBracket) {
                let end = skip_balanced(&toks, i + 1, &RsTok::LBracket, &RsTok::RBracket);
                if is_cfg_test_attr(&toks[i + 2..end.saturating_sub(1)]) {
                    skip_next_item = true;
                }
                i = end;
                continue;
            }
        }

        if skip_next_item {
            i = skip_rust_item(&toks, i);
            skip_next_item = false;
            continue;
        }

        if matches!(&toks[i], RsTok::Ident(s) if s == "pub") {
            if toks.get(i + 1) == Some(&RsTok::LParen) {
                i = skip_rust_item(&toks, i);
                continue;
            }
            let mut j = i + 1;
            let mut is_async = false;
            let mut is_unsafe = false;
            let mut is_extern = false;
            while let Some(RsTok::Ident(kw)) = toks.get(j) {
                match kw.as_str() {
                    "const" => j += 1,
                    "async" => {
                        is_async = true;
                        j += 1;
                    }
                    "unsafe" => {
                        is_unsafe = true;
                        j += 1;
                    }
                    "extern" => {
                        is_extern = true;
                        j += 1;
                        if toks.get(j) == Some(&RsTok::Str) {
                            j += 1;
                        }
                    }
                    _ => break,
                }
            }
            if matches!(toks.get(j), Some(RsTok::Ident(kw)) if kw == "fn") {
                if let Some(RsTok::Ident(fn_name)) = toks.get(j + 1) {
                    let sig_pos = j + 2;
                    if is_async {
                        skipped.push(format!("async fn {mod_prefix}::{fn_name}"));
                        i = skip_rust_item(&toks, sig_pos);
                        continue;
                    }
                    if is_unsafe {
                        skipped.push(format!("unsafe fn {mod_prefix}::{fn_name}"));
                        i = skip_rust_item(&toks, sig_pos);
                        continue;
                    }
                    if is_extern {
                        skipped.push(format!("extern fn {mod_prefix}::{fn_name}"));
                        i = skip_rust_item(&toks, sig_pos);
                        continue;
                    }
                    if toks.get(sig_pos) == Some(&RsTok::Lt) {
                        skipped.push(format!("generic fn {mod_prefix}::{fn_name}"));
                        i = skip_rust_item(&toks, sig_pos);
                        continue;
                    }
                    if toks.get(sig_pos) == Some(&RsTok::LParen) {
                        let params_end =
                            skip_balanced(&toks, sig_pos, &RsTok::LParen, &RsTok::RParen);
                        let params_toks = &toks[sig_pos + 1..params_end.saturating_sub(1)];
                        let (ret_toks, body_start, has_where) =
                            scan_return_clause(&toks, params_end);
                        if has_where {
                            skipped.push(format!("where clause on fn {mod_prefix}::{fn_name}"));
                            i = skip_rust_item(&toks, body_start);
                            continue;
                        }
                        match convert_rust_fn(mod_prefix, fn_name, params_toks, ret_toks) {
                            Ok(sig) => fns.push(sig),
                            Err(reason) => {
                                skipped.push(format!("{mod_prefix}::{fn_name} ({reason})"))
                            }
                        }
                        i = skip_rust_item(&toks, body_start);
                        continue;
                    }
                }
            }
        }

        i = skip_rust_item(&toks, i);
    }
}

fn is_cfg_test_attr(attr_toks: &[RsTok]) -> bool {
    matches!(
        attr_toks,
        [
            RsTok::Ident(cfg),
            RsTok::LParen,
            RsTok::Ident(test),
            RsTok::RParen
        ] if cfg == "cfg" && test == "test"
    )
}

fn skip_balanced(toks: &[RsTok], open_idx: usize, open: &RsTok, close: &RsTok) -> usize {
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < toks.len() {
        if &toks[i] == open {
            depth += 1;
        } else if &toks[i] == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    toks.len()
}

fn skip_rust_item(toks: &[RsTok], start: usize) -> usize {
    let mut i = start;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    while i < toks.len() {
        match &toks[i] {
            RsTok::LParen => paren += 1,
            RsTok::RParen => paren = paren.saturating_sub(1),
            RsTok::LBracket => bracket += 1,
            RsTok::RBracket => bracket = bracket.saturating_sub(1),
            RsTok::Semi if paren == 0 && bracket == 0 => return i + 1,
            RsTok::LBrace if paren == 0 && bracket == 0 => {
                return skip_balanced(toks, i, &RsTok::LBrace, &RsTok::RBrace);
            }
            _ => {}
        }
        i += 1;
    }
    toks.len()
}

fn scan_return_clause(toks: &[RsTok], after_params: usize) -> (&[RsTok], usize, bool) {
    let mut i = after_params;
    let mut ret_start = None;
    if toks.get(i) == Some(&RsTok::Arrow) {
        i += 1;
        ret_start = Some(i);
    }
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut angle = 0usize;
    while i < toks.len() {
        match &toks[i] {
            RsTok::LParen => paren += 1,
            RsTok::RParen => paren = paren.saturating_sub(1),
            RsTok::LBracket => bracket += 1,
            RsTok::RBracket => bracket = bracket.saturating_sub(1),
            RsTok::Lt => angle += 1,
            RsTok::Gt => angle = angle.saturating_sub(1),
            RsTok::Ident(kw) if kw == "where" && paren == 0 && bracket == 0 && angle == 0 => {
                return (&[], i, true);
            }
            RsTok::LBrace | RsTok::Semi if paren == 0 && bracket == 0 && angle == 0 => {
                let slice = ret_start.map(|s| &toks[s..i]).unwrap_or(&[]);
                return (slice, i, false);
            }
            _ => {}
        }
        i += 1;
    }
    (&[], toks.len(), false)
}

fn convert_rust_fn(
    mod_prefix: &str,
    fn_name: &str,
    params_toks: &[RsTok],
    ret_toks: &[RsTok],
) -> Result<String, String> {
    let mut korr_params = Vec::new();
    for (idx, chunk) in split_rust_top_level_commas(params_toks)
        .into_iter()
        .enumerate()
    {
        if chunk.is_empty() {
            continue;
        }
        let Some(colon_pos) = find_top_level_colon(chunk) else {
            return Err("unsupported parameter".to_string());
        };
        let pat_toks = &chunk[..colon_pos];
        let ty_toks = &chunk[colon_pos + 1..];
        let param_name = extract_param_name(pat_toks, idx)?;
        let (rust_ty, consumed) = parse_rust_type(ty_toks)?;
        if consumed != ty_toks.len() {
            return Err("complex parameter type".to_string());
        }
        let (mode, korr_ty) = map_param_type(&rust_ty)?;
        korr_params.push(format!("{param_name} {mode} {korr_ty}"));
    }

    let mut sig = format!("fn {mod_prefix}::{fn_name}({})", korr_params.join(", "));
    if !ret_toks.is_empty() {
        let (ret_ty, consumed) = parse_rust_type(ret_toks)?;
        if consumed != ret_toks.len() {
            return Err("complex return type".to_string());
        }
        if !matches!(ret_ty, RustType::Unit) {
            let (korr_ret, _) = map_korr_type(&ret_ty)?;
            sig.push(' ');
            sig.push_str(&korr_ret);
        }
    }
    Ok(sig)
}

fn split_rust_top_level_commas(toks: &[RsTok]) -> Vec<&[RsTok]> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut angle = 0usize;
    for (i, tok) in toks.iter().enumerate() {
        match tok {
            RsTok::LParen => paren += 1,
            RsTok::RParen => paren = paren.saturating_sub(1),
            RsTok::LBracket => bracket += 1,
            RsTok::RBracket => bracket = bracket.saturating_sub(1),
            RsTok::Lt => angle += 1,
            RsTok::Gt => angle = angle.saturating_sub(1),
            RsTok::Comma if paren == 0 && bracket == 0 && angle == 0 => {
                out.push(&toks[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < toks.len() {
        out.push(&toks[start..]);
    }
    out
}

fn find_top_level_colon(toks: &[RsTok]) -> Option<usize> {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    for (i, tok) in toks.iter().enumerate() {
        match tok {
            RsTok::LParen => paren += 1,
            RsTok::RParen => paren = paren.saturating_sub(1),
            RsTok::LBracket => bracket += 1,
            RsTok::RBracket => bracket = bracket.saturating_sub(1),
            RsTok::Colon if paren == 0 && bracket == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

fn extract_param_name(pat_toks: &[RsTok], idx: usize) -> Result<String, String> {
    let rest = match pat_toks {
        [RsTok::Ident(kw), tail @ ..] if kw == "mut" => tail,
        _ => pat_toks,
    };
    let [RsTok::Ident(raw)] = rest else {
        return Err("pattern parameter".to_string());
    };
    if raw == "self" {
        return Err("self parameter".to_string());
    }
    if raw == "_" {
        return Ok(format!("arg{idx}"));
    }
    if is_korr_keyword(raw) {
        return Ok(format!("{raw}_"));
    }
    Ok(raw.clone())
}

fn is_korr_keyword(ident: &str) -> bool {
    matches!(
        ident,
        "as" | "break"
            | "const"
            | "continue"
            | "defer"
            | "dyn"
            | "elif"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "own"
            | "pub"
            | "r"
            | "return"
            | "select"
            | "self"
            | "static"
            | "struct"
            | "trait"
            | "true"
            | "unsafe"
            | "use"
            | "w"
            | "while"
    )
}

#[derive(Debug, Clone)]
enum RustType {
    Unit,
    Ref { mutable: bool, inner: Box<RustType> },
    Ptr { mutable: bool, inner: Box<RustType> },
    Slice(Box<RustType>),
    Array(Box<RustType>, String),
    Tuple(Vec<RustType>),
    Dyn(String),
    Path { name: String, args: Vec<RustType> },
}

fn parse_rust_type(toks: &[RsTok]) -> Result<(RustType, usize), String> {
    let Some(first) = toks.first() else {
        return Err("empty type".to_string());
    };
    match first {
        RsTok::Amp => {
            let mut pos = 1usize;
            if toks.get(pos) == Some(&RsTok::Lifetime) {
                pos += 1;
            }
            let mutable = matches!(toks.get(pos), Some(RsTok::Ident(s)) if s == "mut");
            if mutable {
                pos += 1;
            }
            let (inner, used) = parse_rust_type(&toks[pos..])?;
            Ok((
                RustType::Ref {
                    mutable,
                    inner: Box::new(inner),
                },
                pos + used,
            ))
        }
        RsTok::Star => {
            let mutable = match toks.get(1) {
                Some(RsTok::Ident(s)) if s == "mut" => true,
                Some(RsTok::Ident(s)) if s == "const" => false,
                _ => return Err("invalid pointer type".to_string()),
            };
            let (inner, used) = parse_rust_type(&toks[2..])?;
            Ok((
                RustType::Ptr {
                    mutable,
                    inner: Box::new(inner),
                },
                2 + used,
            ))
        }
        RsTok::LBracket => {
            let close = skip_balanced(toks, 0, &RsTok::LBracket, &RsTok::RBracket);
            let inner_toks = &toks[1..close.saturating_sub(1)];
            if let Some(semi) = inner_toks.iter().position(|t| *t == RsTok::Semi) {
                let elem_toks = &inner_toks[..semi];
                let len_toks = &inner_toks[semi + 1..];
                let (elem, used) = parse_rust_type(elem_toks)?;
                if used != elem_toks.len() {
                    return Err("complex array element type".to_string());
                }
                let len_str = match len_toks {
                    [RsTok::Num(n)] => n.clone(),
                    _ => return Err("complex array length".to_string()),
                };
                Ok((RustType::Array(Box::new(elem), len_str), close))
            } else {
                let (elem, used) = parse_rust_type(inner_toks)?;
                if used != inner_toks.len() {
                    return Err("complex slice element type".to_string());
                }
                Ok((RustType::Slice(Box::new(elem)), close))
            }
        }
        RsTok::LParen => {
            let close = skip_balanced(toks, 0, &RsTok::LParen, &RsTok::RParen);
            let inner = &toks[1..close.saturating_sub(1)];
            if inner.is_empty() {
                return Ok((RustType::Unit, close));
            }
            let parts = split_rust_top_level_commas(inner);
            let mut elems = Vec::new();
            for part in parts {
                if part.is_empty() {
                    continue;
                }
                let (ty, used) = parse_rust_type(part)?;
                if used != part.len() {
                    return Err("complex tuple element".to_string());
                }
                elems.push(ty);
            }
            if elems.len() == 1 {
                Ok((elems.remove(0), close))
            } else {
                Ok((RustType::Tuple(elems), close))
            }
        }
        RsTok::Ident(kw) if kw == "impl" => Err("impl Trait".to_string()),
        RsTok::Ident(kw) if kw == "fn" => Err("fn pointer type".to_string()),
        RsTok::Ident(kw) if kw == "dyn" => {
            let (ty, used) = parse_rust_type(&toks[1..])?;
            match ty {
                RustType::Path { name, args } if args.is_empty() => {
                    Ok((RustType::Dyn(name), 1 + used))
                }
                _ => Err("complex dyn Trait".to_string()),
            }
        }
        RsTok::Ident(_) | RsTok::ColonColon => {
            let mut pos = 0usize;
            if toks.get(pos) == Some(&RsTok::ColonColon) {
                pos += 1;
            }
            let mut last_name;
            loop {
                match toks.get(pos) {
                    Some(RsTok::Ident(seg)) => {
                        last_name = seg.clone();
                        pos += 1;
                    }
                    _ => return Err("expected type path segment".to_string()),
                }
                if toks.get(pos) == Some(&RsTok::ColonColon) {
                    if toks.get(pos + 1) == Some(&RsTok::Lt) {
                        pos += 1;
                        break;
                    }
                    pos += 1;
                } else {
                    break;
                }
            }
            let mut args = Vec::new();
            if toks.get(pos) == Some(&RsTok::Lt) {
                let close = skip_balanced(toks, pos, &RsTok::Lt, &RsTok::Gt);
                let inner = &toks[pos + 1..close.saturating_sub(1)];
                for part in split_rust_top_level_commas(inner) {
                    if part.is_empty() || part == [RsTok::Lifetime] {
                        continue;
                    }
                    let (arg_ty, used) = parse_rust_type(part)?;
                    if used != part.len() {
                        return Err("complex generic arg".to_string());
                    }
                    args.push(arg_ty);
                }
                pos = close;
            }
            Ok((
                RustType::Path {
                    name: last_name,
                    args,
                },
                pos,
            ))
        }
        _ => Err("unsupported type".to_string()),
    }
}

fn map_param_type(ty: &RustType) -> Result<(&'static str, String), String> {
    match ty {
        RustType::Ref { mutable, .. } => {
            let mode = if *mutable { "w" } else { "r" };
            let (korr_ty, _) = map_korr_type(ty)?;
            Ok((mode, korr_ty))
        }
        _ => {
            let (korr_ty, is_primitive) = map_korr_type(ty)?;
            let mode = if is_primitive { "r" } else { "own" };
            Ok((mode, korr_ty))
        }
    }
}

fn map_korr_type(ty: &RustType) -> Result<(String, bool), String> {
    match ty {
        RustType::Unit => Err("unit type in value position".to_string()),
        RustType::Ref { inner, .. } => match inner.as_ref() {
            RustType::Path { name, args } if name == "str" && args.is_empty() => {
                Ok(("String".to_string(), true))
            }
            RustType::Slice(elem) => {
                let (t, _) = map_korr_type(elem)?;
                Ok((format!("Vec<{t}>"), false))
            }
            other => map_korr_type(other),
        },
        RustType::Slice(elem) => {
            let (t, _) = map_korr_type(elem)?;
            Ok((format!("Vec<{t}>"), false))
        }
        RustType::Array(elem, len) => {
            let (t, _) = map_korr_type(elem)?;
            Ok((format!("[{t}; {len}]"), false))
        }
        RustType::Tuple(elems) => {
            let mut parts = Vec::with_capacity(elems.len());
            for elem in elems {
                let (t, _) = map_korr_type(elem)?;
                parts.push(t);
            }
            Ok((format!("({})", parts.join(", ")), false))
        }
        RustType::Ptr { mutable, inner } => {
            let (t, _) = map_korr_type(inner)?;
            let kw = if *mutable { "mut" } else { "const" };
            Ok((format!("*{kw} {t}"), true))
        }
        RustType::Dyn(tr) => Ok((format!("dyn {tr}"), false)),
        RustType::Path { name, args } => match (name.as_str(), args.as_slice()) {
            ("i32", []) => Ok(("int".to_string(), true)),
            ("i64", []) => Ok(("long".to_string(), true)),
            ("u32", []) => Ok(("uint".to_string(), true)),
            ("u64", []) => Ok(("ulong".to_string(), true)),
            ("u8", []) => Ok(("byte".to_string(), true)),
            ("f64", []) => Ok(("float".to_string(), true)),
            ("bool", []) => Ok(("bool".to_string(), true)),
            ("String", []) => Ok(("String".to_string(), false)),
            ("Vec", [elem]) => {
                let (t, _) = map_korr_type(elem)?;
                Ok((format!("Vec<{t}>"), false))
            }
            ("Option", [elem]) => {
                let (t, _) = map_korr_type(elem)?;
                Ok((format!("Option<{t}>"), false))
            }
            ("HashSet", [elem]) => {
                let (t, _) = map_korr_type(elem)?;
                Ok((format!("HashSet<{t}>"), false))
            }
            ("HashMap", [k, v]) => {
                let (kt, _) = map_korr_type(k)?;
                let (vt, _) = map_korr_type(v)?;
                Ok((format!("HashMap<{kt}, {vt}>"), false))
            }
            ("Result", [ok, _err]) => {
                let ok_str = match ok {
                    RustType::Unit => "unit".to_string(),
                    _ => map_korr_type(ok)?.0,
                };
                Ok((format!("{ok_str}!Error"), false))
            }
            ("str", []) => Err("unsized str".to_string()),
            (_, []) => Ok((name.clone(), false)),
            (_, many) => {
                let mut mapped = Vec::with_capacity(many.len());
                for arg in many {
                    mapped.push(map_korr_type(arg)?.0);
                }
                Ok((format!("{name}<{}>", mapped.join(", ")), false))
            }
        },
    }
}

// ============================================================================
//  UNIT TESTS — manifest parsing & cache key sanity checks
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_package_deps_and_inline_tables() {
        let dir = env::temp_dir().join("korr_test_proj");
        let expected_mylib = format!("{{ path = \"{}\" }}", resolve_dep_path(&dir, "./mylib"));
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
        let parsed = parse_korr_manifest(toml, &dir, "fallback");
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
                    spec: expected_mylib,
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
        let expected_line = format!("mylib = {}", parsed.deps[1].spec);
        assert!(cargo.contains(&expected_line));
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
        fs::write(dir.join("discard.kr"), b"\xff").expect("write unrelated file");
        fs::write(
            dir.join("net/mod.kr"),
            "pub mod tcp\npub mod sub\npub fn up() int\n  2\n",
        )
        .expect("write net/mod.kr");
        fs::write(dir.join("net/tcp.kr"), "pub fn ping() int\n  3\n").expect("write net/tcp.kr");
        fs::write(dir.join("net/sub/mod.kr"), "pub fn deep() int\n  4\n")
            .expect("write net/sub/mod.kr");

        let entry = "mod helper\nmod net\nfn main()\n  let msg = \"\"\"\nmod discard\n\"\"\"\n  print(helper::h())\n";
        let loaded = load_referenced_modules(&dir, entry, "main").expect("load referenced modules");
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
            "{\"reason\":\"compiler-message\",\"message\":{\"level\":\"error\",\"message\":\"mismatched types\",\"spans\":[{\"file_name\":\"src/main.rs\",\"line_start\":3,\"column_start\":12}]}}\n",
            "{\"reason\":\"compiler-message\",\"message\":{\"level\":\"error\",\"message\":\"plain error\",\"spans\":[{\"file_name\":\"src/main.rs\",\"line_start\":5,\"column_start\":16}]}}\n"
        );
        let mapped = rustc_json(cargo_out, &dir);
        assert_eq!(
            mapped,
            "{\"errors\":[{\"code\":\"E_RUST\",\"file\":\"main.kr\",\"line\":12,\"col\":1,\"message\":\"mismatched types\"},{\"code\":\"E_RUST\",\"file\":\"main.kr\",\"line\":8,\"col\":4,\"message\":\"plain error\"}]}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rustc_json_keeps_errors_without_source_spans() {
        let cargo_out =
            "{\"reason\":\"compiler-message\",\"message\":{\"level\":\"error\",\"message\":\"linker unavailable\",\"spans\":[]}}\n";
        assert_eq!(
            rustc_json(cargo_out, Path::new(".")),
            "{\"errors\":[{\"code\":\"E_RUST\",\"message\":\"linker unavailable\"}]}"
        );
    }

    #[test]
    fn rustc_json_uses_rendered_text_for_spanless_errors() {
        let cargo_out = concat!(
            "{\"reason\":\"compiler-message\",\"message\":{\"rendered\":\"error: linking failed\\n  = note: LNK1104\\n\",",
            "\"level\":\"error\",\"message\":\"linking failed\",\"children\":[{\"message\":\"link.exe command\"}],\"spans\":[]}}\n"
        );
        assert_eq!(
            rustc_json(cargo_out, Path::new(".")),
            "{\"errors\":[{\"code\":\"E_RUST\",\"message\":\"error: linking failed\\n  = note: LNK1104\\n\"}]}"
        );
    }

    #[test]
    fn rustc_json_keeps_generated_coordinates_when_no_korr_marker_exists() {
        let cargo_out = "{\"reason\":\"compiler-message\",\"message\":{\"level\":\"error\",\"message\":\"mismatched types\",\"spans\":[{\"file_name\":\"src/main.rs\",\"line_start\":9,\"column_start\":4}]}}\n";
        assert_eq!(
            rustc_json(cargo_out, Path::new("missing-generated-source")),
            "{\"errors\":[{\"code\":\"E_RUST\",\"file\":\"src/main.rs\",\"line\":9,\"col\":4,\"message\":\"mismatched types\"}]}"
        );

        let no_column =
            "{\"reason\":\"compiler-message\",\"message\":{\"level\":\"error\",\"message\":\"error\",\"spans\":[{\"file_name\":\"src/main.rs\",\"line_start\":9}]}}\n";
        assert_eq!(
            rustc_json(no_column, Path::new("missing-generated-source")),
            "{\"errors\":[{\"code\":\"E_RUST\",\"file\":\"src/main.rs\",\"line\":9,\"message\":\"error\"}]}"
        );
    }

    #[test]
    fn generated_rust_source_paths_map_to_korr_module_paths() {
        assert_eq!(
            rust_source_to_korr_file("src/net/tcp.rs").as_deref(),
            Some("net/tcp.kr")
        );
        assert_eq!(
            rust_source_to_korr_file("/tmp/korr/src/net/tcp.rs").as_deref(),
            Some("net/tcp.kr")
        );
    }

    #[test]
    fn json_str_decodes_surrogate_pairs() {
        assert_eq!(
            json_str(r#"{"message":"\ud83d\ude00"}"#, "message"),
            Some("😀".into())
        );
    }

    #[test]
    fn generated_package_names_are_bounded_and_path_specific() {
        let dir_a = PathBuf::from(format!("a{}", "a".repeat(200)));
        let dir_b = PathBuf::from(format!("a{}", "b".repeat(200)));
        let (cache_a, name_a) = crate_layout(&dir_a, &dir_a.join("main.kr"));
        let (cache_b, name_b) = crate_layout(&dir_b, &dir_b.join("main.kr"));
        let target_a = crate_target_dir(&dir_a, &dir_a.join("main.kr"));
        let target_b = crate_target_dir(&dir_b, &dir_b.join("main.kr"));

        assert_eq!(name_a.len(), MAX_GENERATED_PACKAGE_NAME_LEN);
        assert_eq!(name_b.len(), MAX_GENERATED_PACKAGE_NAME_LEN);
        assert_ne!(name_a, name_b);
        assert_ne!(target_a, target_b);
        assert!(!target_a.starts_with(&cache_a));
        assert!(!target_b.starts_with(&cache_b));
        assert_eq!(
            cache_a.file_name().and_then(|n| n.to_str()),
            Some(name_a.as_str())
        );
        assert_eq!(
            cache_b.file_name().and_then(|n| n.to_str()),
            Some(name_b.as_str())
        );

        let manifest_dir = env::temp_dir().join(format!(
            "korr-long-manifest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&manifest_dir).expect("create manifest dir");
        fs::write(
            manifest_dir.join("korr.toml"),
            format!("[package]\nname = \"{}\"\n", "a".repeat(200)),
        )
        .expect("write korr.toml");
        let (manifest_crate, manifest_name) =
            crate_layout(&manifest_dir, &manifest_dir.join("main.kr"));
        let manifest_target = crate_target_dir(&manifest_dir, &manifest_dir.join("main.kr"));
        assert_eq!(manifest_name.len(), MAX_GENERATED_PACKAGE_NAME_LEN);
        assert_eq!(
            manifest_target
                .parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str()),
            Some("korr-build")
        );
        assert!(!manifest_target.starts_with(&manifest_crate));
        let _ = fs::remove_dir_all(&manifest_dir);
    }

    #[test]
    fn merged_rustflags_preserves_existing_and_appends_native_and_strip() {
        let none = BuildOptions::default();
        assert_eq!(merged_rustflags(Some("-C opt-level=2"), &none), None);

        let native = BuildOptions {
            native: true,
            ..Default::default()
        };
        assert_eq!(
            merged_rustflags(None, &native),
            Some("-C target-cpu=native".to_string())
        );
        assert_eq!(
            merged_rustflags(Some("  "), &native),
            Some("-C target-cpu=native".to_string())
        );
        assert_eq!(
            merged_rustflags(Some("-C opt-level=2"), &native),
            Some("-C opt-level=2 -C target-cpu=native".to_string())
        );

        let both = BuildOptions {
            release: true,
            native: true,
            strip: true,
            target: None,
        };
        assert_eq!(
            merged_rustflags(Some("-D warnings"), &both),
            Some("-D warnings -C target-cpu=native -C strip=symbols".to_string())
        );
    }

    #[test]
    fn target_binary_path_resolves_target_triple_and_profile() {
        let target_dir = env::temp_dir().join("my_target");
        let dev = BuildOptions::default();
        assert_eq!(
            target_binary_path(&target_dir, "app", &dev),
            target_dir
                .join("debug")
                .join(format!("app{}", env::consts::EXE_SUFFIX))
        );

        let rel_linux = BuildOptions {
            release: true,
            target: Some("aarch64-unknown-linux-gnu".to_string()),
            ..Default::default()
        };
        assert_eq!(
            target_binary_path(&target_dir, "app", &rel_linux),
            target_dir
                .join("aarch64-unknown-linux-gnu")
                .join("release")
                .join("app")
        );

        let rel_win = BuildOptions {
            release: true,
            target: Some("x86_64-pc-windows-gnu".to_string()),
            ..Default::default()
        };
        assert_eq!(
            target_binary_path(&target_dir, "app", &rel_win),
            target_dir
                .join("x86_64-pc-windows-gnu")
                .join("release")
                .join("app.exe")
        );
    }

    #[test]
    fn collect_kr_mtimes_skips_target_and_git_dirs() {
        let nanos = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = env::temp_dir().join(format!("korr-watch-scan-{}-{nanos}", std::process::id()));
        fs::create_dir_all(dir.join("sub")).expect("mkdir sub");
        fs::create_dir_all(dir.join("target/debug")).expect("mkdir target");
        fs::create_dir_all(dir.join(".git")).expect("mkdir .git");
        fs::write(dir.join("main.kr"), "fn main()\n  print(1)\n").expect("write main.kr");
        fs::write(dir.join("sub/mod.kr"), "pub fn f() int\n  1\n").expect("write sub/mod.kr");
        fs::write(dir.join("notes.txt"), "ignore").expect("write notes.txt");
        fs::write(dir.join("target/debug/gen.kr"), "ignore").expect("write target/gen.kr");
        fs::write(dir.join(".git/hook.kr"), "ignore").expect("write .git/hook.kr");

        let found = collect_kr_mtimes(&dir);
        let keys: Vec<PathBuf> = found.into_keys().collect();
        assert_eq!(keys, vec![dir.join("main.kr"), dir.join("sub/mod.kr")]);

        let _ = fs::remove_dir_all(&dir);
    }
}
