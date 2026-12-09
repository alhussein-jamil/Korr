<p align="center">
  <img src="assets/logo.svg" width="96" alt="">
</p>

<h1 align="center">Korr</h1>

<p align="center">Write less syntax. Keep ownership explicit. Ship native binaries.</p>

<p align="center">
  <a href="https://github.com/alhussein-jamil/Korr/actions/workflows/ci.yml"><img src="https://github.com/alhussein-jamil/Korr/actions/workflows/ci.yml/badge.svg?branch=master" alt="CI"></a>
  · <a href="https://github.com/alhussein-jamil/Korr/releases/latest">Download</a>
  · <a href="docs/getting-started.md">Guide</a>
  · <a href="LICENSE">MIT</a>
</p>

Korr is an indentation-based, statically typed language for people and coding
agents. Put shared (`r`) and mutable (`w`) loans in function signatures, not at
every call site. Check code without invoking Rust, run supported tests with
Cranelift, then compile to a native executable through Rust and Cargo.

```korr
struct Counter
  value int

fn add(counter w Counter, amount int)
  counter.value += amount

@test
fn adds_to_counter()
  let mut counter = Counter{value: 40}
  add(counter, 2)
  assert_eq(counter.value, 42)

fn main()
  let mut counter = Counter{value: 40}
  add(counter, 2)
  println("count: {counter.value}")
```

## Install

[GitHub Releases](https://github.com/alhussein-jamil/Korr/releases/latest) has
archives and `SHA256SUMS` for Linux x86-64, Apple Silicon macOS, and Windows
x86-64.

**Linux and macOS**

```sh
curl -fsSLO https://raw.githubusercontent.com/alhussein-jamil/Korr/master/install.sh
sh install.sh
```

**Windows PowerShell**

```powershell
Invoke-WebRequest https://raw.githubusercontent.com/alhussein-jamil/Korr/master/install.ps1 -OutFile install.ps1
.\install.ps1
```

The installers verify the archive against the release checksum. Install
[Rust](https://rustup.rs/) and a platform linker for `korr run`, `korr build`,
and tests that need native compilation. For unreleased commands, build from a
checkout with `cargo install --locked --path crates/korr-cli`.

## Try it

```sh
korr new hello
cd hello
korr check           # {"errors":[]}
korr test
korr run             # hello, world!
korr build --release # prints the path to the binary
```

Paste the counter example into `main.kr` to try a mutable loan and a test.
Use `korr test --watch` while editing, `korr test --jit-only` to reject native
fallback, and `korr fmt` to format. Use `korr check --pretty` for human-readable
diagnostics or `korr check - < main.kr` for a JSON check from stdin.
`korr --help` lists commands; `korr --spec` prints the language card.

## Explore

- **Language:** [getting started](docs/getting-started.md),
  [grammar](spec/korr.ebnf), and [standard library](docs/stdlib.md).
- **Examples:** [CLI with file I/O](examples/todo_cli),
  [modular log analyzer](examples/log_analyzer), and
  [parallel matrix multiply](examples/matmul). More recipes in the
  [cookbook](docs/cookbook.md).
- **Editors:** [VS Code extension](https://marketplace.visualstudio.com/items?itemName=alhusseinjamil.korr)
  or [local VS Code / Cursor install](editors/install.sh). Includes diagnostics,
  completions, navigation, and test lenses.
- **Rust:** `korr bindgen` generates interop declarations. `korr import-rust`
  converts function bodies in a checked Rust subset and rejects unsupported
  code. See the [conversion and corpus guide](docs/training.md).

On 10 native-verified regression programs, converted Korr used **16.5% fewer
source tokens** with `o200k_base` and **16.45% fewer** with `cl100k_base`. These
are source counts on a small corpus, not a prediction of agent cost or accuracy.

## Development

```sh
cargo fetch --locked
./scripts/verify.sh  # Linux: fmt, clippy, tests, installer, JIT and native smoke
```

Korr is pre-1.0. `korr check` does not invoke `rustc`; keep `korr build --release`
in project CI as the deployment gate. Use the
[compiler audit](docs/audit.md) for backend coverage and architecture notes.
