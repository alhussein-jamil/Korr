use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

struct Session {
    child: Child,
    stdin: ChildStdin,
    rx: mpsc::Receiver<std::io::Result<String>>,
}

impl Session {
    fn spawn() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_korr"))
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn korr lsp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_frame(&mut reader) {
                    Ok(Some(msg)) => {
                        if tx.send(Ok(msg)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => {
                        let _ = tx.send(Err(std::io::Error::new(
                            std::io::ErrorKind::UnexpectedEof,
                            "eof",
                        )));
                        break;
                    }
                    Err(err) => {
                        let _ = tx.send(Err(err));
                        break;
                    }
                }
            }
        });
        Self { child, stdin, rx }
    }

    fn send(&mut self, body: &str) {
        let bytes = frame(body);
        self.stdin.write_all(&bytes).expect("write");
        self.stdin.flush().expect("flush");
    }

    fn send_raw(&mut self, bytes: &[u8]) {
        self.stdin.write_all(bytes).expect("write raw");
        self.stdin.flush().expect("flush");
    }

    fn recv(&self) -> String {
        match self.rx.recv_timeout(Duration::from_secs(8)) {
            Ok(Ok(msg)) => msg,
            Ok(Err(err)) => panic!("lsp read failed: {err}"),
            Err(_) => panic!("timed out waiting for lsp frame"),
        }
    }

    fn recv_response(&self) -> String {
        loop {
            let msg = self.recv();
            if msg.contains("\"id\"") {
                return msg;
            }
        }
    }

    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn expect_exit(&mut self) {
        let start = Instant::now();
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    assert!(status.success(), "lsp exit {status}");
                    return;
                }
                Ok(None) => {
                    if start.elapsed() > Duration::from_secs(5) {
                        let _ = self.child.kill();
                        panic!("lsp did not exit");
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(err) => panic!("wait: {err}"),
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn frame(body: &str) -> Vec<u8> {
    let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

fn read_frame(reader: &mut impl BufRead) -> std::io::Result<Option<String>> {
    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    if n == 0 {
        return Ok(None);
    }
    let header = line.trim_end_matches(['\r', '\n']);
    let Some(rest) = header.strip_prefix("Content-Length:") else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("stdout pollution: {header}"),
        ));
    };
    let len: usize = rest
        .trim()
        .parse()
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "bad Content-Length"))?;
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        if line.trim_end_matches(['\r', '\n']).is_empty() {
            break;
        }
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn json_str(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn did_open(uri: &str, text: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":{uri},"languageId":"korr","version":1,"text":{text}}}}}}}"#,
        uri = json_str(uri),
        text = json_str(text)
    )
}

