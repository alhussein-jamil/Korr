# Korr Cookbook

Nine self-contained recipes covering Korr's CLI, networking, concurrency, parallel SIMD compute, HTTP servers, subprocesses, Rust crate interop, and systems FFI surface.

1. [CLI App with Arguments, File I/O, and Typed Errors](#1-cli-app-with-arguments-file-io-and-typed-errors)
2. [HTTP + JSON Client](#2-http--json-client)
3. [TCP Echo & UDP Datagram Server](#3-tcp-echo--udp-datagram-server)
4. [Concurrent `select` Workers](#4-concurrent-select-workers)
5. [`korr.toml` & Rust Crate Interop](#5-korrtoml--rust-crate-interop)
6. [`@repr(C)`, Raw Pointers, and `unsafe` FFI](#6-reprc-raw-pointers-and-unsafe-ffi)
7. [Parallel Compute & `[float; 4]` SIMD Vector Math](#7-parallel-compute--float-4-simd-vector-math)
8. [HTTP JSON API Server (`http_serve`)](#8-http-json-api-server-http_serve)
9. [Subprocesses (`spawn_process` & `Child`)](#9-subprocesses-spawn_process--child)

---

## 1. CLI App with Arguments, File I/O, and Typed Errors

Uses `args()`, `T!(IoErr | ParseErr)` error unions, `?` auto-lifting, `??` fallbacks, `defer`, and `@test` for millisecond JIT verification.

```korr
struct IoErr
  msg String

struct ParseErr
  line int
  raw String

fn read_file_io(path r String) String!IoErr
  match read_string(path)
    Ok(text) => Ok(text)
    Err(e) => Err(IoErr{msg: e})

fn parse_line_int(raw r String, line_no r int) int!ParseErr
  match raw.parse_int()
    Ok(n) => Ok(n)
    Err(_) => Err(ParseErr{line: line_no, raw: "{raw}"})

fn count_above(path r String, min_val r int) int!(IoErr | ParseErr)
  defer println("finished scanning {path}")
  let text = read_file_io(path)?
  let mut hits = 0
  let mut line_no = 0
  for line in text.lines()
    line_no += 1
    let trimmed = line.trim()
    if trimmed.is_empty()
      continue
    let val = parse_line_int(trimmed, line_no)?
    if val >= min_val
      hits += 1
  Ok(hits)

fn main()
  let argv = args()
  let path = argv.get(0) ?? "scores.txt"
  let min_raw = argv.get(1) ?? "10"
  let min_val = parse_line_int(min_raw, 1) ?? 10
  match count_above(path, min_val)
    Ok(n) => println("{n} values >= {min_val}")
    Err(IoErr(e)) => eprintln("io error: {e.msg}")
    Err(ParseErr(e)) => eprintln("parse error on line {e.line}: {e.raw}")

@test
fn threshold_parses()
  assert_eq(parse_line_int("42", 1) ?? 0, 42)
  assert(parse_line_int("nope", 1).is_err())
```

---

## 2. HTTP + JSON Client

Builds a structured JSON payload with `Json::obj()`, sends custom headers via `http_request`, inspects `HttpResponse` status/headers, and parses the JSON reply.

```korr
fn post_event(url r String, service r String, latency_ms r int) String!Error
  let mut payload = Json::obj()
  payload.set("service", Json::str(service))
  payload.set("latency_ms", Json::int(latency_ms))
  payload.set("ok", Json::bool(true))

  let body = json_stringify(payload)
  let headers = {
    "Content-Type": "application/json",
    "X-Client": "korr-cookbook"
  }

  let resp = http_request("POST", url, body, headers)?
  if resp.status() >= 400
    return Err("HTTP {resp.status()}: {resp.body()}")

  let ct = resp.header("Content-Type") ?? "unknown"
  let parsed = json_parse(resp.body())?
  let id = parsed.get("id").as_str()
  Ok("id={id} content-type={ct}")

fn main() int!Error
  let result = post_event("https://httpbin.org/post", "edge-api", 14) ?? "offline"
  println(result)
  Ok(0)
```

---

## 3. TCP Echo & UDP Datagram Server

Combines `tcp_listen` / `tcp_connect` / `TcpStream` timeouts with `udp_bind` datagram round-trips on `127.0.0.1:0` (ephemeral OS ports).

```korr
fn handle_tcp(listener own TcpListener) int!Error
  let conn = listener.accept()?
  let _ = conn.set_read_timeout(1000)?
  let line = conn.read_line()?
  let _ = conn.write("echo:{line}\n")?
  Ok(0)

fn main() int!Error
  // TCP server + client
  let ln = tcp_listen("127.0.0.1:0")?
  let tcp_addr = ln.local_addr()?
  let h = spawn(move || handle_tcp(ln))

  let client = tcp_connect(tcp_addr)?
  let _ = client.write("hello korr\n")?
  let reply = client.read_line()?
  println("tcp -> {reply}")
  let _ = h.join()?

  // UDP loopback datagram
  let srv = udp_bind("127.0.0.1:0")?
  let srv_addr = srv.local_addr()?
  let cli = udp_bind("127.0.0.1:0")?
  let _ = cli.send_to("ping", srv_addr)?
  let (msg, peer) = srv.recv_from()?
  let _ = srv.send_to("pong:{msg}", peer)?
  let (udp_reply, _) = cli.recv_from()?
  println("udp -> {udp_reply}")
  Ok(0)
```

---

## 4. Concurrent `select` Workers

Fans out background workers over typed `channel<T>()` pairs and multiplexes results alongside a deadline with colorless `select` — no `async`/`await` coloring.

```korr
fn run_job(name own String, delay_ms r int, tx own Sender<String>)
  sleep_ms(delay_ms)
  let _ = tx.send("{name}:done")

fn main()
  let (tx_fast, rx_fast) = channel<String>()
  let (tx_slow, rx_slow) = channel<String>()

  let h1 = spawn(move || run_job("fast-worker", 15, tx_fast))
  let h2 = spawn(move || run_job("slow-worker", 200, tx_slow))

  let mut first = ""
  select
    msg = rx_fast.recv() =>
      first = msg
    msg = rx_slow.recv() =>
      first = msg
    timeout(100) =>
      first = "timeout"

  println("winner: {first}")
  h1.join()
  h2.join()
```

---

## 5. `korr.toml` & Rust Crate Interop

Declare Rust crates in `korr.toml` under `[deps]` (crates.io versions, `features`, or `{ path = "..." }`). Tier 2 forwards `[package]` and `[deps]` straight to `Cargo.toml`, and `extern "Rust"` binds both bare and qualified calls.

**`korr.toml`**

```toml
[package]
name = "rust_bridge"
version = "0.1.0"

[deps]
addlib = { path = "../addlib" }
```

**`main.kr`**

```korr
extern "Rust"
  fn addlib::add_ten(x r int) int

fn main()
  let a = addlib::add_ten(32)
  let b = add_ten(32)
  assert_eq(a, b)
  println("sum = {a}")
```

Run with `korr run` or compile a native LTO binary with `korr build --release`.

---

## 6. `@repr(C)`, Raw Pointers, and `unsafe` FFI

Use `@repr(C)` for C-compatible struct layout, `[T; N]` fixed stack arrays, `*const T` / `*mut T` raw pointers, `size_of<T>()`, and `extern "C"` inside `unsafe` blocks.

```korr
extern "C"
  fn abs(x r int) int

@repr(C)
struct PacketHeader
  magic [byte; 4]
  flags int
  len uint

fn main()
  let mut buf [int; 4] = [10, 20, 30, 40]
  let rp *const int = buf.as_ptr()
  let wp *mut int = buf.as_mut_ptr()

  let mut first = 0
  unsafe
    first = ptr_read(rp)
    ptr_write(wp, 99)

  let hdr = PacketHeader{magic: [75, 79, 82, 82], flags: 1, len: 4}
  let c_abs = abs(-7)
  println("first={first} updated={buf[0]} hdr_bytes={size_of<PacketHeader>()} abs={c_abs} len={hdr.len}")
```

---

## 7. Parallel Compute & `[float; 4]` SIMD Vector Math

Combines `@parallel` range loops, `par_map`, `cpu_count()`, and `[float; 4]` elementwise vector arithmetic (`+`, `-`, `*`, `/`, scalar `*`) for multi-core numeric workloads. See [`examples/matmul/main.kr`](../examples/matmul/main.kr) for a 134-line generic rectangular multi-threaded matrix multiply hitting ~30 GFLOP/s with zero manual unrolling.

```korr
fn dot4(a r [float; 4], b r [float; 4]) float
  let p = a * b
  p[0] + p[1] + p[2] + p[3]

fn axpy_chunks(xs r Vec<[float; 4]>, alpha r float, bias r [float; 4]) Vec<[float; 4]>
  par_map(xs, |v| alpha * v + bias)

fn main()
  let lanes = [[1.0, 2.0, 3.0, 4.0], [2.0, 3.0, 4.0, 5.0]]
  let scaled = axpy_chunks(lanes, 2.0, [0.5, 0.5, 0.5, 0.5])
  let total = AtomicInt::new(0)
  @parallel
  for i in 0..scaled.len()
    let d = dot4(scaled[i], [1.0, 1.0, 1.0, 1.0]) as int
    let _ = total.fetch_add(d)
  println("cores={cpu_count()} sum={total.load()}")
```

---

## 8. HTTP JSON API Server (`http_serve`)

Builds a multi-threaded HTTP/1.1 JSON service with `http_serve`, `HttpRequest`, `HttpResponse::ok`/`json`/`with_status`, `AtomicInt` request tracking, `flag_*` CLI flags, and `log_*` structured logging (adapted from [`examples/http_api/main.kr`](../examples/http_api/main.kr)).

```korr
fn route(req r HttpRequest, hits r AtomicInt, verbose r bool) HttpResponse
  let n = hits.fetch_add(1) + 1
  let m = req.method()
  let p = req.path()
  if verbose
    log_info("#{n} {m} {p}")
  if m == "GET" && p == "/health"
    let mut obj = Json::obj()
    obj.set("status", Json::str("ok"))
    obj.set("requests", Json::int(n))
    return HttpResponse::json(obj)
  if m == "GET" && p == "/ping"
    return HttpResponse::ok("pong")
  log_warn("404 {m} {p}")
  HttpResponse::with_status(404, "not found")

fn main() int!Error
  let host = flag_str("host", "127.0.0.1")
  let port = flag_int("port", 8080)
  let verbose = flag_bool("verbose")
  let hits = AtomicInt::new(0)
  let addr = "{host}:{port}"
  log_info("listening on http://{addr}")
  http_serve(addr, |req| route(req, hits, verbose))?
  Ok(0)
```

---

## 9. Subprocesses (`spawn_process` & `Child`)

Spawns an external process with piped stdin/stdout via `spawn_process`, writes input with `.stdin_write`, reads captured output with `.stdout_read`, and collects the exit code with `.wait()`.

```korr
fn run_filter(input r String) String!Error
  let child = spawn_process("cat", [])?
  let pid = child.pid()
  let _ = child.stdin_write(input)?
  let out = child.stdout_read()?
  let code = child.wait()?
  if code != 0
    return Err("pid {pid} exited with {code}")
  Ok(out.trim())

fn main() int!Error
  let result = run_filter("hello from korr\n")?
  println("subprocess -> {result}")
  Ok(0)
```
