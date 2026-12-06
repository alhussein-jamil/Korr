//! Stdio language server. Frames are `Content-Length: N\r\n\r\n` plus N JSON bytes.
//! Nothing else is written to stdout.

use std::collections::HashMap;
use std::io::{self, BufRead, Read, Write};

use korr_compiler::diagnostics_json;

const MAX_BODY: usize = 16 * 1024 * 1024;
const MAX_HEADER: usize = 65_536;
const MAX_JSON_DEPTH: u32 = 64;
const MAX_JSON_ITEMS: usize = 100_000;

const INIT_RESULT: &str = "{\"capabilities\":{\"textDocumentSync\":1,\"hoverProvider\":true,\"definitionProvider\":true,\"codeActionProvider\":true}}";

pub fn serve() -> i32 {
    let stdin = io::stdin();
    let mut input = io::BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut output = stdout.lock();
    let mut server = Server::default();
    loop {
        let raw = match read_message(&mut input) {
            Ok(Some(raw)) => raw,
            Ok(None) | Err(_) => return 0,
        };
        if raw.is_empty() {
            continue;
        }
        match handle(&mut server, &raw, &mut output) {
            Ok(Step::Continue) => {}
            Ok(Step::Exit) => return if server.shutdown { 0 } else { 1 },
            Err(_) => return 0,
        }
    }
}

#[derive(Default)]
struct Server {
    docs: HashMap<String, Doc>,
    shutdown: bool,
}

struct Doc {
    text: String,
    diags: Vec<Diag>,
}

struct Diag {
    start_line: u32,
    start_char: u32,
    end_line: u32,
    end_char: u32,
    code: String,
    message: String,
    fix: Option<String>,
}

struct Range {
    start_line: u32,
    start_char: u32,
    end_line: u32,
    end_char: u32,
}

struct Change {
    text: String,
    range: Option<Range>,
}

enum Step {
    Continue,
    Exit,
}

enum Id {
    Num(String),
    Str(String),
}

enum Json {
    Null,
    Bool,
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

fn handle(server: &mut Server, raw: &str, out: &mut impl Write) -> io::Result<Step> {
    let Some(msg) = parse_json(raw) else {
        if let Some(id) = scrape_id(raw) {
            write_error(out, &id, -32700, "Parse error")?;
        }
        return Ok(Step::Continue);
    };
    if !matches!(msg, Json::Object(_)) {
        if let Some(id) = scrape_id(raw) {
            write_error(out, &id, -32700, "Parse error")?;
        }
        return Ok(Step::Continue);
    }
    if msg.get("method").is_none() && (msg.get("result").is_some() || msg.get("error").is_some()) {
        return Ok(Step::Continue);
    }
    let method = msg.get("method").and_then(Json::as_str).unwrap_or("");
    let id = take_id(&msg);
    match method {
        "initialize" => reply(out, id.as_ref(), INIT_RESULT)?,
        "initialized" => reply(out, id.as_ref(), "null")?,
        "shutdown" => {
            server.shutdown = true;
            reply(out, id.as_ref(), "null")?;
        }
        "exit" => return Ok(Step::Exit),
        "textDocument/didOpen" => server.did_open(msg.get("params"), out)?,
        "textDocument/didChange" => server.did_change(msg.get("params"), out)?,
        "textDocument/didSave" => server.did_save(msg.get("params"), out)?,
        "textDocument/didClose" => server.did_close(msg.get("params")),
        "textDocument/hover" => reply(out, id.as_ref(), &server.hover_json(msg.get("params")))?,
        "textDocument/definition" => {
            reply(out, id.as_ref(), &server.definition_json(msg.get("params")))?;
        }
        "textDocument/codeAction" => {
            reply(
                out,
                id.as_ref(),
                &server.code_action_json(msg.get("params")),
            )?;
        }
        _ => reply(out, id.as_ref(), "null")?,
    }
    Ok(Step::Continue)
}

fn reply(out: &mut impl Write, id: Option<&Id>, result: &str) -> io::Result<()> {
    let Some(id) = id else {
        return Ok(());
    };
    let mut body = String::from("{\"jsonrpc\":\"2.0\",\"id\":");
    push_id(&mut body, id);
    body.push_str(",\"result\":");
    body.push_str(result);
    body.push('}');
    write_frame(out, &body)
}

fn write_error(out: &mut impl Write, id: &Id, code: i32, message: &str) -> io::Result<()> {
    let mut body = String::from("{\"jsonrpc\":\"2.0\",\"id\":");
    push_id(&mut body, id);
    body.push_str(",\"error\":{\"code\":");
    body.push_str(&code.to_string());
    body.push_str(",\"message\":\"");
    push_escaped(&mut body, message);
    body.push_str("\"}}");
    write_frame(out, &body)
}

fn write_frame(out: &mut impl Write, body: &str) -> io::Result<()> {
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    out.write_all(header.as_bytes())?;
    out.write_all(body.as_bytes())?;
    out.flush()
}

impl Server {
    fn did_open(&mut self, params: Option<&Json>, out: &mut impl Write) -> io::Result<()> {
        let Some(params) = object_params(params) else {
            return Ok(());
        };
        let Some(uri) = doc_uri(params) else {
            return Ok(());
        };
        let text = text_at(params, &["textDocument", "text"]).unwrap_or_default();
        self.publish(uri, text, out)
    }

