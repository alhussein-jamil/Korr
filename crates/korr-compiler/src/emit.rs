//! Lower checked Korr to Rust source.

use std::collections::{BTreeMap, HashMap};

use crate::ast::*;
use crate::check::{ty_of, union_rust_name, union_variant_name, Checked, FuncInfo, Ty, UnionLift};
use crate::diag::to_json;

// ============================================================================
//  EMITTER STATE & ENTRY POINTS — single-file vs split-crate output
// ============================================================================

// Tracks `r`-mode String/Vec parameters that were lowered to `&str` / `&[T]`
// so call sites and operators know not to tack on redundant `.as_str()` or `&`.
type ViewMap = HashMap<String, Ty>;

// Line-oriented code buffer. Stashes Korr source spans in `pending` and flushes
// a `// korr:line:col` breadcrumb right before the next emitted line when enabled.
const PANIC_HOOK_PLACEHOLDER: &str = "__KORR_SOURCE_MAP__";

struct Out {
    buf: String,
    level: usize,
    pending: Option<(u32, u32)>,
    spans: bool,
    kr_file: String,
    map: Vec<(u32, String, u32)>,
    hook_span: Option<(usize, usize)>,
}

impl Out {
    fn new(spans: bool, kr_file: impl Into<String>) -> Self {
        Self {
            buf: String::new(),
            level: 0,
            pending: None,
            spans,
            kr_file: kr_file.into(),
            map: Vec::new(),
            hook_span: None,
        }
    }

    fn next_line(&self) -> u32 {
        self.buf.bytes().filter(|&b| b == b'\n').count() as u32 + 1
    }

    fn line(&mut self, text: &str) {
        let pending = self.pending.take();
        if let Some((line, col)) = pending {
            if self.spans {
                for _ in 0..self.level {
                    self.buf.push_str("    ");
                }
                self.buf.push_str(&format!("// korr:{line}:{col}\n"));
            }
        }
        if let Some((kr_line, _)) = pending {
            if kr_line > 0 {
                let rs_line = self.next_line();
                self.map.push((rs_line, self.kr_file.clone(), kr_line));
            }
        }
        for _ in 0..self.level {
            self.buf.push_str("    ");
        }
        self.buf.push_str(text);
        self.buf.push('\n');
    }

    fn emit_panic_hook_placeholder(&mut self) {
        self.line(&format!(
            "korr_install_panic_hook({PANIC_HOOK_PLACEHOLDER});"
        ));
        if let Some(pos) = self.buf.rfind(PANIC_HOOK_PLACEHOLDER) {
            self.hook_span = Some((pos, pos + PANIC_HOOK_PLACEHOLDER.len()));
        }
    }

    fn finalize_panic_hook(&mut self, line_offset: u32) {
        let Some((start, end)) = self.hook_span.take() else {
            return;
        };
        let mut entries = String::from("&[");
        for (i, (rs_line, kr_file, kr_line)) in self.map.iter().enumerate() {
            if i > 0 {
                entries.push_str(", ");
            }
            entries.push_str(&format!(
                "({}, {kr_file:?}, {kr_line})",
                rs_line + line_offset
            ));
        }
        entries.push(']');
        self.buf.replace_range(start..end, &entries);
    }
}

pub(crate) fn emit_checked(checked: &Checked) -> Result<String, String> {
    if !checked.errors.is_empty() {
        return Err(to_json(&checked.errors));
    }
    let mut out = Out::new(false, "main.kr");
    let mut files = Vec::new();
    emit_unions(&mut out, checked);
    emit_items(
        &mut out,
        checked,
        &checked.program.items,
        &[],
        false,
        &mut files,
        "main.rs",
    );
    // Cheap heuristic: only glue the prelude onto single-file output if the
    // generated code actually touches a `korr_*` helper or `Korr*` runtime type.
    if out.buf.contains("korr_") || out.buf.contains("Korr") {
        let prelude_lines = PRELUDE.bytes().filter(|&b| b == b'\n').count() as u32;
        out.finalize_panic_hook(prelude_lines);
        Ok(format!("{PRELUDE}{}", out.buf))
    } else {
        Ok(out.buf)
    }
}

pub(crate) fn emit_units(checked: &Checked) -> Result<Vec<(String, String)>, String> {
    if !checked.errors.is_empty() {
        return Err(to_json(&checked.errors));
    }
    let mut files = Vec::new();
    let mut out = Out::new(true, "main.kr");
    out.line("mod korr_prelude;");
    out.line("#[allow(unused_imports)]");
    out.line("use korr_prelude::*;");
    emit_unions(&mut out, checked);
    emit_items(
        &mut out,
        checked,
        &checked.program.items,
        &[],
        true,
        &mut files,
        "main.rs",
    );
    out.finalize_panic_hook(0);
    files.push(("main.rs".into(), out.buf));
    files.insert(0, ("korr_prelude.rs".into(), PRELUDE.to_string()));
    Ok(files)
}

// ============================================================================
//  RUNTIME PRELUDE — zero-dep Rust shims bundled into generated crates
// ============================================================================

const PRELUDE: &str = r#"#[allow(dead_code)]
pub fn korr_arg(i: i32) -> Result<String, String> {
    std::env::args().nth(i as usize).ok_or_else(|| format!("missing arg {i}"))
}
#[allow(dead_code)]
pub fn korr_read_string(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_words(text: &str) -> Vec<String> {
    text.split_whitespace().map(|s| s.to_string()).collect()
}
#[allow(dead_code)]
pub fn korr_keys(map: &std::collections::HashMap<String, i32>) -> Vec<String> {
    let mut keys: Vec<String> = map.keys().cloned().collect();
    keys.sort();
    keys
}
#[allow(dead_code)]
pub fn korr_write_string(path: &str, text: &str) -> Result<i32, String> {
    std::fs::write(path, text).map(|_| 0).map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_read_line() -> Result<String, String> {
    use std::io::BufRead;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).map_err(|e| e.to_string())?;
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    Ok(line)
}
#[allow(dead_code)]
pub fn korr_div_i32(a: i32, b: i32) -> i32 {
    if b == 0 {
        eprintln!("division by zero");
        std::process::exit(1);
    }
    a.wrapping_div(b)
}
#[allow(dead_code)]
pub fn korr_rem_i32(a: i32, b: i32) -> i32 {
    if b == 0 {
        eprintln!("division by zero");
        std::process::exit(1);
    }
    a.wrapping_rem(b)
}
#[allow(dead_code)]
pub fn korr_div_i64(a: i64, b: i64) -> i64 {
    if b == 0 {
        eprintln!("division by zero");
        std::process::exit(1);
    }
    a.wrapping_div(b)
}
#[allow(dead_code)]
pub fn korr_rem_i64(a: i64, b: i64) -> i64 {
    if b == 0 {
        eprintln!("division by zero");
        std::process::exit(1);
    }
    a.wrapping_rem(b)
}
#[allow(dead_code)]
pub fn korr_div_u32(a: u32, b: u32) -> u32 {
    if b == 0 {
        eprintln!("division by zero");
        std::process::exit(1);
    }
    a.wrapping_div(b)
}
#[allow(dead_code)]
pub fn korr_rem_u32(a: u32, b: u32) -> u32 {
    if b == 0 {
        eprintln!("division by zero");
        std::process::exit(1);
    }
    a.wrapping_rem(b)
}
#[allow(dead_code)]
pub fn korr_div_u64(a: u64, b: u64) -> u64 {
    if b == 0 {
        eprintln!("division by zero");
        std::process::exit(1);
    }
    a.wrapping_div(b)
}
#[allow(dead_code)]
pub fn korr_rem_u64(a: u64, b: u64) -> u64 {
    if b == 0 {
        eprintln!("division by zero");
        std::process::exit(1);
    }
    a.wrapping_rem(b)
}
#[allow(dead_code)]
pub fn korr_div_u8(a: u8, b: u8) -> u8 {
    if b == 0 {
        eprintln!("division by zero");
        std::process::exit(1);
    }
    a.wrapping_div(b)
}
#[allow(dead_code)]
pub fn korr_rem_u8(a: u8, b: u8) -> u8 {
    if b == 0 {
        eprintln!("division by zero");
        std::process::exit(1);
    }
    a.wrapping_rem(b)
}
#[allow(dead_code)]
pub fn korr_args() -> Vec<String> {
    std::env::args().skip(1).collect()
}
#[allow(dead_code)]
pub fn korr_env(key: &str) -> Option<String> {
    std::env::var(key).ok()
}
#[allow(dead_code)]
pub fn korr_read_bytes(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_write_bytes(path: &str, bytes: &[u8]) -> Result<i32, String> {
    std::fs::write(path, bytes).map(|_| 0).map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}
#[allow(dead_code)]
pub fn korr_list_dir(path: &str) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for ent in std::fs::read_dir(path).map_err(|e| e.to_string())? {
        let ent = ent.map_err(|e| e.to_string())?;
        names.push(ent.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}
#[allow(dead_code)]
pub fn korr_mkdir(path: &str) -> Result<i32, String> {
    std::fs::create_dir_all(path).map(|_| 0).map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_remove_file(path: &str) -> Result<i32, String> {
    std::fs::remove_file(path).map(|_| 0).map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_cwd() -> Result<String, String> {
    std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_time_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
#[allow(dead_code)]
pub fn korr_sleep_ms(ms: i32) {
    if ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(ms as u64));
    }
}
pub fn korr_exec(cmd: &str, args: &[String]) -> Result<String, String> {
    let out = std::process::Command::new(cmd)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}
#[allow(dead_code)]
pub fn korr_channel<T>() -> (std::sync::mpsc::Sender<T>, std::sync::mpsc::Receiver<T>) {
    std::sync::mpsc::channel()
}
#[allow(dead_code)]
pub struct KorrTcpListener(pub std::net::TcpListener);
#[allow(dead_code)]
impl KorrTcpListener {
    pub fn accept(&self) -> Result<KorrTcpStream, String> {
        self.0
            .accept()
            .map(|(s, _)| KorrTcpStream(s))
            .map_err(|e| e.to_string())
    }
    pub fn local_addr(&self) -> Result<String, String> {
        self.0
            .local_addr()
            .map(|a| a.to_string())
            .map_err(|e| e.to_string())
    }
}
#[allow(dead_code)]
pub struct KorrTcpStream(pub std::net::TcpStream);
#[allow(dead_code)]
impl KorrTcpStream {
    pub fn write(&self, data: &str) -> Result<i32, String> {
        use std::io::Write;
        let mut s = &self.0;
        s.write_all(data.as_bytes())
            .map(|_| data.len() as i32)
            .map_err(|e| e.to_string())
    }
    pub fn read_line(&self) -> Result<String, String> {
        use std::io::Read;
        let mut s = &self.0;
        let mut bytes = Vec::new();
        let mut buf = [0u8; 1];
        loop {
            match s.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    bytes.push(buf[0]);
                    if buf[0] == b'\n' {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        if bytes.ends_with(b"\n") {
            bytes.pop();
            if bytes.ends_with(b"\r") {
                bytes.pop();
            }
        }
        String::from_utf8(bytes).map_err(|e| e.to_string())
    }
    pub fn read_all(&self) -> Result<String, String> {
        use std::io::Read;
        let mut s = &self.0;
        let mut out = String::new();
        s.read_to_string(&mut out)
            .map(|_| out)
            .map_err(|e| e.to_string())
    }
    pub fn peer_addr(&self) -> Result<String, String> {
        self.0
            .peer_addr()
            .map(|a| a.to_string())
            .map_err(|e| e.to_string())
    }
    pub fn set_read_timeout(&self, ms: i32) -> Result<i32, String> {
        let dur = if ms > 0 {
            Some(std::time::Duration::from_millis(ms as u64))
        } else {
            None
        };
        self.0
            .set_read_timeout(dur)
            .map(|_| 0)
            .map_err(|e| e.to_string())
    }
    pub fn set_write_timeout(&self, ms: i32) -> Result<i32, String> {
        let dur = if ms > 0 {
            Some(std::time::Duration::from_millis(ms as u64))
        } else {
            None
        };
        self.0
            .set_write_timeout(dur)
            .map(|_| 0)
            .map_err(|e| e.to_string())
    }
}
#[allow(dead_code)]
pub struct KorrUdpSocket(pub std::net::UdpSocket);
#[allow(dead_code)]
impl KorrUdpSocket {
    pub fn local_addr(&self) -> Result<String, String> {
        self.0
            .local_addr()
            .map(|a| a.to_string())
            .map_err(|e| e.to_string())
    }
    pub fn send_to(&self, data: &str, addr: &str) -> Result<i32, String> {
        self.0
            .send_to(data.as_bytes(), addr)
            .map(|n| i32::try_from(n).unwrap_or(i32::MAX))
            .map_err(|e| e.to_string())
    }
    pub fn recv_from(&self) -> Result<(String, String), String> {
        let mut buf = vec![0u8; 65536];
        let (n, peer) = self.0.recv_from(&mut buf).map_err(|e| e.to_string())?;
        buf.truncate(n);
        let text = String::from_utf8(buf).map_err(|e| e.to_string())?;
        Ok((text, peer.to_string()))
    }
}
#[allow(dead_code)]
pub fn korr_udp_bind(addr: &str) -> Result<KorrUdpSocket, String> {
    std::net::UdpSocket::bind(addr)
        .map(KorrUdpSocket)
        .map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_tcp_listen(addr: &str) -> Result<KorrTcpListener, String> {
    std::net::TcpListener::bind(addr)
        .map(KorrTcpListener)
        .map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_tcp_connect(addr: &str) -> Result<KorrTcpStream, String> {
    std::net::TcpStream::connect(addr)
        .map(KorrTcpStream)
        .map_err(|e| e.to_string())
}
fn korr_header_lookup(headers: &[(String, String)], k: &str) -> Option<String> {
    let needle = k.to_ascii_lowercase();
    headers
        .iter()
        .find(|(hk, _)| *hk == needle)
        .map(|(_, v)| v.clone())
}
#[allow(dead_code)]
#[derive(Clone)]
pub struct KorrHttpResponse {
    pub status: i32,
    pub headers: Vec<(String, String)>,
    pub body: String,
}
#[allow(dead_code)]
impl KorrHttpResponse {
    pub fn ok(body: &str) -> Self {
        Self::with_type(200, "text/plain", body.to_string())
    }
    pub fn json(j: &KorrJson) -> Self {
        Self::with_type(200, "application/json", korr_json_stringify(j))
    }
    pub fn with_status(code: i32, body: &str) -> Self {
        Self::with_type(code, "text/plain", body.to_string())
    }
    fn with_type(status: i32, content_type: &str, body: String) -> Self {
        Self {
            status,
            headers: vec![("content-type".to_string(), content_type.to_string())],
            body,
        }
    }
    pub fn status(&self) -> i32 {
        self.status
    }
    pub fn body(&self) -> String {
        self.body.clone()
    }
    pub fn header(&self, k: &str) -> Option<String> {
        korr_header_lookup(&self.headers, k)
    }
}
fn korr_find_hdr_end(raw: &[u8]) -> Option<(usize, usize)> {
    let crlf = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|p| (p, 4));
    let lf = raw.windows(2).position(|w| w == b"\n\n").map(|p| (p, 2));
    match (crlf, lf) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}
fn korr_decode_chunked(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let Some(nl) = data.iter().position(|&b| b == b'\n') else {
            break;
        };
        let line = std::str::from_utf8(&data[..nl])
            .unwrap_or("")
            .trim()
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let Ok(len) = usize::from_str_radix(line, 16) else {
            break;
        };
        data = &data[nl + 1..];
        if len == 0 || data.len() < len {
            break;
        }
        out.extend_from_slice(&data[..len]);
        data = &data[len..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        } else if data.starts_with(b"\n") {
            data = &data[1..];
        }
    }
    out
}
fn korr_parse_http_response(mut raw: &[u8]) -> Result<KorrHttpResponse, String> {
    loop {
        let (pos, sep) = korr_find_hdr_end(raw).ok_or_else(|| "invalid http response".to_string())?;
        let head = String::from_utf8_lossy(&raw[..pos]);
        let mut lines = head.lines();
        let status_line = lines.next().unwrap_or("").trim_end_matches('\r');
        let status: i32 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| "invalid http response".to_string())?;
        let mut headers = Vec::new();
        let mut chunked = false;
        for line in lines {
            let line = line.trim_end_matches('\r');
            if let Some((k, v)) = line.split_once(':') {
                let lk = k.trim().to_ascii_lowercase();
                let val = v.trim().to_string();
                if lk == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                    chunked = true;
                }
                headers.push((lk, val));
            }
        }
        let body_bytes = &raw[pos + sep..];
        if status == 100 && body_bytes.starts_with(b"HTTP/") {
            raw = body_bytes;
            continue;
        }
        let decoded = if chunked {
            korr_decode_chunked(body_bytes)
        } else {
            body_bytes.to_vec()
        };
        return Ok(KorrHttpResponse {
            status,
            headers,
            body: String::from_utf8_lossy(&decoded).into_owned(),
        });
    }
}
#[allow(dead_code)]
pub fn korr_http_request(
    method: &str,
    url: &str,
    body: &str,
    headers: &std::collections::HashMap<String, String>,
) -> Result<KorrHttpResponse, String> {
    use std::io::{Read, Write};
    if url.starts_with("https://") {
        let mut cmd = std::process::Command::new("curl");
        cmd.args(["-sS", "-i", "-X", method]);
        for (k, v) in headers {
            cmd.arg("-H").arg(format!("{k}: {v}"));
        }
        if !body.is_empty() {
            cmd.arg("--data-raw").arg(body);
        }
        cmd.arg(url);
        let out = cmd.output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        return korr_parse_http_response(&out.stdout);
    }
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "unsupported url scheme".to_string())?;
    let (authority, path_owned) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => match rest.find('?') {
            Some(i) => (&rest[..i], format!("/{}", &rest[i..])),
            None => (rest, "/".to_string()),
        },
    };
    let has_port = if let Some(after) = authority.strip_prefix('[') {
        after.contains("]:")
    } else {
        authority.contains(':')
    };
    let addr = if has_port {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    let mut stream = std::net::TcpStream::connect(&addr).map_err(|e| e.to_string())?;
    let has_hdr = |needle: &str| headers.keys().any(|k| k.eq_ignore_ascii_case(needle));
    let mut req = format!("{method} {path_owned} HTTP/1.1\r\n");
    if !has_hdr("host") {
        req.push_str(&format!("Host: {authority}\r\n"));
    }
    if !has_hdr("connection") {
        req.push_str("Connection: close\r\n");
    }
    let has_body = !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH");
    if has_body {
        if !has_hdr("content-type") {
            req.push_str("Content-Type: text/plain\r\n");
        }
        if !has_hdr("content-length") {
            req.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    if !body.is_empty() {
        req.push_str(body);
    }
    stream
        .write_all(req.as_bytes())
        .map_err(|e| e.to_string())?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).map_err(|e| e.to_string())?;
    korr_parse_http_response(&resp)
}
#[allow(dead_code)]
pub fn korr_http_get(url: &str) -> Result<String, String> {
    korr_http_request("GET", url, "", &std::collections::HashMap::new()).map(|r| r.body)
}
#[allow(dead_code)]
pub fn korr_http_post(url: &str, body: &str) -> Result<String, String> {
    korr_http_request("POST", url, body, &std::collections::HashMap::new()).map(|r| r.body)
}

#[allow(dead_code)]
#[derive(Clone)]
pub enum KorrJson {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<KorrJson>),
    Obj(Vec<(String, KorrJson)>),
}

#[allow(dead_code)]
impl KorrJson {
    pub fn obj() -> Self {
        KorrJson::Obj(Vec::new())
    }
    pub fn arr() -> Self {
        KorrJson::Arr(Vec::new())
    }
    pub fn str(s: &str) -> Self {
        KorrJson::Str(s.to_string())
    }
    pub fn int(n: i32) -> Self {
        KorrJson::Int(n as i64)
    }
    pub fn float(f: f64) -> Self {
        KorrJson::Float(f)
    }
    pub fn bool(b: bool) -> Self {
        KorrJson::Bool(b)
    }
    pub fn null() -> Self {
        KorrJson::Null
    }
    pub fn set(&mut self, k: &str, v: KorrJson) {
        if let KorrJson::Obj(pairs) = self {
            if let Some(pair) = pairs.iter_mut().find(|(key, _)| key == k) {
                pair.1 = v;
            } else {
                pairs.push((k.to_string(), v));
            }
        }
    }
    pub fn push(&mut self, v: KorrJson) {
        if let KorrJson::Arr(items) = self {
            items.push(v);
        }
    }
    pub fn get(&self, k: &str) -> KorrJson {
        if let KorrJson::Obj(pairs) = self {
            for (key, val) in pairs {
                if key == k {
                    return val.clone();
                }
            }
        }
        KorrJson::Null
    }
    pub fn at(&self, i: i32) -> KorrJson {
        if i < 0 {
            return KorrJson::Null;
        }
        match self {
            KorrJson::Arr(items) => items.get(i as usize).cloned().unwrap_or(KorrJson::Null),
            _ => KorrJson::Null,
        }
    }
    pub fn as_str(&self) -> String {
        match self {
            KorrJson::Str(s) => s.clone(),
            KorrJson::Int(n) => n.to_string(),
            KorrJson::Float(n) => korr_json_num(*n),
            _ => String::new(),
        }
    }
    pub fn as_int(&self) -> i32 {
        match self {
            KorrJson::Int(n) => i32::try_from(*n).unwrap_or(if *n < 0 { i32::MIN } else { i32::MAX }),
            KorrJson::Float(n) if n.is_finite() => {
                if *n >= i32::MAX as f64 {
                    i32::MAX
                } else if *n <= i32::MIN as f64 {
                    i32::MIN
                } else {
                    *n as i32
                }
            }
            _ => 0,
        }
    }
    pub fn as_float(&self) -> f64 {
        match self {
            KorrJson::Float(n) if n.is_finite() => *n,
            KorrJson::Int(n) => *n as f64,
            _ => 0.0,
        }
    }
    pub fn as_bool(&self) -> bool {
        matches!(self, KorrJson::Bool(true))
    }
    pub fn is_null(&self) -> bool {
        matches!(self, KorrJson::Null)
    }
    pub fn len(&self) -> i32 {
        let n = match self {
            KorrJson::Arr(items) => items.len(),
            KorrJson::Obj(pairs) => pairs.len(),
            KorrJson::Str(s) => s.chars().count(),
            _ => 0,
        };
        i32::try_from(n).unwrap_or(0)
    }
}

fn korr_json_num(n: f64) -> String {
    if !n.is_finite() {
        return "null".into();
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

#[allow(dead_code)]
pub fn korr_json_parse(text: &str) -> Result<KorrJson, String> {
    let mut p = KorrJp { s: text.as_bytes(), i: 0 };
    p.skip();
    let v = p.value(0)?;
    p.skip();
    if p.i != p.s.len() {
        return Err("trailing json".into());
    }
    Ok(v)
}

struct KorrJp<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> KorrJp<'a> {
    fn skip(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }
    fn value(&mut self, depth: u32) -> Result<KorrJson, String> {
        self.skip();
        if self.i >= self.s.len() {
            return Err("unexpected end of json".into());
        }
        match self.s[self.i] {
            b'n' => self.eat(b"null").map(|_| KorrJson::Null),
            b't' => self.eat(b"true").map(|_| KorrJson::Bool(true)),
            b'f' => self.eat(b"false").map(|_| KorrJson::Bool(false)),
            b'"' => Ok(KorrJson::Str(self.string()?)),
            b'[' => self.array(depth),
            b'{' => self.object(depth),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err("bad json".into()),
        }
    }
    fn eat(&mut self, word: &[u8]) -> Result<(), String> {
        if self.s[self.i..].starts_with(word) {
            self.i += word.len();
            Ok(())
        } else {
            Err("bad json".into())
        }
    }
    fn array(&mut self, depth: u32) -> Result<KorrJson, String> {
        if depth >= 64 {
            return Err("json nesting too deep".into());
        }
        self.i += 1;
        self.skip();
        let mut items = Vec::new();
        if self.i < self.s.len() && self.s[self.i] != b']' {
            loop {
                items.push(self.value(depth + 1)?);
                self.skip();
                if self.i < self.s.len() && self.s[self.i] == b',' {
                    self.i += 1;
                    continue;
                }
                break;
            }
        }
        if self.i >= self.s.len() || self.s[self.i] != b']' {
            return Err("expected ]".into());
        }
        self.i += 1;
        Ok(KorrJson::Arr(items))
    }
    fn object(&mut self, depth: u32) -> Result<KorrJson, String> {
        if depth >= 64 {
            return Err("json nesting too deep".into());
        }
        self.i += 1;
        self.skip();
        let mut pairs = Vec::new();
        if self.i < self.s.len() && self.s[self.i] != b'}' {
            loop {
                self.skip();
                if self.i >= self.s.len() || self.s[self.i] != b'"' {
                    return Err("expected key".into());
                }
                let key = self.string()?;
                self.skip();
                if self.i >= self.s.len() || self.s[self.i] != b':' {
                    return Err("expected :".into());
                }
                self.i += 1;
                let val = self.value(depth + 1)?;
                pairs.push((key, val));
                self.skip();
                if self.i < self.s.len() && self.s[self.i] == b',' {
                    self.i += 1;
                    continue;
                }
                break;
            }
        }
        if self.i >= self.s.len() || self.s[self.i] != b'}' {
            return Err("expected }".into());
        }
        self.i += 1;
        Ok(KorrJson::Obj(pairs))
    }
    fn number(&mut self) -> Result<KorrJson, String> {
        let start = self.i;
        if self.s[self.i] == b'-' {
            self.i += 1;
        }
        if self.i >= self.s.len() || !self.s[self.i].is_ascii_digit() {
            return Err("bad number".into());
        }
        if self.s[self.i] == b'0' {
            self.i += 1;
        } else {
            while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                self.i += 1;
            }
        }
        let mut real = false;
        if self.i < self.s.len() && self.s[self.i] == b'.' {
            real = true;
            self.i += 1;
            if self.i >= self.s.len() || !self.s[self.i].is_ascii_digit() {
                return Err("bad number".into());
            }
            while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                self.i += 1;
            }
        }
        if self.i < self.s.len() && matches!(self.s[self.i], b'e' | b'E') {
            real = true;
            self.i += 1;
            if self.i < self.s.len() && matches!(self.s[self.i], b'+' | b'-') {
                self.i += 1;
            }
            if self.i >= self.s.len() || !self.s[self.i].is_ascii_digit() {
                return Err("bad number".into());
            }
            while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                self.i += 1;
            }
        }
        let text = std::str::from_utf8(&self.s[start..self.i]).map_err(|_| "bad number".to_string())?;
        if real {
            let n: f64 = text.parse().map_err(|_| "bad number".to_string())?;
            if !n.is_finite() {
                return Err("bad number".into());
            }
            Ok(KorrJson::Float(n))
        } else {
            match text.parse::<i64>() {
                Ok(n) => Ok(KorrJson::Int(n)),
                Err(_) => {
                    let n: f64 = text.parse().map_err(|_| "bad number".to_string())?;
                    if !n.is_finite() {
                        return Err("bad number".into());
                    }
                    Ok(KorrJson::Float(n))
                }
            }
        }
    }
    fn string(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut out = String::new();
        while self.i < self.s.len() {
            let c = self.s[self.i];
            if c == b'"' {
                self.i += 1;
                return Ok(out);
            }
            if c == b'\\' {
                self.i += 1;
                if self.i >= self.s.len() {
                    return Err("bad escape".into());
                }
                match self.s[self.i] {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000c}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        self.i += 1;
                        let mut n = 0u32;
                        for _ in 0..4 {
                            if self.i >= self.s.len() {
                                return Err("bad unicode".into());
                            }
                            n = n * 16 + hex_val(self.s[self.i])?;
                            self.i += 1;
                        }
                        let ch = char::from_u32(n).ok_or_else(|| "bad unicode".to_string())?;
                        out.push(ch);
                        continue;
                    }
                    _ => return Err("bad escape".into()),
                }
                self.i += 1;
                continue;
            }
            if c < 0x20 {
                return Err("bad string".into());
            }
            let rest = std::str::from_utf8(&self.s[self.i..]).map_err(|_| "bad utf-8".to_string())?;
            let ch = rest.chars().next().ok_or_else(|| "bad string".to_string())?;
            out.push(ch);
            self.i += ch.len_utf8();
        }
        Err("unterminated string".into())
    }
}

