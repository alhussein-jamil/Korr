# Getting Started with Korr

This guide walks through a first project and the ownership and error rules.

Install and the command list are in the [README](../README.md). `korr doctor` checks the compiler, Rust, and the build cache.

## 1. Create and Run a Project

```sh
korr new hello
cd hello
korr test
korr run
```

A Korr project is simply a directory containing `main.kr` (and optional sibling module `.kr` files declared via `mod name`). Running `korr check`, `korr test`, `korr run`, `korr build`, `korr fmt`, or `korr clean` without a path defaults to the current directory (`.`).

## 2. Core Rules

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

`korr test` runs `@test` functions with the Cranelift JIT. `korr run` and `korr build --release` lower the program to Rust and build a native binary. See the README for the two tiers.

## 4. Rust & C Interop

Use `extern "Rust"` or `extern "C"` blocks to call directly into existing crates or C symbols:

```korr
extern "Rust"
  fn std::env::var(k r String) String!Error

fn main()
  let home = std::env::var("HOME") ?? "unknown"
  print("HOME={home}")
```

## 5. Editor

`./editors/install.sh` installs `editors/vscode` into Cursor and VS Code. Reload the window after it. `korr repl` evaluates statements. `korr --spec` prints the language card.
