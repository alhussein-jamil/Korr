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
- **Explicit ownership modes (`r`, `w`, `own`)** — declared once in function signatures, never `&` or `&mut` at call sites.
- **Compact `T!E` errors and `?` / `??`** — checked error handling without boilerplate; unused `T!E` values are compile errors.
- **Two-tier compiler** — Tier 1 Cranelift JIT runs `@test` suites in milliseconds; Tier 2 lowers deterministically to Rust + LLVM/LTO for zero-overhead native binaries.
- **Agent-native tooling** — `korr --spec` prints the entire language card in ~500 words; `korr check` emits compact JSON diagnostics with machine-applicable `fix` hints.

## Install

### Prebuilt binary (Linux, macOS Apple Silicon, Windows)

```sh
curl -fsSL https://raw.githubusercontent.com/alhussein-jamil/Korr/master/install.sh | sh
```

The installer verifies the release `SHA256SUMS` checksum before extracting, supports interactive prompts when run in a terminal, and falls back to building from source if no prebuilt archive matches your platform.

Options:

```sh
sh install.sh --prefix ~/.local          # custom install prefix
sh install.sh --version v0.1.0           # pin a release tag
sh install.sh --from-source              # build with cargo
sh install.sh --uninstall                # remove installed binary
```

### From source with Cargo

```sh
cargo install --git https://github.com/alhussein-jamil/Korr korr-cli
```

### Editor support (VS Code / Cursor)

```sh
./editors/install.sh
```

Reload your editor to enable `.kr` file icons, TextMate syntax highlighting, and live diagnostics via `korr lsp`.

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

`r` is a shared loan, `w` is an exclusive mutable loan, and `own` moves ownership. Call sites pass values by name — never `&` or `&mut`.

### Error handling, `??`, maps, and interpolation

```korr
fn parse_port(s r String) int!Error
  let n = s.parse_int()?
  if n < 1 || n > 65535
    return Err("port out of range: {n}")
  Ok(n)

fn main()
  let cfg = {"host": "127.0.0.1", "port": "8080"}
  let host = cfg.get("host") ?? "localhost"
  let port = parse_port(cfg.get("port") ?? "80") ?? 80
  print("listening on {host}:{port}")
```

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

Recursive enum variants are auto-boxed during lowering. Full language surface includes generics, tuples, `HashSet<T>`, `Json`, iterators (`.map`, `.filter`, `.fold`, `.zip`, `.enumerate`, `.collect`), `extern "C"` / `extern "Rust"` FFI, `spawn` + `channel` concurrency, and OS prelude (`read_string`, `write_string`, `list_dir`, `mkdir`, `remove_file`, `cwd`, `exec`, `time_ms`, `sleep_ms`).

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

## For AI Coding Agents

Korr is designed to drop cleanly into agentic loops and fine-tuning pipelines:

- **Single-prompt spec:** `korr --spec` outputs a ~500-word language card with a canonical example.
- **Structured JSON diagnostics:** `korr check <path|->` exits immediately with compact JSON including line, column, code, message, and optional `fix` hints (e.g., `"omit ->"`, `"use 2-space indent, no braces"`, `"add mut"`, typo suggestions).
- **LSP server:** `korr lsp` provides stdio diagnostics, hover, go-to-definition, and quick-fix code actions.
- **Eval harness:** `scripts/agent_eval.py` runs zero-shot + 1-turn repair evaluation against any OpenAI-compatible endpoint (`--dry-run` validates all embedded reference tasks offline).

```sh
korr --spec
korr check - < main.kr
python3 scripts/agent_eval.py --dry-run
```

## CLI Reference

| Command | Description |
|---|---|
| `korr new <name>` | Create a new Korr project with `main.kr` and `.gitignore` |
| `korr init` | Initialize a Korr project in the current directory |
| `korr check [path\|-]` | Typecheck & mode-check; emit compact JSON diagnostics (default: `.`) |
| `korr test [path]` | Run `@test` functions via Tier 1 Cranelift JIT (default: `.`) |
| `korr run [--release] [path] [-- args]` | Build and run a Korr program (default: `.`) |
| `korr build [--release] [path]` | Compile a binary (incremental dev cache or `--release` LLVM/LTO) |
| `korr fmt [--check] [path]` | Format `.kr` files in place or verify formatting (default: `.`) |
| `korr repl` | Start an interactive Korr REPL |
| `korr clean [path]` | Remove cached build artifacts |
| `korr doctor` | Verify `korr`, `rustc`/`cargo`, cache directory, and editor setup |
| `korr lsp` | Start the stdio Language Server Protocol server |
| `korr --spec` | Print the compact LLM language card |

## Documentation & Examples

- **Getting Started:** [`docs/getting-started.md`](docs/getting-started.md)
- **Formal Grammar:** [`spec/korr.ebnf`](spec/korr.ebnf)
- **Examples:** [`examples/e2e`](examples/e2e), [`examples/todo_cli`](examples/todo_cli), [`examples/log_analyzer`](examples/log_analyzer), [`examples/bench`](examples/bench)
- **Verification & Benchmarks:** `./scripts/verify.sh`, `./scripts/bench.sh`, `scripts/token_bench.py`