fn hex_val(c: u8) -> Result<u32, String> {
    match c {
        b'0'..=b'9' => Ok((c - b'0') as u32),
        b'a'..=b'f' => Ok((c - b'a' + 10) as u32),
        b'A'..=b'F' => Ok((c - b'A' + 10) as u32),
        _ => Err("bad unicode".into()),
    }
}

#[allow(dead_code)]
pub fn korr_json_stringify(v: &KorrJson) -> String {
    let mut out = String::new();
    korr_json_write(&mut out, v);
    out
}

fn korr_json_write(out: &mut String, v: &KorrJson) {
    match v {
        KorrJson::Null => out.push_str("null"),
        KorrJson::Bool(true) => out.push_str("true"),
        KorrJson::Bool(false) => out.push_str("false"),
        KorrJson::Int(n) => out.push_str(&n.to_string()),
        KorrJson::Float(n) => out.push_str(&korr_json_num(*n)),
        KorrJson::Str(s) => korr_json_escape(out, s),
        KorrJson::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                korr_json_write(out, item);
            }
            out.push(']');
        }
        KorrJson::Obj(pairs) => {
            out.push('{');
            for (i, (k, val)) in pairs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                korr_json_escape(out, k);
                out.push(':');
                korr_json_write(out, val);
            }
            out.push('}');
        }
    }
}

