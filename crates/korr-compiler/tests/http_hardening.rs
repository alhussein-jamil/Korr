//! Exercise the exact bundled native runtime over real TCP sockets.
use std::fs;
use std::process::Command;

#[test]
fn native_http_rejects_bad_framing_bounds_requests_and_limits_connections() {
    let scratch = std::env::temp_dir().join(format!("korr-http-hardening-{}", std::process::id()));
    fs::create_dir_all(&scratch).expect("create scratch");
    let mut source =
        korr_compiler::emit_rust("fn runtime_type(req r HttpRequest) String\n  req.path()\n")
            .expect("emit runtime");
    source.push_str(
        r#"
fn exchange(request: &[u8]) -> Result<KorrHttpRequest, String> {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        korr_read_http_request(&mut socket, std::time::Instant::now() + std::time::Duration::from_secs(2))
    });
    let mut client = std::net::TcpStream::connect(address).unwrap();
    client.set_write_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
    let _ = client.write_all(request);
    let _ = client.shutdown(std::net::Shutdown::Write);
    server.join().unwrap()
}

fn assert_rejected(request: &[u8], reason: &str) {
    match exchange(request) {
        Ok(_) => panic!("accepted invalid request: {reason}"),
        Err(error) => assert!(error.contains(reason), "expected {reason:?}, got {error:?}"),
    }
}

fn main() {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    let valid = exchange(b"POST /items?q=yes HTTP/1.1\r\nHost: local\r\nContent-Length: 3\r\nContent-Length: 3\r\n\r\nabc").unwrap();
    assert_eq!(valid.method(), "POST");
    assert_eq!(valid.path(), "/items");
    assert_eq!(valid.query(), "q=yes");
    assert_eq!(valid.body(), "abc");
    for value in ["no", "-1", "+1", "", "18446744073709551616000000000"] {
        assert_rejected(format!("POST / HTTP/1.1\r\nContent-Length: {value}\r\n\r\n").as_bytes(), "invalid content-length");
    }
    assert_rejected(b"POST / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nx", "conflicting content-length");
    assert_rejected(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n", "transfer-encoding is unsupported");
    assert_rejected(b"POST / HTTP/1.1\r\nContent-Length: 8388609\r\n\r\n", "http body too large");
    assert_rejected(b"POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\nx", "unexpected eof in http body");
    assert_rejected(b"GET / HTTP/1.1 extra\r\n\r\n", "invalid http request line");
    assert_rejected(b"GET / HTTP/1.1\r\nBad header\r\n\r\n", "invalid http header");
    assert_rejected(b"GET / HTTP/1.1\r\nBad : value\r\n\r\n", "invalid http header");
    assert_rejected(b"GET / HTTP/1.1\n\n", "require CRLF");
    assert_rejected(b"POST / HTTP/1.1\r\nContent-Length: 1\r\n\r\n\xff", "not UTF-8");

    let header_prefix = "GET / HTTP/1.1\r\nX: ";
    let max_header = format!("{header_prefix}{}\r\n\r\n", "a".repeat(65536 - header_prefix.len() - 4));
    assert!(exchange(max_header.as_bytes()).is_ok());
    let oversized = format!("{header_prefix}{}\r\n\r\n", "a".repeat(65536));
    assert_rejected(oversized.as_bytes(), "http headers too large");
    let max_body = format!("POST / HTTP/1.1\r\nContent-Length: 8388608\r\n\r\n{}", "a".repeat(8388608));
    assert_eq!(exchange(max_body.as_bytes()).unwrap().body().len(), 8388608);

    // A total deadline also stops a client that sends a byte before each
    // individual socket read timeout expires.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let writer = std::thread::spawn(move || {
        let mut socket = std::net::TcpStream::connect(address).unwrap();
        for _ in 0..100 {
            if socket.write_all(b"G").is_err() { break; }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let (mut socket, _) = listener.accept().unwrap();
    let started = Instant::now();
    assert!(korr_read_http_request(&mut socket, started + Duration::from_millis(60)).is_err());
    assert!(started.elapsed() < Duration::from_secs(2));
    drop(socket);
    writer.join().unwrap();

    // Run the exported server too: stalled clients cannot create unlimited
    // handler threads. Extra sockets close; releasing slots restores service.
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = probe.local_addr().unwrap();
    drop(probe);
    std::thread::spawn(move || {
        korr_http_serve(&address.to_string(), |_| KorrHttpResponse::ok("served")).unwrap();
    });
    let started = Instant::now();
    let ready = loop {
        if let Ok(socket) = std::net::TcpStream::connect(address) { break socket; }
        assert!(started.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(5));
    };
    drop(ready);
    std::thread::sleep(Duration::from_millis(20));
    let mut held = Vec::new();
    for _ in 0..64 {
        let mut socket = std::net::TcpStream::connect(address).unwrap();
        socket.write_all(b"G").unwrap();
        held.push(socket);
    }
    std::thread::sleep(Duration::from_millis(50));
    let mut excess = std::net::TcpStream::connect(address).unwrap();
    excess.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    match excess.read(&mut [0u8; 1]) {
        Ok(0) => {},
        Err(error) if matches!(error.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted) => {},
        other => panic!("connection limit did not close excess socket: {other:?}"),
    }
    drop(held);
    let started = Instant::now();
    loop {
        let mut client = std::net::TcpStream::connect(address).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let _ = client.write_all(b"GET / HTTP/1.1\r\n\r\n");
        let mut response = String::new();
        if client.read_to_string(&mut response).is_ok() && response.ends_with("served") { break; }
        assert!(started.elapsed() < Duration::from_secs(3), "server did not recover");
        std::thread::sleep(Duration::from_millis(10));
    }
}
"#,
    );
    let rust = scratch.join("main.rs");
    let binary = scratch.join("http-tests");
    fs::write(&rust, source).expect("write native harness");
    let compile = Command::new("rustc")
        .args(["--edition", "2021"])
        .arg(&rust)
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("compile native harness");
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&binary).output().expect("run native harness");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    fs::remove_dir_all(scratch).expect("remove scratch");
}