    fn did_change(&mut self, params: Option<&Json>, out: &mut impl Write) -> io::Result<()> {
        let Some(params) = object_params(params) else {
            return Ok(());
        };
        let Some(uri) = doc_uri(params) else {
            return Ok(());
        };
        let changes = content_changes(params);
        let current = self
            .docs
            .get(&uri)
            .map(|doc| doc.text.clone())
            .unwrap_or_default();
        if changes.is_empty() {
            if self.docs.contains_key(&uri) {
                return self.publish(uri, current, out);
            }
            return Ok(());
        }
        self.publish(uri, apply_changes(&current, &changes), out)
    }

    fn did_save(&mut self, params: Option<&Json>, out: &mut impl Write) -> io::Result<()> {
        let Some(params) = object_params(params) else {
            return Ok(());
        };
        let Some(uri) = doc_uri(params) else {
            return Ok(());
        };
        if let Some(text) = params.get("text").and_then(Json::as_str) {
            return self.publish(uri, text.to_string(), out);
        }
        let Some(text) = self.docs.get(&uri).map(|doc| doc.text.clone()) else {
            return Ok(());
        };
        self.publish(uri, text, out)
    }

    fn did_close(&mut self, params: Option<&Json>) {
        let Some(params) = object_params(params) else {
            return;
        };
        if let Some(uri) = doc_uri(params) {
            self.docs.remove(&uri);
        }
    }

    fn publish(&mut self, uri: String, text: String, out: &mut impl Write) -> io::Result<()> {
        let diags = collect_diags(&text);
        let payload = diag_notification(&uri, &diags);
        self.docs.insert(uri, Doc { text, diags });
        write_frame(out, &payload)
    }

    fn hover_json(&self, params: Option<&Json>) -> String {
        let Some(found) = self.ident_at(params) else {
            return "null".to_string();
        };
        let mut value = found.name;
        if let Some(decl) = declaration_line(found.text, &value) {
            value.push('\n');
            value.push_str(&decl);
        }
        let mut body = String::from("{\"contents\":{\"kind\":\"plaintext\",\"value\":\"");
        push_escaped(&mut body, &value);
        body.push_str("\"}}");
        body
    }

    fn definition_json(&self, params: Option<&Json>) -> String {
        let Some(found) = self.ident_at(params) else {
            return "null".to_string();
        };
        let Some((line, start, end)) = find_decl(found.text, &found.name) else {
            return "null".to_string();
        };
        let mut body = String::from("{\"uri\":\"");
        push_escaped(&mut body, &found.uri);
        body.push_str("\",\"range\":");
        push_range(&mut body, line, start, line, end);
        body.push('}');
        body
    }

