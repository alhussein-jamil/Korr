<p align="center">
  <img src="assets/logo.svg" width="96" alt="Korr">
</p>

<h1 align="center">Korr</h1>

<p align="center">A small, token-efficient systems language built for humans and AI coding agents. JIT-tested in milliseconds. Shipped as native Rust.</p>

<p align="center">
  <a href="https://github.com/alhussein-jamil/Korr/actions/workflows/ci.yml"><img src="https://github.com/alhussein-jamil/Korr/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/alhussein-jamil/Korr/releases"><img src="https://img.shields.io/github/v/release/alhussein-jamil/Korr?color=E0913A" alt="Release"></a>
  <img src="https://img.shields.io/badge/compiler-Rust-000000?logo=rust&logoColor=white" alt="Compiler: Rust">
  <img src="https://img.shields.io/badge/license-MIT-7EB8C9" alt="License: MIT">
</p>

<p align="center">
  <code style="color:#E0913A">copper</code> mark
  &nbsp;·&nbsp;
  <code style="color:#7EB8C9">teal</code> stem
  &nbsp;·&nbsp;
  ink on paper
</p>

---

## Why Korr

Modern coding agents burn tokens on syntactic noise and wait seconds per edit for compilation feedback. Korr lowers a compact ownership-based language to Rust for native deployment. The checker and JIT cover a subset of Rust's semantics; native compilation and differential tests remain required deployment gates:

- **2-space indentation, no block braces or semicolons** — compact source; measure token savings with your tokenizer.
- **Ownership modes (`r`, `w`, optional `own`)** — ownership by default, loans declared once in function signatures, never `&` or `&mut` at call sites; `r String` and `r Vec<T>` lower zero-copy to `&str` and `&[T]` without lifetime annotations.
- **Dense, expressive syntax** — `|>` pipes, list comprehensions (`[x * 2 for x in xs if x > 0]`), struct update (`S{f: v, ..base}`), and elementwise `[T; N]` SIMD arithmetic (`+`, `-`, `*`, `/`, scalar `*`).
- **Compact `T!E` & typed error unions `T!(E1 | E2 | ...)`** — `?` auto-lifts constituent errors or sub-unions into `T!(E1 | E2)` and auto-coerces into `T!Error`, `Err(val)` wraps into the union, `??` provides lazy fallbacks, and unused `T!E` values are compile errors.
- **Batteries-included systems, parallel & HTTP surface** — `@parallel` range loops, `par_map` + `cpu_count()`, `Mutex<T>`, `AtomicInt`, `http_serve` (`HttpRequest` / `HttpResponse`), `spawn_process` (`Child`), `flag_str`/`flag_int`/`flag_bool`, `log_info`/`log_warn`/`log_err`, nested `mod`s, rich `match`, `trait` / `dyn Trait` / `Drop`, raw pointers + `unsafe`, `Json`, TCP/UDP, and colorless `select`.
- **Two-tier compiler** — Tier 1 Cranelift JIT natively runs `@test` suites (including `Option`/`Result` matching, `Vec` `for-in`, and string interpolation) in milliseconds (`korr test --watch`); Tier 2 lowers deterministically to Rust + LLVM/LTO (`korr build --release --native --strip`).
- **Agent-native tooling** — `korr --spec` prints the language card; `korr check` emits compact JSON diagnostics with machine-applicable `fix` hints; `korr bindgen` generates Rust FFI bindings; `korr doc` generates Markdown API docs; smart LSP linting + compiler-backed completions.

## Install

### Prebuilt binary (Linux, macOS Apple Silicon, Windows)

```sh
curl -fsSL https://raw.githubusercontent.com/alhussein-jamil/Korr/master/install.sh | sh
```

The installer verifies the release `SHA256SUMS` checksum before extracting, supports interactive prompts when run in a terminal, and falls back to building from source if no prebuilt archive matches your platform.

Options:

```sh
sh install.sh --prefix ~/.local          # custom install prefix
sh install.sh --version v0.3.0           # pin a release tag
sh install.sh --from-source              # build with cargo
sh install.sh --uninstall                # remove installed binary
```

### From source with Cargo

```sh
cargo install --git https://github.com/alhussein-jamil/Korr korr-cli
```

Generate shell completions anytime with `korr completions bash|zsh|fish` (auto-configured on Bash by `install.sh`).

