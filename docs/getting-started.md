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

A Korr project is a directory containing `main.kr` and optional `korr.toml`.
An external `mod net` loads `net.kr` or `net/mod.kr`. An external `mod tcp`
inside `net` loads `net/tcp.kr` or `net/tcp/mod.kr`, even if `net` itself is
inline. The compiler rejects cyclic module references and module trees deeper
than 64 levels. Running `korr check`, `korr test`, `korr run`, `korr build`,
`korr fmt`, `korr doc`, or `korr clean` without a path defaults to the current
directory (`.`).

## 2. Core Rules

1. **2-space offside blocks.** No `{}` braces for blocks, no `;` semicolons, and no tabs.
2. **Ownership modes in function signatures only:**
   - `r` — shared loan (passed by value for copy primitives like `int`, `bool`, `float`; `r String` and `r Vec<T>` lower zero-copy to `&str` and `&[T]` in Rust without lifetime annotations).
   - `w` — exclusive mutable loan.
   - `own` — moves ownership into the callee; this is the default when omitted (`x int` means `x own int`).
   - Never write `&` or `&mut` at call sites; the callee's signature determines the borrow.
3. **Explicit error handling with `T!E` and typed unions `T!(E1 | E2 | ...)`:**
   - Return `Ok(val)` or `Err(msg)`.
   - Use typed error unions `T!(E1 | E2 | ...)` when callers need structured error variants: `?` auto-lifts any constituent error or sub-union, `Err(val)` wraps directly into the union, and `match` destructures union variants (`Err(IoErr(e)) => ...`).
   - Propagate with `?` (also auto-coerces any `U!E` into `T!Error`) or provide a lazy fallback with `??`.
   - Ignoring a `T!E` return value is a compile error.
4. **Visibility, constants, `static`, and `defer`:**
   - `pub` marks items public across nested modules (`fn`, `struct`, `enum`, `const`, `static`, `trait`, `mod`).
   - `const NAME [Type] = expr` defines constants at module or block scope; `static NAME [Type] = expr` defines module-level statics.
   - `defer expr` schedules cleanup at block exit in LIFO order.
5. **Exhaustive `match`, raw/multiline strings, and `Json` builder:**
   - `match` enforces exhaustiveness and supports or-patterns (`1 | 2`), ranges (`0..=9`), and struct destructuring (`Point{x, ..}`).
   - Use `r"..."` for raw strings and `"""..."""` for multiline interpolated strings.
   - Construct JSON programmatically with `Json::obj()`, `Json::arr()`, `.set(k, v)`, and `.push(v)`.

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

`korr test` runs `@test` functions with the Cranelift JIT when supported and
compiles them with Cargo otherwise. Use `korr test --jit-only` to require
Cranelift. `korr run` and `korr build --release` lower the program to Rust and
build a native binary.

## 3. Traits, `dyn Trait`, `Drop`, Default/Named Args, and `defer`

Functions support default parameter values and named arguments at call sites, while lightweight `trait`s, generic bounds (`<T: Bound + Bound>`), `dyn Trait` trait objects, and `impl Drop for T` destructors express shared behavior and deterministic cleanup:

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

The prelude includes TCP/UDP sockets (`TcpListener`, `TcpStream`, `UdpSocket`, `tcp_listen`, `tcp_connect`, `udp_bind`), `http_get`/`http_post`/`http_request` (`HttpResponse`), colorless `select` over channels (`msg = rx.recv() => ...`) with optional `timeout(ms) => ...`, non-blocking/timed channel receives (`try_recv`, `recv_timeout`), `@repr(C)` structs, fixed-size stack arrays `[T; N]`, raw pointers (`*const T`, `*mut T`, `ptr_read`, `ptr_write`, `size_of<T>`), `unsafe` blocks, and OS/crypto helpers (`walk_dir`, `temp_dir`, `is_dir`, `is_file`, `remove_dir_all`, `stdin_read_all`, `env_vars`, `sha256`, `base64_encode`, `glob_match`, `regex_find`):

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

## 6. Editor, Docs, and Shell Completions

Install the extension from the VS Code Marketplace (`alhusseinjamil.korr`) or run `./editors/install.sh` for Cursor and VS Code (syntax highlighting, smart LSP linting & Pylance-grade completions, Debugger, and `@test` lenses). Reload the window after installing. Use `korr doc` to generate Markdown API docs, `korr completions bash|zsh|fish` for shell completions, `korr repl` for the interactive REPL, and `korr --spec` for the language card.