    fn code_action_json(&self, params: Option<&Json>) -> String {
        let Some(params) = object_params(params) else {
            return "[]".to_string();
        };
        if !wants_quickfix(params) {
            return "[]".to_string();
        }
        let Some(uri) = doc_uri(params) else {
            return "[]".to_string();
        };
        let Some(doc) = self.docs.get(&uri) else {
            return "[]".to_string();
        };
        let range = params.get("range").and_then(parse_range);
        let mut body = String::from("[");
        let mut count = 0usize;
        for diag in &doc.diags {
            let Some(fix) = &diag.fix else {
                continue;
            };
            if let Some(range) = &range {
                if !range_hits(diag, range) {
                    continue;
                }
            }
            if count > 0 {
                body.push(',');
            }
            count += 1;
            push_quickfix(&mut body, &uri, diag, fix);
        }
        body.push(']');
        body
    }

    fn ident_at(&self, params: Option<&Json>) -> Option<Found<'_>> {
        let params = object_params(params)?;
        let uri = doc_uri(params)?;
        let doc = self.docs.get(&uri)?;
        let (line, character) = position_of(params)?;
        let line_text = nth_line(&doc.text, line)?;
        let name = ident_at(line_text, character)?;
        Some(Found {
            uri,
            text: &doc.text,
            name,
        })
    }
}

struct Found<'a> {
    uri: String,
    text: &'a str,
    name: String,
}

fn object_params(params: Option<&Json>) -> Option<&Json> {
    params.filter(|value| matches!(value, Json::Object(_)))
}

fn push_quickfix(body: &mut String, uri: &str, diag: &Diag, fix: &str) {
    body.push_str("{\"title\":\"");
    push_escaped(body, fix);
    body.push_str("\",\"kind\":\"quickfix\",\"edit\":{\"changes\":{\"");
    push_escaped(body, uri);
    body.push_str("\":[{\"range\":");
    push_range(
        body,
        diag.start_line,
        diag.start_char,
        diag.end_line,
        diag.end_char,
    );
    body.push_str(",\"newText\":\"");
    push_escaped(body, fix);
    body.push_str("\"}]}}}");
}

fn wants_quickfix(params: &Json) -> bool {
    let Some(only) = params
        .get("context")
        .and_then(|ctx| ctx.get("only"))
        .and_then(Json::as_array)
    else {
        return true;
    };
    if only.is_empty() {
        return true;
    }
    only.iter().any(|item| {
        item.as_str()
            .is_some_and(|kind| kind == "quickfix" || kind.starts_with("quickfix."))
    })
}

fn range_hits(diag: &Diag, range: &Range) -> bool {
    diag.end_line >= range.start_line && diag.start_line <= range.end_line
}

