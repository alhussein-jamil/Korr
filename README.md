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

Modern coding agents burn tokens on syntactic noise and wait seconds per edit for compilation feedback. Korr keeps Rust's ownership safety and native performance while stripping ceremony to the bone:

- **2-space indentation, zero braces or semicolons** — fewer tokens per program, fewer syntax errors.
- **Explicit ownership modes (`r`, `w`, `own`)** — declared once in function signatures, never `&` or `&mut` at call sites; `r String` and `r Vec<T>` lower zero-copy to `&str` and `&[T]` without lifetime annotations.
- **Compact `T!E` & typed error unions `T!(E1 | E2 | ...)`** — `?` auto-lifts constituent errors or sub-unions into `T!(E1 | E2)` and auto-coerces into `T!Error`, `Err(val)` wraps into the union, `??` provides lazy fallbacks, and unused `T!E` values are compile errors.
- **Batteries-included systems & net surface** — nested `mod`s, rich `match` with exhaustiveness (`|`, `a..b`, `Struct{f, ..}`), `trait` / `dyn Trait` / `Drop`, `const` & `static`, raw pointers (`*const T` / `*mut T`) + `unsafe`, `r"..."` & `"""..."""` strings, `Json` builder, `TcpListener`, `TcpStream`, `UdpSocket`, `http_request`, and colorless `select` over channels + timeouts.
- **Two-tier compiler** — Tier 1 Cranelift JIT runs `@test` suites in milliseconds; Tier 2 lowers deterministically to Rust + LLVM/LTO for zero-overhead native binaries.
- **Agent-native tooling** — `korr --spec` prints the entire language card in under 580 words; `korr check` emits compact JSON diagnostics with machine-applicable `fix` hints; `korr doc` generates Markdown API docs; smart LSP linting + Pylance-grade completions.

## Install

### Prebuilt binary (Linux, macOS Apple Silicon, Windows)

```sh
curl -fsSL https://raw.githubusercontent.com/alhussein-jamil/Korr/master/install.sh | sh
```

The installer verifies the release `SHA256SUMS` checksum before extracting, supports interactive prompts when run in a terminal, and falls back to building from source if no prebuilt archive matches your platform.

Options:

```sh
sh install.sh --prefix ~/.local          # custom install prefix
sh install.sh --version v0.2.0           # pin a release tag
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

Reload your editor. `.kr` files get the Korr icon, TextMate highlighting, a built-in Debugger, and a smart language server: diagnostics, static lints with quick fixes, Pylance-grade completions, hover, go to definition, references, signature help, outline, rename, format, folding, semantic tokens, inlay hints, and `@test` code lenses. `korr test <path> [name]` runs one test or all of them.

## Quickstart

```sh
korr doctor                              # verify korr, rustc/cargo, and cache
korr new hello && cd hello               # scaffold a new project
korr test                                # run @test functions via Cranelift JIT
korr run                                 # build and execute
korr build --release                     # emit optimized native binary (LLVM/LTO)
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

`r` is a shared loan, `w` is an exclusive mutable loan, and `own` moves ownership. Call sites pass values by name — never `&` or `&mut`. In Rust lowering, `r String` becomes `&str` and `r Vec<T>` becomes `&[T]` zero-copy with no lifetime annotations.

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

Full language surface also includes tuples, `HashSet<T>`, raw (`r"..."`) and multiline (`"""..."""`) strings, `Json` builder (`Json::obj()`, `.set`, `.push`), iterators (`.map`, `.filter`, `.fold`, `.zip`, `.enumerate`, `.collect`), math (`clamp`, `sin`, `cos`, `log`, `exp`), and OS/crypto batteries (`walk_dir`, `temp_dir`, `is_dir`, `is_file`, `remove_dir_all`, `stdin_read_all`, `env_vars`, `sha256`, `base64_encode`, `glob_match`, `regex_find`, `exec`).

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
| `korr check [path\|-]` | Typecheck & mode-check; emit compact JSON diagnostics (default: `.`) |
| `korr test [path] [name]` | Run `@test` functions via Tier 1 Cranelift JIT (default: `.`). A name runs that test only. |
| `korr run [--release] [path] [-- args]` | Build and run a Korr program (default: `.`) |
| `korr build [--release] [path]` | Compile a binary (incremental dev cache or `--release` LLVM/LTO) |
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
- **Examples:** [`examples/e2e`](examples/e2e), [`examples/todo_cli`](examples/todo_cli), [`examples/log_analyzer`](examples/log_analyzer), [`examples/snake`](examples/snake)
- **Editor:** [`editors/vscode`](editors/vscode), installed with `./editors/install.sh`
- **Verify:** `./scripts/verify.sh`