### Editor support (VS Code / Cursor)

Install from the VS Code Marketplace (`alhusseinjamil.korr`) or locally from source:

```sh
./editors/install.sh
```

Reload your editor. `.kr` files get the Korr icon, TextMate highlighting, a built-in Debugger, and a smart language server: diagnostics, static lints with quick fixes, compiler-backed completions, hover, go to definition, references, signature help, outline, rename, format, folding, semantic tokens, inlay hints, and `@test` code lenses. `korr test <path> [name]` runs one test or all of them.

## Quickstart

```sh
korr doctor                              # verify korr, rustc/cargo, and cache
korr new hello && cd hello               # scaffold a new project
korr test --watch                        # run @test via Cranelift JIT on every save
korr run                                 # build and execute
korr build --release --native --strip    # emit tuned, stripped native binary
korr repl                                # interactive REPL
```

## Language Tour

### Ownership modes & structs

```korr
struct Point
  x int
  y int

fn dist2(a r Point, b r Point) int
  let dx = a.x - b.x
  let dy = a.y - b.y
  dx * dx + dy * dy

fn bump(p w Point)
  p.x += 1
```

`r` is a shared loan, `w` is an exclusive mutable loan, and `own` moves ownership and is the default when omitted (`x int` means `x own int`). Call sites pass values by name — never `&` or `&mut`. In Rust lowering, `r String` becomes `&str` and `r Vec<T>` becomes `&[T]` zero-copy with no lifetime annotations.

### Error handling, unions, `??`, maps, and interpolation

```korr
struct IoErr
  msg String

struct ParseErr
  line int

fn parse_port(s r String) int!Error
  let n = s.parse_int()?
  if n < 1 || n > 65535
    return Err("port out of range: {n}")
  Ok(n)

fn load_port(s r String) int!(IoErr | ParseErr)
  if s.is_empty()
    return Err(IoErr{msg: "empty"})
  let n = s.parse_int().map_err(|_| ParseErr{line: 1})?
  Ok(n)

fn main()
  let cfg = {"host": "127.0.0.1", "port": "8080"}
  let host = cfg.get("host") ?? "localhost"
  let port = parse_port(cfg.get("port") ?? "80") ?? 80
  match load_port(cfg.get("port") ?? "")
    Ok(p) => print("listening on {host}:{p}")
    Err(IoErr(e)) => eprintln("io: {e.msg}")
    Err(ParseErr(e)) => eprintln("parse line {e.line} (fallback {port})")
```

Typed error unions `T!(E1 | E2 | ...)` auto-lift `?` from any constituent error or sub-union, wrap `Err(val)` directly, and match cleanly on variants.

### Pattern matching, loops, closures, and `@test`

```korr
enum Expr
  Num(int)
  Add(Expr, Expr)

fn eval(e r Expr) int
  match e
    Num(n) => n
    Add(a, b) => eval(a) + eval(b)

@test
fn eval_works()
  let mut sum = 0
  loop
    sum += eval(Add(Num(2), Num(3)))
    if sum >= 10
      break
  assert_eq(sum, 10)
```

Recursive enum variants are auto-boxed during lowering. `match` enforces exhaustiveness and supports or-patterns (`1 | 2`), integer ranges (`0..=9`), and struct destructuring (`Point{x, ..}`).

### Traits, `dyn Trait`, `Drop`, default/named args, and `defer`

```korr
const DEFAULT_PORT int = 8080
static APP_NAME String = "korr"

pub trait Summary
  fn summarize(self r) String

pub struct Config
  host String
  port int

impl Summary for Config
  pub fn summarize(self r) String
    "{self.host}:{self.port}"

impl Drop for Config
  fn drop(self w)
    println("closing {self.host}")

fn render<T: Summary>(item r T, prefix r String = "cfg") String
  defer println("rendered {prefix}")
  "{prefix}: {item.summarize()}"

fn main()
  let cfg = Config{host: "127.0.0.1", port: DEFAULT_PORT}
  println(render(item: cfg, prefix: APP_NAME))
  let obj dyn Summary = cfg
  println(obj.summarize())
```

`defer expr` runs at block exit in LIFO order, `impl Drop for T` runs deterministic destructors, `dyn Trait` supports dynamic dispatch, and `pub` controls visibility across nested modules (`fn`, `struct`, `enum`, `const`, `static`, `trait`, `mod`).