fn collect_diags(text: &str) -> Vec<Diag> {
    let json = diagnostics_json(text);
    let Some(value) = parse_json(&json) else {
        return Vec::new();
    };
    let Some(errors) = value.get("errors").and_then(Json::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for error in errors {
        let line = error.get("line").and_then(Json::as_u32).unwrap_or(1);
        let col = error.get("col").and_then(Json::as_u32).unwrap_or(1);
        let (start_line, start_char, end_line, end_char) = diag_span(text, line, col);
        out.push(Diag {
            start_line,
            start_char,
            end_line,
            end_char,
            code: error
                .get("code")
                .and_then(Json::as_str)
                .unwrap_or("E_UNKNOWN")
                .to_string(),
            message: error
                .get("message")
                .and_then(Json::as_str)
                .unwrap_or("error")
                .to_string(),
            fix: error.get("fix").and_then(Json::as_str).map(str::to_string),
        });
    }
    out
}

fn diag_span(text: &str, line_1: u32, col_1: u32) -> (u32, u32, u32, u32) {
    let line = line_1.saturating_sub(1);
    let character = col_1.saturating_sub(1);
    let end = nth_line(text, line)
        .map(|line_text| token_end(line_text, character))
        .unwrap_or(character.saturating_add(1));
    let end = if end > character {
        end
    } else {
        character.saturating_add(1)
    };
    (line, character, line, end)
}

fn diag_notification(uri: &str, diags: &[Diag]) -> String {
    let mut body = String::from(
        "{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"",
    );
    push_escaped(&mut body, uri);
    body.push_str("\",\"diagnostics\":[");
    for (i, diag) in diags.iter().enumerate() {
        if i > 0 {
            body.push(',');
        }
        body.push_str("{\"range\":");
        push_range(
            &mut body,
            diag.start_line,
            diag.start_char,
            diag.end_line,
            diag.end_char,
        );
        body.push_str(",\"severity\":1,\"code\":\"");
        push_escaped(&mut body, &diag.code);
        body.push_str("\",\"source\":\"korr\",\"message\":\"");
        push_escaped(&mut body, &diag.message);
        body.push('"');
        if let Some(fix) = &diag.fix {
            body.push_str(",\"data\":{\"fix\":\"");
            push_escaped(&mut body, fix);
            body.push_str("\"}");
        }
        body.push('}');
    }
    body.push_str("]}}");
    body
}

fn content_changes(params: &Json) -> Vec<Change> {
    let Some(items) = params.get("contentChanges").and_then(Json::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(text) = item.get("text").and_then(Json::as_str) else {
            continue;
        };
        out.push(Change {
            text: text.to_string(),
            range: item.get("range").and_then(parse_range),
        });
    }
    out
}

fn apply_changes(text: &str, changes: &[Change]) -> String {
    let mut current = text.to_string();
    for change in changes {
        match &change.range {
            None => current = change.text.clone(),
            Some(range) => current = splice(&current, range, &change.text),
        }
    }
    current
}

fn splice(text: &str, range: &Range, new_text: &str) -> String {
    let mut start = offset_at(text, range.start_line, range.start_char);
    let mut end = offset_at(text, range.end_line, range.end_char);
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    end = end.min(text.len());
    start = start.min(end);
    let mut out = String::with_capacity(text.len() + new_text.len());
    out.push_str(&text[..start]);
    out.push_str(new_text);
    out.push_str(&text[end..]);
    out
}

fn doc_uri(params: &Json) -> Option<String> {
    params
        .get("textDocument")
        .and_then(|doc| doc.get("uri"))
        .and_then(Json::as_str)
        .map(str::to_string)
}

fn text_at(params: &Json, path: &[&str]) -> Option<String> {
    let mut cur = params;
    for key in path {
        cur = cur.get(key)?;
    }
    cur.as_str().map(str::to_string)
}

fn position_of(params: &Json) -> Option<(u32, u32)> {
    let pos = params.get("position")?;
    let line = pos.get("line").and_then(Json::as_u32)?;
    let character = pos
        .get("character")
        .or_else(|| pos.get("col"))
        .and_then(Json::as_u32)?;
    Some((line, character))
}

fn parse_range(value: &Json) -> Option<Range> {
    let start = value.get("start")?;
    let end = value.get("end")?;
    Some(Range {
        start_line: start.get("line").and_then(Json::as_u32)?,
        start_char: char_of(start)?,
        end_line: end.get("line").and_then(Json::as_u32)?,
        end_char: char_of(end)?,
    })
}

fn char_of(pos: &Json) -> Option<u32> {
    pos.get("character")
        .or_else(|| pos.get("col"))
        .and_then(Json::as_u32)
}

fn push_range(out: &mut String, start_line: u32, start_char: u32, end_line: u32, end_char: u32) {
    out.push_str("{\"start\":{\"line\":");
    push_u32(out, start_line);
    out.push_str(",\"character\":");
    push_u32(out, start_char);
    out.push_str("},\"end\":{\"line\":");
    push_u32(out, end_line);
    out.push_str(",\"character\":");
    push_u32(out, end_char);
    out.push_str("}}");
}

fn push_u32(out: &mut String, n: u32) {
    out.push_str(&n.to_string());
}

fn push_id(out: &mut String, id: &Id) {
    match id {
        Id::Num(n) => out.push_str(n),
        Id::Str(s) => {
            out.push('"');
            push_escaped(out, s);
            out.push('"');
        }
    }
}

fn push_escaped(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
}

fn take_id(value: &Json) -> Option<Id> {
    match value.get("id")? {
        Json::Number(n) if number_is_safe(n) => Some(Id::Num(n.clone())),
        Json::String(s) => Some(Id::Str(s.clone())),
        _ => None,
    }
}

fn number_is_safe(n: &str) -> bool {
    !n.is_empty()
        && n.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'))
}

fn scrape_id(raw: &str) -> Option<Id> {
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if &bytes[i..i + 4] == b"\"id\"" {
            let mut j = i + 4;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b':' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if let Some(id) = id_at(raw, j) {
                    return Some(id);
                }
            }
        }
        i += 1;
    }
    None
}

