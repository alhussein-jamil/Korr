# Korr Standard Library & Prelude Reference

Every item in this reference is available automatically in every `.kr` file — no imports required.

- [Primitive & Built-in Types](#primitive--built-in-types)
- [String Methods](#string-methods)
- [Collections (`Vec<T>`, `[T; N]`, `HashMap<K, V>`, `HashSet<T>`)](#collections)
- [Option, Result (`T!E`), and Error Unions](#option-result-te-and-error-unions)
- [Iterators (`Iter<T>`)](#iterators-itert)
- [Numerics (`int`, `long`, `uint`, `ulong`, `byte`, `float`)](#numerics)
- [JSON (`Json`)](#json)
- [Networking & HTTP (`TcpListener`, `TcpStream`, `UdpSocket`, `HttpResponse`)](#networking--http)
- [Concurrency & `select`](#concurrency--select)
- [Filesystem, Paths & OS](#filesystem-paths--os)
- [Crypto, Encoding, Time & Random](#crypto-encoding-time--random)
- [Regex, Glob, CLI & Low-Level Systems](#regex-glob-cli--low-level-systems)

---

## Primitive & Built-in Types

| Korr Type | Rust Lowering | Notes |
|---|---|---|
| `bool` | `bool` | `true`, `false` (`Copy`) |
| `byte` | `u8` | unsigned 8-bit integer (`Copy`) |
| `int` | `i32` | signed 32-bit integer (`Copy`) |
| `long` | `i64` | signed 64-bit integer (`Copy`) |
| `uint` | `u32` | unsigned 32-bit integer (`Copy`) |
| `ulong` | `u64` | unsigned 64-bit integer (`Copy`) |
| `float` | `f64` | IEEE-754 64-bit float (`Copy`) |
| `String` | `String` / `&str` | `r String` lowers zero-copy to `&str` |
| `[T; N]` | `[T; N]` | fixed-size stack array (`[val; N]` repeat literal, elementwise `+ - * /` & scalar `*`) |
| `(A, B, ...)` | `(A, B, ...)` | tuples with 2+ elements |
| `fn(T, ...) R` | `fn(T, ...) -> R` | function type |
| `dyn Trait` | `dyn Trait` | dynamic trait object |
| `*const T` / `*mut T` | `*const T` / `*mut T` | raw pointers (`ptr_read`/`ptr_write` require `unsafe`) |
| `Vec<T>` | `Vec<T>` / `&[T]` | `r Vec<T>` lowers zero-copy to `&[T]` |
| `HashMap<K, V>` | `HashMap<K, V>` | `{"k": v}` infers `HashMap<String, V>` |
| `HashSet<T>` | `HashSet<T>` | `HashSet::new()` |
| `Option<T>` | `Option<T>` | `Some(v)`, `None`, supports `??` |
| `T!E` / `Result<T, E>` | `Result<T, E>` | `Ok(v)`, `Err(e)`, supports `?` and `??`; `Error` = `String` |
| `T!(E1 \| E2 \| ...)` | generated enum | typed error union; `?` auto-lifts constituent errors |
| `Json` | `KorrJson` | dynamic JSON value (`Json::obj()`, `Json::arr()`, ...) |
| `HttpRequest` | `KorrHttpRequest` | incoming HTTP request passed to `http_serve` handlers |
| `Child` | `KorrChild` | spawned subprocess handle returned by `spawn_process` |
| `Mutex<T>` | `KorrMutex<T>` | thread-safe shared mutable wrapper (`Mutex::new(v)`) |
| `AtomicInt` | `KorrAtomicInt` | thread-safe atomic `int` counter (`AtomicInt::new(n)`) |

---

## String Methods

| Method | Signature | Description |
|---|---|---|
| `len` | `len() int` | Byte length |
| `is_empty` | `is_empty() bool` | True if length is 0 |
| `is_digit` | `is_digit() bool` | True if non-empty and all ASCII digits |
| `is_alpha` | `is_alpha() bool` | True if non-empty and all alphabetic |
| `trim` | `trim() String` | Trim leading/trailing whitespace |
| `split` | `split(sep r String) Vec<String>` | Split on separator |
| `lines` | `lines() Vec<String>` | Split into lines |
| `chars` | `chars() Vec<String>` | Split into single-character strings |
| `bytes` | `bytes() Vec<byte>` | Raw UTF-8 bytes |
| `slice` | `slice(start r int, end r int) String` | Substring slice |
| `index_of` | `index_of(sub r String) Option<int>` | First byte index of substring |
| `repeat` | `repeat(n r int) String` | Repeat string `n` times |
| `contains` | `contains(sub r String) bool` | True if substring exists |
| `starts_with` | `starts_with(prefix r String) bool` | Prefix check |
| `ends_with` | `ends_with(suffix r String) bool` | Suffix check |
| `replace` | `replace(from r String, to r String) String` | Replace all occurrences |
| `to_upper` | `to_upper() String` | Uppercase copy |
| `to_lower` | `to_lower() String` | Lowercase copy |
| `parse_int` | `parse_int() int!Error` | Parse as `int` |
| `parse_float` | `parse_float() float!Error` | Parse as `float` |
| `push_str` | `push_str(s r String)` | Append in place (requires `mut` / `w`) |

---

## Collections

### `Vec<T>`

Construct with `[a, b, c]` or `Vec::new()`.

| Method | Signature | Description |
|---|---|---|
| `push` | `push(val own T)` | Append element |
| `pop` | `pop() Option<T>` | Remove and return last element |
| `len` | `len() int` | Element count |
| `is_empty` | `is_empty() bool` | True if empty |
| `get` | `get(i r int) Option<T>` | Bounds-checked element lookup |
| `first` / `last` | `first() Option<T>`, `last() Option<T>` | First or last element |
| `insert` | `insert(i r int, val own T)` | Insert at index |
| `remove` | `remove(i r int) T` | Remove and return element at index |
| `clear` | `clear()` | Remove all elements |
| `contains` | `contains(val r T) bool` | Membership check |
| `slice` | `slice(start r int, end r int) Vec<T>` | Sub-slice copy |
| `sort` | `sort()` | Sort ascending |
| `sort_by` | `sort_by(cmp fn(T, T) int)` | Custom comparator (`< 0`, `0`, `> 0`) |
| `reverse` | `reverse()` | Reverse in place |
| `extend` | `extend(other r Vec<T>)` | Append all elements from `other` |
| `join` | `join(sep r String) String` | Join elements (on `Vec<String>`) |
| `dedup` | `dedup()` | Remove consecutive duplicates |
| `retain` | `retain(pred fn(T) bool)` | Keep only matching elements |
| `chunk` | `chunk(size r int) Vec<Vec<T>>` | Partition into chunks (size clamped >= 1) |
| `iter` | `iter() Iter<T>` | Create iterator |
| `as_ptr` / `as_mut_ptr` | `*const T` / `*mut T` | Raw pointer to backing buffer |

### Fixed Arrays `[T; N]`

Numeric fixed arrays support elementwise `+`, `-`, `*`, `/`, compound assignment (`+=`, `-=`, `*=`, `/=`), and scalar multiplication (`a * vec` / `vec * a`), lowering cleanly to auto-vectorizable fixed-lane Rust loops.

| Method | Signature | Description |
|---|---|---|
| `len` | `len() int` | Compile-time length `N` |
| `as_ptr` / `as_mut_ptr` | `*const T` / `*mut T` | Raw pointer to stack buffer |

### `HashMap<K, V>`

Construct with `{"k": v}` or `HashMap::new()`. Helper `keys(map)` also returns `Vec<String>`.

| Method | Signature | Description |
|---|---|---|
| `get` | `get(k r K) Option<V>` | Lookup cloned value |
| `insert` | `insert(k own K, v own V)` | Insert or overwrite entry |
| `remove` | `remove(k r K) Option<V>` | Remove entry |
| `contains_key` | `contains_key(k r K) bool` | Key existence check |
| `len` | `len() int` | Number of entries |
| `keys` | `keys() Vec<K>` | All keys |
| `values` | `values() Vec<V>` | All values |
| `get_or_insert` | `get_or_insert(k own K, default own V) V` | Return existing or insert default |

### `HashSet<T>`

Construct with `HashSet::new()`.

| Method | Signature | Description |
|---|---|---|
| `insert` | `insert(v own T) bool` | Insert element (`true` if newly inserted) |
| `remove` | `remove(v r T) bool` | Remove element |
| `contains` | `contains(v r T) bool` | Membership check |
| `len` / `is_empty` | `len() int`, `is_empty() bool` | Size queries |
| `iter` | `iter() Iter<T>` | Iterate elements |

---

## Option, Result (`T!E`), and Error Unions

- `Option<T>`: `Some(v)`, `None`, `.unwrap_or(default)`, `.is_some()`, `.is_none()`, `.ok_or(err)` (`T!E`).
- `T!E` / `Result<T, E>`: `Ok(v)`, `Err(e)`, `.unwrap_or(default)`, `.map_err(f)`, `.is_ok()`, `.is_err()`.
- `expr ?? fallback` — lazy nil/error coalescing for both `Option<T>` and `T!E`.
- `expr?` — propagates `Err`, auto-lifts constituent errors or sub-unions into `T!(E1 | E2 | ...)`, and auto-coerces any `U!E` into `T!Error`.

---

## Iterators (`Iter<T>`)

Created via `.iter()` on `Vec<T>` or `HashSet<T>`.

| Method | Description |
|---|---|
| `map(f)` | Transform each element |
| `filter(pred)` | Keep elements matching predicate |
| `enumerate()` | Yield `(int, T)` index-value pairs |
| `zip(other)` | Pair elements with `other` |
| `rev()` | Reverse iterator order |
| `fold(init, f)` | Reduce with accumulator `f(acc, x)` |
| `sum()` | Sum numeric elements |
| `count()` | Count elements |
| `any(pred)` / `all(pred)` | Short-circuit boolean checks |
| `collect()` | Materialize into `Vec<T>` |

---

## Numerics

- **All integer & float types** (`int`, `long`, `uint`, `ulong`, `byte`, `float`): `.abs()`, `.min(other)`, `.max(other)`, `.pow(exp)`, `.clamp(lo, hi)`.
- **`float` only**: `.sqrt()`, `.floor()`, `.ceil()`, `.round()`, `.sin()`, `.cos()`, `.tan()`, `.log()`, `.exp()`.

---

## JSON

Constructors: `Json::obj()`, `Json::arr()`, `Json::str(s)`, `Json::int(n)`, `Json::float(f)`, `Json::bool(b)`, `Json::null()`.

| Function / Method | Signature | Description |
|---|---|---|
| `json_parse` | `fn json_parse(text r String) Json!Error` | Parse JSON text |
| `json_stringify` | `fn json_stringify(value r Json) String` | Serialize JSON to string |
| `get` | `get(key r String) Json` | Object field lookup (`null` if missing) |
| `at` | `at(index r int) Json` | Array index lookup |
| `set` | `set(key r String, val own Json)` | Mutate object field |
| `push` | `push(val own Json)` | Append to JSON array |
| `as_str` / `as_int` / `as_float` / `as_bool` | `String` / `int` / `float` / `bool` | Extract typed value |
| `is_null` / `len` | `bool` / `int` | Null check / array or object length |

---

## Networking & HTTP

### Top-level functions

| Function | Signature | Description |
|---|---|---|
| `tcp_listen` | `fn tcp_listen(addr r String) TcpListener!Error` | Bind TCP listener |
| `tcp_connect` | `fn tcp_connect(addr r String) TcpStream!Error` | Connect to TCP endpoint |
| `udp_bind` | `fn udp_bind(addr r String) UdpSocket!Error` | Bind UDP socket |
| `http_get` | `fn http_get(url r String) String!Error` | HTTP GET body |
| `http_post` | `fn http_post(url r String, body r String) String!Error` | HTTP POST body |
| `http_request` | `fn http_request(method r String, url r String, body r String, headers r HashMap<String, String>) HttpResponse!Error` | Full HTTP request with custom method & headers |
| `http_serve` | `fn http_serve(addr r String, handler fn(HttpRequest) HttpResponse) int!Error` | Multi-threaded HTTP/1.1 server |

`http_serve` closes each connection after one request. It accepts at most 64 active
connections; excess connections close immediately. Requests have a 10-second total
read deadline, 64 KiB header limit, and 8 MiB UTF-8 body limit. Response socket writes
have a 10-second timeout. Headers require CRLF framing. Malformed requests, invalid
or conflicting `Content-Length` values, truncated bodies, and `Transfer-Encoding`
(including chunked requests) close without invoking the handler. Matching duplicate
`Content-Length` values are accepted. TLS and HTTP keep-alive are not implemented;
use a reverse proxy when those features are required. Handler execution itself has
no deadline, so handlers must bound their own work.

### Socket, Request & Response Methods

- **`TcpListener`**: `.accept() TcpStream!Error`, `.local_addr() String!Error`
- **`TcpStream`**: `.write(data r String) int!Error`, `.read_line() String!Error`, `.read_all() String!Error`, `.peer_addr() String!Error`, `.set_read_timeout(ms r int) int!Error`, `.set_write_timeout(ms r int) int!Error`
- **`UdpSocket`**: `.local_addr() String!Error`, `.send_to(data r String, addr r String) int!Error`, `.recv_from() (String, String)!Error` (returns `(payload, peer_addr)`)
- **`HttpRequest`**: `.method() String`, `.path() String`, `.query() String`, `.header(k r String) Option<String>`, `.body() String`
- **`HttpResponse`**: constructors `HttpResponse::ok(body r String)`, `HttpResponse::json(j r Json)`, `HttpResponse::with_status(code r int, body r String)`; methods `.status() int`, `.body() String`, `.header(k r String) Option<String>` (case-insensitive)

---

## Concurrency & `select`

| API | Signature / Syntax | Description |
|---|---|---|
| `spawn` | `fn spawn(f fn() T) Handle<T>` | Spawn OS thread (use `move \|\| ...` to move captures) |
| `Handle<T>.join` | `join() T` | Wait for thread completion and return value |
| `channel` | `fn channel<T>() (Sender<T>, Receiver<T>)` | Unbounded MPSC channel |
| `Sender<T>.send` | `send(val own T) bool` | Send value (`false` if receiver closed) |
| `Receiver<T>.recv` | `recv() Option<T>` | Block until value or channel closed |
| `Receiver<T>.try_recv` | `try_recv() Option<T>` | Non-blocking poll |
| `Receiver<T>.recv_timeout` | `recv_timeout(ms r int) Option<T>` | Wait up to `ms` milliseconds |
| `select` | `select` + `v = rx.recv() => ...` / `timeout(ms) => ...` | Colorless multi-channel wait with optional deadline arm |
| `cpu_count` | `fn cpu_count() int` | Hardware concurrency thread count |
| `par_map` | `fn par_map(xs r Vec<T>, f fn(T) U) Vec<U>` | Data-parallel map across CPU workers |
| `@parallel` | `@parallel` / `@parallel(n)` before `for i in a..b` | Parallelize range loop across `cpu_count()` or `n` threads |
| `Mutex<T>` | `Mutex::new(v own T)` · `.lock_get() T` · `.lock_set(v own T)` · `.clone()` | Thread-safe shared mutable state |
| `AtomicInt` | `AtomicInt::new(n r int)` · `.load() int` · `.store(v r int)` · `.fetch_add(n r int) int` · `.clone()` | Lock-free atomic 32-bit integer |

---

## Filesystem, Paths & OS

| Function | Signature | Description |
|---|---|---|
| `read_string` | `fn read_string(path r String) String!Error` | Read UTF-8 file |
| `write_string` | `fn write_string(path r String, text r String) String!Error` | Write UTF-8 file |
| `read_bytes` | `fn read_bytes(path r String) Vec<byte>!Error` | Read raw bytes |
| `write_bytes` | `fn write_bytes(path r String, bytes r Vec<byte>) String!Error` | Write raw bytes |
| `exists` / `is_file` / `is_dir` | `fn(path r String) bool` | Path metadata checks |
| `list_dir` | `fn list_dir(path r String) Vec<String>!Error` | Direct directory entries |
| `walk_dir` | `fn walk_dir(path r String) Vec<String>!Error` | Recursive file walk |
| `mkdir` | `fn mkdir(path r String) String!Error` | Create directory (recursive) |
| `remove_file` | `fn remove_file(path r String) String!Error` | Delete file |
| `remove_dir_all` | `fn remove_dir_all(path r String) int!Error` | Delete directory tree |
| `copy_file` | `fn copy_file(src r String, dst r String) int!Error` | Copy file (bytes copied) |
| `rename_file` | `fn rename_file(src r String, dst r String) int!Error` | Rename / move file |
| `temp_dir` / `cwd` | `fn() String` | System temp dir / current working dir |
| `path_join` | `fn path_join(a r String, b r String) String` | Join path segments |
| `path_parent` / `path_basename` / `path_ext` | `fn(p r String) String` | Path component helpers |
| `stdin_read_all` | `fn stdin_read_all() String!Error` | Read entire stdin |
| `env` / `env_set` / `env_vars` | `env(k) String`, `env_set(k, v)`, `env_vars() HashMap<String, String>` | Environment variables |
| `exec` | `fn exec(cmd r String, args r Vec<String>) String!Error` | Run subprocess; non-zero exit returns `Err(stderr)` |
| `spawn_process` | `fn spawn_process(cmd r String, args r Vec<String>) Child!Error` | Spawn subprocess with piped stdin/stdout |
| `Child` | `.pid() int`, `.wait() int!Error`, `.kill() int!Error`, `.stdout_read() String!Error`, `.stdin_write(s r String) int!Error` | Manage a spawned `Child` process |

---

## Crypto, Encoding, Time & Random

| Function | Signature | Description |
|---|---|---|
| `sha256` | `fn sha256(s r String) String` | Hex-encoded SHA-256 digest |
| `hex_encode` | `fn hex_encode(bs r Vec<byte>) String` | Lowercase hex encoding |
| `base64_encode` | `fn base64_encode(s r String) String` | Base64 encode UTF-8 string |
| `base64_decode` | `fn base64_decode(s r String) String!Error` | Base64 decode to UTF-8 string |
| `time_ms` | `fn time_ms() int` | Monotonic / epoch milliseconds |
| `now_iso` | `fn now_iso() String` | Current UTC ISO-8601 timestamp |
| `sleep_ms` | `fn sleep_ms(ms r int)` | Sleep current thread |
| `rand_int` | `fn rand_int(min r int, max r int) int` | Pseudo-random integer in `[min, max]` |

---

## Regex, Glob, CLI & Low-Level Systems

| Function | Signature | Description |
|---|---|---|
| `glob_match` | `fn glob_match(pat r String, text r String) bool` | Wildcard (`*`, `?`) glob match |
| `regex_find` | `fn regex_find(pat r String, text r String) Option<String>` | First regex match in `text` |
| `print` / `println` / `eprintln` | `fn(values...)` | Console output (stdout / stderr) |
| `read_line` | `fn read_line() String` | Read single line from stdin |
| `arg` / `args` | `arg(i r int) String`, `args() Vec<String>` | CLI arguments |
| `flag_str` / `flag_int` / `flag_bool` | `flag_str(name, def) String`, `flag_int(name, def) int`, `flag_bool(name) bool` | Parse `--name val` / `--name=val` / `--name` CLI flags |
| `log_info` / `log_warn` / `log_err` | `fn(msg r String)` | Structured timestamped logging (`[INFO]`/`[WARN]`/`[ERR]`) to stderr |
| `to_string` | `fn to_string(value) String` | Convert value to `String` |
| `words` | `fn words(text r String) Vec<String>` | Split on whitespace |
| `keys` | `fn keys(map) Vec<String>` | Keys of a `HashMap` |
| `assert` / `assert_eq` | `assert(cond r bool)`, `assert_eq(left r T, right r T)` | Runtime / `@test` assertions |
| `exit` | `fn exit(code r int)` | Exit process with status code |
| `bit_and` / `bit_or` / `bit_not` | `bit_and(a, b)`, `bit_or(a, b)`, `bit_not(a)` | Bitwise operations (`<<`, `>>`, `^` are operators) |
| `size_of<T>` | `fn size_of<T>() int` | Compile-time byte size of type `T` |
| `ptr_read` / `ptr_write` | `ptr_read(p *const T) T`, `ptr_write(p *mut T, v T)` | Raw pointer read/write (must be inside `unsafe`) |