### Networking, concurrency, and low-level systems

```korr
@repr(C)
struct Packet
  header [byte; 4]
  len uint

fn fetch_status(url r String) String!Error
  let body = http_get(url)?
  let _ack = http_post(url, body)?
  Ok(body)

fn ping_tcp(addr r String = "127.0.0.1:8080") String!Error
  let listener = tcp_listen(addr)?
  let bound = listener.local_addr()?
  let (tx, rx) = channel()
  let h = spawn(||
    let stream = tcp_connect(bound)?
    stream.write("ping\n")?
    tx.send(stream.read_line()?)
    Ok(())
  )
  let conn = listener.accept()?
  let msg = conn.read_line()?
  conn.write("pong:{msg}\n")?
  h.join()
  let mut out = "timeout"
  select
    reply = rx.recv() => out = reply
    timeout(500) => out = rx.try_recv() ?? "timeout"
  Ok(out)
```

Use colorless `select` with indented channel arms (`msg = rx.recv() => ...`) and optional `timeout(ms) => ...` without async/await coloring, `http_get`/`http_post`/`http_request` (`HttpResponse`) and `udp_bind` (`UdpSocket`) for networking, and `@repr(C)`, `[T; N]`, `*const T` / `*mut T` raw pointers (`ptr_read`, `ptr_write`, `size_of<T>`), and `unsafe` blocks for low-level systems and C ABI interop.

### `korr.toml` & Rust crate dependencies

`korr new` and `korr init` create a `korr.toml` manifest whose `[package]` and `[deps]` forward directly to Tier 2 `Cargo.toml` for `extern "Rust"` crates (supporting crates.io versions, `features`, and `{ path = "..." }`):

```toml
[package]
name = "my_app"
version = "0.1.0"

[deps]
serde_json = "1.0"
addlib = { path = "../addlib" }
```

In `extern "Rust"` blocks, both bare (`add_ten(32)`) and qualified (`addlib::add_ten(32)`) calls resolve cleanly:

```korr
extern "Rust"
  fn addlib::add_ten(x r int) int

fn main()
  println("{addlib::add_ten(32)} == {add_ten(32)}")
```

Full language surface also includes `|>` pipes, list comprehensions (`[x * 2 for x in xs if x > 0]`), struct update (`S{f: v, ..base}`), tuples, `HashSet<T>`, raw (`r"..."`) and multiline (`"""..."""`) strings, `Json` builder (`Json::obj()`, `.set`, `.push`), iterators (`.map`, `.filter`, `.fold`, `.zip`, `.enumerate`, `.collect`), math (`clamp`, `sin`, `cos`, `log`, `exp`), and OS/crypto batteries (`walk_dir`, `temp_dir`, `is_dir`, `is_file`, `remove_dir_all`, `stdin_read_all`, `env_vars`, `sha256`, `base64_encode`, `glob_match`, `regex_find`, `exec`, `spawn_process`).

### Parallel SIMD, HTTP Server & Benchmarks

Korr v0.3.0 pairs `[T; N]` elementwise vector arithmetic (`+`, `-`, `*`, `/`, scalar `*`) with `@parallel` / `par_map` / `cpu_count()` for data-parallel native performance, alongside `http_serve`, `Mutex<T>`, `AtomicInt`, `flag_*`, and `log_*` for concise backend services:

```korr
fn saxpy4(a r float, x r [float; 4], y r [float; 4]) [float; 4]
  a * x + y

fn main() int!Error
  let scaled = [1, 2, 3, 4] |> par_map(|n| n * n)
  let evens = [x for x in scaled if x % 2 == 0]
  let hits = AtomicInt::new(0)
  @parallel
  for i in 0..evens.len()
    let _ = hits.fetch_add(evens[i])
  let addr = "{flag_str(\"host\", \"127.0.0.1\")}:{flag_int(\"port\", 8080)}"
  log_info("serving on http://{addr}, hits={hits.load()}")
  http_serve(addr, |req|
    if req.path() == "/ping"
      return HttpResponse::ok("pong")
    HttpResponse::with_status(404, "not found")
  )?
  Ok(0)
```