fn id_at(raw: &str, at: usize) -> Option<Id> {
    let bytes = raw.as_bytes();
    if at >= bytes.len() {
        return None;
    }
    let mut parser = Parser {
        s: raw,
        i: at,
        depth: 0,
    };
    if bytes[at] == b'"' {
        return parser.string().map(Id::Str);
    }
    if bytes[at] == b'-' || bytes[at].is_ascii_digit() {
        let n = parser.number()?;
        if number_is_safe(&n) {
            return Some(Id::Num(n));
        }
    }
    None
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
    depth: u32,
}

fn parse_json(raw: &str) -> Option<Json> {
    let mut parser = Parser {
        s: raw,
        i: 0,
        depth: 0,
    };
    parser.skip();
    let value = parser.value()?;
    parser.skip();
    if parser.i != parser.s.len() {
        return None;
    }
    Some(value)
}

impl<'a> Parser<'a> {
    fn value(&mut self) -> Option<Json> {
        self.skip();
        match self.peek()? {
            '{' => self.object(),
            '[' => self.array(),
            '"' => self.string().map(Json::String),
            't' => self.literal("true", Json::Bool),
            'f' => self.literal("false", Json::Bool),
            'n' => self.literal("null", Json::Null),
            '-' | '0'..='9' => self.number().map(Json::Number),
            _ => None,
        }
    }

    fn object(&mut self) -> Option<Json> {
        self.enter()?;
        self.bump()?;
        self.skip();
        let mut pairs = Vec::new();
        if self.peek() == Some('}') {
            self.bump()?;
            self.depth -= 1;
            return Some(Json::Object(pairs));
        }
        loop {
            if pairs.len() >= MAX_JSON_ITEMS {
                return None;
            }
            self.skip();
            let key = self.string()?;
            self.skip();
            if self.bump() != Some(':') {
                return None;
            }
            pairs.push((key, self.value()?));
            self.skip();
            match self.bump()? {
                ',' => continue,
                '}' => {
                    self.depth -= 1;
                    return Some(Json::Object(pairs));
                }
                _ => return None,
            }
        }
    }

    fn array(&mut self) -> Option<Json> {
        self.enter()?;
        self.bump()?;
        self.skip();
        let mut items = Vec::new();
        if self.peek() == Some(']') {
            self.bump()?;
            self.depth -= 1;
            return Some(Json::Array(items));
        }
        loop {
            if items.len() >= MAX_JSON_ITEMS {
                return None;
            }
            items.push(self.value()?);
            self.skip();
            match self.bump()? {
                ',' => continue,
                ']' => {
                    self.depth -= 1;
                    return Some(Json::Array(items));
                }
                _ => return None,
            }
        }
    }

    fn enter(&mut self) -> Option<()> {
        if self.depth >= MAX_JSON_DEPTH {
            return None;
        }
        self.depth += 1;
        Some(())
    }

