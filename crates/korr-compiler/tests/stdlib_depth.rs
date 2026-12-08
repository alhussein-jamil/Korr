use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use korr_compiler::{diagnostics_json, emit_rust, jit_tests};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn ok(src: &str) {
    let json = diagnostics_json(src);
    assert_eq!(json, r#"{"errors":[]}"#, "{json}\n{src}");
}

fn err_contains(src: &str, code: &str, needle: &str) {
    let json = diagnostics_json(src);
    assert!(json.contains(code), "expected {code} in {json}\n{src}");
    assert!(
        json.contains(needle),
        "expected {needle:?} in {json}\n{src}"
    );
}

fn compile_tier2(name: &str, src: &str) -> (PathBuf, PathBuf, String) {
    ok(src);
    let rs = emit_rust(src).unwrap_or_else(|e| panic!("{name} emit failed: {e}"));
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir: PathBuf = std::env::temp_dir().join(format!("korr_depth_{name}_{id}"));
    fs::create_dir_all(&dir).expect("mkdir");
    let rs_path = dir.join("main.rs");
    let bin_path = dir.join("main_bin");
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
    (dir, bin_path, rs)
}

fn run_tier2(name: &str, src: &str) -> (String, String) {
    let (dir, bin_path, rs) = compile_tier2(name, src);
    let run = Command::new(&bin_path).output().expect("run main_bin");
    let _ = fs::remove_dir_all(&dir);
    assert!(
        run.status.success(),
        "{name} execution failed\n--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    (String::from_utf8_lossy(&run.stdout).into_owned(), rs)
}

#[test]
fn udp_socket_roundtrip_and_tcp_timeouts() {
    let src = r#"
fn hold_conn(ln own TcpListener) int
  let conn = ln.accept()
  sleep_ms(120)
  let _ = conn
  0

fn main() int!Error
  // Live UDP loopback round-trip
  let srv = udp_bind("127.0.0.1:0")?
  let srv_addr = srv.local_addr()?
  assert(srv_addr.len() > 0)

  let cli = udp_bind("127.0.0.1:0")?
  let cli_addr = cli.local_addr()?
  let sent = cli.send_to("hello udp", srv_addr)?
  assert_eq(sent, 9)

  let (payload, peer) = srv.recv_from()?
  assert_eq(payload, "hello udp")
  assert_eq(peer, cli_addr)

  let reply_sent = srv.send_to("ack", peer)?
  assert_eq(reply_sent, 3)
  let (reply, from_srv) = cli.recv_from()?
  assert_eq(reply, "ack")
  assert_eq(from_srv, srv_addr)

  // TCP read/write timeouts
  let ln = tcp_listen("127.0.0.1:0")?
  let tcp_addr = ln.local_addr()?
  let hold = spawn(move || hold_conn(ln))

  let stream = tcp_connect(tcp_addr)?
  let _ = stream.set_write_timeout(500)?
  let _ = stream.set_read_timeout(20)?
  let timed_out = stream.read_line()
  assert(timed_out.is_err())
  let _ = stream.set_read_timeout(0)?
  let _ = hold.join()

  print("net_depth_ok")
  Ok(0)
"#;
    let (out, rs) = run_tier2("udp_tcp_timeouts", src);
    assert_eq!(out.trim(), "net_depth_ok");
    assert!(rs.contains("pub struct KorrUdpSocket"), "{rs}");
    assert!(rs.contains("korr_udp_bind"), "{rs}");
    assert!(rs.contains("set_read_timeout"), "{rs}");
    assert!(rs.contains("set_write_timeout"), "{rs}");
}

#[test]
fn filesystem_os_and_stdin_read_all() {
    let src = r#"
fn main() int!Error
  let base = path_join(temp_dir(), "korr_depth_fs_test")
  if exists(base)
    let _ = remove_dir_all(base)?
  let sub = path_join(path_join(base, "nested"), "deep")
  let _ = mkdir(sub)?

  let f1 = path_join(base, "alpha.txt")
  let f2 = path_join(sub, "beta.txt")
  let _ = write_string(f1, "one")?
  let _ = write_string(f2, "two")?

  assert(is_dir(base))
  assert(is_dir(sub))
  assert(!is_file(base))
  assert(is_file(f1))
  assert(is_file(f2))
  assert(!is_file(path_join(base, "missing.txt")))
  assert(!is_dir(f1))

  let walked = walk_dir(base)?
  assert_eq(walked.len(), 2)
  assert_eq(walked[0], f1)
  assert_eq(walked[1], f2)

  let _ = remove_dir_all(base)?
  assert(!exists(base))

  env_set("KORR_DEPTH_ENV_KEY", "depth_val")
  let vars = env_vars()
  assert_eq(vars.get("KORR_DEPTH_ENV_KEY") ?? "", "depth_val")

  print("fs_os_ok")
  Ok(0)
"#;
    let (out, _) = run_tier2("fs_os", src);
    assert_eq!(out.trim(), "fs_os_ok");

    let stdin_src = r#"
fn main() int!Error
  let text = stdin_read_all()?
  print(text.trim())
  Ok(0)
"#;
    let (dir, bin_path, _) = compile_tier2("stdin_all", stdin_src);
    let mut child = Command::new(&bin_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn stdin_all");
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(b"line1\nline2\n")
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait stdin_all");
    let _ = fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "stdin_all failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "line1\nline2");
}

#[test]
fn collections_and_math_methods() {
    let src = r#"
fn approx(a r float, b r float) bool
  (a - b).abs() < 0.000001

fn main()
  // Vec.dedup
  let mut nums = [1, 1, 2, 2, 2, 3, 1, 1]
  nums.dedup()
  assert_eq(nums, [1, 2, 3, 1])

  let mut strs = ["a", "a", "b", "c", "c"]
  strs.dedup()
  assert_eq(strs, ["a", "b", "c"])

  // Vec.retain
  let mut evens = [1, 2, 3, 4, 5, 6]
  evens.retain(|x| x % 2 == 0)
  assert_eq(evens, [2, 4, 6])

  let mut words = ["hi", "hello", "go", "rust"]
  words.retain(|w| w.len() > 2)
  assert_eq(words, ["hello", "rust"])

  // Vec.chunk
  let src_v = [10, 20, 30, 40, 50]
  let chunks = src_v.chunk(2)
  assert_eq(chunks.len(), 3)
  assert_eq(chunks[0], [10, 20])
  assert_eq(chunks[1], [30, 40])
  assert_eq(chunks[2], [50])
  let clamped_chunks = src_v.chunk(0)
  assert_eq(clamped_chunks.len(), 5)
  let empty_v = Vec<int>::new()
  assert_eq(empty_v.chunk(3).len(), 0)

  // HashMap.get_or_insert (including inference on HashMap::new())
  let mut counts = HashMap::new()
  let v1 = counts.get_or_insert("apples", 3)
  assert_eq(v1, 3)
  let v2 = counts.get_or_insert("apples", 99)
  assert_eq(v2, 3)
  assert_eq(counts.get("apples") ?? 0, 3)

  // Float math
  assert(approx(0.0.sin(), 0.0))
  assert(approx(0.0.cos(), 1.0))
  assert(approx(0.0.tan(), 0.0))
  assert(approx(1.0.log(), 0.0))
  assert(approx(0.0.exp(), 1.0))
  assert(approx(1.0.exp().log(), 1.0))
  assert(approx(5.5.clamp(0.0, 3.0), 3.0))
  assert(approx((-2.5).clamp(0.0, 3.0), 0.0))
  assert(approx(1.5.clamp(0.0, 3.0), 1.5))

  // Integer clamp (literals and variables)
  assert_eq(5.clamp(1, 3), 3)
  assert_eq((-5).clamp(0, 10), 0)
  let n = 4
  assert_eq(n.clamp(0, 10), 4)
  let big long = 100
  let lo long = 10
  let hi long = 50
  assert_eq(big.clamp(lo, hi), hi)

  print("coll_math_ok")
"#;
    let (out, _) = run_tier2("coll_math", src);
    assert_eq!(out.trim(), "coll_math_ok");
}

#[test]
fn assert_eq_rich_failure_diff_and_type_checks() {
    let fail_src = r#"
fn main()
  assert_eq(10, 20)
"#;
    let (dir, bin_path, _) = compile_tier2("assert_diff", fail_src);
    let out = Command::new(&bin_path).output().expect("run assert_diff");
    let _ = fs::remove_dir_all(&dir);
    assert!(!out.status.success(), "expected failure");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("left")
            && stderr.contains("10")
            && stderr.contains("right")
            && stderr.contains("20"),
        "expected rich assert_eq diff, got:\n{stderr}"
    );

    // Mutation & type errors
    let immut_dedup = "\
fn bad()
  let v = [1, 1]
  v.dedup()
";
    err_contains(immut_dedup, "E_", "mut");

    let immut_retain = "\
fn bad()
  let v = [1, 2]
  v.retain(|x| x > 0)
";
    err_contains(immut_retain, "E_", "mut");

    let immut_map = "\
fn bad()
  let m = {\"a\": 1}
  let _ = m.get_or_insert(\"b\", 2)
";
    err_contains(immut_map, "E_", "mut");

    let bad_dedup_struct = "\
struct Item
  x int
fn bad()
  let mut v = [Item{x: 1}]
  v.dedup()
";
    err_contains(
        bad_dedup_struct,
        "E_TYPE",
        "dedup needs a primitive element",
    );
}

#[test]
fn new_builtins_fall_back_from_jit() {
    let samples = [
        "@test\nfn t()\n  let _ = udp_bind(\"127.0.0.1:0\")\n  assert(true)\n",
        "@test\nfn t()\n  let _ = walk_dir(\".\")\n  assert(true)\n",
        "@test\nfn t()\n  assert(temp_dir().len() > 0)\n",
        "@test\nfn t()\n  assert(is_dir(\".\"))\n",
        "@test\nfn t()\n  assert(!is_file(\".\"))\n",
        "@test\nfn t()\n  let _ = remove_dir_all(\"/tmp/__korr_no_such_dir__\")\n  assert(true)\n",
        "@test\nfn t()\n  let _ = stdin_read_all()\n  assert(true)\n",
        "@test\nfn t()\n  let _ = env_vars()\n  assert(true)\n",
        "@test\nfn t()\n  let mut v = [1, 1, 2]\n  v.dedup()\n  assert(v.len() == 2)\n",
        "@test\nfn t()\n  let mut v = [1, 2, 3]\n  v.retain(|x| x > 1)\n  assert(v.len() == 2)\n",
        "@test\nfn t()\n  let v = [1, 2, 3]\n  let c = v.chunk(2)\n  assert(c.len() == 2)\n",
        "@test\nfn t()\n  let mut m = HashMap<String, int>::new()\n  assert(m.get_or_insert(\"k\", 5) == 5)\n",
        "@test\nfn t()\n  assert(0.0.sin() == 0.0)\n",
        "@test\nfn t()\n  assert(5.clamp(1, 3) == 3)\n",
    ];
    for src in samples {
        let err = jit_tests(src).unwrap_err();
        assert_eq!(err, "JIT_FALLBACK", "{src}\n{err}");
    }
}