fn korr_json_escape(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[allow(dead_code)]
pub struct KorrDefer<F: FnOnce()>(pub Option<F>);
impl<F: FnOnce()> Drop for KorrDefer<F> {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

#[allow(dead_code)]
pub fn korr_path_join(a: &str, b: &str) -> String {
    std::path::Path::new(a).join(b).to_string_lossy().into_owned()
}
#[allow(dead_code)]
pub fn korr_path_parent(p: &str) -> String {
    std::path::Path::new(p)
        .parent()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_default()
}
#[allow(dead_code)]
pub fn korr_path_basename(p: &str) -> String {
    std::path::Path::new(p)
        .file_name()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_default()
}
#[allow(dead_code)]
pub fn korr_path_ext(p: &str) -> String {
    std::path::Path::new(p)
        .extension()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_default()
}
#[allow(dead_code)]
pub fn korr_copy_file(src: &str, dst: &str) -> Result<i32, String> {
    std::fs::copy(src, dst)
        .map(|n| i32::try_from(n).unwrap_or(i32::MAX))
        .map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_rename_file(src: &str, dst: &str) -> Result<i32, String> {
    std::fs::rename(src, dst)
        .map(|_| 0)
        .map_err(|e| e.to_string())
}
#[allow(dead_code)]
#[allow(unused_unsafe)]
pub fn korr_env_set(k: &str, v: &str) {
    unsafe {
        std::env::set_var(k, v);
    }
}
#[allow(dead_code)]
pub fn korr_hex_encode(bs: &[u8]) -> String {
    let mut out = String::with_capacity(bs.len() * 2);
    for b in bs {
        out.push_str(&format!("{b:02x}"));
    }
    out
}
#[allow(dead_code)]
pub fn korr_sha256(s: &str) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let data = s.as_bytes();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            let j = i * 4;
            w[i] = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}
#[allow(dead_code)]
pub fn korr_base64_encode(s: &str) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let b = s.as_bytes();
    let mut out = String::with_capacity(((b.len() + 2) / 3) * 4);
    for chunk in b.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TBL[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TBL[(n & 63) as usize] as char } else { '=' });
    }
    out
}
#[allow(dead_code)]
pub fn korr_base64_decode(s: &str) -> Result<String, String> {
    fn val(c: u8) -> Result<u8, String> {
        match c {
            b'A'..=b'Z' => Ok(c - b'A'),
            b'a'..=b'z' => Ok(c - b'a' + 26),
            b'0'..=b'9' => Ok(c - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("invalid base64 char".into()),
        }
    }
    let b = s.as_bytes();
    if b.len() % 4 != 0 {
        return Err("invalid base64 length".into());
    }
    if b.is_empty() {
        return Ok(String::new());
    }
    let mut out = Vec::with_capacity((b.len() / 4) * 3);
    for (idx, chunk) in b.chunks_exact(4).enumerate() {
        let last = idx + 1 == b.len() / 4;
        if chunk[0] == b'=' || chunk[1] == b'=' {
            return Err("invalid base64 padding".into());
        }
        let c0 = val(chunk[0])? as u32;
        let c1 = val(chunk[1])? as u32;
        if chunk[2] == b'=' {
            if !last || chunk[3] != b'=' {
                return Err("invalid base64 padding".into());
            }
            out.push(((c0 << 2) | (c1 >> 4)) as u8);
        } else if chunk[3] == b'=' {
            if !last {
                return Err("invalid base64 padding".into());
            }
            let c2 = val(chunk[2])? as u32;
            out.push(((c0 << 2) | (c1 >> 4)) as u8);
            out.push((((c1 & 0x0f) << 4) | (c2 >> 2)) as u8);
        } else {
            let c2 = val(chunk[2])? as u32;
            let c3 = val(chunk[3])? as u32;
            out.push(((c0 << 2) | (c1 >> 4)) as u8);
            out.push((((c1 & 0x0f) << 4) | (c2 >> 2)) as u8);
            out.push((((c2 & 0x03) << 6) | c3) as u8);
        }
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_rand_int(min: i32, max: i32) -> i32 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEED: AtomicU64 = AtomicU64::new(0);
    if min >= max {
        return min;
    }
    let mut cur = SEED.load(Ordering::Relaxed);
    if cur == 0 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e3779b97f4a7c15);
        let pid = std::process::id() as u64;
        cur = nanos ^ pid.wrapping_mul(0x9e3779b97f4a7c15) ^ 0x517cc1b727220a95;
        if cur == 0 {
            cur = 0x9e3779b97f4a7c15;
        }
        let _ = SEED.compare_exchange(0, cur, Ordering::Relaxed, Ordering::Relaxed);
    }
    loop {
        let prev = SEED.load(Ordering::Relaxed);
        let mut x = if prev == 0 { cur } else { prev };
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        if SEED
            .compare_exchange_weak(prev, x, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            let span = (max as i64 - min as i64) as u64;
            return (min as i64 + (x % span) as i64) as i32;
        }
    }
}
#[allow(dead_code)]
pub fn korr_now_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}
#[allow(dead_code)]
pub fn korr_glob_match(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}
enum KorrRxAtom {
    Any,
    Lit(char),
    Digit,
    Word,
    Space,
    Class {
        neg: bool,
        ranges: Vec<(char, char)>,
        classes: Vec<u8>,
    },
}
enum KorrRxQuant {
    One,
    Star,
    Plus,
    Opt,
}
struct KorrRxTok {
    atom: KorrRxAtom,
    quant: KorrRxQuant,
}
fn korr_rx_atom_matches(atom: &KorrRxAtom, ch: char) -> bool {
    match atom {
        KorrRxAtom::Any => ch != '\n',
        KorrRxAtom::Lit(c) => *c == ch,
        KorrRxAtom::Digit => ch.is_ascii_digit(),
        KorrRxAtom::Word => ch.is_ascii_alphanumeric() || ch == '_',
        KorrRxAtom::Space => ch.is_whitespace(),
        KorrRxAtom::Class { neg, ranges, classes } => {
            let mut hit = ranges.iter().any(|&(a, b)| ch >= a && ch <= b);
            if !hit {
                for &k in classes {
                    let ok = match k {
                        b'd' => ch.is_ascii_digit(),
                        b'w' => ch.is_ascii_alphanumeric() || ch == '_',
                        b's' => ch.is_whitespace(),
                        _ => false,
                    };
                    if ok {
                        hit = true;
                        break;
                    }
                }
            }
            if *neg { !hit } else { hit }
        }
    }
}
fn korr_rx_parse(pat: &str) -> Option<(bool, bool, Vec<KorrRxTok>)> {
    let chars: Vec<char> = pat.chars().collect();
    let mut i = 0usize;
    let start_anchor = chars.first() == Some(&'^');
    if start_anchor {
        i += 1;
    }
    let mut toks = Vec::new();
    let mut end_anchor = false;
    while i < chars.len() {
        if chars[i] == '$' && i + 1 == chars.len() {
            end_anchor = true;
            break;
        }
        let atom = match chars[i] {
            '.' => {
                i += 1;
                KorrRxAtom::Any
            }
            '\\' => {
                i += 1;
                if i >= chars.len() {
                    return None;
                }
                let esc = chars[i];
                i += 1;
                match esc {
                    'd' => KorrRxAtom::Digit,
                    'w' => KorrRxAtom::Word,
                    's' => KorrRxAtom::Space,
                    'n' => KorrRxAtom::Lit('\n'),
                    'r' => KorrRxAtom::Lit('\r'),
                    't' => KorrRxAtom::Lit('\t'),
                    other => KorrRxAtom::Lit(other),
                }
            }
            '[' => {
                i += 1;
                let neg = i < chars.len() && chars[i] == '^';
                if neg {
                    i += 1;
                }
                let mut ranges = Vec::new();
                let mut classes = Vec::new();
                let mut closed = false;
                while i < chars.len() {
                    if chars[i] == ']' {
                        i += 1;
                        closed = true;
                        break;
                    }
                    if chars[i] == '\\' {
                        i += 1;
                        if i >= chars.len() {
                            return None;
                        }
                        let esc = chars[i];
                        i += 1;
                        match esc {
                            'd' => classes.push(b'd'),
                            'w' => classes.push(b'w'),
                            's' => classes.push(b's'),
                            'n' => ranges.push(('\n', '\n')),
                            'r' => ranges.push(('\r', '\r')),
                            't' => ranges.push(('\t', '\t')),
                            other => ranges.push((other, other)),
                        }
                        continue;
                    }
                    let lo = chars[i];
                    i += 1;
                    if i + 1 < chars.len() && chars[i] == '-' && chars[i + 1] != ']' {
                        let hi = chars[i + 1];
                        i += 2;
                        ranges.push((lo, hi));
                    } else {
                        ranges.push((lo, lo));
                    }
                }
                if !closed {
                    return None;
                }
                KorrRxAtom::Class { neg, ranges, classes }
            }
            c => {
                i += 1;
                KorrRxAtom::Lit(c)
            }
        };
        let quant = if i < chars.len() {
            match chars[i] {
                '*' => {
                    i += 1;
                    KorrRxQuant::Star
                }
                '+' => {
                    i += 1;
                    KorrRxQuant::Plus
                }
                '?' => {
                    i += 1;
                    KorrRxQuant::Opt
                }
                _ => KorrRxQuant::One,
            }
        } else {
            KorrRxQuant::One
        };
        toks.push(KorrRxTok { atom, quant });
    }
    Some((start_anchor, end_anchor, toks))
}
fn korr_rx_match(toks: &[KorrRxTok], chars: &[char], pos: usize, end_anchor: bool) -> Option<usize> {
    if toks.is_empty() {
        return if !end_anchor || pos == chars.len() {
            Some(pos)
        } else {
            None
        };
    }
    let tok = &toks[0];
    let rest = &toks[1..];
    match tok.quant {
        KorrRxQuant::One => {
            if pos < chars.len() && korr_rx_atom_matches(&tok.atom, chars[pos]) {
                korr_rx_match(rest, chars, pos + 1, end_anchor)
            } else {
                None
            }
        }
        KorrRxQuant::Opt => {
            if pos < chars.len() && korr_rx_atom_matches(&tok.atom, chars[pos]) {
                if let Some(end) = korr_rx_match(rest, chars, pos + 1, end_anchor) {
                    return Some(end);
                }
            }
            korr_rx_match(rest, chars, pos, end_anchor)
        }
        KorrRxQuant::Star | KorrRxQuant::Plus => {
            let mut max_end = pos;
            while max_end < chars.len() && korr_rx_atom_matches(&tok.atom, chars[max_end]) {
                max_end += 1;
            }
            let min_end = if matches!(tok.quant, KorrRxQuant::Plus) {
                pos + 1
            } else {
                pos
            };
            if max_end < min_end {
                return None;
            }
            for k in (min_end..=max_end).rev() {
                if let Some(end) = korr_rx_match(rest, chars, k, end_anchor) {
                    return Some(end);
                }
            }
            None
        }
    }
}
#[allow(dead_code)]
pub fn korr_regex_find(pat: &str, text: &str) -> Option<String> {
    let (start_anchor, end_anchor, toks) = korr_rx_parse(pat)?;
    let chars: Vec<char> = text.chars().collect();
    let limit = if start_anchor { 1 } else { chars.len() + 1 };
    for start in 0..limit {
        if start > chars.len() {
            break;
        }
        if let Some(end) = korr_rx_match(&toks, &chars, start, end_anchor) {
            return Some(chars[start..end].iter().collect());
        }
    }
    None
}
#[allow(dead_code)]
pub fn korr_walk_dir(path: &str) -> Result<Vec<String>, String> {
    fn visit(dir: &std::path::Path, out: &mut Vec<String>) -> Result<(), String> {
        for ent in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let ent = ent.map_err(|e| e.to_string())?;
            let p = ent.path();
            let ft = ent.file_type().map_err(|e| e.to_string())?;
            if ft.is_dir() {
                visit(&p, out)?;
            } else {
                out.push(p.to_string_lossy().into_owned());
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    visit(std::path::Path::new(path), &mut out)?;
    out.sort();
    Ok(out)
}
#[allow(dead_code)]
pub fn korr_temp_dir() -> String {
    std::env::temp_dir().to_string_lossy().into_owned()
}
#[allow(dead_code)]
pub fn korr_is_dir(path: &str) -> bool {
    std::path::Path::new(path).is_dir()
}
#[allow(dead_code)]
pub fn korr_is_file(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}
#[allow(dead_code)]
pub fn korr_remove_dir_all(path: &str) -> Result<i32, String> {
    std::fs::remove_dir_all(path)
        .map(|_| 0)
        .map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_stdin_read_all() -> Result<String, String> {
    use std::io::Read;
    let mut out = String::new();
    std::io::stdin()
        .read_to_string(&mut out)
        .map(|_| out)
        .map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_env_vars() -> std::collections::HashMap<String, String> {
    std::env::vars().collect()
}
#[allow(dead_code)]
pub fn korr_install_panic_hook(source_map: &'static [(u32, &'static str, u32)]) {
    std::panic::set_hook(Box::new(move |info| {
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "panic".to_string()
        };
        let mapped = info.location().and_then(|loc| {
            let line = loc.line();
            source_map
                .iter()
                .filter(|(rs_line, _, _)| *rs_line <= line)
                .max_by_key(|(rs_line, _, _)| *rs_line)
                .map(|(_, kr_file, kr_line)| (*kr_file, *kr_line))
        });
        if let Some((kr_file, kr_line)) = mapped {
            eprintln!("korr panic at {kr_file}:{kr_line}: {payload}");
        } else {
            eprintln!("{payload}");
        }
    }));
}
#[allow(dead_code)]
pub fn korr_cpu_count() -> i32 {
    std::thread::available_parallelism()
        .map(|n| i32::try_from(n.get()).unwrap_or(i32::MAX))
        .unwrap_or(1)
}
#[allow(dead_code)]
pub fn korr_par_map<T: Clone + Sync, U: Send, F: Fn(T) -> U + Sync>(xs: &[T], f: F) -> Vec<U> {
    let n = xs.len();
    if n == 0 {
        return Vec::new();
    }
    let workers = (korr_cpu_count().max(1) as usize).min(n);
    if workers <= 1 {
        return xs.iter().cloned().map(f).collect();
    }
    let chunk = n.div_ceil(workers);
    let f_ref = &f;
    let parts: Vec<Vec<U>> = std::thread::scope(|s| {
        let handles: Vec<_> = xs
            .chunks(chunk)
            .map(|c| s.spawn(move || c.iter().cloned().map(f_ref).collect::<Vec<U>>()))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut out = Vec::with_capacity(n);
    for mut p in parts {
        out.append(&mut p);
    }
    out
}

#[allow(dead_code)]
#[derive(Clone)]
pub struct KorrHttpRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}
#[allow(dead_code)]
impl KorrHttpRequest {
    pub fn method(&self) -> String {
        self.method.clone()
    }
    pub fn path(&self) -> String {
        self.path.clone()
    }
    pub fn query(&self) -> String {
        self.query.clone()
    }
    pub fn header(&self, k: &str) -> Option<String> {
        korr_header_lookup(&self.headers, k)
    }
    pub fn body(&self) -> String {
        self.body.clone()
    }
}
fn korr_read_http_request(stream: &mut std::net::TcpStream) -> Result<KorrHttpRequest, String> {
    use std::io::Read;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let (hdr_end, sep) = loop {
        if let Some(found) = korr_find_hdr_end(&buf) {
            break found;
        }
        if buf.len() > 65536 {
            return Err("http headers too large".into());
        }
        match stream.read(&mut tmp) {
            Ok(0) => return Err("unexpected eof".into()),
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    };
    let head = String::from_utf8_lossy(&buf[..hdr_end]);
    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("").trim_end_matches('\r');
    let mut parts = req_line.split_whitespace();
    let method = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing method".to_string())?
        .to_string();
    let target = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing target".to_string())?;
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };
    let mut headers = Vec::new();
    let mut content_len: usize = 0;
    for line in lines {
        let line = line.trim_end_matches('\r');
        if let Some((k, v)) = line.split_once(':') {
            let lk = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if lk == "content-length" {
                content_len = val.parse().unwrap_or(0);
            }
            headers.push((lk, val));
        }
    }
    let body_start = hdr_end + sep;
    while buf.len().saturating_sub(body_start) < content_len {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    let body_end = (body_start + content_len).min(buf.len());
    let body = String::from_utf8_lossy(&buf[body_start..body_end]).into_owned();
    Ok(KorrHttpRequest {
        method,
        path,
        query,
        headers,
        body,
    })
}
fn korr_write_http_response(
    stream: &mut std::net::TcpStream,
    resp: &KorrHttpResponse,
) -> Result<(), String> {
    use std::io::Write;
    let reason = match resp.status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\n", resp.status);
    for (k, v) in &resp.headers {
        if !k.eq_ignore_ascii_case("content-length") && !k.eq_ignore_ascii_case("connection") {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        resp.body.len()
    ));
    stream.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
    stream
        .write_all(resp.body.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())
}
#[allow(dead_code)]
pub fn korr_http_serve<F>(addr: &str, handler: F) -> Result<i32, String>
where
    F: Fn(KorrHttpRequest) -> KorrHttpResponse + Sync,
{
    let listener = std::net::TcpListener::bind(addr).map_err(|e| e.to_string())?;
    let handler_ref = &handler;
    std::thread::scope(|s| {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            s.spawn(move || {
                if let Ok(req) = korr_read_http_request(&mut stream) {
                    let resp = handler_ref(req);
                    let _ = korr_write_http_response(&mut stream, &resp);
                }
                let _ = stream.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    Ok(0)
}

#[allow(dead_code)]
pub struct KorrChild(pub std::sync::Mutex<std::process::Child>);
#[allow(dead_code)]
impl KorrChild {
    pub fn pid(&self) -> i32 {
        self.0.lock().map(|c| c.id() as i32).unwrap_or(0)
    }
    pub fn wait(&self) -> Result<i32, String> {
        let mut guard = self.0.lock().map_err(|_| "child lock poisoned".to_string())?;
        let status = guard.wait().map_err(|e| e.to_string())?;
        Ok(status.code().unwrap_or(-1))
    }
    pub fn kill(&self) -> Result<i32, String> {
        let mut guard = self.0.lock().map_err(|_| "child lock poisoned".to_string())?;
        guard.kill().map(|_| 0).map_err(|e| e.to_string())
    }
    pub fn stdout_read(&self) -> Result<String, String> {
        use std::io::Read;
        let mut out = self
            .0
            .lock()
            .map_err(|_| "child lock poisoned".to_string())?
            .stdout
            .take()
            .ok_or_else(|| "stdout already read".to_string())?;
        let mut s = String::new();
        out.read_to_string(&mut s).map(|_| s).map_err(|e| e.to_string())
    }
    pub fn stdin_write(&self, s: &str) -> Result<i32, String> {
        use std::io::Write;
        let mut stdin = self
            .0
            .lock()
            .map_err(|_| "child lock poisoned".to_string())?
            .stdin
            .take()
            .ok_or_else(|| "stdin already closed".to_string())?;
        stdin.write_all(s.as_bytes()).map_err(|e| e.to_string())?;
        stdin.flush().map_err(|e| e.to_string())?;
        Ok(i32::try_from(s.len()).unwrap_or(i32::MAX))
    }
}
#[allow(dead_code)]
pub fn korr_spawn_process(cmd: &str, args: &[String]) -> Result<KorrChild, String> {
    std::process::Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map(|c| KorrChild(std::sync::Mutex::new(c)))
        .map_err(|e| e.to_string())
}

#[allow(dead_code)]
pub struct KorrMutex<T>(pub std::sync::Arc<std::sync::Mutex<T>>);
impl<T> Clone for KorrMutex<T> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}
#[allow(dead_code)]
impl<T> KorrMutex<T> {
    pub fn new(v: T) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(v)))
    }
    pub fn lock_set(&self, v: T) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *g = v;
    }
}
#[allow(dead_code)]
impl<T: Clone> KorrMutex<T> {
    pub fn lock_get(&self) -> T {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[allow(dead_code)]
#[derive(Clone)]
pub struct KorrAtomicInt(pub std::sync::Arc<std::sync::atomic::AtomicI32>);
#[allow(dead_code)]
impl KorrAtomicInt {
    pub fn new(v: i32) -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicI32::new(v)))
    }
    pub fn load(&self) -> i32 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
    pub fn store(&self, v: i32) {
        self.0.store(v, std::sync::atomic::Ordering::SeqCst);
    }
    pub fn fetch_add(&self, n: i32) -> i32 {
        self.0.fetch_add(n, std::sync::atomic::Ordering::SeqCst)
    }
}

fn korr_flag_name(name: &str) -> String {
    if name.starts_with("--") {
        name.to_string()
    } else {
        format!("--{name}")
    }
}
fn korr_find_flag(name: &str) -> Option<String> {
    let flag = korr_flag_name(name);
    let eq = format!("{flag}=");
    let mut args = std::env::args().skip(1);
    let mut found = None;
    while let Some(a) = args.next() {
        if let Some(val) = a.strip_prefix(&eq) {
            found = Some(val.to_string());
        } else if a == flag {
            if let Some(val) = args.next() {
                found = Some(val);
            }
        }
    }
    found
}
#[allow(dead_code)]
pub fn korr_flag_str(name: &str, default: &str) -> String {
    korr_find_flag(name).unwrap_or_else(|| default.to_string())
}
#[allow(dead_code)]
pub fn korr_flag_int(name: &str, default: i32) -> i32 {
    korr_find_flag(name)
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(default)
}
#[allow(dead_code)]
pub fn korr_flag_bool(name: &str) -> bool {
    let flag = korr_flag_name(name);
    let eq = format!("{flag}=");
    let mut found = false;
    for a in std::env::args().skip(1) {
        if a == flag {
            found = true;
        } else if let Some(val) = a.strip_prefix(&eq) {
            found = matches!(val, "true" | "1" | "yes");
        }
    }
    found
}
#[allow(dead_code)]
pub fn korr_log(level: &str, msg: &str) {
    eprintln!("[{level}] {} {msg}", korr_now_iso());
}

"#;

// ============================================================================
//  ANONYMOUS UNIONS — synthesize concrete Rust enums before items
// ============================================================================

// Korr's `(A | B)` union types have no direct Rust equivalent, so we hoist every
// concrete union into a top-level `pub enum KorrUnion_...` in deterministic order.
fn emit_unions(out: &mut Out, ck: &Checked) {
    for (name, members) in collect_unions(ck) {
        out.line("#[allow(dead_code)]");
        out.line("#[derive(Clone, Debug, PartialEq)]");
        out.line(&format!("pub enum {name} {{"));
        out.level += 1;
        for m in &members {
            let vname = union_variant_name(m);
            out.line(&format!("{vname}({}),", m.rust()));
        }
        out.level -= 1;
        out.line("}");
    }
}

fn collect_unions(ck: &Checked) -> BTreeMap<String, Vec<Ty>> {
    let mut map = BTreeMap::new();
    for f in &ck.index.funcs {
        for p in &f.params {
            walk_union_tys(&p.ty, &mut map);
        }
        walk_union_tys(&f.ret, &mut map);
    }
    for s in &ck.index.structs {
        for (_, t) in &s.fields {
            walk_union_tys(t, &mut map);
        }
    }
    for e in &ck.index.enums {
        for (_, ts) in &e.variants {
            for t in ts {
                walk_union_tys(t, &mut map);
            }
        }
    }
    for t in ck.const_types.values() {
        walk_union_tys(t, &mut map);
    }
    for t in ck.exprs.values() {
        walk_union_tys(t, &mut map);
    }
    map
}

fn ty_concrete(ty: &Ty) -> bool {
    match ty {
        Ty::Param(_) | Ty::Infer => false,
        Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) => ty_concrete(t),
        Ty::Result(a, b) => ty_concrete(a) && ty_concrete(b),
        Ty::Union(ms) | Ty::Tuple(ms) => ms.iter().all(ty_concrete),
        Ty::Named { args, .. } => args.iter().all(ty_concrete),
        Ty::Fn { params, ret } => params.iter().all(ty_concrete) && ty_concrete(ret),
        Ty::Closure { params, ret } => {
            params.iter().all(ty_concrete) && ret.as_ref().is_none_or(|r| ty_concrete(r))
        }
        _ => true,
    }
}

fn walk_union_tys(ty: &Ty, map: &mut BTreeMap<String, Vec<Ty>>) {
    match ty {
        Ty::Union(ms) => {
            if ty_concrete(ty) {
                map.entry(union_rust_name(ms)).or_insert_with(|| ms.clone());
            }
            for m in ms {
                walk_union_tys(m, map);
            }
        }
        Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) => walk_union_tys(t, map),
        Ty::Result(a, b) => {
            walk_union_tys(a, map);
            walk_union_tys(b, map);
        }
        Ty::Tuple(xs) => {
            for x in xs {
                walk_union_tys(x, map);
            }
        }
        Ty::Named { args, .. } => {
            for a in args {
                walk_union_tys(a, map);
            }
        }
        Ty::Fn { params, ret } => {
            for p in params {
                walk_union_tys(p, map);
            }
            walk_union_tys(ret, map);
        }
        Ty::Closure { params, ret } => {
            for p in params {
                walk_union_tys(p, map);
            }
            if let Some(r) = ret {
                walk_union_tys(r, map);
            }
        }
        _ => {}
    }
}

// ============================================================================
//  TOP-LEVEL ITEMS & MODULES — structs, enums, traits, impls, and FFI
// ============================================================================

fn join_path(prefix: &[String], name: &str) -> Vec<String> {
    let mut p = prefix.to_vec();
    p.push(name.to_string());
    p
}

fn emit_items(
    out: &mut Out,
    ck: &Checked,
    items: &[Item],
    prefix: &[String],
    split: bool,
    files: &mut Vec<(String, String)>,
    parent: &str,
) {
    for item in items {
        match item {
            Item::Struct(s) => emit_struct(out, ck, s, prefix),
            Item::Enum(e) => emit_enum(out, ck, e, prefix),
            Item::Trait(tr) => emit_trait(out, ck, tr, prefix),
            Item::Const(c) => emit_const_item(out, ck, c, prefix),
            Item::Static(s) => emit_static_item(out, ck, s, prefix),
            Item::Fn(f) => emit_fn(
                out,
                ck,
                f,
                prefix,
                f.is_pub || !prefix.is_empty(),
                None,
                true,
                prefix.is_empty() && !f.test,
            ),
            Item::Impl(im) => emit_impl(out, ck, im, prefix),
            Item::Extern(ex) => emit_extern(out, ck, ex, prefix),
            Item::Mod(m) => {
                let is_pub = m.is_pub || (!prefix.is_empty() && !ck.index.scope_has_pub(prefix));
                let pub_prefix = if is_pub { "pub " } else { "" };
                if split {
                    out.line(&format!("{pub_prefix}mod {};", m.name));
                    if let Some(items) = &m.items {
                        let child = child_rs(parent, &m.name);
                        let kr_file = if m.origin.is_empty() {
                            out.kr_file.clone()
                        } else {
                            format!("{}.kr", m.origin)
                        };
                        let mut nested = Out::new(out.spans, kr_file);
                        nested.line("#[allow(unused_imports)]");
                        nested.line("use crate::korr_prelude::*;");
                        let mut p = prefix.to_vec();
                        p.push(m.name.clone());
                        emit_items(&mut nested, ck, items, &p, true, files, &child);
                        files.push((child, nested.buf));
                    }
                } else {
                    out.line(&format!("{pub_prefix}mod {} {{", m.name));
                    out.level += 1;
                    if let Some(items) = &m.items {
                        let mut p = prefix.to_vec();
                        p.push(m.name.clone());
                        let prev_file = if m.origin.is_empty() {
                            None
                        } else {
                            Some(std::mem::replace(
                                &mut out.kr_file,
                                format!("{}.kr", m.origin),
                            ))
                        };
                        emit_items(out, ck, items, &p, false, files, parent);
                        if let Some(prev) = prev_file {
                            out.kr_file = prev;
                        }
                    }
                    out.level -= 1;
                    out.line("}");
                }
            }
            Item::Use(u) => {
                let segs: Vec<String> = u.path.segs.iter().map(|s| s.name.clone()).collect();
                let path = if ck.import_const_fns.contains(&segs) && !segs.is_empty() {
                    let mut p = segs;
                    let last = p.pop().unwrap();
                    p.push(format!("__korr_const_{last}"));
                    p.join("::")
                } else {
                    segs.join("::")
                };
                out.line(&format!("use {path};"));
            }
        }
    }
}

fn emit_const_item(out: &mut Out, ck: &Checked, c: &ConstItem, prefix: &[String]) {
    let vis = if c.is_pub || !prefix.is_empty() {
        "pub "
    } else {
        ""
    };
    let path = join_path(prefix, &c.name);
    let ty = ck
        .const_types
        .get(&path)
        .cloned()
        .or_else(|| c.ty.as_ref().map(|t| ty_of(t, &[])))
        .or_else(|| ck.exprs.get(&c.expr.id).cloned())
        .unwrap_or(Ty::Unit);
    let empty_views = ViewMap::new();
    let val = emit_expr(ck, &c.expr, prefix, &empty_views);
    // Function-valued or non-const-evaluable Korr `const`s lower to a zero-arg
    // Rust fn (`__korr_const_NAME`) so `String::from(...)` etc. still compile.
    if ck.const_is_fn.contains(&c.expr.id) {
        out.line(&format!(
            "#[allow(dead_code, non_snake_case)] {vis}fn __korr_const_{}() -> {} {{ {val} }}",
            c.name,
            ty.rust()
        ));
    } else {
        out.line(&format!("{vis}const {}: {} = {val};", c.name, ty.rust()));
    }
}

fn emit_static_item(out: &mut Out, ck: &Checked, s: &StaticItem, prefix: &[String]) {
    let vis = if s.is_pub || !prefix.is_empty() {
        "pub "
    } else {
        ""
    };
    let path = join_path(prefix, &s.name);
    let ty = ck
        .const_types
        .get(&path)
        .cloned()
        .or_else(|| s.ty.as_ref().map(|t| ty_of(t, &[])))
        .or_else(|| ck.exprs.get(&s.expr.id).cloned())
        .unwrap_or(Ty::Unit);
    let empty_views = ViewMap::new();
    let val = emit_expr(ck, &s.expr, prefix, &empty_views);
    out.line(&format!("{vis}static {}: {} = {val};", s.name, ty.rust()));
}