- **Pure-Korr parallel SIMD matmul ([`examples/matmul/main.kr`](examples/matmul/main.kr)):** 134 lines of generic rectangular `(m × k) * (k × n)` pure Korr using `[float; 4]` elementwise ops and `par_map` across `cpu_count()` threads (zero manual unrolling) reaches **~30 GFLOP/s** (`korr build --release --native --strip`).
- **43-line HTTP JSON API ([`examples/http_api/main.kr`](examples/http_api/main.kr)):** `http_serve` + `HttpRequest` + `HttpResponse::json` + `AtomicInt` + `flag_str`/`flag_int`/`flag_bool` + `log_info`/`log_warn` in 43 lines.

## Rust conversion and training

```sh
korr import-rust original.rs > converted.kr
korr import-rust --json - < original.rs > converted.kr
```

The syntax-tree importer translates a checked subset and rejects unsupported
constructs without partial output. This converts function bodies; `bindgen`
produces FFI declarations. Conversion alone does not prove equivalence.

[`docs/training.md`](docs/training.md) documents supported Rust, native-verified
JSONL corpus generation, deterministic repository splits, deduplication, and
actual tokenizer measurements. [`docs/audit.md`](docs/audit.md) records compiler
findings, fixes, and remaining architecture risks. A small fine-tune's adequacy
and end-to-end agent token savings remain experimental questions.

## Two-Tier Compiler Architecture

```text
  .kr source ──▶ Lexer / Parser / Type & Mode Checker (korr-compiler)
                        │
          ┌─────────────┴──────────────┐
          ▼                            ▼
   Tier 1: Cranelift JIT        Tier 2: Rust + LLVM/LTO
   (korr test / korr check)     (korr run / korr build --release)
   • in-process cranelift-jit   • deterministic Rust lowering
   • korr-rt runtime helpers    • incremental dev cache or full LTO
   • millisecond feedback       • zero-overhead native binary
```

## Checking programs

- **Language card:** `korr --spec` prints the language summary.
- **Diagnostics:** `korr check <path|->` prints JSON with line, column, code, message, and an optional `fix`.
- **Editor:** `korr lsp` serves diagnostics, hover, go to definition, completion, and the rest of the language server.

```sh
korr --spec
korr check - < main.kr
```

## CLI Reference

| Command | Description |
|---|---|
| `korr new <name>` | Create a new Korr project with `korr.toml`, `main.kr`, and `.gitignore` |
| `korr init` | Initialize a Korr project in the current directory |
| `korr check [--pretty\|--json] [path\|-]` | Typecheck & mode-check; emit compact JSON or pretty diagnostics (default: `.`) |
| `korr import-rust [--json] <path\|->` | Convert supported Rust bodies to Korr; diagnostics on stderr |
| `korr bindgen <path>` | Generate Korr `extern "Rust"` bindings from a Rust crate or file |
| `korr test [--watch\|-w] [path] [name]` | Run `@test` functions via Tier 1 Cranelift JIT (optional watch mode) |
| `korr run [--release] [--native] [path] [-- args]` | Build and run a Korr program (default: `.`) |
| `korr build [--release] [--native] [--strip] [--target <triple>] [path]` | Compile a binary (dev cache, `--release` LTO, `--native` CPU tuning, `--strip`) |
| `korr fmt [--check] [path]` | Format `.kr` files in place or verify formatting (default: `.`) |
| `korr doc [path]` | Generate Markdown API documentation from `pub` items (default: `.`) |
| `korr completions <bash\|zsh\|fish>` | Print shell completions for CLI commands and flags |
| `korr repl` | Start an interactive Korr REPL |
| `korr clean [path]` | Remove cached build artifacts |
| `korr doctor` | Verify `korr`, `rustc`/`cargo`, cache directory, and editor setup |
| `korr lsp` | Start the stdio Language Server Protocol server |
| `korr --spec` | Print the language card |

## Documentation & Examples

- **Getting Started:** [`docs/getting-started.md`](docs/getting-started.md)
- **Formal Grammar:** [`spec/korr.ebnf`](spec/korr.ebnf)
- **Examples:** [`examples/matmul`](examples/matmul), [`examples/http_api`](examples/http_api), [`examples/e2e`](examples/e2e), [`examples/todo_cli`](examples/todo_cli), [`examples/log_analyzer`](examples/log_analyzer), [`examples/snake`](examples/snake)
- **Editor:** [`editors/vscode`](editors/vscode), installed with `./editors/install.sh`
- **Verify:** `./scripts/verify.sh`