    fn string(&mut self) -> Option<String> {
        if self.bump() != Some('"') {
            return None;
        }
        let mut out = String::new();
        loop {
            match self.bump()? {
                '"' => return Some(out),
                '\\' => out.push(self.escape()?),
                c if (c as u32) < 0x20 => return None,
                c => out.push(c),
            }
        }
    }

    fn escape(&mut self) -> Option<char> {
        match self.bump()? {
            '"' => Some('"'),
            '\\' => Some('\\'),
            '/' => Some('/'),
            'b' => Some('\u{0008}'),
            'f' => Some('\u{000c}'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            'u' => self.unicode_escape(),
            _ => None,
        }
    }

    fn unicode_escape(&mut self) -> Option<char> {
        let unit = self.hex4()?;
        if (0xD800..=0xDBFF).contains(&unit) {
            let save = self.i;
            if self.bump() == Some('\\') && self.bump() == Some('u') {
                if let Some(low) = self.hex4() {
                    if (0xDC00..=0xDFFF).contains(&low) {
                        let cp = 0x10000 + (((unit - 0xD800) << 10) | (low - 0xDC00));
                        return char::from_u32(cp).or(Some('\u{FFFD}'));
                    }
                }
            }
            self.i = save;
        }
        char::from_u32(unit).or(Some('\u{FFFD}'))
    }

    fn hex4(&mut self) -> Option<u32> {
        let mut hex = 0u32;
        for _ in 0..4 {
            hex = (hex << 4) | hex_val(self.bump()?)?;
        }
        Some(hex)
    }

    fn number(&mut self) -> Option<String> {
        let start = self.i;
        if self.peek() == Some('-') {
            self.bump()?;
        }
        match self.peek()? {
            '0' => {
                self.bump()?;
                if self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    return None;
                }
            }
            '1'..='9' => {
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.bump()?;
                }
            }
            _ => return None,
        }
        if self.peek() == Some('.') {
            self.bump()?;
            if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
                return None;
            }
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.bump()?;
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.bump()?;
            if matches!(self.peek(), Some('+' | '-')) {
                self.bump()?;
            }
            if !self.peek().is_some_and(|c| c.is_ascii_digit()) {
                return None;
            }
            while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                self.bump()?;
            }
        }
        Some(self.s[start..self.i].to_string())
    }

    fn literal(&mut self, lit: &str, value: Json) -> Option<Json> {
        if self.s[self.i..].starts_with(lit) {
            self.i += lit.len();
            Some(value)
        } else {
            None
        }
    }

    fn skip(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<char> {
        self.s[self.i..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += c.len_utf8();
        Some(c)
    }
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        let Json::Object(pairs) = self else {
            return None;
        };
        pairs
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }

    fn as_u32(&self) -> Option<u32> {
        let Json::Number(n) = self else {
            return None;
        };
        if n.chars().all(|c| c.is_ascii_digit()) {
            n.parse().ok()
        } else {
            None
        }
    }
}

fn read_message(input: &mut impl BufRead) -> io::Result<Option<String>> {
    let Some(len) = read_headers(input)? else {
        return Ok(None);
    };
    if len > MAX_BODY {
        return if discard(input, len)? {
            Ok(Some(String::new()))
        } else {
            Ok(None)
        };
    }
    let mut buf = vec![0u8; len];
    if !read_exact(input, &mut buf)? {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

fn read_headers(input: &mut impl BufRead) -> io::Result<Option<usize>> {
    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let n = input.read_line(&mut line)?;
        if n == 0 {
            return Ok(None);
        }
        if n > MAX_HEADER {
            content_length = None;
            continue;
        }
        if line.ends_with('\n') {
            line.pop();
        }
        if line.ends_with('\r') {
            line.pop();
        }
        if line.is_empty() {
            if let Some(len) = content_length {
                return Ok(Some(len));
            }
            continue;
        }
        if let Some(rest) = strip_prefix_ci(&line, "Content-Length:") {
            if let Ok(len) = rest.trim().parse::<usize>() {
                content_length = Some(len);
            }
            continue;
        }
        if content_length.is_none() {
            continue;
        }
    }
}

fn strip_prefix_ci<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    if line.len() < prefix.len() {
        return None;
    }
    if line.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes()) {
        Some(&line[prefix.len()..])
    } else {
        None
    }
}

