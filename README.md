<p align="center">
  <img src="assets/logo.svg" width="96" alt="Korr">
</p>

<h1 align="center">Korr</h1>

<p align="center">A small, token-efficient language for agents. JIT-tested in milliseconds. Shipped as Rust.</p>

<p align="center">
  <a href=".github/workflows/ci.yml"><img src="https://img.shields.io/badge/CI-workflow-3E7C8C" alt="CI workflow"></a>
  <img src="https://img.shields.io/badge/language-Korr-E0913A" alt="Language: Korr">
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

## Syntax

Indentation blocks, no braces or semicolons, explicit ownership modes (`r`, `w`, `own`), and compact `T!E` errors.

```korr
struct Point
  x int
  y int

fn dist2(a r Point, b r Point) int
  let dx = a.x-b.x
  let dy = a.y-b.y
  dx*dx+dy*dy

fn bump(p w Point)
  p.x=p.x+1
```

`r` is a shared loan, `w` is exclusive, and `own` moves. Call sites pass variables by name without `&` or `&mut`.

`byte` lowers to `u8`. Cast with `as`. `<<` and `>>` shift, `^` is xor, and `bit_and`, `bit_or`, and `bit_not` are calls.

`"hello {name}"` interpolates an expression. `{{` and `}}` are literal braces. A `{...}` that is not an expression stays text.

`HashSet<T>` has `insert`, `remove`, `contains`, `len`, `is_empty`, and `iter`. `json_parse` returns `Json!Error`; `json_stringify` returns `String`. Json values use `get`, `at`, `as_str`, `as_int`, `as_float`, `as_bool`, `is_null`, and `len`.

`fn(int) int` is a function type. `xs.sort_by(cmp)` takes `fn(T, T) int`. A match arm may be `Pat if cond => expr`, or an indented block after `=>`.

`??` is a lazy fallback, looser than `||`: `Option<T> ?? b` and `T!E ?? b` both yield `T`. `{"a": 1}` is a `HashMap<String, V>` with string keys; `Name{field: expr}` stays a struct literal. Tuples are n-ary (`(a, b, c)`); `(a)` only groups. `exec(cmd, args)` runs a process (`args` is `Vec<String>`) and returns `String!Error`.

## Errors

```korr
fn parse_byte(n r int) int!String
  if n<0
    return Err("neg")
  if n>255
    return Err("big")
  Ok(n)

fn next_byte(n r int) int!String
  let v = parse_byte(n)?
  Ok(v+1)
```

## Test

```korr
@test
fn checks()
  assert(next_byte(2)==Ok(3))
```

## Compile

`korr check <path|->` parses, typechecks, and mode-checks a file, project directory, or stdin (`-`), printing compact JSON diagnostics without invoking `rustc`.

`korr test <path>` compiles `@test` functions in-process via Cranelift JIT (`cranelift-jit` + `korr-rt`) for a millisecond edit-test loop.

`korr run <path> [args]` compiles and runs a Korr program directly.

`korr build --release <path>` lowers deterministically to Rust + `Cargo.toml` and builds an optimized native binary via LLVM/LTO.

`korr fmt <path>` normalizes indentation and whitespace in place. `korr fmt --check <path>` exits non-zero when a file would change and does not write a file that still fails to parse. `korr --version` prints the version. `korr --spec` prints the compact language card for agents.

Grammar: [`spec/korr.ebnf`](spec/korr.ebnf). Benchmarks: `scripts/bench.sh`, `scripts/token_bench.py`.

## Use it

`sh install.sh` installs the CLI.

```sh
cargo install --path crates/korr-cli
sh install.sh
./editors/install.sh
korr --version
korr --spec
korr check examples/e2e
korr check - < examples/e2e/main.kr
korr test examples/e2e
korr run examples/e2e
korr fmt --check examples/e2e
korr build --release examples/e2e
./scripts/verify.sh
./scripts/bench.sh
```

Reload the editor after `editors/install.sh`. `.kr` files get the Korr icon, syntax highlighting, and live diagnostics.
