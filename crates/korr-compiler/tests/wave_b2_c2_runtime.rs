use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use korr_compiler::{diagnostics_json, emit_rust, IdeSession};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn ok(src: &str) {
    let json = diagnostics_json(src);
    assert_eq!(json, r#"{"errors":[]}"#, "{json}\n{src}");
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("korr_b2c2_{name}_{id}"));
        fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn compile_korr_bin(dir: &TempDir, name: &str, src: &str) -> PathBuf {
    ok(src);
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let rs_path = dir.0.join(format!("{name}.rs"));
    let mut bin_path = dir.0.join(name);
    if !std::env::consts::EXE_EXTENSION.is_empty() {
        bin_path.set_extension(std::env::consts::EXE_EXTENSION);
    }
    fs::write(&rs_path, &rs).expect("write rs");
    let compile = Command::new("rustc")
        .args(["--edition", "2021"])
        .arg(&rs_path)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .expect("rustc");
    assert!(
        compile.status.success(),
        "{name} rustc failed\n--- rust ---\n{rs}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    bin_path
}

fn run_bin(bin: &PathBuf, args: &[&str]) -> Output {
    let out = Command::new(bin).args(args).output().expect("run bin");
    assert!(
        out.status.success(),
        "{} failed\n--- stdout ---\n{}\n--- stderr ---\n{}",
        bin.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn escape_korr_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[test]
fn mutex_and_atomic_shared_across_spawn_and_parallel() {
    let dir = TempDir::new("mutex_atomic");
    let src = "\
struct Boxed
  label String
  count int

fn bump_atomic(c own AtomicInt, n r int) int
  for _i in 0..n
    let _ = c.fetch_add(1)
  0

fn set_mutex_i(m own Mutex<int>, v r int) int
  m.lock_set(v)
  0

fn inc_mutex_i(m own Mutex<int>) int
  let v = m.lock_get()
  m.lock_set(v + 1)
  0

fn set_mutex_box(m own Mutex<Boxed>, b own Boxed) int
  m.lock_set(b)
  0

fn main() int!Error
  let counter = AtomicInt::new(10)
  let prev = counter.fetch_add(5)
  assert_eq(prev, 10)
  assert_eq(counter.load(), 15)
  counter.store(0)
  assert_eq(counter.load(), 0)

  let c1 = counter.clone()
  let c2 = counter.clone()
  let c3 = counter.clone()
  let c4 = counter.clone()
  let h1 = spawn(move || bump_atomic(c1, 100))
  let h2 = spawn(move || bump_atomic(c2, 100))
  let h3 = spawn(move || bump_atomic(c3, 100))
  let h4 = spawn(move || bump_atomic(c4, 100))
  let _ = h1.join()
  let _ = h2.join()
  let _ = h3.join()
  let _ = h4.join()
  assert_eq(counter.load(), 400)

  @parallel(4)
  for _i in 0..50
    let _ = counter.fetch_add(1)
  assert_eq(counter.load(), 450)

  let _ = par_map([1, 2, 3, 4], |x| counter.fetch_add(x))
  assert_eq(counter.load(), 460)

  let mtx = Mutex::new(1)
  let m1 = mtx.clone()
  let m2 = mtx.clone()
  let hm1 = spawn(move || set_mutex_i(m1, 41))
  let _ = hm1.join()
  assert_eq(mtx.lock_get(), 41)
  let hm2 = spawn(move || inc_mutex_i(m2))
  let _ = hm2.join()
  assert_eq(mtx.lock_get(), 42)

  let sb = Mutex<Boxed>::new(Boxed{label: \"init\", count: 1})
  let sb1 = sb.clone()
  let hs = spawn(move || set_mutex_box(sb1, Boxed{label: \"done\", count: 9}))
  let _ = hs.join()
  let got = sb.lock_get()
  assert_eq(got.label, \"done\")
  assert_eq(got.count, 9)
  println(\"ok\")
  Ok(0)
";
    let bin = compile_korr_bin(&dir, "mutex_atomic", src);
    let out = run_bin(&bin, &[]);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok");
}

#[test]
fn spawn_process_stdio_wait_and_kill() {
    let dir = TempDir::new("spawn_proc");
    let helper_src = "\
fn main() int!Error
  let mode = flag_str(\"mode\", \"echo\")
  if mode == \"sleep\"
    sleep_ms(10000)
    return Ok(0)
  let input = stdin_read_all()?
  print(\"got:{input}\")
  exit(7)
  Ok(0)
";
    let helper_bin = compile_korr_bin(&dir, "child_helper", helper_src);
    let helper_esc = escape_korr_str(&helper_bin.to_string_lossy());

    let expect_kill_signal = if cfg!(unix) { -1 } else { 1 };
    let parent_src = format!(
        "\
fn main() int!Error
  let helper = \"{helper_esc}\"
  let echo_proc = spawn_process(helper, [\"--mode=echo\"])?
  assert(echo_proc.pid() > 0)
  let written = echo_proc.stdin_write(\"hello child\")?
  assert_eq(written, 11)
  let stdout = echo_proc.stdout_read()?
  assert_eq(stdout.trim(), \"got:hello child\")
  let code = echo_proc.wait()?
  assert_eq(code, 7)

  let sleep_proc = spawn_process(helper, [\"--mode\", \"sleep\"])?
  assert(sleep_proc.pid() > 0)
  sleep_ms(30)
  let _ = sleep_proc.kill()?
  let kill_code = sleep_proc.wait()?
  if {expect_kill_signal} == -1
    assert_eq(kill_code, -1)
  else
    assert(kill_code != 0)
  println(\"proc-ok\")
  Ok(0)
"
    );
    let parent_bin = compile_korr_bin(&dir, "parent_proc", &parent_src);
    let out = run_bin(&parent_bin, &[]);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "proc-ok");
}

#[test]
fn http_serve_handles_routes_headers_queries_post_and_bad_clients() {
    let dir = TempDir::new("http_serve");
    let probe = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral");
    let addr = probe.local_addr().expect("local_addr").to_string();
    drop(probe);

    let src = "\
fn handle_req(req r HttpRequest) HttpResponse
  let m = req.method()
  let p = req.path()
  let q = req.query()
  if m == \"GET\" && p == \"/hello\"
    let tag = req.header(\"X-Custom-Tag\").unwrap_or(\"none\")
    return HttpResponse::ok(\"hi:{q}:{tag}\")
  if m == \"POST\" && p == \"/json\"
    let mut obj = Json::obj()
    obj.set(\"method\", Json::str(m))
    obj.set(\"body\", Json::str(req.body()))
    return HttpResponse::json(obj)
  HttpResponse::with_status(404, \"missing:{p}\")

fn main() int!Error
  let addr = flag_str(\"addr\", \"127.0.0.1:0\")
  let srv_addr = \"{addr}\"
  let _srv = spawn(move || http_serve(srv_addr, handle_req))

  let mut ready = false
  for _i in 0..80
    match tcp_connect(addr)
      Ok(_) =>
        ready = true
        break
      Err(_) => sleep_ms(10)
  assert(ready)

  // Send an abrupt empty TCP connection to ensure server recovers cleanly.
  let bad = tcp_connect(addr)?
  let _ = bad.write(\"GARBAGE\")?

  let mut hdrs = HashMap<String, String>::new()
  hdrs.insert(\"x-custom-tag\", \"wave-c2\")
  let r1 = http_request(\"GET\", \"http://{addr}/hello?name=korr&v=2\", \"\", hdrs)?
  assert_eq(r1.status(), 200)
  assert_eq(r1.body(), \"hi:name=korr&v=2:wave-c2\")
  assert_eq(r1.header(\"content-type\").unwrap_or(\"\"), \"text/plain\")

  let post_body = http_post(\"http://{addr}/json\", \"payload\")?
  let parsed = json_parse(post_body)?
  assert_eq(parsed.get(\"method\").as_str(), \"POST\")
  assert_eq(parsed.get(\"body\").as_str(), \"payload\")

  let empty_hdrs = HashMap<String, String>::new()
  let r_json = http_request(\"POST\", \"http://{addr}/json\", \"abc\", empty_hdrs)?
  assert_eq(r_json.status(), 200)
  assert_eq(r_json.header(\"Content-Type\").unwrap_or(\"\"), \"application/json\")

  let r404 = http_request(\"GET\", \"http://{addr}/nope\", \"\", HashMap<String, String>::new())?
  assert_eq(r404.status(), 404)
  assert_eq(r404.body(), \"missing:/nope\")

  let get_body = http_get(\"http://{addr}/hello?ping=1\")?
  assert_eq(get_body, \"hi:ping=1:none\")

  println(\"http-ok\")
  Ok(0)
";
    let bin = compile_korr_bin(&dir, "http_srv_test", src);
    let out = run_bin(&bin, &["--addr", &addr]);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "http-ok");
}

#[test]
fn cli_flags_and_structured_logging() {
    let dir = TempDir::new("flags_logs");
    let src = "\
fn main() int!Error
  let host = flag_str(\"host\", \"localhost\")
  let mode = flag_str(\"mode\", \"dev\")
  let missing_s = flag_str(\"missing\", \"fallback\")
  let port = flag_int(\"port\", 3000)
  let workers = flag_int(\"workers\", 4)
  let missing_i = flag_int(\"nope\", 99)
  let bad_i = flag_int(\"host\", 77)
  let verbose = flag_bool(\"verbose\")
  let quiet = flag_bool(\"quiet\")
  let disabled = flag_bool(\"disabled\")

  assert_eq(host, \"0.0.0.0\")
  assert_eq(mode, \"prod\")
  assert_eq(missing_s, \"fallback\")
  assert_eq(port, 9090)
  assert_eq(workers, 8)
  assert_eq(missing_i, 99)
  assert_eq(bad_i, 77)
  assert(verbose)
  assert(!quiet)
  assert(!disabled)

  log_info(\"server ready\")
  log_warn(\"cache cold\")
  log_err(\"disk full\")
  println(\"flags-ok\")
  Ok(0)
";
    let bin = compile_korr_bin(&dir, "flags_logs_test", src);
    let out = run_bin(
        &bin,
        &[
            "--host",
            "0.0.0.0",
            "--mode=prod",
            "--port",
            "9090",
            "--workers=8",
            "--verbose",
            "--disabled=false",
        ],
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stdout.trim(), "flags-ok");
    assert!(stderr.contains("[INFO] "), "{stderr}");
    assert!(stderr.contains("server ready"), "{stderr}");
    assert!(stderr.contains("[WARN] "), "{stderr}");
    assert!(stderr.contains("cache cold"), "{stderr}");
    assert!(stderr.contains("[ERROR] "), "{stderr}");
    assert!(stderr.contains("disk full"), "{stderr}");
}

#[test]
fn http_api_example_typechecks_and_ide_completions_work() {
    let example_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples/http_api/main.kr");
    let example_src = fs::read_to_string(&example_path).expect("read examples/http_api/main.kr");
    ok(&example_src);

    let req_items = IdeSession::from_source("fn f(r r HttpRequest)\n  r.\n").complete(2, 5);
    for m in ["method", "path", "query", "header", "body"] {
        assert!(
            req_items.iter().any(|i| i.label == m),
            "missing HttpRequest.{m}: {req_items:?}"
        );
    }

    let child_items = IdeSession::from_source("fn f(c r Child)\n  c.\n").complete(2, 5);
    for m in ["pid", "wait", "kill", "stdout_read", "stdin_write"] {
        assert!(
            child_items.iter().any(|i| i.label == m),
            "missing Child.{m}: {child_items:?}"
        );
    }

    let mtx_items = IdeSession::from_source("fn f(m r Mutex<int>)\n  m.\n").complete(2, 5);
    for m in ["lock_get", "lock_set", "clone"] {
        assert!(
            mtx_items.iter().any(|i| i.label == m),
            "missing Mutex.{m}: {mtx_items:?}"
        );
    }

    let atom_items = IdeSession::from_source("fn f(a r AtomicInt)\n  a.\n").complete(2, 5);
    for m in ["load", "store", "fetch_add", "clone"] {
        assert!(
            atom_items.iter().any(|i| i.label == m),
            "missing AtomicInt.{m}: {atom_items:?}"
        );
    }

    let resp_colon = IdeSession::from_source("fn f()\n  HttpResponse::\n").complete(2, 17);
    for ctor in ["ok", "json", "with_status"] {
        assert!(
            resp_colon.iter().any(|i| i.label == ctor),
            "missing HttpResponse::{ctor}: {resp_colon:?}"
        );
    }
}