fn discard(input: &mut impl Read, mut len: usize) -> io::Result<bool> {
    let mut buf = [0u8; 8192];
    while len > 0 {
        let take = len.min(buf.len());
        let n = input.read(&mut buf[..take])?;
        if n == 0 {
            return Ok(false);
        }
        len -= n;
    }
    Ok(true)
}

fn read_exact(input: &mut impl Read, buf: &mut [u8]) -> io::Result<bool> {
    let mut off = 0;
    while off < buf.len() {
        match input.read(&mut buf[off..]) {
            Ok(0) => return Ok(false),
            Ok(n) => off += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

fn nth_line(text: &str, line: u32) -> Option<&str> {
    let mut rest = text;
    let mut index = 0u32;
    loop {
        let (content, next) = split_line(rest);
        if index == line {
            return Some(content);
        }
        let next = next?;
        rest = next;
        index += 1;
    }
}

fn split_line(text: &str) -> (&str, Option<&str>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            return (&text[..i], Some(&text[i + 1..]));
        }
        if bytes[i] == b'\r' {
            let next = if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i + 2
            } else {
                i + 1
            };
            return (&text[..i], Some(&text[next..]));
        }
        i += 1;
    }
    (text, None)
}

fn offset_at(text: &str, line: u32, character: u32) -> usize {
    let mut rest = text;
    let mut base = 0usize;
    let mut index = 0u32;
    loop {
        let (content, next) = split_line(rest);
        let Some(next_text) = next else {
            return base + utf16_byte(content, character);
        };
        if index == line {
            return base + utf16_byte(content, character);
        }
        base += rest.len() - next_text.len();
        rest = next_text;
        index += 1;
    }
}

fn utf16_byte(line: &str, character: u32) -> usize {
    let mut units = 0u32;
    for (byte, ch) in line.char_indices() {
        if units >= character {
            return byte;
        }
        units += u32::try_from(ch.len_utf16()).unwrap_or(1);
    }
    line.len()
}

fn ident_at(line: &str, character: u32) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut idx = char_index(&chars, character)?;
    if idx == chars.len() || !is_ident_char(chars[idx]) {
        if idx == 0 || !is_ident_char(chars[idx - 1]) {
            return None;
        }
        idx -= 1;
    }
    let mut start = idx;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_ident_char(chars[end]) {
        end += 1;
    }
    if !chars[start].is_ascii_alphabetic() && chars[start] != '_' {
        return None;
    }
    Some(chars[start..end].iter().collect())
}

fn char_index(chars: &[char], character: u32) -> Option<usize> {
    let mut units = 0u32;
    for (i, ch) in chars.iter().enumerate() {
        if units == character {
            return Some(i);
        }
        let next = units + u32::try_from(ch.len_utf16()).unwrap_or(1);
        if character < next {
            return Some(i);
        }
        units = next;
    }
    if units == character {
        Some(chars.len())
    } else {
        None
    }
}

fn token_end(line: &str, character: u32) -> u32 {
    let chars: Vec<char> = line.chars().collect();
    let Some(start) = char_index(&chars, character) else {
        return character.saturating_add(1);
    };
    if start >= chars.len() {
        return character.saturating_add(1);
    }
    let mut end = start + 1;
    if is_ident_char(chars[start]) {
        while end < chars.len() && is_ident_char(chars[end]) {
            end += 1;
        }
    }
    utf16_len(&chars[..end])
}