#[test]
fn lsp_initialize_diagnostics_hover_definition() {
    let mut session = Session::spawn();
    session.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#);
    let init = session.recv();
    assert!(init.contains("\"id\":1"), "{init}");
    assert!(
        init.contains("hoverProvider") || init.contains("definitionProvider"),
        "{init}"
    );

    session.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    let src = "fn add(a r int, b r int) int\n  a+true\n";
    session.send(&did_open("file:///tmp/add.kr", src));
    let diag = session.recv();
    assert!(diag.contains("publishDiagnostics"), "{diag}");
    assert!(diag.contains("E_TYPE"), "{diag}");

    session.send(
        r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///tmp/add.kr"},"position":{"line":0,"character":3}}}"#,
    );
    let hover = session.recv_response();
    assert!(hover.contains("\"id\":2"), "{hover}");
    assert!(hover.contains("add"), "{hover}");

    session.send(
        r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/definition","params":{"textDocument":{"uri":"file:///tmp/add.kr"},"position":{"line":0,"character":3}}}"#,
    );
    let defn = session.recv_response();
    assert!(defn.contains("\"id\":3"), "{defn}");
    assert!(defn.contains("file:///tmp/add.kr"), "{defn}");
    assert!(defn.contains("\"range\""), "{defn}");

    let call = "fn add(a r int, b r int) int\n  add(1, 2)\n";
    session.send(&did_open("file:///tmp/use.kr", call));
    let call_diag = session.recv();
    assert!(call_diag.contains("publishDiagnostics"), "{call_diag}");
    session.send(
        r#"{"jsonrpc":"2.0","id":5,"method":"textDocument/definition","params":{"textDocument":{"uri":"file:///tmp/use.kr"},"position":{"line":1,"character":2}}}"#,
    );
    let call_def = session.recv_response();
    assert!(call_def.contains("\"id\":5"), "{call_def}");
    assert!(call_def.contains("file:///tmp/use.kr"), "{call_def}");
    assert!(call_def.contains("\"line\":0"), "{call_def}");

    session.send_raw(b"this is garbage\n");
    assert!(session.alive(), "process died on garbage");
    session.send(r#"{"jsonrpc":"2.0","id":4,"method":"shutdown"}"#);
    let shut = session.recv();
    assert!(shut.contains("\"id\":4"), "{shut}");
    session.send(r#"{"jsonrpc":"2.0","method":"exit"}"#);
    session.expect_exit();
}

#[test]
fn lsp_code_action_malformed_and_unknown() {
    let mut session = Session::spawn();
    session.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null}}"#);
    let init = session.recv();
    assert!(init.contains("codeActionProvider"), "{init}");

    let src = "fn f()\n  prntln(\"hi\")\n";
    session.send(&did_open("file:///tmp/typo.kr", src));
    let diag = session.recv();
    assert!(diag.contains("publishDiagnostics"), "{diag}");
    assert!(diag.contains("\"fix\":\"println\""), "{diag}");

    session.send(
        r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/codeAction","params":{"textDocument":{"uri":"file:///tmp/typo.kr"},"range":{"start":{"line":0,"character":0},"end":{"line":3,"character":0}},"context":{"diagnostics":[]}}}"#,
    );
    let action = session.recv_response();
    assert!(action.contains("\"id\":2"), "{action}");
    assert!(action.contains("quickfix"), "{action}");
    assert!(action.contains("println"), "{action}");

    session.send_raw(frame(r#"{"jsonrpc":"2.0","id":9,"method":"#).as_slice());
    let bad = session.recv();
    assert!(bad.contains("\"id\":9"), "{bad}");
    assert!(bad.contains("error"), "{bad}");

    session.send(r#"{"jsonrpc":"2.0","id":10,"method":"textDocument/formatting","params":{}}"#);
    let unknown = session.recv_response();
    assert!(unknown.contains("\"id\":10"), "{unknown}");
    assert!(unknown.contains("\"result\":null"), "{unknown}");

    session.send_raw(b"not a frame\n");
    assert!(session.alive(), "process died on garbage");
    session.send(r#"{"jsonrpc":"2.0","id":11,"method":"shutdown"}"#);
    let shut = session.recv();
    assert!(shut.contains("\"id\":11"), "{shut}");
    session.send(r#"{"jsonrpc":"2.0","method":"exit"}"#);
    session.expect_exit();
}

#[test]
fn lsp_completion_symbols_format_rename_and_lens() {
    let mut session = Session::spawn();
    session.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootUri":null,"capabilities":{}}}"#);
    let init = session.recv_response();
    assert!(init.contains("completionProvider"), "{init}");
    assert!(init.contains("semanticTokensProvider"), "{init}");
    assert!(init.contains("codeLensProvider"), "{init}");
    session.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);

    let src = "struct Point\n  x int\n\n@test\nfn checks()\n  let n = 1\n  n\n";
    session.send(&did_open("file:///tmp/point.kr", src));
    let diag = session.recv();
    assert!(diag.contains("publishDiagnostics"), "{diag}");

    session.send(
        r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/completion","params":{"textDocument":{"uri":"file:///tmp/point.kr"},"position":{"line":0,"character":0}}}"#,
    );
    let completion = session.recv_response();
    assert!(
        completion.contains("Point") || completion.contains("fn"),
        "{completion}"
    );

    session.send(
        r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/documentSymbol","params":{"textDocument":{"uri":"file:///tmp/point.kr"}}}"#,
    );
    let symbols = session.recv_response();
    assert!(symbols.contains("Point"), "{symbols}");
    assert!(symbols.contains("checks"), "{symbols}");

    session.send(
        r#"{"jsonrpc":"2.0","id":4,"method":"textDocument/formatting","params":{"textDocument":{"uri":"file:///tmp/point.kr"}}}"#,
    );
    let formatted = session.recv_response();
    assert!(formatted.contains("\"id\":4"), "{formatted}");

    session.send(
        r#"{"jsonrpc":"2.0","id":5,"method":"textDocument/codeLens","params":{"textDocument":{"uri":"file:///tmp/point.kr"}}}"#,
    );
    let lenses = session.recv_response();
    assert!(lenses.contains("korr.runTest"), "{lenses}");
    assert!(lenses.contains("checks"), "{lenses}");

    session.send(
        r#"{"jsonrpc":"2.0","id":6,"method":"textDocument/rename","params":{"textDocument":{"uri":"file:///tmp/point.kr"},"position":{"line":0,"character":7},"newName":"Dot"}}"#,
    );
    let renamed = session.recv_response();
    assert!(renamed.contains("Dot"), "{renamed}");

    session.send(
        r#"{"jsonrpc":"2.0","id":7,"method":"textDocument/semanticTokens/full","params":{"textDocument":{"uri":"file:///tmp/point.kr"}}}"#,
    );
    let tokens = session.recv_response();
    assert!(tokens.contains("\"data\""), "{tokens}");

    session.send(
        r#"{"jsonrpc":"2.0","id":8,"method":"textDocument/inlayHint","params":{"textDocument":{"uri":"file:///tmp/point.kr"},"range":{"start":{"line":0,"character":0},"end":{"line":8,"character":0}}}}"#,
    );
    let hints = session.recv_response();
    assert!(hints.contains("int"), "{hints}");

    session.send(r#"{"jsonrpc":"2.0","id":9,"method":"shutdown"}"#);
    let shut = session.recv_response();
    assert!(shut.contains("\"id\":9"), "{shut}");
    session.send(r#"{"jsonrpc":"2.0","method":"exit"}"#);
    session.expect_exit();
}

#[test]
fn spec_and_usage_mention_lsp() {
    let spec = Command::new(env!("CARGO_BIN_EXE_korr"))
        .arg("--spec")
        .output()
        .expect("spec");
    assert!(spec.status.success());
    let spec_text = String::from_utf8(spec.stdout).expect("spec utf8");
    assert!(spec_text.contains("lsp"), "{spec_text}");

    let help = Command::new(env!("CARGO_BIN_EXE_korr"))
        .arg("--help")
        .output()
        .expect("help");
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout).expect("help utf8");
    assert!(help_text.contains("lsp"), "{help_text}");
}

#[test]
fn lsp_lint_warnings_quick_fix_and_snippet_completion() {
    let mut session = Session::spawn();
    session.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"capabilities":{}}}"#);
    let init = session.recv();
    assert!(init.contains("\":\""), "{init}");
    session.send(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);

    let src = "fn demo(flag r bool) int\n  let mut x = 1\n  if flag == true\n    return x\n    println(\"dead\")\n  0\n";
    session.send(&did_open("file:///tmp/lint.kr", src));
    let diag = session.recv();
    assert!(diag.contains("publishDiagnostics"), "{diag}");
    assert!(diag.contains("\"severity\":2"), "{diag}");
    assert!(diag.contains("W_UNUSED_MUT"), "{diag}");
    assert!(diag.contains("W_REDUNDANT_BOOL"), "{diag}");
    assert!(diag.contains("W_UNREACHABLE"), "{diag}");

    session.send(
        r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/codeAction","params":{"textDocument":{"uri":"file:///tmp/lint.kr"},"range":{"start":{"line":1,"character":0},"end":{"line":1,"character":15}},"context":{"diagnostics":[]}}}"#,
    );
    let action = session.recv_response();
    assert!(action.contains("\"id\":2"), "{action}");
    assert!(action.contains("Remove mut"), "{action}");
    assert!(action.contains("\"newText\":\"\""), "{action}");

    let comp_src = "fn main()\n  let s = \"hello\"\n  s.\n";
    session.send(&did_open("file:///tmp/comp.kr", comp_src));
    let _ = session.recv();
    session.send(
        r#"{"jsonrpc":"2.0","id":3,"method":"textDocument/completion","params":{"textDocument":{"uri":"file:///tmp/comp.kr"},"position":{"line":2,"character":4}}}"#,
    );
    let comp = session.recv_response();
    assert!(comp.contains("\"id\":3"), "{comp}");
    assert!(comp.contains("\"label\":\"split\""), "{comp}");
    assert!(comp.contains("\"insertText\":\"split($1)\""), "{comp}");
    assert!(comp.contains("\"insertTextFormat\":2"), "{comp}");
    assert!(comp.contains("\"sortText\":\"1_split\""), "{comp}");
    assert!(comp.contains("\"documentation\":"), "{comp}");

    session.send(r#"{"jsonrpc":"2.0","id":4,"method":"shutdown"}"#);
    let shut = session.recv_response();
    assert!(shut.contains("\"id\":4"), "{shut}");
    session.send(r#"{"jsonrpc":"2.0","method":"exit"}"#);
    session.expect_exit();
}

#[test]
fn lsp_unicode_positions_roundtrip_in_utf16() {
    let mut session = Session::spawn();
    session.send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootUri":null,"capabilities":{}}}"#);
    session.recv_response();
    let uri = "file:///tmp/korr_unicode_positions.kr";
    let prefix = "  assert_eq(\"é😀\".len(), ";
    let column = prefix.encode_utf16().count();
    let source = format!("fn main()\n  let value = 7\n{prefix}value)\n");
    session.send(&did_open(uri, &source));
    let diagnostics = session.recv();
    assert!(!diagnostics.contains("E_"), "{diagnostics}");

    session.send(&format!(r#"{{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":2,"character":{column}}}}}}}"#));
    let hover = session.recv_response();
    assert!(hover.contains("value") && hover.contains("int"), "{hover}");

    session.send(&format!(r#"{{"jsonrpc":"2.0","id":3,"method":"textDocument/rename","params":{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":2,"character":{column}}},"newName":"renamed"}}}}"#));
    let rename = session.recv_response();
    assert!(
        rename.contains(&format!(r#""start":{{"line":2,"character":{column}}}"#)),
        "{rename}"
    );
    assert!(
        rename.contains(&format!(r#""end":{{"line":2,"character":{}}}"#, column + 5)),
        "{rename}"
    );

    session.send(&format!(r#"{{"jsonrpc":"2.0","id":4,"method":"textDocument/semanticTokens/full","params":{{"textDocument":{{"uri":"{uri}"}}}}}}"#));
    let encoded = session.recv_response();
    let start = encoded.find("\"data\":[").unwrap() + "\"data\":[".len();
    let end = encoded[start..].find(']').unwrap() + start;
    let values: Vec<u32> = encoded[start..end]
        .split(',')
        .map(|value| value.parse().unwrap())
        .collect();
    let (mut line, mut col) = (0, 0);
    let mut found = false;
    for token in values.as_chunks::<5>().0 {
        line += token[0];
        col = if token[0] == 0 {
            col + token[1]
        } else {
            token[1]
        };
        found |= line == 2 && col == column as u32 && token[2] == 5;
    }
    assert!(found, "{encoded}");

    let broken = format!("fn main()\n{prefix}missing)\n");
    session.send(&did_open(uri, &broken));
    let diagnostics = session.recv();
    assert!(diagnostics.contains("E_UNDEF"), "{diagnostics}");
    assert!(
        diagnostics.contains(&format!(r#""start":{{"line":1,"character":{column}}}"#)),
        "{diagnostics}"
    );

    session.send(r#"{"jsonrpc":"2.0","id":5,"method":"shutdown"}"#);
    session.recv_response();
    session.send(r#"{"jsonrpc":"2.0","method":"exit"}"#);
    session.expect_exit();
}
