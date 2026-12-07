# Getting Started with Korr

This guide walks through installing Korr, creating a project, understanding ownership modes and error handling, and using Korr in AI agent workflows.

## 1. Install

```sh
curl -fsSL https://raw.githubusercontent.com/alhussein-jamil/Korr/master/install.sh | sh
korr doctor
```

`korr doctor` checks that `korr`, `rustc`, `cargo`, and the local build cache are healthy.

## 2. Create and Run a Project

```sh
korr new hello
cd hello
korr test
korr run
```

A Korr project is simply a directory containing `main.kr` (and optional sibling module `.kr` files declared via `mod name`). Running `korr check`, `korr test`, `korr run`, `korr build`, `korr fmt`, or `korr clean` without a path defaults to the current directory (`.`).

## 3. Core Rules

1. **2-space offside blocks.** No `{}` braces for blocks, no `;` semicolons, and no tabs.
2. **Ownership modes in function signatures only:**
   - `r` — shared loan (passed by value for copy primitives like `int`, `bool`, `float`).
   - `w` — exclusive mutable loan.
   - `own` — moves ownership into the callee.
   - Never write `&` or `&mut` at call sites; the callee's signature determines the borrow.
3. **Explicit error handling with `T!E`:**
   - Return `Ok(val)` or `Err(msg)`.
   - Propagate with `?` or provide a lazy fallback with `??`.
   - Ignoring a `T!E` return value is a compile error.

```korr
struct Counter
  n int

fn add(c w Counter, delta r int) int!Error
  if delta < 0
    return Err("negative delta")
  c.n += delta
  Ok(c.n)

@test
fn counter_works()
  let mut c = Counter{n: 10}
  let v = add(c, 5) ?? 0
  assert_eq(v, 15)
```

## 4. Two-Tier Execution

- **Tier 1 (`korr test`)** compiles `@test` functions in-process with Cranelift JIT (`korr-rt`) for millisecond feedback. Tests that use full Rust stdlib features (such as `exec`, `spawn`, or `extern "Rust"`) automatically fall back to an incremental dev build.
- **Tier 2 (`korr run`, `korr build --release`)** lowers Korr deterministically to Rust and compiles a native binary via `rustc`/`cargo` with LTO in release mode.

## 5. Rust & C Interop

Use `extern "Rust"` or `extern "C"` blocks to call directly into existing crates or C symbols:

```korr
extern "Rust"
  fn std::env::var(k r String) String!Error

fn main()
  let home = std::env::var("HOME") ?? "unknown"
  print("HOME={home}")
```

## 6. Editor & Agent Integration

- **VS Code / Cursor:** run `./editors/install.sh` from the repo root and reload the window. `korr lsp` provides diagnostics, hover, go-to-definition, and quick-fix code actions.
- **AI Coding Agents:** inject `korr --spec` into the system prompt and validate generated code with `korr check -`. Diagnostics are single-line JSON objects with `code`, `line`, `col`, `message`, and optional `fix` hints.
- **Interactive experimentation:** run `korr repl` to evaluate expressions and statements interactively.
