//! Runtime prelude shims and panic-hook placeholder bundled into generated Rust crates.

pub(super) const PANIC_HOOK_PLACEHOLDER: &str = "__KORR_SOURCE_MAP__";

// ============================================================================
//  RUNTIME PRELUDE — zero-dep Rust shims bundled into generated crates
// ============================================================================

pub(super) const PRELUDE: &str = r#"#[allow(dead_code)]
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
fn korr_read_http_request(
    stream: &mut std::net::TcpStream,
    deadline: std::time::Instant,
) -> Result<KorrHttpRequest, String> {
    use std::io::Read;
    const MAX_HEADERS: usize = 64 * 1024;
    const MAX_BODY: usize = 8 * 1024 * 1024;
    let read = |stream: &mut std::net::TcpStream, bytes: &mut [u8]| {
        let remaining = deadline.checked_duration_since(std::time::Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| "http request timed out".to_string())?;
        stream.set_read_timeout(Some(remaining)).map_err(|error| error.to_string())?;
        stream.read(bytes).map_err(|error| error.to_string())
    };
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let (hdr_end, sep) = loop {
        if let Some((end, sep)) = korr_find_hdr_end(&buf) {
            if sep != 4 {
                return Err("http headers require CRLF".into());
            }
            if end + sep > MAX_HEADERS {
                return Err("http headers too large".into());
            }
            break (end, sep);
        }
        if buf.len() >= MAX_HEADERS {
            return Err("http headers too large".into());
        }
        let available = (MAX_HEADERS - buf.len()).min(tmp.len());
        match read(stream, &mut tmp[..available])? {
            0 => return Err("unexpected eof".into()),
            count => buf.extend_from_slice(&tmp[..count]),
        }
    };
    let head = std::str::from_utf8(&buf[..hdr_end])
        .map_err(|_| "invalid http headers".to_string())?;
    let mut lines = head.split("\r\n");
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split(' ');
    let method = parts.next().filter(|s| korr_http_token(s))
        .ok_or_else(|| "invalid method".to_string())?.to_string();
    let target = parts.next().filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .ok_or_else(|| "invalid target".to_string())?;
    if !matches!(parts.next(), Some("HTTP/1.0" | "HTTP/1.1")) || parts.next().is_some() {
        return Err("invalid http request line".into());
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };
    let mut headers = Vec::new();
    let mut content_len = None;
    for line in lines {
        let (key, value) = line.split_once(':')
            .filter(|(key, value)| korr_http_token(key) && !value.chars().any(|c| c.is_control() && c != '\t'))
            .ok_or_else(|| "invalid http header".to_string())?;
        let key = key.to_ascii_lowercase();
        let value = value.trim().to_string();
        if key == "transfer-encoding" {
            return Err("http transfer-encoding is unsupported".into());
        }
        if key == "content-length" {
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err("invalid content-length".into());
            }
            let len = value.parse::<usize>().map_err(|_| "invalid content-length".to_string())?;
            if content_len.is_some_and(|previous| previous != len) {
                return Err("conflicting content-length".into());
            }
            if len > MAX_BODY {
                return Err("http body too large".into());
            }
            content_len = Some(len);
        }
        headers.push((key, value));
    }
    let body_start = hdr_end + sep;
    let content_len = content_len.unwrap_or(0);
    let body_end = body_start.checked_add(content_len)
        .ok_or_else(|| "http body too large".to_string())?;
    while buf.len() < body_end {
        let available = (body_end - buf.len()).min(tmp.len());
        match read(stream, &mut tmp[..available])? {
            0 => return Err("unexpected eof in http body".into()),
            count => buf.extend_from_slice(&tmp[..count]),
        }
    }
    let body = String::from_utf8(buf[body_start..body_end].to_vec())
        .map_err(|_| "http body is not UTF-8".to_string())?;
    Ok(KorrHttpRequest { method, path, query, headers, body })
}

fn korr_http_token(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    const MAX_CONNECTIONS: usize = 64;
    const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
    struct ConnectionGuard<'a>(&'a AtomicUsize);
    impl Drop for ConnectionGuard<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let listener = std::net::TcpListener::bind(addr).map_err(|e| e.to_string())?;
    let active = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for stream in listener.incoming() {
            let mut stream = stream.map_err(|error| error.to_string())?;
            stream.set_write_timeout(Some(REQUEST_TIMEOUT)).map_err(|error| error.to_string())?;
            if active.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
                let _ = stream.shutdown(std::net::Shutdown::Both);
                continue;
            }
            active.fetch_add(1, Ordering::Relaxed);
            let guard = ConnectionGuard(&active);
            let handler = &handler;
            let deadline = std::time::Instant::now() + REQUEST_TIMEOUT;
            std::thread::Builder::new().spawn_scoped(scope, move || {
                let _guard = guard;
                if let Ok(req) = korr_read_http_request(&mut stream, deadline) {
                    let resp = handler(req);
                    let _ = korr_write_http_response(&mut stream, &resp);
                }
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }).map_err(|error| error.to_string())?;
        }
        Ok::<(), String>(())
    })?;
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
