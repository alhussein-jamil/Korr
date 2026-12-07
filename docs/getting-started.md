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

A Korr project is a directory containing `main.kr` (and optional `korr.toml` plus sibling module `.kr` files declared via `mod name` or `pub mod name`). Running `korr check`, `korr test`, `korr run`, `korr build`, `korr fmt`, or `korr clean` without a path defaults to the current directory (`.`).

## 2. Core Rules

1. **2-space offside blocks.** No `{}` braces for blocks, no `;` semicolons, and no tabs.
2. **Ownership modes in function signatures only:**
   - `r` — shared loan (passed by value for copy primitives like `int`, `bool`, `float`; `r String` and `r Vec<T>` lower zero-copy to `&str` and `&[T]` in Rust without lifetime annotations).
   - `w` — exclusive mutable loan.
   - `own` — moves ownership into the callee.
   - Never write `&` or `&mut` at call sites; the callee's signature determines the borrow.
3. **Explicit error handling with `T!E` and typed unions `T!(E1 | E2 | ...)`:**
   - Return `Ok(val)` or `Err(msg)`.
   - Use typed error unions `T!(E1 | E2 | ...)` when callers need structured error variants: `?` auto-lifts any constituent error or sub-union, `Err(val)` wraps directly into the union, and `match` destructures union variants (`Err(IoErr(e)) => ...`).
   - Propagate with `?` (also auto-coerces any `U!E` into `T!Error`) or provide a lazy fallback with `??`.
   - Ignoring a `T!E` return value is a compile error.
4. **Visibility, constants, and `defer`:**
   - `pub` marks items public across modules (`fn`, `struct`, `enum`, `const`, `trait`, `mod`).
   - `const NAME [Type] = expr` defines constants at module or block scope.
   - `defer expr` schedules cleanup at block exit in LIFO order.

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

## 3. Traits, Default/Named Args, and `defer`

Functions support default parameter values and named arguments at call sites, while lightweight `trait`s and generic bounds (`<T: Bound + Bound>`) express shared behavior:

```korr
pub trait Describable
  fn describe(self r) String

pub struct Service
  host String
  port int

impl Describable for Service
  pub fn describe(self r) String
    "{self.host}:{self.port}"

fn serve<T: Describable>(target r T, label r String = "http") String
  defer println("finished {label}")
  "{label} -> {target.describe()}"

fn main()
  let svc = Service{host: "127.0.0.1", port: 8080}
  println(serve(target: svc, label: "api"))
```

## 4. Networking, Concurrency, and Systems

The prelude includes TCP sockets (`TcpListener`, `TcpStream`, `tcp_listen`, `tcp_connect`), `http_get`, `http_post`, colorless `select` over channels (`msg = rx.recv() => ...`) with optional `timeout(ms) => ...`, non-blocking/timed channel receives (`try_recv`, `recv_timeout`), plus `@repr(C)` structs, fixed-size stack arrays `[T; N]`, and `unsafe` blocks:

```korr
@repr(C)
struct Header
  magic [byte; 4]
  size uint

fn fetch_and_check(url r String) String!Error
  let body = http_get(url)?
  let _posted = http_post(url, body)?
  let (tx, rx) = channel()
  let listener = tcp_listen("127.0.0.1:0")?
  let addr = listener.local_addr()?
  let h = spawn(||
    let client = tcp_connect(addr)?
    client.write("ping\n")?
    tx.send(client.read_all()?)
    Ok(())
  )
  let conn = listener.accept()?
  let line = conn.read_line()?
  conn.write("ok:{line}")?
  h.join()
  let mut reply = ""
  select
    msg = rx.recv() => reply = msg
    timeout(250) => reply = rx.try_recv() ?? ""
  unsafe
    let _hdr = Header{magic: [75, 79, 82, 82], size: 4}
  Ok("{body.len()}:{reply}")
```

## 5. `korr.toml`, Rust & C Interop

`korr.toml` declares `[package]` metadata and `[deps]` forwarded to Tier 2 `Cargo.toml` for `extern "Rust"` crates (crates.io versions/features or `{ path = "..." }`):

```toml
[package]
name = "hello"
version = "0.1.0"

[deps]
addlib = { path = "../addlib" }
```

Use `extern "Rust"` or `extern "C"` blocks to call directly into existing crates or C symbols. For `extern "Rust"`, both bare (`add_ten(32)`) and qualified (`addlib::add_ten(32)`) calls resolve cleanly:

```korr
extern "Rust"
  fn addlib::add_ten(x r int) int

fn main()
  println("{addlib::add_ten(32)} == {add_ten(32)}")
```

## 6. Editor

`./editors/install.sh` installs `editors/vscode` into Cursor and VS Code. Reload the window after it. `korr repl` evaluates statements. `korr --spec` prints the language card.
