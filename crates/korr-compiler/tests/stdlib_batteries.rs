use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use korr_compiler::{diagnostics_json, emit_rust, jit_tests};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn run_tier2(src: &str) -> (String, String) {
    let diag = diagnostics_json(src);
    assert!(
        !diag.contains("\"code\":\"E_"),
        "unexpected compiler diagnostics:\n{diag}\n--- src ---\n{src}"
    );
    let rs = emit_rust(src).expect("emit");
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("korr-stdlib-bat-{}-{id}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let rs_path = dir.join("main.rs");
    let bin = dir.join("prog");
    fs::write(&rs_path, &rs).unwrap();
    let out = Command::new("rustc")
        .args(["--edition", "2021", "-A", "warnings", "-o"])
        .arg(&bin)
        .arg(&rs_path)
        .output()
        .expect("rustc");
    assert!(
        out.status.success(),
        "rustc failed:\n{}\n--- generated ---\n{rs}",
        String::from_utf8_lossy(&out.stderr)
    );
    let run = Command::new(&bin).output().expect("run");
    let _ = fs::remove_dir_all(&dir);
    assert!(
        run.status.success(),
        "binary failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    (String::from_utf8_lossy(&run.stdout).into_owned(), rs)
}

#[test]
fn raw_and_multiline_strings() {
    let src = r#"
fn take_ref(s r String) String
  let r = s.len()
  assert(r > 0)
  "{s}"

fn main()
  let raw1 = r"C:\Users\name\file.txt"
  assert_eq(raw1.len(), 22)
  assert(raw1.contains("\\n"))
  let raw2 = r"no {interp} here \d+"
  assert_eq(raw2, "no {{interp}} here \\d+")

  let single_ml = """hello "world" 'ok'"""
  assert_eq(single_ml, "hello \"world\" 'ok'")

  let name = "Korr"
  let ml = """
line1: "quoted"
line2: {name} {{braces}}
line3: \tindented"""
  let lines = ml.lines()
  assert_eq(lines.len(), 3)
  assert_eq(lines[0], "line1: \"quoted\"")
  assert_eq(lines[1], "line2: Korr {{braces}}")
  assert(lines[2].starts_with("line3: \t"))

  let echoed = take_ref(r"\d+\w+")
  assert_eq(echoed, "\\d+\\w+")

  let unclosed_brace = """hello { world
next line"""
  assert(unclosed_brace.contains("{ world"))
  print("strings_ok")
"#;
    let (out, _) = run_tier2(src);
    assert_eq!(out.trim(), "strings_ok");

    let bad_raw = "fn f() String\n  r\"unterminated\n";
    let diag = diagnostics_json(bad_raw);
    assert!(diag.contains("unterminated string"), "{diag}");

    let bad_ml = "fn f() String\n  \"\"\"\nunterminated\n";
    let diag = diagnostics_json(bad_ml);
    assert!(diag.contains("unterminated string"), "{diag}");
}

#[test]
fn mutable_json_builder_and_roundtrip() {
    let src = r#"
fn make_tag(k r String, v r String) Json
  let mut obj = Json::obj()
  obj.set(k, Json::str(v))
  obj

fn set_num(j w Json, k r String, n r int)
  j.set(k, Json::int(n))

fn main() int!Error
  let mut root = Json::obj()
  set_num(root, "w_num", 99)
  root.set("name", Json::str("korr"))
  root.set("version", Json::int(2))
  root.set("version", Json::int(3))
  root.set("pi", Json::float(3.5))
  root.set("active", Json::bool(true))
  root.set("empty", Json::null())

  let mut items = Json::arr()
  items.push(Json::int(10))
  items.push(Json::str("twenty"))
  items.push(make_tag("tag", "fast"))
  root.set("items", items)

  let encoded = json_stringify(root)
  let parsed = json_parse(encoded)?
  assert_eq(parsed.get("name").as_str(), "korr")
  assert_eq(parsed.get("w_num").as_int(), 99)
  assert_eq(parsed.get("version").as_int(), 3)
  assert(parsed.get("pi").as_float() == 3.5)
  assert(parsed.get("active").as_bool())
  assert(parsed.get("empty").is_null())
  assert_eq(parsed.get("items").len(), 3)
  assert_eq(parsed.get("items").at(0).as_int(), 10)
  assert_eq(parsed.get("items").at(1).as_str(), "twenty")
  assert_eq(parsed.get("items").at(2).get("tag").as_str(), "fast")
  print("json_ok")
  Ok(0)
"#;
    let (out, _) = run_tier2(src);
    assert_eq!(out.trim(), "json_ok");

    // Mutating immutable Json binding must fail borrow check
    let immut_err = "\
fn bad()
  let j = Json::obj()
  j.set(\"a\", Json::int(1))
";
    let diag = diagnostics_json(immut_err);
    assert!(diag.contains("E_"), "{diag}");
}

#[test]
fn http_request_and_response_methods() {
    let src = r#"
fn serve_once(listener own TcpListener) String!Error
  let conn = listener.accept()?
  let raw = conn.read_all()?
  let _ = conn.write("HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nX-Custom-Header: KorrValue\r\nConnection: close\r\n\r\n{\"ok\":true}")?
  Ok(raw)

fn send_put(url r String, body r String, hdrs r HashMap<String, String>) HttpResponse!Error
  http_request("PUT", url, body, hdrs)

fn main() int!Error
  let ln = tcp_listen("127.0.0.1:0")?
  let addr = ln.local_addr()?
  let h = spawn(move || serve_once(ln))

  let mut hdrs = {"X-Auth": "secret-token", "Content-Type": "application/json"}
  let resp = send_put("http://{addr}/items/42?q=1", "{\"x\":1}", hdrs)?
  assert_eq(resp.status(), 201)
  assert_eq(resp.body(), "{\"ok\":true}")
  assert_eq(resp.header("x-custom-header") ?? "", "KorrValue")
  assert_eq(resp.header("X-CUSTOM-HEADER") ?? "", "KorrValue")
  assert_eq(resp.header("Content-Type") ?? "", "application/json")
  assert(resp.header("X-Missing").is_none())

  let req_seen = h.join()?
  assert(req_seen.starts_with("PUT /items/42?q=1 HTTP/1.1"))
  assert(req_seen.contains("X-Auth: secret-token"))
  assert(req_seen.contains("Content-Type: application/json"))
  assert(req_seen.ends_with("{\"x\":1}"))

  let bad = http_request("GET", "ftp://example.com", "", HashMap::new())
  assert(bad.is_err())
  print("http_ok")
  Ok(0)
"#;
    let (out, rs) = run_tier2(src);
    assert_eq!(out.trim(), "http_ok");
    assert!(rs.contains("pub struct KorrHttpResponse"), "{rs}");
    assert!(rs.contains("Command::new(\"curl\")"), "{rs}");
    assert_eq!(jit_tests(src).unwrap_err(), "JIT_FALLBACK");
}

#[test]
fn stdlib_path_fs_env_crypto_encoding_time_rand_and_patterns() {
    let dir = std::env::temp_dir().join(format!("korr-fs-bat-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let dir_str = dir.to_string_lossy().replace('\\', "/");

    let src = format!(
        r#"
fn view_hex(bs r Vec<byte>) String
  hex_encode(bs)

fn test_views(p r String, msg r String)
  assert_eq(path_basename(p), "report.tar.gz")
  assert_eq(path_ext(p), "gz")
  assert_eq(sha256(msg), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
  assert_eq(view_hex("hi".bytes()), "6869")

fn main() int!Error
  // Path helpers
  let joined = path_join("/tmp/korr", "sub/file.txt")
  assert(joined.starts_with("/tmp/korr"))
  assert_eq(path_basename(path_parent(joined)), "sub")
  assert_eq(path_basename(joined), "file.txt")
  assert_eq(path_ext(joined), "txt")
  assert_eq(path_ext("/tmp/noext"), "")
  test_views("/var/log/report.tar.gz", "abc")

  // FS copy_file / rename_file
  let src_p = path_join("{dir_str}", "a.txt")
  let cpy_p = path_join("{dir_str}", "b.txt")
  let ren_p = path_join("{dir_str}", "c.txt")
  let _ = write_string(src_p, "hello fs")?
  let n = copy_file(src_p, cpy_p)?
  assert_eq(n, 8)
  assert_eq(read_string(cpy_p)?, "hello fs")
  let _ = rename_file(cpy_p, ren_p)?
  assert(!exists(cpy_p))
  assert(exists(ren_p))
  assert_eq(read_string(ren_p)?, "hello fs")
  assert(copy_file(path_join("{dir_str}", "missing.txt"), cpy_p).is_err())

  // env_set + env
  env_set("KORR_STDLIB_BAT_KEY", "val_123")
  assert_eq(env("KORR_STDLIB_BAT_KEY") ?? "", "val_123")

  // SHA-256 known vectors
  assert_eq(sha256(""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
  assert_eq(sha256("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
  assert_eq(sha256("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1")

  // hex_encode
  assert_eq(hex_encode("hello".bytes()), "68656c6c6f")
  let empty_bs = Vec<byte>::new()
  assert_eq(hex_encode(empty_bs), "")

  // base64_encode & base64_decode
  assert_eq(base64_encode(""), "")
  assert_eq(base64_encode("f"), "Zg==")
  assert_eq(base64_encode("fo"), "Zm8=")
  assert_eq(base64_encode("foo"), "Zm9v")
  assert_eq(base64_encode("foobar"), "Zm9vYmFy")
  assert_eq(base64_decode("Zm9vYmFy")?, "foobar")
  assert_eq(base64_decode("Zg==")?, "f")
  assert_eq(base64_decode("")?, "")
  assert(base64_decode("bad!") .is_err())
  assert(base64_decode("abc").is_err())

  // rand_int
  for i in 0..50
    let r = rand_int(-5, 5)
    assert(r >= -5 && r < 5)
  assert_eq(rand_int(7, 7), 7)

  // now_iso
  let ts = now_iso()
  assert_eq(ts.len(), 20)
  assert(ts.ends_with("Z"))
  let iso_hit = regex_find(r"^\d\d\d\d-\d\d-\d\dT\d\d:\d\d:\d\dZ$", ts)
  assert(iso_hit.is_some())

  // glob_match
  assert(glob_match("*.kr", "main.kr"))
  assert(!glob_match("*.kr", "main.rs"))
  assert(glob_match("foo?bar*", "fooxbar123"))
  assert(!glob_match("foo?bar*", "foobar123"))
  assert(glob_match("a*b*c", "axxxbyyyc"))
  assert(glob_match("", ""))
  assert(glob_match("***", "anything"))

  // regex_find
  assert_eq(regex_find(r"\d+", "port=8080 ok") ?? "", "8080")
  assert_eq(regex_find(r"[a-z]+-\d+", "ID: abc-42!") ?? "", "abc-42")
  assert_eq(regex_find(r"[^0-9]+", "123hello456") ?? "", "hello")
  assert_eq(regex_find(r"^hello\s+\w+$", "hello   world_1") ?? "", "hello   world_1")
  assert(regex_find(r"^world", "hello world").is_none())
  assert_eq(regex_find(r"a.*end", "xxa123endyy") ?? "", "a123end")
  assert_eq(regex_find(r"colou?r", "color") ?? "", "color")
  assert_eq(regex_find(r"a\\b", r"x a\b y") ?? "", r"a\b")
  print("batteries_ok")
  Ok(0)
"#
    );

    let (out, _) = run_tier2(&src);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(out.trim(), "batteries_ok");
    assert_eq!(jit_tests(&src).unwrap_err(), "JIT_FALLBACK");
}