fn utf16_len(chars: &[char]) -> u32 {
    chars
        .iter()
        .map(|c| u32::try_from(c.len_utf16()).unwrap_or(1))
        .sum()
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn declaration_line(text: &str, name: &str) -> Option<String> {
    let mut rest = text;
    loop {
        let (line, next) = split_line(rest);
        if find_decl_on_line(line, name).is_some() || let_binds(line, name) {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        let next = next?;
        rest = next;
    }
}

fn find_decl(text: &str, name: &str) -> Option<(u32, u32, u32)> {
    let mut rest = text;
    let mut line_no = 0u32;
    loop {
        let (line, next) = split_line(rest);
        if let Some((start, end)) = find_decl_on_line(line, name) {
            return Some((line_no, start, end));
        }
        let next = next?;
        rest = next;
        line_no += 1;
    }
}

fn find_decl_on_line(line: &str, name: &str) -> Option<(u32, u32)> {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut in_string = false;
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_string = true;
            i += 1;
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        }
        if let Some(klen) = keyword_at(&chars, i) {
            let mut j = i + klen;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if ident_matches(&chars, j, name) {
                let end = j + name.chars().count();
                return Some((utf16_len(&chars[..j]), utf16_len(&chars[..end])));
            }
            i += klen;
            continue;
        }
        i += 1;
    }
    None
}

fn keyword_at(chars: &[char], i: usize) -> Option<usize> {
    if i > 0 && is_ident_char(chars[i - 1]) {
        return None;
    }
    for kw in ["fn", "struct", "enum"] {
        let len = kw.len();
        if starts_with_ascii(chars, i, kw) {
            let after = i + len;
            if after < chars.len() && is_ident_char(chars[after]) {
                continue;
            }
            return Some(len);
        }
    }
    None
}

fn starts_with_ascii(chars: &[char], i: usize, kw: &str) -> bool {
    let bytes = kw.as_bytes();
    if chars.len() < i + bytes.len() {
        return false;
    }
    chars[i..i + bytes.len()]
        .iter()
        .zip(bytes)
        .all(|(c, b)| *c as u32 == u32::from(*b))
}

fn ident_matches(chars: &[char], i: usize, name: &str) -> bool {
    let name_chars: Vec<char> = name.chars().collect();
    if chars.len() < i + name_chars.len() {
        return false;
    }
    if chars[i..i + name_chars.len()] != name_chars[..] {
        return false;
    }
    let after = i + name_chars.len();
    after == chars.len() || !is_ident_char(chars[after])
}

fn let_binds(line: &str, name: &str) -> bool {
    let code = strip_comment(line);
    let Some(rest) = strip_kw(code.trim_start(), "let") else {
        return false;
    };
    let rest = strip_kw(rest, "mut").unwrap_or(rest);
    if ident_prefix(rest, name) {
        return true;
    }
    let head = rest.split('=').next().unwrap_or(rest);
    head.contains('(') && ident_list_has(head, name)
}

fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (byte, c) = chars[i];
        if in_string {
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_string = true;
            i += 1;
            continue;
        }
        if c == '/' && chars.get(i + 1).is_some_and(|(_, n)| *n == '/') {
            return &line[..byte];
        }
        i += 1;
    }
    line
}

fn strip_kw<'a>(text: &'a str, kw: &str) -> Option<&'a str> {
    let text = text.trim_start();
    let rest = text.strip_prefix(kw)?;
    if rest.starts_with(is_ident_char) {
        return None;
    }
    Some(rest.trim_start())
}

fn ident_prefix(text: &str, name: &str) -> bool {
    let text = text.trim_start();
    let Some(rest) = text.strip_prefix(name) else {
        return false;
    };
    !rest.starts_with(is_ident_char)
}

fn ident_list_has(text: &str, name: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if is_ident_char(chars[i]) && (i == 0 || !is_ident_char(chars[i - 1])) {
            let start = i;
            while i < chars.len() && is_ident_char(chars[i]) {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            if ident == name && (chars[start].is_ascii_alphabetic() || chars[start] == '_') {
                return true;
            }
            continue;
        }
        i += 1;
    }
    false
}

fn hex_val(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(u32::from(c) - u32::from('0')),
        'a'..='f' => Some(u32::from(c) - u32::from('a') + 10),
        'A'..='F' => Some(u32::from(c) - u32::from('A') + 10),
        _ => None,
    }
}