fn child_rs(parent: &str, name: &str) -> String {
    if parent == "main.rs" {
        format!("{name}.rs")
    } else {
        format!("{}/{name}.rs", parent.trim_end_matches(".rs"))
    }
}

fn emit_implicit_display(out: &mut Out, name: &str, generics: &[String]) {
    let impl_gens = if generics.is_empty() {
        String::new()
    } else {
        let bounds: Vec<(String, Vec<String>)> = generics
            .iter()
            .map(|g| (g.clone(), vec!["std::fmt::Debug".into()]))
            .collect();
        gen_list_bounded(generics, &bounds)
    };
    let ty_gens = gen_list(generics);
    out.line(&format!(
        "impl{impl_gens} std::fmt::Display for {name}{ty_gens} {{"
    ));
    out.level += 1;
    out.line("fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {");
    out.level += 1;
    out.line("write!(f, \"{self:?}\")");
    out.level -= 1;
    out.line("}");
    out.level -= 1;
    out.line("}");
}

fn emit_struct(out: &mut Out, ck: &Checked, s: &StructItem, prefix: &[String]) {
    let ty = Ty::Named {
        path: vec![s.name.clone()],
        args: s.generics.iter().map(|g| Ty::Param(g.clone())).collect(),
    };
    let canon = join_path(prefix, &s.name);
    let has_drop = ck.index.has_drop(&canon);
    let is_copy = !has_drop
        && (ck.index.is_copy(&ty)
            || s.fields
                .iter()
                .all(|f| ck.index.is_copy(&ty_of(&f.ty, &s.generics))));
    if s.repr_c {
        out.line("#[repr(C)]");
    }
    let need_debug = ck.debug_types.contains(&canon);
    let need_union = ck.union_types.contains(&canon);
    let need_clone = !has_drop && ck.clone_types.contains(&canon);
    match (is_copy, need_debug, need_union, need_clone) {
        (true, _, true, _) => out.line("#[derive(Clone, Copy, Debug, PartialEq)]"),
        (false, _, true, _) => out.line("#[derive(Clone, Debug, PartialEq)]"),
        (true, true, false, _) => out.line("#[derive(Clone, Copy, Debug)]"),
        (true, false, false, _) => out.line("#[derive(Clone, Copy)]"),
        (false, true, false, true) => out.line("#[derive(Clone, Debug)]"),
        (false, true, false, false) => out.line("#[derive(Debug)]"),
        (false, false, false, true) => out.line("#[derive(Clone)]"),
        (false, false, false, false) => {}
    }
    let gens = gen_list(&s.generics);
    out.line(&format!("pub struct {}{gens} {{", s.name));
    out.level += 1;
    for f in &s.fields {
        out.line(&format!(
            "pub {}: {},",
            f.name,
            ty_of(&f.ty, &s.generics).rust()
        ));
    }
    out.level -= 1;
    out.line("}");
    if ck.display_types.contains(&canon) && !ck.index.has_display(&canon) {
        emit_implicit_display(out, &s.name, &s.generics);
    }
}

fn ty_mentions(ty: &Ty, name: &str) -> bool {
    matches!(ty, Ty::Named { path, .. } if path.last().map(String::as_str) == Some(name))
}

fn emit_enum(out: &mut Out, ck: &Checked, e: &EnumItem, prefix: &[String]) {
    let has_drop = ck.index.has_drop(&join_path(prefix, &e.name));
    let all_copy = !has_drop
        && e.variants.iter().all(|v| {
            v.fields.iter().all(|t| {
                let fty = ty_of(t, &e.generics);
                !ty_mentions(&fty, &e.name)
                    && (matches!(fty, Ty::Param(_)) || ck.index.is_copy(&fty))
            })
        });
    let need_debug = ck.debug_types.contains(&join_path(prefix, &e.name));
    let need_union = ck.union_types.contains(&join_path(prefix, &e.name));
    match (all_copy, need_debug, need_union) {
        (true, _, true) => out.line("#[derive(Clone, Copy, Debug, PartialEq)]"),
        (false, _, true) => out.line("#[derive(Clone, Debug, PartialEq)]"),
        (true, true, false) => out.line("#[derive(Clone, Copy, Debug)]"),
        (true, false, false) => out.line("#[derive(Clone, Copy)]"),
        (false, true, false) => out.line("#[derive(Clone, Debug)]"),
        (false, false, false) => out.line("#[derive(Clone)]"),
    }
    let gens = gen_list(&e.generics);
    out.line(&format!("pub enum {}{gens} {{", e.name));
    out.level += 1;
    for v in &e.variants {
        if v.fields.is_empty() {
            out.line(&format!("{},", v.name));
        } else {
            let fs = v
                .fields
                .iter()
                .map(|t| {
                    let fty = ty_of(t, &e.generics);
                    // Self-referential enum fields get boxed automatically so Rust doesn't
                    // complain about infinite size (`E0072`).
                    if ty_mentions(&fty, &e.name) {
                        format!("Box<{}>", fty.rust())
                    } else {
                        fty.rust()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            out.line(&format!("{}({fs}),", v.name));
        }
    }
    out.level -= 1;
    out.line("}");
    let canon = join_path(prefix, &e.name);
    if ck.display_types.contains(&canon) && !ck.index.has_display(&canon) {
        emit_implicit_display(out, &e.name, &e.generics);
    }
}

fn gen_list(g: &[String]) -> String {
    if g.is_empty() {
        String::new()
    } else {
        format!("<{}>", g.join(", "))
    }
}

fn gen_list_bounded(g: &[String], bounds: &[(String, Vec<String>)]) -> String {
    if g.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = g
        .iter()
        .map(|name| {
            if let Some((_, bs)) = bounds.iter().find(|(n, _)| n == name) {
                if !bs.is_empty() {
                    return format!("{name}: {}", bs.join(" + "));
                }
            }
            name.clone()
        })
        .collect();
    format!("<{}>", parts.join(", "))
}

fn emit_trait(out: &mut Out, ck: &Checked, tr: &TraitItem, prefix: &[String]) {
    let vis = if tr.is_pub || !prefix.is_empty() {
        "pub "
    } else {
        ""
    };
    out.line(&format!("{vis}trait {} {{", tr.name));
    out.level += 1;
    for f in &tr.fns {
        emit_fn(out, ck, f, prefix, false, None, false, false);
    }
    out.level -= 1;
    out.line("}");
}

#[allow(clippy::too_many_arguments)]
fn emit_fn(
    out: &mut Out,
    ck: &Checked,
    f: &FnItem,
    prefix: &[String],
    public: bool,
    abi_wrap: Option<&str>,
    lower_views: bool,
    install_hook: bool,
) {
    // `fn main() i32!E` gets wrapped in a Rust `fn main()` that prints any `Err`
    // and exits with the returned code, because Rust's `Termination` isn't our vibe.
    let is_main = install_hook && f.name == "main" && f.body.is_some();
    let entry = f.name == "main"
        && f.ret
            .as_ref()
            .is_some_and(|t| matches!(ty_of(t, &f.generics), Ty::Result(ok, _) if *ok == Ty::Int));
    if entry {
        out.line("fn main() {");
        if is_main {
            out.level += 1;
            out.emit_panic_hook_placeholder();
            out.level -= 1;
        }
        out.line("    let code = match korr_entry() {");
        out.line("        Ok(code) => code,");
        out.line("        Err(err) => {");
        out.line("            eprintln!(\"{err}\");");
        out.line("            1");
        out.line("        }");
        out.line("    };");
        out.line("    std::process::exit(code);");
        out.line("}");
    }
    if f.test {
        out.line("#[test]");
    }
    let mut sig = String::new();
    if public {
        sig.push_str("pub ");
    }
    sig.push_str("fn ");
    sig.push_str(if entry { "korr_entry" } else { f.name.as_str() });
    sig.push_str(&gen_list_bounded(&f.generics, &f.generic_bounds));
    sig.push('(');
    let mut views = ViewMap::new();
    for (i, p) in f.params.iter().enumerate() {
        if i > 0 {
            sig.push_str(", ");
        }
        sig.push_str(&emit_param(ck, p, &f.generics, lower_views));
        if lower_views && !p.is_self && p.mode == Mode::R {
            if let Some(t) = &p.ty {
                let ty = ty_of(t, &f.generics);
                if matches!(ty, Ty::String | Ty::Vec(_)) {
                    views.insert(p.name.clone(), ty);
                }
            }
        }
    }
    sig.push(')');
    if let Some(ret) = &f.ret {
        sig.push_str(" -> ");
        sig.push_str(&ty_of(ret, &f.generics).rust());
    }
    if f.body.is_none() {
        sig.push(';');
        out.line(&sig);
        return;
    }
    sig.push_str(" {");
    out.line(&sig);
    out.level += 1;
    if is_main && !entry {
        out.emit_panic_hook_placeholder();
    }
    if let Some(body) = &f.body {
        let value = f.ret.is_some();
        if let Some(abi) = abi_wrap {
            if body.stmts.len() == 1 {
                if let StmtKind::Expr(e) = &body.stmts[0].kind {
                    let call = emit_expr(ck, e, prefix, &views);
                    out.line(&format!("unsafe {{ {abi}::{call} }}"));
                }
            }
        } else {
            emit_block(out, ck, body, prefix, value, &views);
        }
    }
    out.level -= 1;
    out.line("}");
}

fn emit_param(ck: &Checked, p: &Param, generics: &[String], lower_views: bool) -> String {
    if p.is_self {
        return match p.mode {
            Mode::W => "&mut self".into(),
            Mode::Own => "self".into(),
            Mode::R => "&self".into(),
        };
    }
    let ty =
        p.ty.as_ref()
            .map(|t| ty_of(t, generics))
            .unwrap_or(Ty::Unit);
    // Read-only String/Vec params in normal functions lower to `&str` / `&[T]`
    // so callers can pass literals or slices without allocating.
    if lower_views && p.mode == Mode::R {
        match &ty {
            Ty::String => return format!("{}: &str", p.name),
            Ty::Vec(inner) => return format!("{}: &[{}]", p.name, inner.rust()),
            _ => {}
        }
    }
    let rust = ty.rust();
    let copied = ck.index.is_copy(&ty);
    match p.mode {
        Mode::W => format!("{}: &mut {rust}", p.name),
        Mode::R if !copied => format!("{}: &{rust}", p.name),
        _ => format!("{}: {rust}", p.name),
    }
}

fn emit_impl(out: &mut Out, ck: &Checked, im: &ImplItem, prefix: &[String]) {
    let ty = ty_of(&im.ty, &[]).rust();
    if im.trait_name.as_deref() == Some("Display")
        && !ck
            .index
            .traits
            .iter()
            .any(|t| t.path.last().map(String::as_str) == Some("Display"))
    {
        out.line(&format!("impl std::fmt::Display for {ty} {{"));
        out.level += 1;
        out.line("fn fmt(&self, __korr_f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {");
        out.level += 1;
        if let Some(f) = im.fns.iter().find(|f| f.name == "fmt") {
            if let Some(body) = &f.body {
                out.line("let __korr_s: String = (|| -> String {");
                out.level += 1;
                let empty_views = ViewMap::new();
                emit_block(out, ck, body, prefix, true, &empty_views);
                out.level -= 1;
                out.line("})();");
                out.line("write!(__korr_f, \"{__korr_s}\")");
            }
        }
        out.level -= 1;
        out.line("}");
        out.level -= 1;
        out.line("}");
        return;
    }
    if let Some(trait_name) = &im.trait_name {
        out.line(&format!("impl {trait_name} for {ty} {{"));
    } else {
        out.line(&format!("impl {ty} {{"));
    }
    out.level += 1;
    for f in &im.fns {
        let public = if im.trait_name.is_some() {
            false
        } else {
            f.is_pub || !prefix.is_empty()
        };
        emit_fn(
            out,
            ck,
            f,
            prefix,
            public,
            None,
            im.trait_name.is_none(),
            false,
        );
    }
    out.level -= 1;
    out.line("}");
}

fn emit_extern(out: &mut Out, ck: &Checked, ex: &ExternItem, prefix: &[String]) {
    if let Some(crate_prefix) = rust_crate_prefix(&ex.abi) {
        let public = !prefix.is_empty();
        for f in &ex.fns {
            emit_rust_extern(out, ck, f, crate_prefix, public);
        }
        return;
    }
    if ex.abi == "C" {
        out.line("extern \"C\" {");
        out.level += 1;
        for f in &ex.fns {
            emit_fn(out, ck, f, prefix, false, None, false, false);
        }
        out.level -= 1;
        out.line("}");
        return;
    }
    for f in &ex.fns {
        emit_fn(out, ck, f, prefix, false, Some(&ex.abi), false, false);
    }
}

fn rust_crate_prefix(abi: &str) -> Option<&str> {
    // `Rust\n{prefix}` stashes the crate prefix; bare `Rust` has none.
    if abi == "Rust" {
        Some("")
    } else {
        abi.strip_prefix("Rust\n")
    }
}

fn emit_rust_extern(out: &mut Out, ck: &Checked, f: &FnItem, crate_prefix: &str, public: bool) {
    let korr_name = last_path_seg(&f.name);
    let mut sig = String::new();
    if public {
        sig.push_str("pub ");
    }
    sig.push_str("fn ");
    sig.push_str(korr_name);
    sig.push_str(&gen_list(&f.generics));
    sig.push('(');
    for (i, p) in f.params.iter().enumerate() {
        if i > 0 {
            sig.push_str(", ");
        }
        sig.push_str(&emit_param(ck, p, &f.generics, false));
    }
    sig.push(')');
    let ret = f.ret.as_ref().map(|t| ty_of(t, &f.generics));
    if let Some(ret) = &ret {
        sig.push_str(" -> ");
        sig.push_str(&ret.rust());
    }
    sig.push_str(" {");
    out.line(&sig);
    out.level += 1;
    let target = if crate_prefix.is_empty() {
        f.name.clone()
    } else {
        format!("{crate_prefix}::{}", f.name)
    };
    let args = f
        .params
        .iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let call = format!("{target}({args})");
    // Korr `T!String` is Result<T, String>; foreign Results need an error adapter.
    let body = if ret.as_ref().is_some_and(result_string_err) {
        format!("{call}.map_err(|e| e.to_string())")
    } else {
        call
    };
    out.line(&body);
    out.level -= 1;
    out.line("}");
}

fn result_string_err(ty: &Ty) -> bool {
    matches!(ty, Ty::Result(_, err) if err.as_ref() == &Ty::String)
}

fn last_path_seg(name: &str) -> &str {
    name.rsplit_once("::").map_or(name, |(_, last)| last)
}

fn channel_type_arg(ck: &Checked, call: &Expr) -> String {
    let Some(Ty::Tuple(parts)) = ck.exprs.get(&call.id) else {
        return "_".into();
    };
    let Some(left) = parts.first() else {
        return "_".into();
    };
    match left {
        Ty::Named { args, .. } => args.first().map(Ty::rust).unwrap_or_else(|| "_".into()),
        _ => "_".into(),
    }
}

// ============================================================================
//  STATEMENTS & CONTROL FLOW — blocks, bindings, loops, and select
// ============================================================================

// Rebinding a name shadows any outer `&str` / `&[T]` view with a fresh local.
fn drop_pat_views(pat: &Pat, views: &mut ViewMap) {
    match pat {
        Pat::Wild | Pat::Lit(_) | Pat::Range { .. } => {}
        Pat::Bind(n, _) => {
            views.remove(n);
        }
        Pat::Variant { fields, .. } | Pat::Tuple(fields, _) | Pat::Or(fields) => {
            for f in fields {
                drop_pat_views(f, views);
            }
        }
        Pat::Struct { fields, .. } => {
            for (fname, sub) in fields {
                match sub {
                    None => {
                        views.remove(fname);
                    }
                    Some(p) => drop_pat_views(p, views),
                }
            }
        }
    }
}

fn emit_block(
    out: &mut Out,
    ck: &Checked,
    b: &Block,
    prefix: &[String],
    value: bool,
    views: &ViewMap,
) {
    let mut cur_views = views.clone();
    let last = b.stmts.len().saturating_sub(1);
    for (i, stmt) in b.stmts.iter().enumerate() {
        let tail = value && i == last;
        emit_stmt(out, ck, stmt, prefix, tail, &mut cur_views);
    }
}

fn emit_stmt(
    out: &mut Out,
    ck: &Checked,
    s: &Stmt,
    prefix: &[String],
    tail: bool,
    views: &mut ViewMap,
) {
    out.pending = Some((s.span.line, s.span.col));
    match &s.kind {
        StmtKind::Let {
            mutable,
            pat,
            ty,
            init,
            ..
        } => {
            let lhs = emit_let_pat(pat, *mutable);
            let init = emit_expr(ck, init, prefix, views);
            if let Some(t) = ty {
                let resolved = ty_of(t, &[]);
                out.line(&format!("let {lhs}: {} = {init};", resolved.rust()));
            } else {
                out.line(&format!("let {lhs} = {init};"));
            }
            drop_pat_views(pat, views);
        }
        StmtKind::Const { name, ty, expr, .. } => {
            let resolved_ty = ty
                .as_ref()
                .map(|t| ty_of(t, &[]))
                .or_else(|| ck.exprs.get(&expr.id).cloned())
                .unwrap_or(Ty::Unit);
            let val = emit_expr(ck, expr, prefix, views);
            if ck.const_is_fn.contains(&expr.id) {
                out.line(&format!(
                    "#[allow(dead_code, non_snake_case)] fn __korr_const_{name}_{}() -> {} {{ {val} }}",
                    expr.id,
                    resolved_ty.rust()
                ));
            } else {
                out.line(&format!("const {name}: {} = {val};", resolved_ty.rust()));
            }
        }
        StmtKind::Defer(expr) => {
            // RAII drop guard runs the deferred expr when the enclosing Rust block unwinds or returns.
            let val = emit_expr(ck, expr, prefix, views);
            out.line(&format!(
                "let _korr_defer_{} = KorrDefer(Some(|| {{ let _ = {val}; }}));",
                expr.id
            ));
        }
        StmtKind::Return(e) => {
            let e = emit_expr(ck, e, prefix, views);
            out.line(&format!("return {e};"));
        }
        StmtKind::For {
            name,
            start,
            end,
            inclusive,
            parallel,
            body,
            ..
        } => {
            let a = emit_expr(ck, start, prefix, views);
            let b = emit_expr(ck, end, prefix, views);
            let mut inner_views = views.clone();
            inner_views.remove(name);
            if let Some(threads_opt) = parallel {
                let t_expr = threads_opt
                    .as_ref()
                    .map(|t| emit_expr(ck, t, prefix, views))
                    .unwrap_or_else(|| "korr_cpu_count()".into());
                let end_adj = if *inclusive { " + 1" } else { "" };
                let loop_range = if *inclusive {
                    "(__lo as i32)..=((__hi - 1) as i32)"
                } else {
                    "(__lo as i32)..(__hi as i32)"
                };
                out.line("{");
                out.level += 1;
                out.line(&format!("let __start = ({a}) as i64;"));
                out.line(&format!("let __end = ({b}) as i64{end_adj};"));
                out.line("let __total = __end - __start;");
                out.line("if __total > 0 {");
                out.level += 1;
                out.line(&format!(
                    "let __threads = ({t_expr} as i64).clamp(1, __total);"
                ));
                out.line("let __worker = |__lo: i64, __hi: i64| {");
                out.level += 1;
                out.line(&format!("for {name} in {loop_range} {{"));
                out.level += 1;
                emit_block(out, ck, body, prefix, false, &inner_views);
                out.level -= 1;
                out.line("}");
                out.level -= 1;
                out.line("};");
                out.line("if __threads == 1 {");
                out.level += 1;
                out.line("__worker(__start, __end);");
                out.level -= 1;
                out.line("} else {");
                out.level += 1;
                out.line("let __base = __total / __threads;");
                out.line("let __rem = __total % __threads;");
                out.line("let __work = &__worker;");
                out.line("std::thread::scope(|__s| {");
                out.level += 1;
                out.line("for __t in 0..__threads {");
                out.level += 1;
                out.line("let __lo = __start + __t * __base + __t.min(__rem);");
                out.line("let __hi = __lo + __base + if __t < __rem { 1 } else { 0 };");
                out.line("__s.spawn(move || __work(__lo, __hi));");
                out.level -= 1;
                out.line("}");
                out.level -= 1;
                out.line("});");
                out.level -= 1;
                out.line("}");
                out.level -= 1;
                out.line("}");
                out.level -= 1;
                out.line("}");
            } else {
                let dots = if *inclusive { "..=" } else { ".." };
                out.line(&format!("for {name} in {a}{dots}{b} {{"));
                out.level += 1;
                emit_block(out, ck, body, prefix, false, &inner_views);
                out.level -= 1;
                out.line("}");
            }
        }
        StmtKind::ForIn { pat, iter, body } => {
            let it = emit_expr(ck, iter, prefix, views);
            let name = emit_for_pat(pat);
            out.line(&format!("for {name} in {it} {{"));
            out.level += 1;
            let mut inner_views = views.clone();
            drop_pat_views(pat, &mut inner_views);
            emit_block(out, ck, body, prefix, false, &inner_views);
            out.level -= 1;
            out.line("}");
        }
        StmtKind::Break => out.line("break;"),
        StmtKind::Continue => out.line("continue;"),
        StmtKind::While { cond, body } => {
            let c = emit_expr(ck, cond, prefix, views);
            out.line(&format!("while {c} {{"));
            out.level += 1;
            emit_block(out, ck, body, prefix, false, views);
            out.level -= 1;
            out.line("}");
        }
        StmtKind::Loop { body } => {
            out.line("loop {");
            out.level += 1;
            emit_block(out, ck, body, prefix, false, views);
            out.level -= 1;
            out.line("}");
        }
        StmtKind::Unsafe { body } => {
            out.line("unsafe {");
            out.level += 1;
            emit_block(out, ck, body, prefix, tail, views);
            out.level -= 1;
            out.line("}");
        }
        StmtKind::If { cond, then, els } => emit_if(out, ck, cond, then, els, prefix, tail, views),
        StmtKind::Assign { place, op, expr } => {
            let p = emit_place(ck, place, prefix, views);
            let e = emit_expr(ck, expr, prefix, views);
            if *op == AssignOp::Add && ck.exprs.get(&place.id) == Some(&Ty::String) {
                out.line(&format!("{p}.push_str(&{e});"));
            } else if *op != AssignOp::Eq
                && matches!(ck.exprs.get(&place.id), Some(Ty::Array(_, _)))
            {
                if let Some(Ty::Array(elem, n)) = ck.exprs.get(&place.id) {
                    let rhs_val = if ck.place_mode.get(&expr.id) == Some(&Mode::W) {
                        format!("*({e})")
                    } else {
                        e
                    };
                    let lhs_ref = if ck.place_mode.get(&place.id) == Some(&Mode::W) {
                        format!("&mut (*({p}))")
                    } else {
                        format!("&mut ({p})")
                    };
                    let rhs_elem = if matches!(ck.exprs.get(&expr.id), Some(Ty::Array(_, _))) {
                        "__rhs[__i]"
                    } else {
                        "__rhs"
                    };
                    let step = if elem.integer() {
                        let upd = emit_int_binop(
                            Some(elem),
                            assign_bin(op).unwrap(),
                            "__lhs[__i]",
                            rhs_elem,
                        )
                        .unwrap();
                        format!("__lhs[__i] = {upd};")
                    } else {
                        let sym = assign_sym(op);
                        format!("__lhs[__i] {sym} {rhs_elem};")
                    };
                    out.line(&format!(
                        "{{ let __rhs = {rhs_val}; let __lhs = {lhs_ref}; for __i in 0..{n} {{ {step} }} }}"
                    ));
                }
            } else if place_stable(place) {
                if let Some(text) = emit_int_update(&p, e.as_str(), op, ck.exprs.get(&place.id)) {
                    out.line(&text);
                } else {
                    let sym = assign_sym(op);
                    out.line(&format!("{p} {sym} {e};"));
                }
            } else if let Some(text) = emit_index_update(ck, place, op, &e, prefix, views) {
                out.line(&text);
            } else {
                let sym = assign_sym(op);
                out.line(&format!("{p} {sym} {e};"));
            }
        }
        StmtKind::Select { arms } => {
            // Poll channels in a 1ms sleep loop; not epoll, but zero dependencies and works everywhere.
            out.line("{");
            out.level += 1;
            out.line("let __korr_select_start = std::time::Instant::now();");
            out.line("loop {");
            out.level += 1;
            for arm in arms {
                match &arm.kind {
                    SelectArmKind::Recv { ident, channel, .. } => {
                        let ch = emit_place(ck, channel, prefix, views);
                        out.line(&format!("if let Ok({ident}) = {ch}.try_recv() {{"));
                        out.level += 1;
                        let mut arm_views = views.clone();
                        arm_views.remove(ident);
                        emit_block(out, ck, &arm.body, prefix, false, &arm_views);
                        out.line("break;");
                        out.level -= 1;
                        out.line("}");
                    }
                    SelectArmKind::Timeout(ms) => {
                        let ms_s = emit_expr(ck, ms, prefix, views);
                        out.line(&format!(
                            "if __korr_select_start.elapsed() >= std::time::Duration::from_millis(({ms_s}).max(0) as u64) {{"
                        ));
                        out.level += 1;
                        emit_block(out, ck, &arm.body, prefix, false, views);
                        out.line("break;");
                        out.level -= 1;
                        out.line("}");
                    }
                }
            }
            out.line("std::thread::sleep(std::time::Duration::from_millis(1));");
            out.level -= 1;
            out.line("}");
            out.level -= 1;
            out.line("}");
        }
        StmtKind::Expr(e) => {
            let text = emit_expr(ck, e, prefix, views);
            if tail && !ck.dropped.contains(&e.id) {
                out.line(&text);
            } else {
                out.line(&format!("{text};"));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_if(
    out: &mut Out,
    ck: &Checked,
    cond: &Expr,
    then: &Block,
    els: &Option<Else>,
    prefix: &[String],
    tail: bool,
    views: &ViewMap,
) {
    let c = emit_expr(ck, cond, prefix, views);
    out.line(&format!("if {c} {{"));
    out.level += 1;
    emit_block(out, ck, then, prefix, tail, views);
    out.level -= 1;
    match els {
        None => out.line("}"),
        Some(Else::Block(b)) => {
            out.line("} else {");
            out.level += 1;
            emit_block(out, ck, b, prefix, tail, views);
            out.level -= 1;
            out.line("}");
        }
        Some(Else::If(inner)) => {
            if let StmtKind::If { cond, then, els } = &inner.kind {
                let (rest, inner_map) = emit_if_inline(
                    ck,
                    cond,
                    then,
                    els,
                    prefix,
                    tail,
                    views,
                    &out.kr_file,
                    inner.span,
                );
                let base_rs_line = out.next_line();
                out.line(&format!("}} else {rest}"));
                for (r, f, l) in inner_map {
                    out.map.push((base_rs_line + r - 1, f, l));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_if_inline(
    ck: &Checked,
    cond: &Expr,
    then: &Block,
    els: &Option<Else>,
    prefix: &[String],
    tail: bool,
    views: &ViewMap,
    kr_file: &str,
    span: Span,
) -> (String, Vec<(u32, String, u32)>) {
    let mut nested = Out::new(false, kr_file);
    nested.pending = Some((span.line, span.col));
    emit_if(&mut nested, ck, cond, then, els, prefix, tail, views);
    (nested.buf.trim_end().to_string(), nested.map)
}

// ============================================================================
//  PLACES, VIEWS & UNION COERCIONS — borrow lowering and sub-union lifts
// ============================================================================

/// Emit an expression used as a place: no clone on indexed reads.
fn emit_place(ck: &Checked, e: &Expr, prefix: &[String], views: &ViewMap) -> String {
    match &e.kind {
        ExprKind::Index { expr, index } => {
            format!(
                "{}[({}) as usize]",
                emit_place(ck, expr, prefix, views),
                emit_expr(ck, index, prefix, views)
            )
        }
        ExprKind::Field { expr, name, .. } => {
            format!("{}.{}", emit_place(ck, expr, prefix, views), name)
        }
        _ => emit_expr(ck, e, prefix, views),
    }
}

fn is_view_str(e: &Expr, views: &ViewMap) -> bool {
    matches!(&e.kind, ExprKind::Path(p) if p.segs.len() == 1 && matches!(views.get(&p.segs[0].name), Some(Ty::String)))
}

fn is_view_vec(e: &Expr, views: &ViewMap) -> bool {
    matches!(&e.kind, ExprKind::Path(p) if p.segs.len() == 1 && matches!(views.get(&p.segs[0].name), Some(Ty::Vec(_))))
}

fn emit_as_str(ck: &Checked, e: &Expr, prefix: &[String], views: &ViewMap) -> String {
    if let ExprKind::Str(s) = &e.kind {
        format!("\"{}\"", escape(s))
    } else if is_view_str(e, views) {
        emit_expr(ck, e, prefix, views)
    } else {
        format!("{}.as_str()", emit_expr(ck, e, prefix, views))
    }
}

fn emit_as_str_method_arg(ck: &Checked, e: &Expr, prefix: &[String], views: &ViewMap) -> String {
    if is_view_str(e, views) {
        emit_expr(ck, e, prefix, views)
    } else {
        format!("{}.as_str()", emit_expr(ck, e, prefix, views))
    }
}

fn emit_as_slice(ck: &Checked, e: &Expr, prefix: &[String], views: &ViewMap) -> String {
    if is_view_vec(e, views) {
        emit_expr(ck, e, prefix, views)
    } else {
        format!("{}.as_slice()", emit_expr(ck, e, prefix, views))
    }
}

fn emit_as_ref(ck: &Checked, e: &Expr, prefix: &[String], views: &ViewMap) -> String {
    let s = emit_expr(ck, e, prefix, views);
    if matches!(ck.place_mode.get(&e.id), Some(Mode::R | Mode::W)) {
        s
    } else {
        format!("&{s}")
    }
}

fn qualify_union_enum(name: &str, prefix: &[String]) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("crate::{name}")
    }
}

// Lifts a narrow error/union into a wider `(A | B | C)` union enum via `.map_err(...)`.
fn emit_union_lift_fn(lift: &UnionLift, prefix: &[String]) -> String {
    match lift {
        UnionLift::Member { enum_name, variant } => {
            format!("{}::{variant}", qualify_union_enum(enum_name, prefix))
        }
        UnionLift::SubUnion {
            from_enum,
            to_enum,
            variants,
        } => {
            let fq_from = qualify_union_enum(from_enum, prefix);
            let fq_to = qualify_union_enum(to_enum, prefix);
            let arms = variants
                .iter()
                .map(|v| format!("{fq_from}::{v}(__x) => {fq_to}::{v}(__x)"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("|__e| match __e {{ {arms} }}")
        }
    }
}

fn emit_union_lift_val(lift: &UnionLift, val: &str, prefix: &[String]) -> String {
    match lift {
        UnionLift::Member { enum_name, variant } => {
            format!(
                "{}::{variant}({val})",
                qualify_union_enum(enum_name, prefix)
            )
        }
        UnionLift::SubUnion {
            from_enum,
            to_enum,
            variants,
        } => {
            let fq_from = qualify_union_enum(from_enum, prefix);
            let fq_to = qualify_union_enum(to_enum, prefix);
            let arms = variants
                .iter()
                .map(|v| format!("{fq_from}::{v}(__x) => {fq_to}::{v}(__x)"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("match {val} {{ {arms} }}")
        }
    }
}

// ============================================================================
//  EXPRESSIONS & PATTERN MATCHING — literals, ops, closures, and match arms
// ============================================================================

fn emit_expr(ck: &Checked, e: &Expr, prefix: &[String], views: &ViewMap) -> String {
    let raw = emit_expr_inner(ck, e, prefix, views);
    if ck.dyn_box.contains(&e.id) {
        if let Some(tr) = ck.dyn_box_traits.get(&e.id) {
            format!("(Box::new({raw}) as Box<dyn {tr}>)")
        } else {
            format!("Box::new({raw})")
        }
    } else {
        raw
    }
}

fn emit_expr_inner(ck: &Checked, e: &Expr, prefix: &[String], views: &ViewMap) -> String {
    match &e.kind {
        ExprKind::Int(n) => match ck.exprs.get(&e.id) {
            Some(Ty::Byte) => format!("{n}_u8"),
            Some(Ty::Long) => format!("{n}_i64"),
            Some(Ty::Uint) => format!("{n}_u32"),
            Some(Ty::Ulong) => format!("{n}_u64"),
            _ => n.to_string(),
        },
        ExprKind::Float(n) => {
            let mut s = format!("{n}");
            if !s.contains('.') {
                s.push_str(".0");
            }
            if ck.exprs.get(&e.id) == Some(&Ty::Float) {
                format!("{s}_f64")
            } else {
                s
            }
        }
        ExprKind::Str(s) => format!("String::from(\"{}\")", escape(s)),
        ExprKind::Interp(parts) => emit_interp(ck, parts, prefix, views),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Path(p) => {
            if let Some(cref) = ck.resolved_consts.get(&e.id) {
                if cref.is_fn {
                    if let Some(lid) = cref.local_id {
                        let last = p.segs.last().map(|s| s.name.as_str()).unwrap_or("");
                        return format!("__korr_const_{last}_{lid}()");
                    }
                    let mut segs: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
                    if let Some(last) = segs.pop() {
                        segs.push(format!("__korr_const_{last}"));
                    }
                    return format!("{}()", segs.join("::"));
                }
                return emit_path(p);
            }
            if p.segs.len() == 1 {
                if let Some(q) = qualify_variant(ck, e, &p.segs[0].name) {
                    return q;
                }
            }
            emit_path(p)
        }
        ExprKind::Unary { op, expr } => {
            let x = emit_expr(ck, expr, prefix, views);
            match op {
                // Integer negation wraps (two's complement) rather than panicking on MIN in debug builds.
                UnOp::Neg
                    if matches!(
                        ck.exprs.get(&expr.id),
                        Some(Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong)
                    ) =>
                {
                    let ty = ck
                        .exprs
                        .get(&expr.id)
                        .map(|t| t.rust())
                        .unwrap_or_else(|| "i32".into());
                    format!("{ty}::wrapping_neg({x})")
                }
                UnOp::Neg => format!("-{x}"),
                UnOp::Not => format!("!{x}"),
            }
        }
        ExprKind::Binary { op, left, right } => {
            let strlit = |x: &Expr| match &x.kind {
                ExprKind::Str(s) => Some(format!("\"{}\"", escape(s))),
                _ => None,
            };
            let l = strlit(left).unwrap_or_else(|| emit_expr(ck, left, prefix, views));
            let r = strlit(right).unwrap_or_else(|| emit_expr(ck, right, prefix, views));
            if *op == BinOp::Eq
                && (ck.exprs.get(&left.id) == Some(&Ty::String)
                    || ck.exprs.get(&right.id) == Some(&Ty::String))
            {
                let lh = emit_as_str(ck, left, prefix, views);
                let rh = emit_as_str(ck, right, prefix, views);
                format!("{lh} == {rh}")
            } else if *op == BinOp::Ne
                && (ck.exprs.get(&left.id) == Some(&Ty::String)
                    || ck.exprs.get(&right.id) == Some(&Ty::String))
            {
                let lh = emit_as_str(ck, left, prefix, views);
                let rh = emit_as_str(ck, right, prefix, views);
                format!("{lh} != {rh}")
            } else if matches!(op, BinOp::Eq | BinOp::Ne)
                && (is_view_vec(left, views) || is_view_vec(right, views))
            {
                let lh = emit_as_slice(ck, left, prefix, views);
                let rh = emit_as_slice(ck, right, prefix, views);
                format!("{lh} {} {rh}", bin(*op))
            } else if *op == BinOp::Add
                && (ck.exprs.get(&left.id) == Some(&Ty::String)
                    || ck.exprs.get(&right.id) == Some(&Ty::String))
            {
                format!("format!(\"{{}}{{}}\", {l}, {r})")
            } else if matches!(
                (ck.exprs.get(&e.id), op),
                (
                    Some(Ty::Array(_, _)),
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div
                )
            ) {
                let Some(Ty::Array(elem, n)) = ck.exprs.get(&e.id) else {
                    unreachable!()
                };
                let l_val = if ck.place_mode.get(&left.id) == Some(&Mode::W) {
                    format!("*({l})")
                } else {
                    l
                };
                let r_val = if ck.place_mode.get(&right.id) == Some(&Mode::W) {
                    format!("*({r})")
                } else {
                    r
                };
                let l_elem = if matches!(ck.exprs.get(&left.id), Some(Ty::Array(_, _))) {
                    "__l[__i]"
                } else {
                    "__l"
                };
                let r_elem = if matches!(ck.exprs.get(&right.id), Some(Ty::Array(_, _))) {
                    "__r[__i]"
                } else {
                    "__r"
                };
                let body = if elem.integer() {
                    emit_int_binop(Some(elem), *op, l_elem, r_elem).unwrap()
                } else {
                    format!("{l_elem} {} {r_elem}", bin(*op))
                };
                format!(
                    "{{ let __l = {l_val}; let __r = {r_val}; std::array::from_fn::<_, {n}, _>(|__i| {body}) }}"
                )
            } else if let Some(text) = emit_int_binop(ck.exprs.get(&e.id), *op, &l, &r) {
                text
            } else {
                let p = bin_prec(*op);
                let l_wrap = match &left.kind {
                    ExprKind::Binary { op: lop, .. } if bin_prec(*lop) < p => format!("({l})"),
                    ExprKind::Coalesce { .. } => format!("({l})"),
                    _ => l,
                };
                let r_wrap = match &right.kind {
                    ExprKind::Binary { op: rop, .. }
                        if bin_prec(*rop) < p
                            || (bin_prec(*rop) == p
                                && matches!(
                                    op,
                                    BinOp::Sub | BinOp::Div | BinOp::Rem | BinOp::Shl | BinOp::Shr
                                )) =>
                    {
                        format!("({r})")
                    }
                    ExprKind::Coalesce { .. } => format!("({r})"),
                    _ => r,
                };
                format!("{l_wrap} {} {r_wrap}", bin(*op))
            }
        }
        ExprKind::Call { callee, args, .. } => {
            let resolved = ck
                .resolved_calls
                .get(&e.id)
                .map(Vec::as_slice)
                .unwrap_or(args);
            emit_call(ck, callee, resolved, e, prefix, views)
        }
        ExprKind::Field { expr, name, .. } => {
            format!("{}.{}", emit_place(ck, expr, prefix, views), name)
        }
        ExprKind::Index { .. } => {
            // Indexing a non-Copy element (like `Vec<String>[i]`) clones out of the slot
            // so Korr's value-ish indexing doesn't trip Rust's "cannot move out of index".
            let place = emit_place(ck, e, prefix, views);
            match ck.exprs.get(&e.id) {
                Some(ty) if !ck.index.is_copy(ty) => format!("{place}.clone()"),
                _ => place,
            }
        }
        ExprKind::Cast { expr, ty } => {
            let inner = emit_expr(ck, expr, prefix, views);
            let wrapped = if matches!(
                expr.kind,
                ExprKind::Binary { .. } | ExprKind::Unary { .. } | ExprKind::Coalesce { .. }
            ) {
                format!("({inner})")
            } else {
                inner
            };
            format!("{wrapped} as {}", ty_of(ty, &[]).rust())
        }
        ExprKind::Try(inner) => {
            let s = emit_expr(ck, inner, prefix, views);
            let wrap = || {
                if matches!(
                    inner.kind,
                    ExprKind::If(_) | ExprKind::Match { .. } | ExprKind::Coalesce { .. }
                ) {
                    format!("({s})")
                } else {
                    s.clone()
                }
            };
            if ck.try_coerce.contains(&e.id) {
                format!("{}.map_err(|e| format!(\"{{e:?}}\"))?", wrap())
            } else if let Some(lift) = ck.try_union_lift.get(&e.id) {
                format!("{}.map_err({})?", wrap(), emit_union_lift_fn(lift, prefix))
            } else {
                format!("{s}?")
            }
        }
        ExprKind::Struct { path, fields, base } => {
            let name = emit_path(path);
            let mut parts: Vec<String> = fields
                .iter()
                .map(|(n, v)| format!("{n}: {}", emit_expr(ck, v, prefix, views)))
                .collect();
            if let Some(base_expr) = base {
                parts.push(format!(
                    "..{}",
                    emit_struct_base(ck, base_expr, prefix, views)
                ));
            }
            format!("{name} {{ {} }}", parts.join(", "))
        }
        ExprKind::Range {
            start,
            end,
            inclusive,
        } => {
            let a = emit_expr(ck, start, prefix, views);
            let b = emit_expr(ck, end, prefix, views);
            let dots = if *inclusive { "..=" } else { ".." };
            format!("({a}{dots}{b})")
        }
        ExprKind::Tuple(xs) => {
            let inner = xs
                .iter()
                .map(|x| emit_expr(ck, x, prefix, views))
                .collect::<Vec<_>>()
                .join(", ");
            format!("({inner})")
        }
        ExprKind::Map(entries) => {
            let pairs = entries
                .iter()
                .map(|(k, v)| {
                    format!(
                        "({}, {})",
                        emit_expr(ck, k, prefix, views),
                        emit_expr(ck, v, prefix, views)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("std::collections::HashMap::from([{pairs}])")
        }
        ExprKind::Coalesce { left, right } => {
            let l = emit_expr(ck, left, prefix, views);
            let r = emit_expr(ck, right, prefix, views);
            // `Err(_)` / `None` both lower to `.unwrap_or_else(...)`; infer-errored Results need a cast
            // so rustc doesn't stall on an unconstrained `E` type parameter.
            let (recv, lazy) = match ck.exprs.get(&left.id) {
                Some(Ty::Result(ok, err)) if **err == Ty::Infer && **ok != Ty::Infer => (
                    format!("(({l}) as Result<{}, ()>)", ok.rust()),
                    format!("|_| {r}"),
                ),
                Some(Ty::Result(_, _)) => (format!("({l})"), format!("|_| {r}")),
                _ => (format!("({l})"), format!("|| {r}")),
            };
            format!("{recv}.unwrap_or_else({lazy})")
        }
        ExprKind::Closure {
            movable,
            params,
            body,
        } => {
            let inferred_tys: Option<&[Ty]> = match ck.exprs.get(&e.id) {
                Some(Ty::Fn { params, .. } | Ty::Closure { params, .. }) => Some(params.as_slice()),
                _ => None,
            };
            let ps = params
                .iter()
                .enumerate()
                .map(|(idx, (n, _, _))| {
                    if let Some(ty) = inferred_tys.and_then(|ts| ts.get(idx)) {
                        if !matches!(
                            ty,
                            Ty::Infer | Ty::Param(_) | Ty::Fn { .. } | Ty::Closure { .. }
                        ) {
                            return format!("{n}: {}", ty.rust());
                        }
                    }
                    n.clone()
                })
                .collect::<Vec<_>>()
                .join(", ");
            let kw = if *movable { "move " } else { "" };
            let mut body_views = views.clone();
            for (n, _, _) in params {
                body_views.remove(n);
            }
            format!("{kw}|{ps}| {}", emit_expr(ck, body, prefix, &body_views))
        }
        ExprKind::Repeat { value, count } => {
            if let Some(Ty::Array(_, n)) = ck.exprs.get(&e.id) {
                format!("[{}; {n}]", emit_expr(ck, value, prefix, views))
            } else {
                format!(
                    "vec![{}; ({}) as usize]",
                    emit_expr(ck, value, prefix, views),
                    emit_expr(ck, count, prefix, views)
                )
            }
        }
        ExprKind::List(items) => {
            let xs = items
                .iter()
                .map(|i| emit_expr(ck, i, prefix, views))
                .collect::<Vec<_>>()
                .join(", ");
            if matches!(ck.exprs.get(&e.id), Some(Ty::Array(_, _))) {
                format!("[{xs}]")
            } else {
                format!("vec![{xs}]")
            }
        }
        ExprKind::ListComp {
            expr,
            pat,
            iter,
            cond,
        } => {
            let it = emit_expr(ck, iter, prefix, views);
            let iter_code = match ck.exprs.get(&iter.id) {
                Some(Ty::Vec(_) | Ty::Array(_, _)) => {
                    if matches!(
                        iter.kind,
                        ExprKind::Path(_)
                            | ExprKind::Field { .. }
                            | ExprKind::Call { .. }
                            | ExprKind::List(_)
                            | ExprKind::Repeat { .. }
                            | ExprKind::Index { .. }
                    ) && ck.place_mode.get(&iter.id) != Some(&Mode::W)
                    {
                        format!("{it}.iter().cloned()")
                    } else {
                        format!("({it}).iter().cloned()")
                    }
                }
                _ => it,
            };
            let pat_s = emit_for_pat(pat);
            let mut inner_views = views.clone();
            drop_pat_views(pat, &mut inner_views);
            let elem_s = emit_expr(ck, expr, prefix, &inner_views);
            if let Some(c) = cond {
                let cond_s = emit_expr(ck, c, prefix, &inner_views);
                format!(
                    "{{ let mut __v = Vec::new(); for {pat_s} in {iter_code} {{ if {cond_s} {{ __v.push({elem_s}); }} }} __v }}"
                )
            } else {
                format!(
                    "{{ let mut __v = Vec::new(); for {pat_s} in {iter_code} {{ __v.push({elem_s}); }} __v }}"
                )
            }
        }
        ExprKind::Let { pat, expr } => {
            format!(
                "let {} = {}",
                emit_pat(pat, ck.exprs.get(&expr.id), prefix),
                emit_expr(ck, expr, prefix, views)
            )
        }
        ExprKind::If(s) => {
            if let StmtKind::If { cond, then, els } = &s.kind {
                emit_if_inline(ck, cond, then, els, prefix, true, views, "", s.span).0
            } else {
                String::new()
            }
        }
        ExprKind::Match { expr, arms } => {
            let scrut_ty = ck.exprs.get(&expr.id);
            let borrowed = ck.place_mode.get(&expr.id) == Some(&Mode::R)
                && scrut_ty.is_some_and(|t| !ck.index.is_copy(t));
            let scrut_s = if scrut_ty == Some(&Ty::String) {
                emit_as_str(ck, expr, prefix, views)
            } else {
                emit_expr(ck, expr, prefix, views)
            };
            let mut s = format!("match {scrut_s} {{\n");
            for arm in arms {
                s.push_str("        ");
                s.push_str(&emit_pat(&arm.pat, scrut_ty, prefix));
                let mut arm_views = views.clone();
                drop_pat_views(&arm.pat, &mut arm_views);
                if let Some(guard) = &arm.guard {
                    s.push_str(" if ");
                    s.push_str(&emit_expr(ck, guard, prefix, &arm_views));
                }
                s.push_str(" => ");
                let rebinds = match_rebinds(ck, &arm.pat, scrut_ty, borrowed);
                if let Some(block) = &arm.block {
                    let mut nested = Out::new(false, "");
                    emit_block(&mut nested, ck, block, prefix, true, &arm_views);
                    s.push_str("{\n");
                    if !rebinds.is_empty() {
                        s.push_str("        ");
                        s.push_str(&rebinds);
                        s.push('\n');
                    }
                    s.push_str(&nested.buf);
                    s.push_str("    }");
                } else {
                    let body = emit_expr(ck, &arm.expr, prefix, &arm_views);
                    if rebinds.is_empty() {
                        s.push_str(&body);
                    } else {
                        s.push_str(&format!("{{ {rebinds} {body} }}"));
                    }
                }
                s.push_str(",\n");
            }
            s.push_str("    }");
            s
        }
    }
}

// When matching on a borrowed enum or boxed recursive variant, Rust binds pattern
// variables as `&T` or `Box<T>`. Rebind Copy/boxed fields so Korr arm bodies see `T` / `&T`.
fn match_rebinds(ck: &Checked, pat: &Pat, scrut_ty: Option<&Ty>, borrowed: bool) -> String {
    match pat {
        Pat::Or(ps) => ps
            .first()
            .map(|p| match_rebinds(ck, p, scrut_ty, borrowed))
            .unwrap_or_default(),
        Pat::Struct { path, fields, .. } => {
            if !borrowed {
                return String::new();
            }
            let Some(st) = ck.index.structs.iter().find(|s| match scrut_ty {
                Some(Ty::Named { path: tp, .. }) => &s.path == tp || s.path.last() == tp.last(),
                _ => s.path.ends_with(path) || s.path.last() == path.last(),
            }) else {
                return String::new();
            };
            let mut out = String::new();
            for (fname, sub) in fields {
                if let Some((_, fty)) = st.fields.iter().find(|(n, _)| n == fname) {
                    match sub {
                        None => {
                            if ck.index.is_copy(fty) {
                                out.push_str(&format!("let {fname} = *{fname}; "));
                            }
                        }
                        Some(Pat::Bind(b, _)) => {
                            if ck.index.is_copy(fty) {
                                out.push_str(&format!("let {b} = *{b}; "));
                            }
                        }
                        Some(other) => {
                            out.push_str(&match_rebinds(ck, other, Some(fty), borrowed));
                        }
                    }
                }
            }
            out
        }
        Pat::Tuple(xs, _) => {
            if !borrowed {
                return String::new();
            }
            let Some(Ty::Tuple(ts)) = scrut_ty else {
                return String::new();
            };
            let mut out = String::new();
            for (p, t) in xs.iter().zip(ts.iter()) {
                if let Pat::Bind(b, _) = p {
                    if ck.index.is_copy(t) {
                        out.push_str(&format!("let {b} = *{b}; "));
                    }
                } else {
                    out.push_str(&match_rebinds(ck, p, Some(t), borrowed));
                }
            }
            out
        }
        Pat::Variant { name, fields, .. } => {
            if let Some(Ty::Union(members)) = scrut_ty {
                if borrowed {
                    if let Some(m) = members
                        .iter()
                        .find(|m| union_variant_name(m) == *name || m.korr() == *name)
                    {
                        if ck.index.is_copy(m) {
                            if let Some(Pat::Bind(b, _)) = fields.first() {
                                return format!("let {b} = *{b}; ");
                            }
                        }
                    }
                }
                return String::new();
            }
            let Some(Ty::Named { path, .. }) = scrut_ty else {
                return String::new();
            };
            let Some(en) = ck
                .index
                .enums
                .iter()
                .find(|e| &e.path == path || e.path.last() == path.last())
            else {
                return String::new();
            };
            let Some(en_name) = en.path.last() else {
                return String::new();
            };
            let Some(var) = en.variants.iter().find(|v| v.0 == *name) else {
                return String::new();
            };
            let mut out = String::new();
            for (p, fty) in fields.iter().zip(var.1.iter()) {
                if let Pat::Bind(b, _) = p {
                    let boxed = ty_mentions(fty, en_name);
                    if borrowed {
                        if boxed {
                            out.push_str(&format!("let {b} = &**{b}; "));
                        } else if ck.index.is_copy(fty) {
                            out.push_str(&format!("let {b} = *{b}; "));
                        }
                    } else if boxed {
                        out.push_str(&format!("let {b} = *{b}; "));
                    }
                }
            }
            out
        }
        _ => String::new(),
    }
}

fn qualify_variant(ck: &Checked, e: &Expr, name: &str) -> Option<String> {
    let ty = ck.exprs.get(&e.id)?;
    let Ty::Named { path, .. } = ty else {
        return None;
    };
    let en = ck
        .index
        .enums
        .iter()
        .find(|en| &en.path == path || en.path.last() == path.last())?;
    let var = en.variants.iter().find(|v| v.0 == name)?;
    if !var.1.is_empty() {
        return None;
    }
    Some(format!("{}::{name}", en.path.last()?))
}

// ============================================================================
//  STDLIB METHODS & CALL LOWERING — builtins, traits, and mode passing
// ============================================================================

fn emit_std_method(
    ck: &Checked,
    recv: &Expr,
    name: &str,
    args: &[Expr],
    prefix: &[String],
    views: &ViewMap,
) -> Option<String> {
    let base = ck.exprs.get(&recv.id)?;
    let raw = emit_place(ck, recv, prefix, views);
    let r = match &recv.kind {
        ExprKind::Unary { .. } | ExprKind::Binary { .. } | ExprKind::Cast { .. } => {
            format!("({raw})")
        }
        _ => raw,
    };
    let a: Vec<String> = args
        .iter()
        .map(|e| emit_expr(ck, e, prefix, views))
        .collect();
    let a0 = a.first().cloned().unwrap_or_default();
    let a1 = a.get(1).cloned().unwrap_or_default();
    let str_arg = |i: usize| {
        args.get(i)
            .map(|e| emit_as_str_method_arg(ck, e, prefix, views))
            .unwrap_or_default()
    };
    let map_key_arg = |i: usize| {
        args.get(i)
            .map(|e| {
                let s = emit_expr(ck, e, prefix, views);
                if is_view_str(e, views) || is_view_vec(e, views) {
                    s
                } else {
                    format!("&{s}")
                }
            })
            .unwrap_or_default()
    };
    let text = match (base, name) {
        (Ty::String, "trim") => format!("{r}.trim().to_string()"),
        (Ty::String, "is_digit") => {
            format!("{{ let s = &{r}; s.chars().all(|c| c.is_ascii_digit()) && !s.is_empty() }}")
        }
        (Ty::String, "is_alpha") => {
            format!("{{ let s = &{r}; s.chars().all(|c| c.is_alphabetic()) && !s.is_empty() }}")
        }
        (Ty::String, "is_empty") => format!("{r}.is_empty()"),
        (Ty::String, "to_upper") => format!("{r}.to_uppercase()"),
        (Ty::String, "to_lower") => format!("{r}.to_lowercase()"),
        (Ty::String, "contains" | "starts_with" | "ends_with") => {
            format!("{r}.{name}({})", str_arg(0))
        }
        (Ty::String, "push_str") => format!("{r}.push_str({})", str_arg(0)),
        (Ty::String, "replace") => format!("{r}.replace({}, {})", str_arg(0), str_arg(1)),
        (Ty::String, "split") => {
            format!(
                "{r}.split({}).map(|s| s.to_string()).collect::<Vec<_>>()",
                str_arg(0)
            )
        }
        (Ty::String, "lines") => format!("{r}.lines().map(|s| s.to_string()).collect::<Vec<_>>()"),
        (Ty::String, "chars") => format!("{r}.chars().map(|c| c.to_string()).collect::<Vec<_>>()"),
        (Ty::String, "parse_int") => format!("{r}.parse::<i32>().map_err(|e| e.to_string())"),
        (Ty::String, "parse_float") => format!("{r}.parse::<f64>().map_err(|e| e.to_string())"),
        (Ty::String, "slice") => format!(
            "{{ let __a = ({a0}).max(0) as usize; let __b = ({a1}).max(0) as usize; {r}.chars().skip(__a).take(__b.saturating_sub(__a)).collect::<String>() }}"
        ),
        (Ty::String, "index_of") => format!("{r}.find({}).map(|i| i as i32)", str_arg(0)),
        (Ty::String, "repeat") => format!("{r}.repeat(({a0}).max(0) as usize)"),
        (Ty::String, "bytes") => format!("{r}.as_bytes().to_vec()"),
        (Ty::Vec(_), "push") => format!("{r}.push({a0})"),
        (Ty::Vec(_), "join") => format!("{r}.join({})", str_arg(0)),
        (Ty::Vec(_), "pop") => format!("{r}.pop()"),
        (Ty::Vec(_), "is_empty") => format!("{r}.is_empty()"),
        (Ty::Vec(_), "get") => format!("{r}.get(({a0}) as usize).cloned()"),
        (Ty::Vec(_), "first") => format!("{r}.first().cloned()"),
        (Ty::Vec(_), "last") => format!("{r}.last().cloned()"),
        (Ty::Vec(_), "clear") => format!("{r}.clear()"),
        (Ty::Vec(_), "dedup") => format!("{r}.dedup()"),
        (Ty::Vec(_), "retain") => format!("{r}.retain(|x| ({a0})(x.clone()))"),
        (Ty::Vec(_), "chunk") => {
            format!("{r}.chunks(({a0}).max(1) as usize).map(|c| c.to_vec()).collect::<Vec<_>>()")
        }
        (Ty::Vec(_), "slice") => format!(
            "{{ let __v = &{r}; let __a = (({a0}).max(0) as usize).min(__v.len()); let __b = (({a1}).max(0) as usize).min(__v.len()); if __a <= __b {{ __v[__a..__b].to_vec() }} else {{ Vec::new() }} }}"
        ),
        (Ty::Vec(_), "insert") => format!("{r}.insert(({a0}) as usize, {a1})"),
        (Ty::Vec(_), "remove") => format!("{r}.remove(({a0}) as usize)"),
        (Ty::Vec(_), "contains") => {
            let arg_ref = if args.first().is_some_and(|e| is_view_str(e, views)) {
                format!("{a0}.to_string()")
            } else if args.first().is_some_and(|e| is_view_vec(e, views)) {
                format!("{a0}.to_vec()")
            } else {
                a0.clone()
            };
            format!("{r}.contains(&{arg_ref})")
        }
        (Ty::Vec(_), "sort") => format!("{r}.sort()"),
        (Ty::Vec(_), "sort_by") => {
            let cmp = args
                .first()
                .map(|a| emit_expr(ck, a, prefix, views))
                .unwrap_or_default();
            format!(
                "{r}.sort_by(|a, b| {{ let c = ({cmp})(a.clone(), b.clone()); if c < 0 {{ std::cmp::Ordering::Less }} else if c > 0 {{ std::cmp::Ordering::Greater }} else {{ std::cmp::Ordering::Equal }} }})"
            )
        }
        (Ty::Vec(_), "reverse") => format!("{r}.reverse()"),
        (Ty::Vec(_), "extend") => format!("{r}.extend({a0})"),
        (Ty::Vec(_), "as_ptr") | (Ty::Array(_, _), "as_ptr") => format!("{r}.as_ptr()"),
        (Ty::Vec(_), "as_mut_ptr") | (Ty::Array(_, _), "as_mut_ptr") => {
            format!("{r}.as_mut_ptr()")
        }
        (Ty::Array(_, _), "len") => format!("({r}.len() as i32)"),
        (Ty::Named { path, .. }, "get") if path.last().map(String::as_str) == Some("HashMap") => {
            format!("{r}.get({}).cloned()", map_key_arg(0))
        }
        (Ty::Named { path, .. }, "insert")
            if path.last().map(String::as_str) == Some("HashMap") =>
        {
            format!("{r}.insert({a0}, {a1})")
        }
        (Ty::Named { path, .. }, "remove")
            if path.last().map(String::as_str) == Some("HashMap") =>
        {
            format!("{r}.remove({})", map_key_arg(0))
        }
        (Ty::Named { path, .. }, "contains_key")
            if path.last().map(String::as_str) == Some("HashMap") =>
        {
            format!("{r}.contains_key({})", map_key_arg(0))
        }
        (Ty::Named { path, .. }, "keys") if path.last().map(String::as_str) == Some("HashMap") => {
            format!("{r}.keys().cloned().collect::<Vec<_>>()")
        }
        (Ty::Named { path, .. }, "values")
            if path.last().map(String::as_str) == Some("HashMap") =>
        {
            format!("{r}.values().cloned().collect::<Vec<_>>()")
        }
        (Ty::Named { path, .. }, "get_or_insert")
            if path.last().map(String::as_str) == Some("HashMap") =>
        {
            format!("{r}.entry({a0}).or_insert({a1}).clone()")
        }
        (Ty::Named { path, .. }, "insert")
            if path.last().map(String::as_str) == Some("HashSet") =>
        {
            format!("{r}.insert({a0})")
        }
        (Ty::Named { path, .. }, "remove")
            if path.last().map(String::as_str) == Some("HashSet") =>
        {
            format!("{r}.remove({})", map_key_arg(0))
        }
        (Ty::Named { path, .. }, "contains")
            if path.last().map(String::as_str) == Some("HashSet") =>
        {
            format!("{r}.contains({})", map_key_arg(0))
        }
        (Ty::Named { path, .. }, "iter") if path.last().map(String::as_str) == Some("HashSet") => {
            format!("{r}.iter().cloned()")
        }
        (Ty::Json, "get") => format!("{r}.get({})", str_arg(0)),
        (Ty::Json, "at") => format!("{r}.at({a0})"),
        (Ty::Json, "as_str") => format!("{r}.as_str()"),
        (Ty::Json, "as_int") => format!("{r}.as_int()"),
        (Ty::Json, "as_float") => format!("{r}.as_float()"),
        (Ty::Json, "as_bool") => format!("{r}.as_bool()"),
        (Ty::Json, "is_null") => format!("{r}.is_null()"),
        (Ty::Json, "len") => format!("{r}.len()"),
        (Ty::Json, "set") => format!("{r}.set({}, {a1})", str_arg(0)),
        (Ty::Json, "push") => format!("{r}.push({a0})"),
        (Ty::Named { path, .. }, "unwrap_or")
            if path.last().map(String::as_str) == Some("Option") =>
        {
            format!("{r}.unwrap_or({a0})")
        }
        (Ty::Named { path, .. }, "is_some")
            if path.last().map(String::as_str) == Some("Option") =>
        {
            format!("{r}.is_some()")
        }
        (Ty::Named { path, .. }, "is_none")
            if path.last().map(String::as_str) == Some("Option") =>
        {
            format!("{r}.is_none()")
        }
        (Ty::Named { path, .. }, "ok_or") if path.last().map(String::as_str) == Some("Option") => {
            format!("{r}.ok_or({a0})")
        }
        (Ty::Result(_, _), "unwrap_or") => format!("{r}.unwrap_or({a0})"),
        (Ty::Result(_, _), "map_err") => format!("{r}.map_err(|_| {a0})"),
        (Ty::Result(_, _), "is_ok") => format!("{r}.is_ok()"),
        (Ty::Result(_, _), "is_err") => format!("{r}.is_err()"),
        (Ty::Float, "abs") => format!("{r}.abs()"),
        (Ty::Float, "min") => format!("{r}.min({a0})"),
        (Ty::Float, "max") => format!("{r}.max({a0})"),
        (Ty::Float, "pow") => format!("{r}.powi({a0})"),
        (Ty::Float, "sqrt" | "floor" | "ceil" | "round" | "sin" | "cos" | "tan" | "exp") => {
            format!("{r}.{name}()")
        }
        (Ty::Float, "log") => format!("{r}.ln()"),
        (Ty::Float, "clamp") => format!("f64::clamp({r}, {a0}, {a1})"),
        (ty, "abs") if ty.numeric() => format!("{}::wrapping_abs({r})", ty.rust()),
        (ty, "min") if ty.numeric() => format!("{r}.min({a0})"),
        (ty, "max") if ty.numeric() => format!("{r}.max({a0})"),
        (ty, "pow") if ty.numeric() => format!("{r}.pow({a0} as u32)"),
        (ty, "clamp") if ty.numeric() => format!("{}::clamp({r}, {a0}, {a1})", ty.rust()),
        (Ty::Vec(_), "iter") => format!("{r}.iter().cloned()"),
        (Ty::Iter(_), "map" | "any" | "all") => format!("{r}.{name}({a0})"),
        (Ty::Iter(_), "filter") => match args.first().map(|e| &e.kind) {
            Some(ExprKind::Closure {
                movable,
                params,
                body,
            }) => {
                let p = params.first().map(|(n, _, _)| n.as_str()).unwrap_or("x");
                let kw = if *movable { "move " } else { "" };
                let mut body_views = views.clone();
                for (n, _, _) in params {
                    body_views.remove(n);
                }
                format!(
                    "{r}.filter({kw}|{p}| {{ let {p} = {p}.clone(); {} }})",
                    emit_expr(ck, body, prefix, &body_views)
                )
            }
            _ => format!("{r}.filter({a0})"),
        },
        (Ty::Iter(elem), "sum") => format!("{r}.sum::<{}>()", elem.rust()),
        (Ty::Iter(_), "count") => format!("({r}.count() as i32)"),
        (Ty::Iter(_), "collect") => format!("{r}.collect::<Vec<_>>()"),
        (Ty::Iter(_), "enumerate") => format!("{r}.enumerate().map(|(i, x)| ((i as i32), x))"),
        (Ty::Iter(_), "zip") => {
            let other = if args
                .first()
                .is_some_and(|e| matches!(ck.exprs.get(&e.id), Some(Ty::Vec(_))))
            {
                format!("{a0}.iter().cloned()")
            } else {
                a0
            };
            format!("{r}.zip({other})")
        }
        (Ty::Iter(_), "fold") => format!("{r}.fold({a0}, {a1})"),
        (Ty::Iter(_), "rev") => format!("{r}.rev()"),
        (Ty::Named { path, .. }, "join") if path.last().map(String::as_str) == Some("Handle") => {
            format!("{r}.join().unwrap_or_else(|_| panic!(\"thread panicked\"))")
        }
        (Ty::Named { path, .. }, "send") if path.last().map(String::as_str) == Some("Sender") => {
            format!("{r}.send({a0}).is_ok()")
        }
        (Ty::Named { path, .. }, "recv") if path.last().map(String::as_str) == Some("Receiver") => {
            format!("{r}.recv().ok()")
        }
        (Ty::Named { path, .. }, "try_recv")
            if path.last().map(String::as_str) == Some("Receiver") =>
        {
            format!("{r}.try_recv().ok()")
        }
        (Ty::Named { path, .. }, "recv_timeout")
            if path.last().map(String::as_str) == Some("Receiver") =>
        {
            format!("{r}.recv_timeout(std::time::Duration::from_millis(({a0}).max(0) as u64)).ok()")
        }
        (Ty::Named { path, .. }, "accept")
            if path.last().map(String::as_str) == Some("TcpListener") =>
        {
            format!("{r}.accept()")
        }
        (Ty::Named { path, .. }, "local_addr")
            if path.last().map(String::as_str) == Some("TcpListener") =>
        {
            format!("{r}.local_addr()")
        }
        (Ty::Named { path, .. }, "write")
            if path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.write(&{a0})")
        }
        (Ty::Named { path, .. }, "read_line")
            if path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.read_line()")
        }
        (Ty::Named { path, .. }, "read_all")
            if path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.read_all()")
        }
        (Ty::Named { path, .. }, "peer_addr")
            if path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.peer_addr()")
        }
        (Ty::Named { path, .. }, "set_read_timeout")
            if path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.set_read_timeout({a0})")
        }
        (Ty::Named { path, .. }, "set_write_timeout")
            if path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.set_write_timeout({a0})")
        }
        (Ty::Named { path, .. }, "local_addr")
            if path.last().map(String::as_str) == Some("UdpSocket") =>
        {
            format!("{r}.local_addr()")
        }
        (Ty::Named { path, .. }, "send_to")
            if path.last().map(String::as_str) == Some("UdpSocket") =>
        {
            format!("{r}.send_to({}, {})", str_arg(0), str_arg(1))
        }
        (Ty::Named { path, .. }, "recv_from")
            if path.last().map(String::as_str) == Some("UdpSocket") =>
        {
            format!("{r}.recv_from()")
        }
        (Ty::Named { path, .. }, "status")
            if path.last().map(String::as_str) == Some("HttpResponse") =>
        {
            format!("{r}.status()")
        }
        (Ty::Named { path, .. }, "body")
            if path.last().map(String::as_str) == Some("HttpResponse") =>
        {
            format!("{r}.body()")
        }
        (Ty::Named { path, .. }, "header")
            if path.last().map(String::as_str) == Some("HttpResponse") =>
        {
            format!("{r}.header({})", str_arg(0))
        }
        (Ty::Named { path, .. }, "method" | "path" | "query" | "body")
            if path.last().map(String::as_str) == Some("HttpRequest") =>
        {
            format!("{r}.{name}()")
        }
        (Ty::Named { path, .. }, "header")
            if path.last().map(String::as_str) == Some("HttpRequest") =>
        {
            format!("{r}.header({})", str_arg(0))
        }
        (Ty::Named { path, .. }, "pid" | "wait" | "kill" | "stdout_read")
            if path.last().map(String::as_str) == Some("Child") =>
        {
            format!("{r}.{name}()")
        }
        (Ty::Named { path, .. }, "stdin_write")
            if path.last().map(String::as_str) == Some("Child") =>
        {
            format!("{r}.stdin_write({})", str_arg(0))
        }
        (Ty::Named { path, .. }, "lock_get" | "clone")
            if path.last().map(String::as_str) == Some("Mutex") =>
        {
            format!("{r}.{name}()")
        }
        (Ty::Named { path, .. }, "lock_set")
            if path.last().map(String::as_str) == Some("Mutex") =>
        {
            format!("{r}.lock_set({a0})")
        }
        (Ty::Named { path, .. }, "load" | "clone")
            if path.last().map(String::as_str) == Some("AtomicInt") =>
        {
            format!("{r}.{name}()")
        }
        (Ty::Named { path, .. }, "store" | "fetch_add")
            if path.last().map(String::as_str) == Some("AtomicInt") =>
        {
            format!("{r}.{name}({a0})")
        }
        _ => return None,
    };
    Some(text)
}

fn path_takes_ref_first(ck: &Checked, expr: &Expr) -> bool {
    let ExprKind::Path(p) = &expr.kind else {
        return false;
    };
    let names: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
    ck.funcs_named(&names)
        .and_then(|f| f.params.first())
        .is_some_and(|param| param.mode == Mode::R && !ck.index.is_copy(&param.ty))
}

fn emit_call(
    ck: &Checked,
    callee: &Expr,
    args: &[Expr],
    call: &Expr,
    prefix: &[String],
    views: &ViewMap,
) -> String {
    if let ExprKind::Path(p) = &callee.kind {
        if p.segs.len() == 1 {
            let name = p.segs[0].name.as_str();
            let rendered: Vec<String> = args
                .iter()
                .map(|a| emit_expr(ck, a, prefix, views))
                .collect();
            let fmt_print = |mac: &str| {
                if rendered.is_empty() {
                    format!("{mac}!()")
                } else {
                    let fmt = vec!["{}"; rendered.len()].join(" ");
                    format!("{mac}!(\"{fmt}\", {})", rendered.join(", "))
                }
            };
            let builtin = match name {
                "assert_eq" => {
                    if args.len() >= 2
                        && (is_view_str(&args[0], views) || is_view_str(&args[1], views))
                    {
                        Some(format!(
                            "assert_eq!({}, {})",
                            emit_as_str(ck, &args[0], prefix, views),
                            emit_as_str(ck, &args[1], prefix, views)
                        ))
                    } else if args.len() >= 2
                        && (is_view_vec(&args[0], views) || is_view_vec(&args[1], views))
                    {
                        Some(format!(
                            "assert_eq!({}, {})",
                            emit_as_slice(ck, &args[0], prefix, views),
                            emit_as_slice(ck, &args[1], prefix, views)
                        ))
                    } else {
                        Some(
                            format!(
                                "assert_eq!({}, {});",
                                rendered.first().cloned().unwrap_or_default(),
                                rendered.get(1).cloned().unwrap_or_default()
                            )
                            .trim_end_matches(';')
                            .to_string(),
                        )
                    }
                }
                "println" | "print" => Some(fmt_print("println")),
                "arg" => Some(format!(
                    "korr_arg({})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "read_string" => Some(format!(
                    "korr_read_string(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "words" => Some(format!(
                    "korr_words(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "to_string" => Some(format!(
                    "format!(\"{{}}\", {})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "keys" => Some(format!(
                    "korr_keys(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "write_string" => Some(format!(
                    "korr_write_string(&{}, &{})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "read_line" => Some("korr_read_line()".into()),
                "args" => Some("korr_args()".into()),
                "env" => Some(format!(
                    "korr_env(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "read_bytes" => Some(format!(
                    "korr_read_bytes(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "write_bytes" => Some(format!(
                    "korr_write_bytes(&{}, &{})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "exists" => Some(format!(
                    "korr_exists(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "list_dir" => Some(format!(
                    "korr_list_dir(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "mkdir" => Some(format!(
                    "korr_mkdir(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "remove_file" => Some(format!(
                    "korr_remove_file(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "cwd" => Some("korr_cwd()".into()),
                "time_ms" => Some("korr_time_ms()".into()),
                "sleep_ms" => Some(format!(
                    "korr_sleep_ms({})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "exec" => Some(format!(
                    "korr_exec(&{}, &{})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "bit_and" => Some(format!(
                    "({} & {})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "bit_or" => Some(format!(
                    "({} | {})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "bit_not" => Some(format!(
                    "(!{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "json_parse" => Some(format!(
                    "korr_json_parse(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "json_stringify" => Some(format!(
                    "korr_json_stringify(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "eprintln" => Some(fmt_print("eprintln")),
                "exit" => Some(format!(
                    "std::process::exit({})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "spawn" => Some(format!(
                    "std::thread::spawn(move || {{{}}}())",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "cpu_count" => Some("korr_cpu_count()".into()),
                "par_map" => {
                    let xs = args
                        .first()
                        .map(|a| emit_as_slice(ck, a, prefix, views))
                        .unwrap_or_else(|| "&[]".into());
                    let f = rendered.get(1).cloned().unwrap_or_default();
                    Some(format!("korr_par_map({xs}, {f})"))
                }
                "channel" => Some(format!("korr_channel::<{}>()", channel_type_arg(ck, call))),
                "ptr_read" => Some(format!(
                    "std::ptr::read({})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "ptr_write" => Some(format!(
                    "std::ptr::write({}, {})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "size_of" => {
                    let ty_s = p
                        .segs
                        .first()
                        .and_then(|s| s.tys.first())
                        .map(|t| ty_of(t, &[]).rust())
                        .unwrap_or_else(|| "()".into());
                    Some(format!("(std::mem::size_of::<{ty_s}>() as i32)"))
                }
                "tcp_listen" => Some(format!(
                    "korr_tcp_listen(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "tcp_connect" => Some(format!(
                    "korr_tcp_connect(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "http_get" => Some(format!(
                    "korr_http_get(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "http_post" => Some(format!(
                    "korr_http_post(&{}, &{})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "http_request" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"GET\"".into());
                    let s1 = args
                        .get(1)
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    let s2 = args
                        .get(2)
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    let h3 = args
                        .get(3)
                        .map(|a| emit_as_ref(ck, a, prefix, views))
                        .unwrap_or_else(|| "&std::collections::HashMap::new()".into());
                    Some(format!("korr_http_request({s0}, {s1}, {s2}, {h3})"))
                }
                "path_join" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    let s1 = args
                        .get(1)
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_path_join({s0}, {s1})"))
                }
                "path_parent" | "path_basename" | "path_ext" | "sha256" | "base64_encode"
                | "base64_decode" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_{name}({s0})"))
                }
                "copy_file" | "rename_file" | "env_set" | "glob_match" | "regex_find" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    let s1 = args
                        .get(1)
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_{name}({s0}, {s1})"))
                }
                "hex_encode" => {
                    let bs = args
                        .first()
                        .map(|a| emit_as_slice(ck, a, prefix, views))
                        .unwrap_or_else(|| "&[]".into());
                    Some(format!("korr_hex_encode({bs})"))
                }
                "rand_int" => Some(format!(
                    "korr_rand_int({}, {})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "now_iso" => Some("korr_now_iso()".into()),
                "udp_bind" | "walk_dir" | "is_dir" | "is_file" | "remove_dir_all" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_{name}({s0})"))
                }
                "temp_dir" => Some("korr_temp_dir()".into()),
                "stdin_read_all" => Some("korr_stdin_read_all()".into()),
                "env_vars" => Some("korr_env_vars()".into()),
                "spawn_process" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    let s1 = args
                        .get(1)
                        .map(|a| emit_as_slice(ck, a, prefix, views))
                        .unwrap_or_else(|| "&[]".into());
                    Some(format!("korr_spawn_process({s0}, {s1})"))
                }
                "http_serve" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    let h = args
                        .get(1)
                        .map(|a| {
                            let raw = emit_expr(ck, a, prefix, views);
                            if path_takes_ref_first(ck, a) {
                                format!("|__req| {raw}(&__req)")
                            } else {
                                raw
                            }
                        })
                        .unwrap_or_default();
                    Some(format!("korr_http_serve({s0}, {h})"))
                }
                "flag_str" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    let s1 = args
                        .get(1)
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_flag_str({s0}, {s1})"))
                }
                "flag_int" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    let d = rendered.get(1).cloned().unwrap_or_else(|| "0".into());
                    Some(format!("korr_flag_int({s0}, {d})"))
                }
                "flag_bool" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_flag_bool({s0})"))
                }
                "log_info" | "log_warn" | "log_err" => {
                    let lvl = match name {
                        "log_info" => "INFO",
                        "log_warn" => "WARN",
                        _ => "ERROR",
                    };
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_log(\"{lvl}\", {s0})"))
                }
                _ => None,
            };
            if let Some(text) = builtin {
                return text;
            }
        }
        if p.segs.len() == 1 && p.segs[0].name == "assert" {
            let a = args
                .first()
                .map(|a| emit_expr(ck, a, prefix, views))
                .unwrap_or_default();
            return format!("assert!({a})");
        }
        if p.segs.len() == 1 && p.segs[0].name == "Err" {
            if let Some(lift) = ck.err_union_wrap.get(&call.id) {
                let val = args
                    .first()
                    .map(|a| emit_expr(ck, a, prefix, views))
                    .unwrap_or_default();
                return format!("Err({})", emit_union_lift_val(lift, &val, prefix));
            }
        }
        if let Some(text) = emit_variant_call(ck, p, args, call, prefix, views) {
            return text;
        }
        if p.segs.len() == 2 && p.segs[0].name == "Json" {
            let ctor = p.segs[1].name.as_str();
            match ctor {
                "obj" | "arr" | "null" => return format!("KorrJson::{ctor}()"),
                "str" => {
                    let s = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    return format!("KorrJson::str({s})");
                }
                "int" | "float" | "bool" => {
                    let a = args
                        .first()
                        .map(|a| emit_expr(ck, a, prefix, views))
                        .unwrap_or_default();
                    return format!("KorrJson::{ctor}({a})");
                }
                _ => {}
            }
        }
        if p.segs.len() == 2 && p.segs[0].name == "Mutex" && p.segs[1].name == "new" {
            let v = args
                .first()
                .map(|a| emit_expr(ck, a, prefix, views))
                .unwrap_or_default();
            if let Some(t) = p.segs[0].tys.first() {
                return format!("KorrMutex::<{}>::new({v})", ty_of(t, &[]).rust());
            }
            return format!("KorrMutex::new({v})");
        }
        if p.segs.len() == 2 && p.segs[0].name == "AtomicInt" && p.segs[1].name == "new" {
            let v = args
                .first()
                .map(|a| emit_expr(ck, a, prefix, views))
                .unwrap_or_else(|| "0".into());
            return format!("KorrAtomicInt::new({v})");
        }
        if p.segs.len() == 2 && p.segs[0].name == "HttpResponse" {
            let ctor = p.segs[1].name.as_str();
            match ctor {
                "ok" => {
                    let s = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    return format!("KorrHttpResponse::ok({s})");
                }
                "json" => {
                    let j = args
                        .first()
                        .map(|a| emit_as_ref(ck, a, prefix, views))
                        .unwrap_or_default();
                    return format!("KorrHttpResponse::json({j})");
                }
                "with_status" => {
                    let code = args
                        .first()
                        .map(|a| emit_expr(ck, a, prefix, views))
                        .unwrap_or_else(|| "200".into());
                    let s = args
                        .get(1)
                        .map(|a| emit_as_str(ck, a, prefix, views))
                        .unwrap_or_else(|| "\"\"".into());
                    return format!("KorrHttpResponse::with_status({code}, {s})");
                }
                _ => {}
            }
        }
    }
    if let ExprKind::Field { expr, name, .. } = &callee.kind {
        if let Some(text) = emit_std_method(ck, expr, name, args, prefix, views) {
            return text;
        }
    }
    let args_s = args
        .iter()
        .enumerate()
        .map(|(i, a)| emit_arg(ck, callee, call.id, i, a, prefix, views))
        .collect::<Vec<_>>()
        .join(", ");
    let mut callee_s = emit_expr(ck, callee, prefix, views);
    if let ExprKind::Path(p) = &callee.kind {
        if p.segs.len() >= 2 {
            let names: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
            if let Some(func) = ck.funcs_named(&names) {
                if func.abi.as_deref() == Some("Rust") {
                    callee_s = if !prefix.is_empty() && func.path.starts_with(prefix) {
                        func.path[prefix.len()..].join("::")
                    } else {
                        func.path.join("::")
                    };
                }
            }
        }
    }
    if let Some(ty) = ck.exprs.get(&call.id) {
        if callee_s.ends_with(".get") {
            return format!("{callee_s}(&{args_s}).cloned()");
        }
        if callee_s.ends_with(".len") {
            callee_s = match ty {
                Ty::Long => format!("({callee_s}() as i64)"),
                Ty::Uint => format!("({callee_s}() as u32)"),
                Ty::Ulong => format!("({callee_s}() as u64)"),
                _ => format!("({callee_s}() as i32)"),
            };
            return callee_s;
        }
    }
    if is_extern_c(ck, callee, prefix) {
        if let ExprKind::Path(p) = &callee.kind {
            if p.segs.len() == 1 && p.segs[0].name == "abs" {
                let arg = args
                    .first()
                    .map(|a| emit_expr(ck, a, prefix, views))
                    .unwrap_or_else(|| "0".into());
                let ty = args
                    .first()
                    .and_then(|a| ck.exprs.get(&a.id))
                    .map(|t| t.rust())
                    .unwrap_or_else(|| "i32".to_string());
                return format!("{ty}::wrapping_abs({arg})");
            }
        }
        return format!("unsafe {{ {callee_s}({args_s}) }}");
    }
    if matches!(callee.kind, ExprKind::Closure { .. }) {
        format!("({callee_s})({args_s})")
    } else {
        format!("{callee_s}({args_s})")
    }
}

fn needs_field_clone(ck: &Checked, e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Path(_) => matches!(ck.place_mode.get(&e.id), Some(Mode::R | Mode::W)),
        ExprKind::Index { .. } => true,
        ExprKind::Field { expr, .. } => needs_field_clone(ck, expr),
        _ => false,
    }
}

fn emit_struct_base(ck: &Checked, base: &Expr, prefix: &[String], views: &ViewMap) -> String {
    let s = emit_expr(ck, base, prefix, views);
    let is_copy = ck.exprs.get(&base.id).is_some_and(|t| ck.index.is_copy(t));
    let mode = ck.place_mode.get(&base.id).copied();
    match (is_copy, mode) {
        (true, Some(Mode::W)) => format!("*({s})"),
        (false, Some(Mode::R | Mode::W)) => format!("{s}.clone()"),
        _ if !is_copy
            && matches!(base.kind, ExprKind::Field { .. })
            && needs_field_clone(ck, base) =>
        {
            format!("{s}.clone()")
        }
        _ => s,
    }
}

fn emit_variant_call(
    ck: &Checked,
    p: &Path,
    args: &[Expr],
    call: &Expr,
    prefix: &[String],
    views: &ViewMap,
) -> Option<String> {
    let Ty::Named { path, .. } = ck.exprs.get(&call.id)? else {
        return None;
    };
    let vname = p.segs.last()?.name.as_str();
    let en = ck
        .index
        .enums
        .iter()
        .find(|e| &e.path == path || e.path.last() == path.last())?;
    let en_name = en.path.last()?;
    let var = en.variants.iter().find(|v| v.0 == vname)?;
    let rendered = args
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let s = emit_expr(ck, a, prefix, views);
            if var.1.get(i).is_some_and(|ft| ty_mentions(ft, en_name)) {
                format!("Box::new({s})")
            } else {
                s
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let qual = if p.segs.len() == 1 {
        format!("{en_name}::{vname}")
    } else {
        emit_path(p)
    };
    Some(format!("{qual}({rendered})"))
}

fn emit_arg(
    ck: &Checked,
    callee: &Expr,
    call_id: u32,
    index: usize,
    arg: &Expr,
    prefix: &[String],
    views: &ViewMap,
) -> String {
    let info = arg_param_info(ck, callee, call_id, index);
    let mode = info.as_ref().map(|(m, _, _, _)| *m);
    if ck.dyn_box.contains(&arg.id) {
        let boxed = emit_expr(ck, arg, prefix, views);
        return if mode == Some(Mode::R) {
            format!("&{boxed}")
        } else {
            boxed
        };
    }
    let is_param = info.as_ref().is_some_and(|(_, p, _, _)| *p);
    let param_ty = info.as_ref().map(|(_, _, t, _)| t);
    let lowered_target = info.as_ref().is_some_and(|(_, _, _, l)| *l);
    let text = if matches!(mode, Some(Mode::R | Mode::W)) {
        emit_place(ck, arg, prefix, views)
    } else {
        emit_expr(ck, arg, prefix, views)
    };
    match mode {
        Some(Mode::W) => {
            if ck.place_mode.get(&arg.id) == Some(&Mode::W) {
                text
            } else {
                format!("&mut {text}")
            }
        }
        Some(Mode::R) => {
            let ty = ck.exprs.get(&arg.id);
            let is_view = is_view_str(arg, views) || is_view_vec(arg, views);
            if lowered_target && !is_param && matches!(param_ty, Some(Ty::String | Ty::Vec(_))) {
                if is_view
                    || ck.place_mode.get(&arg.id) == Some(&Mode::R)
                    || ck.place_mode.get(&arg.id) == Some(&Mode::W)
                {
                    text
                } else {
                    format!("&{text}")
                }
            } else if is_view {
                if is_view_str(arg, views) {
                    format!("&{text}.to_string()")
                } else {
                    format!("&{text}.to_vec()")
                }
            } else if is_param {
                let already_ref = ck.place_mode.get(&arg.id) == Some(&Mode::W)
                    || (ck.place_mode.get(&arg.id) == Some(&Mode::R)
                        && ty.is_some_and(|t| !ck.index.is_copy(t)));
                if already_ref {
                    text
                } else {
                    format!("&{text}")
                }
            } else if ck.place_mode.get(&arg.id) == Some(&Mode::R)
                || ck.place_mode.get(&arg.id) == Some(&Mode::W)
            {
                text
            } else if ty.is_some_and(|t| !ck.index.is_copy(t)) {
                format!("&{text}")
            } else {
                text
            }
        }
        _ => text,
    }
}

fn arg_param_info(
    ck: &Checked,
    callee: &Expr,
    call_id: u32,
    index: usize,
) -> Option<(Mode, bool, Ty, bool)> {
    if let Some(func) = ck.trait_calls.get(&call_id) {
        return func
            .params
            .get(index + 1)
            .map(|p| (p.mode, matches!(p.ty, Ty::Param(_)), p.ty.clone(), false));
    }
    if let ExprKind::Field { expr, name, .. } = &callee.kind {
        if let Some(Ty::Named { path, .. }) = ck.exprs.get(&expr.id) {
            let tname = path.last().map(String::as_str)?;
            let func = ck.index.funcs.iter().find(|f| {
                f.path.len() >= 2
                    && f.path[f.path.len() - 2] == tname
                    && f.path.last().map(String::as_str) == Some(name.as_str())
            })?;
            return func.params.get(index + 1).map(|p| {
                (
                    p.mode,
                    matches!(p.ty, Ty::Param(_)),
                    p.ty.clone(),
                    !func.is_trait,
                )
            });
        }
        return None;
    }
    let ExprKind::Path(p) = &callee.kind else {
        return None;
    };
    let names: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
    let func = ck.funcs_named(&names)?;
    func.params.get(index).map(|p| {
        (
            p.mode,
            matches!(p.ty, Ty::Param(_)),
            p.ty.clone(),
            func.abi.is_none() && !func.is_trait,
        )
    })
}

fn is_extern_c(ck: &Checked, callee: &Expr, _prefix: &[String]) -> bool {
    let ExprKind::Path(p) = &callee.kind else {
        return false;
    };
    let names: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
    ck.funcs_named(&names).and_then(|f| f.abi.as_deref()) == Some("C")
}

fn emit_path(p: &Path) -> String {
    let body = p
        .segs
        .iter()
        .map(|s| {
            if s.tys.is_empty() {
                s.name.clone()
            } else {
                let args = s
                    .tys
                    .iter()
                    .map(|t| ty_of(t, &[]).rust())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{}::<{args}>", s.name)
            }
        })
        .collect::<Vec<_>>()
        .join("::");
    if p.segs
        .first()
        .is_some_and(|s| s.name == "HashMap" || s.name == "HashSet")
    {
        format!("std::collections::{body}")
    } else {
        body
    }
}

// ============================================================================
//  PATTERNS & INTEGER ARITHMETIC — wrapping math, div-by-zero, and index updates
// ============================================================================

fn emit_let_pat(pat: &Pat, mutable: bool) -> String {
    let m = if mutable { "mut " } else { "" };
    match pat {
        Pat::Bind(n, _) => format!("{m}{n}"),
        Pat::Tuple(xs, _) => {
            let inner = xs
                .iter()
                .map(|p| emit_let_pat(p, mutable))
                .collect::<Vec<_>>()
                .join(", ");
            format!("({inner})")
        }
        Pat::Struct { path, fields, rest } => {
            let mut parts: Vec<String> = fields
                .iter()
                .map(|(fname, sub)| match sub {
                    None => format!("{m}{fname}"),
                    Some(p) => format!("{fname}: {}", emit_let_pat(p, mutable)),
                })
                .collect();
            if *rest {
                parts.push("..".into());
            }
            format!("{} {{ {} }}", path.join("::"), parts.join(", "))
        }
        Pat::Wild => "_".into(),
        _ => "_".into(),
    }
}

fn emit_for_pat(pat: &Pat) -> String {
    match pat {
        Pat::Bind(n, _) => n.clone(),
        Pat::Tuple(xs, _) => {
            let inner = xs.iter().map(emit_for_pat).collect::<Vec<_>>().join(", ");
            format!("({inner})")
        }
        Pat::Wild => "_".into(),
        _ => "_".into(),
    }
}

fn emit_pat(pat: &Pat, scrut: Option<&Ty>, prefix: &[String]) -> String {
    match pat {
        Pat::Wild => "_".into(),
        Pat::Bind(n, _) => n.clone(),
        Pat::Tuple(xs, _) => {
            let inner = xs
                .iter()
                .map(|p| emit_pat(p, None, prefix))
                .collect::<Vec<_>>()
                .join(", ");
            format!("({inner})")
        }
        Pat::Or(xs) => xs
            .iter()
            .map(|p| emit_pat(p, scrut, prefix))
            .collect::<Vec<_>>()
            .join(" | "),
        Pat::Range {
            start,
            end,
            inclusive,
        } => {
            if *inclusive {
                format!("{start}..={end}")
            } else {
                format!("{start}..{end}")
            }
        }
        Pat::Struct { path, fields, rest } => {
            let struct_path = if let Some(Ty::Named { path: tp, .. }) = scrut {
                let rel = if !prefix.is_empty() && tp.starts_with(prefix) {
                    &tp[prefix.len()..]
                } else {
                    tp.as_slice()
                };
                if rel.is_empty() {
                    path.join("::")
                } else {
                    rel.join("::")
                }
            } else {
                path.join("::")
            };
            let mut parts: Vec<String> = fields
                .iter()
                .map(|(fname, sub)| match sub {
                    None => fname.clone(),
                    Some(p) => format!("{fname}: {}", emit_pat(p, None, prefix)),
                })
                .collect();
            if *rest {
                parts.push("..".into());
            }
            format!("{struct_path} {{ {} }}", parts.join(", "))
        }
        Pat::Lit(e) => match &e.kind {
            ExprKind::Int(n) => n.to_string(),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Str(s) => {
                if scrut == Some(&Ty::String) {
                    format!("\"{}\"", escape(s))
                } else {
                    format!("String::from(\"{}\")", escape(s))
                }
            }
            _ => "_".into(),
        },
        Pat::Variant { name, fields, .. } => {
            if let Some(Ty::Union(members)) = scrut {
                let matched = members
                    .iter()
                    .find(|m| union_variant_name(m) == *name || m.korr() == *name);
                let vname = matched
                    .map(union_variant_name)
                    .unwrap_or_else(|| name.clone());
                let enum_name = qualify_union_enum(&union_rust_name(members), prefix);
                let fs = fields
                    .iter()
                    .map(|p| emit_pat(p, matched, prefix))
                    .collect::<Vec<_>>()
                    .join(", ");
                return format!("{enum_name}::{vname}({fs})");
            }
            let (enum_prefix, field_scruts): (String, Vec<Option<&Ty>>) = match scrut {
                Some(Ty::Result(ok, err)) => {
                    let inner = if name == "Ok" {
                        Some(ok.as_ref())
                    } else if name == "Err" {
                        Some(err.as_ref())
                    } else {
                        None
                    };
                    (String::new(), vec![inner])
                }
                Some(Ty::Named { path, args }) => {
                    let rel = if !prefix.is_empty() && path.starts_with(prefix) {
                        &path[prefix.len()..]
                    } else {
                        path.as_slice()
                    };
                    let pref = if rel.is_empty() {
                        String::new()
                    } else {
                        format!("{}::", rel.join("::"))
                    };
                    let inner =
                        if path.last().map(String::as_str) == Some("Option") && name == "Some" {
                            vec![args.first()]
                        } else {
                            vec![]
                        };
                    (pref, inner)
                }
                _ => (String::new(), vec![]),
            };
            if fields.is_empty() {
                format!("{enum_prefix}{name}")
            } else {
                let fs = fields
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let inner = field_scruts.get(i).copied().flatten();
                        emit_pat(p, inner, prefix)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{enum_prefix}{name}({fs})")
            }
        }
    }
}

fn place_stable(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Path(_) => true,
        ExprKind::Field { expr, .. } => place_stable(expr),
        _ => false,
    }
}

fn assign_sym(op: &AssignOp) -> &'static str {
    match op {
        AssignOp::Eq => "=",
        AssignOp::Add => "+=",
        AssignOp::Sub => "-=",
        AssignOp::Mul => "*=",
        AssignOp::Div => "/=",
        AssignOp::Rem => "%=",
    }
}

fn int_suffix(ty: &Ty) -> &'static str {
    match ty {
        Ty::Byte => "u8",
        Ty::Long => "i64",
        Ty::Uint => "u32",
        Ty::Ulong => "u64",
        _ => "i32",
    }
}

// Korr integer ops wrap on overflow (`wrapping_*`) and exit(1) cleanly on `/ 0` or `% 0`.
fn emit_int_binop(ty: Option<&Ty>, op: BinOp, l: &str, r: &str) -> Option<String> {
    let ty = ty?;
    if !ty.integer() {
        return None;
    }
    if !matches!(
        op,
        BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Div
            | BinOp::Rem
            | BinOp::Shl
            | BinOp::Shr
            | BinOp::BitXor
    ) {
        return None;
    }
    let rust = ty.rust();
    let suf = int_suffix(ty);
    Some(match op {
        BinOp::Add => format!("{rust}::wrapping_add({l}, {r})"),
        BinOp::Sub => format!("{rust}::wrapping_sub({l}, {r})"),
        BinOp::Mul => format!("{rust}::wrapping_mul({l}, {r})"),
        BinOp::Div => format!("korr_div_{suf}({l}, {r})"),
        BinOp::Rem => format!("korr_rem_{suf}({l}, {r})"),
        BinOp::Shl => format!("{rust}::wrapping_shl({l}, ({r}) as u32)"),
        BinOp::Shr => format!("{rust}::wrapping_shr({l}, ({r}) as u32)"),
        BinOp::BitXor => format!("({l} ^ {r})"),
        _ => return None,
    })
}

// `v[i] += 1` evaluates `i` once into `korr_slot` so side-effecting index exprs aren't run twice.
fn emit_index_update(
    ck: &Checked,
    place: &Expr,
    op: &AssignOp,
    rhs: &str,
    prefix: &[String],
    views: &ViewMap,
) -> Option<String> {
    let ExprKind::Index { expr, index } = &place.kind else {
        return None;
    };
    let ty = ck.exprs.get(&place.id)?;
    let base = emit_place(ck, expr, prefix, views);
    let ix = emit_expr(ck, index, prefix, views);
    let updated = emit_int_binop(Some(ty), assign_bin(op)?, "*korr_slot", rhs)?;
    Some(format!(
        "{{ let korr_slot = &mut {base}[({ix}) as usize]; *korr_slot = {updated}; }}"
    ))
}

fn assign_bin(op: &AssignOp) -> Option<BinOp> {
    Some(match op {
        AssignOp::Add => BinOp::Add,
        AssignOp::Sub => BinOp::Sub,
        AssignOp::Mul => BinOp::Mul,
        AssignOp::Div => BinOp::Div,
        AssignOp::Rem => BinOp::Rem,
        AssignOp::Eq => return None,
    })
}

fn emit_int_update(place: &str, rhs: &str, op: &AssignOp, ty: Option<&Ty>) -> Option<String> {
    let text = emit_int_binop(ty, assign_bin(op)?, place, rhs)?;
    Some(format!("{place} = {text};"))
}

fn bin_prec(op: BinOp) -> u8 {
    match op {
        BinOp::Or => 1,
        BinOp::And => 2,
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 3,
        BinOp::BitXor => 4,
        BinOp::Shl | BinOp::Shr => 5,
        BinOp::Add | BinOp::Sub => 6,
        BinOp::Mul | BinOp::Div | BinOp::Rem => 7,
    }
}

fn bin(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Rem => "%",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Gt => ">",
        BinOp::Le => "<=",
        BinOp::Ge => ">=",
        BinOp::And => "&&",
        BinOp::Or => "||",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::BitXor => "^",
    }
}

// ============================================================================
//  STRING INTERPOLATION, ESCAPING & INDEX LOOKUP — format!() and path resolution
// ============================================================================

fn emit_interp(ck: &Checked, parts: &[InterpPart], prefix: &[String], views: &ViewMap) -> String {
    if parts.iter().all(|p| matches!(p, InterpPart::Lit(_))) {
        let mut text = String::new();
        for part in parts {
            if let InterpPart::Lit(s) = part {
                text.push_str(s);
            }
        }
        return format!("String::from(\"{}\")", rust_string(&text));
    }
    let mut fmt = String::new();
    let mut args = Vec::new();
    for part in parts {
        match part {
            InterpPart::Lit(s) => fmt.push_str(&format_lit(s)),
            InterpPart::Hole(e) => {
                fmt.push_str("{}");
                args.push(emit_expr(ck, e, prefix, views));
            }
        }
    }
    format!("format!(\"{fmt}\", {})", args.join(", "))
}

fn rust_string(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

fn format_lit(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '{' => out.push_str("{{"),
            '}' => out.push_str("}}"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

impl Checked {
    fn funcs_named(&self, names: &[String]) -> Option<&FuncInfo> {
        self.index.funcs.iter().find(|f| {
            if f.path == names {
                return true;
            }
            if f.abi.as_deref() == Some("Rust")
                && f.extern_paths.iter().any(|ep| ep.as_slice() == names)
            {
                return true;
            }
            if names.len() != 1 || f.path.last() != names.last() {
                return false;
            }
            let method = f.path.len() >= 2
                && (self
                    .index
                    .structs
                    .iter()
                    .any(|s| s.path.last() == f.path.get(f.path.len() - 2))
                    || self
                        .index
                        .enums
                        .iter()
                        .any(|e| e.path.last() == f.path.get(f.path.len() - 2)));
            !method
        })
    }
}
