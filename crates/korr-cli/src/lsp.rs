//! Stdio language server. Frames are `Content-Length: N\r\n\r\n` plus N JSON bytes.
//! Nothing else is written to stdout.

use std::collections::HashMap;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};

use korr_compiler::{format_source, IdeSession};

// ============================================================================
//  LSP SERVER LOOP & CAPABILITIES — stdio JSON-RPC, zero external crates
// ============================================================================

// Hard caps so a runaway client or malformed header can't OOM the server.
const MAX_BODY: usize = 16 * 1024 * 1024;
const MAX_HEADER: usize = 65_536;
const MAX_JSON_DEPTH: u32 = 64;
const MAX_JSON_ITEMS: usize = 100_000;

// Keep tokenTypes in sync with `editors/vscode/extension.js` (`tokenLegend`),
// otherwise semantic highlighting turns into modern art.
const INIT_RESULT: &str = "{\"capabilities\":{\"textDocumentSync\":1,\"hoverProvider\":true,\"definitionProvider\":true,\"referencesProvider\":true,\"documentSymbolProvider\":true,\"workspaceSymbolProvider\":true,\"documentFormattingProvider\":true,\"foldingRangeProvider\":true,\"codeActionProvider\":true,\"inlayHintProvider\":true,\"renameProvider\":{\"prepareProvider\":true},\"completionProvider\":{\"triggerCharacters\":[\".\",\":\"]},\"signatureHelpProvider\":{\"triggerCharacters\":[\"(\",\",\"]},\"codeLensProvider\":{\"resolveProvider\":false},\"semanticTokensProvider\":{\"legend\":{\"tokenTypes\":[\"keyword\",\"string\",\"number\",\"comment\",\"operator\",\"function\",\"parameter\",\"variable\",\"type\",\"property\",\"enum\",\"enumMember\",\"method\"],\"tokenModifiers\":[]},\"full\":true}}}";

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
            // LSP spec: exit 0 only if `shutdown` was sent first, else 1.
            Ok(Step::Exit) => return if server.shutdown { 0 } else { 1 },
            Err(_) => return 0,
        }
    }
}

#[derive(Default)]
struct Server {
    docs: HashMap<String, Doc>,
    root: Option<PathBuf>,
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
    severity: u32,
    code: String,
    message: String,
    fix: Option<String>,
    fix_title: Option<String>,
    fix_range: Option<Range>,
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

// ============================================================================
//  JSON-RPC DISPATCH & FRAMING — routing requests to compiler IDE queries
// ============================================================================

fn handle(server: &mut Server, raw: &str, out: &mut impl Write) -> io::Result<Step> {
    let Some(msg) = parse_json(raw) else {
        // Even on broken JSON, try to fish out `"id"` so the client gets an error instead of hanging.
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
        "initialize" => {
            server.root = root_uri(msg.get("params"));
            reply(out, id.as_ref(), INIT_RESULT)?;
        }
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
        "textDocument/references" => {
            reply(out, id.as_ref(), &server.references_json(msg.get("params")))?;
        }
        "textDocument/completion" => {
            reply(out, id.as_ref(), &server.completion_json(msg.get("params")))?;
        }
        "textDocument/signatureHelp" => {
            reply(out, id.as_ref(), &server.signature_json(msg.get("params")))?;
        }
        "textDocument/documentSymbol" => {
            reply(out, id.as_ref(), &server.symbols_json(msg.get("params")))?;
        }
        "workspace/symbol" => reply(out, id.as_ref(), &server.workspace_json(msg.get("params")))?,
        "textDocument/prepareRename" => {
            reply(
                out,
                id.as_ref(),
                &server.prepare_rename_json(msg.get("params")),
            )?;
        }
        "textDocument/rename" => reply(out, id.as_ref(), &server.rename_json(msg.get("params")))?,
        "textDocument/formatting" => {
            reply(out, id.as_ref(), &server.formatting_json(msg.get("params")))?;
        }
        "textDocument/foldingRange" => {
            reply(out, id.as_ref(), &server.folding_json(msg.get("params")))?;
        }
        "textDocument/semanticTokens/full" => {
            reply(out, id.as_ref(), &server.tokens_json(msg.get("params")))?;
        }
        "textDocument/inlayHint" => reply(out, id.as_ref(), &server.hints_json(msg.get("params")))?,
        "textDocument/codeLens" => reply(out, id.as_ref(), &server.lenses_json(msg.get("params")))?,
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

// ============================================================================
//  DOCUMENT LIFECYCLE & DIAGNOSTICS — open/change/save/close -> publish
// ============================================================================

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
        self.docs.insert(
            uri,
            Doc {
                text,
                diags: Vec::new(),
            },
        );
        self.refresh(out)
    }

    // Re-checks every open doc and also pushes diagnostics for sibling `.kr`
    // files that aren't open in the editor yet (so cross-file errors still show up).
    fn refresh(&mut self, out: &mut impl Write) -> io::Result<()> {
        let uris: Vec<String> = self.docs.keys().cloned().collect();
        let mut extra: HashMap<String, Vec<Diag>> = HashMap::new();
        for uri in &uris {
            let Some(session) = session_for(&self.docs, self.root.as_deref(), uri) else {
                continue;
            };
            let mut entry = Vec::new();
            let dir = uri_path(uri).map(|path| project_dir(&path, self.root.as_deref()));
            for err in session.errors() {
                let diag = diag_from_ide(&err);
                if err.file.is_empty() {
                    entry.push(self.utf16_diag(uri, diag));
                    continue;
                }
                let Some(dir) = &dir else { continue };
                let path = dir.join(format!("{}.kr", err.file));
                let other = path_uri(&path);
                if uris.iter().any(|open| open == &other) {
                    continue;
                }
                let diag = self.utf16_diag(&other, diag);
                extra.entry(other).or_default().push(diag);
            }
            for lint in session.lint() {
                let fix_range = if lint.fix_line > 0 {
                    Some(Range {
                        start_line: lint.fix_line.saturating_sub(1),
                        start_char: lint.fix_col.saturating_sub(1),
                        end_line: lint.fix_line.saturating_sub(1),
                        end_char: lint.fix_end_col.saturating_sub(1),
                    })
                } else {
                    None
                };
                let diag = Diag {
                    start_line: lint.line.saturating_sub(1),
                    start_char: lint.col.saturating_sub(1),
                    end_line: lint.line.saturating_sub(1),
                    end_char: lint.end_col.saturating_sub(1),
                    severity: 2,
                    code: lint.code,
                    message: lint.message,
                    fix: lint.fix,
                    fix_title: lint.fix_title,
                    fix_range,
                };
                if lint.file.is_empty() {
                    entry.push(self.utf16_diag(uri, diag));
                }
            }
            write_frame(out, &diag_notification(uri, &entry))?;
            if let Some(doc) = self.docs.get_mut(uri) {
                doc.diags = entry;
            }
        }
        for (uri, diags) in extra {
            write_frame(out, &diag_notification(&uri, &diags))?;
        }
        Ok(())
    }

    // ========================================================================
    //  IDE REQUEST HANDLERS — hover, goto, refs, completions, rename, fmt...
    // ========================================================================

    fn hover_json(&self, params: Option<&Json>) -> String {
        let Some((session, line, col, _)) = self.at(params) else {
            return "null".into();
        };
        let Some(text) = session.hover(line, col) else {
            return "null".into();
        };
        let mut body = String::from("{\"contents\":{\"kind\":\"plaintext\",\"value\":\"");
        push_escaped(&mut body, &text);
        body.push_str("\"}}");
        body
    }

    fn definition_json(&self, params: Option<&Json>) -> String {
        let Some((session, line, col, uri)) = self.at(params) else {
            return "null".into();
        };
        let Some(pos) = session.definition(line, col) else {
            return "null".into();
        };
        let target = self.loc_uri(&uri, &pos.file);
        let pos = self.utf16_pos(&target, pos);
        let mut body = String::from("{\"uri\":\"");
        push_escaped(&mut body, &target);
        body.push_str("\",\"range\":");
        push_range(
            &mut body,
            pos.line.saturating_sub(1),
            pos.col.saturating_sub(1),
            pos.line.saturating_sub(1),
            pos.end_col.saturating_sub(1),
        );
        body.push('}');
        body
    }

    fn references_json(&self, params: Option<&Json>) -> String {
        let Some((session, line, col, uri)) = self.at(params) else {
            return "[]".into();
        };
        locations_json(&self.located(&uri, &session.references(line, col)))
    }

    fn completion_json(&self, params: Option<&Json>) -> String {
        let Some((session, line, col, _)) = self.at(params) else {
            return "{\"isIncomplete\":false,\"items\":[]}".into();
        };
        let mut body = String::from("{\"isIncomplete\":false,\"items\":[");
        for (i, item) in session.complete(line, col).iter().enumerate() {
            if i > 0 {
                body.push(',');
            }
            body.push_str("{\"label\":\"");
            push_escaped(&mut body, &item.label);
            body.push_str("\",\"kind\":");
            body.push_str(&completion_kind(&item.kind).to_string());
            body.push_str(",\"detail\":\"");
            push_escaped(&mut body, &item.detail);
            body.push('"');
            if !item.documentation.is_empty() {
                body.push_str(",\"documentation\":\"");
                push_escaped(&mut body, &item.documentation);
                body.push('"');
            }
            if !item.sort_text.is_empty() {
                body.push_str(",\"sortText\":\"");
                push_escaped(&mut body, &item.sort_text);
                body.push('"');
            }
            if let Some(insert) = &item.insert_text {
                body.push_str(",\"insertText\":\"");
                push_escaped(&mut body, insert);
                body.push('"');
                if item.is_snippet {
                    body.push_str(",\"insertTextFormat\":2");
                }
            }
            body.push('}');
        }
        body.push_str("]}");
        body
    }

    fn signature_json(&self, params: Option<&Json>) -> String {
        let Some((session, line, col, _)) = self.at(params) else {
            return "null".into();
        };
        let Some(sig) = session.signature(line, col) else {
            return "null".into();
        };
        let mut body = String::from("{\"signatures\":[{\"label\":\"");
        push_escaped(&mut body, &sig.label);
        body.push_str("\",\"parameters\":[");
        for (i, param) in sig.params.iter().enumerate() {
            if i > 0 {
                body.push(',');
            }
            body.push_str("{\"label\":\"");
            push_escaped(&mut body, param);
            body.push_str("\"}");
        }
        body.push_str("]}],\"activeSignature\":0,\"activeParameter\":");
        body.push_str(&sig.active.to_string());
        body.push('}');
        body
    }

    fn symbols_json(&self, params: Option<&Json>) -> String {
        let Some(params) = object_params(params) else {
            return "[]".into();
        };
        let Some(uri) = doc_uri(params) else {
            return "[]".into();
        };
        let Some(session) = session_for(&self.docs, self.root.as_deref(), &uri) else {
            return "[]".into();
        };
        symbols_json(
            &session
                .symbols()
                .into_iter()
                .map(|symbol| self.utf16_symbol(&uri, symbol))
                .collect::<Vec<_>>(),
        )
    }

    fn workspace_json(&self, params: Option<&Json>) -> String {
        let query = object_params(params)
            .and_then(|params| params.get("query"))
            .and_then(Json::as_str)
            .unwrap_or("");
        let mut body = String::from("[");
        let mut count = 0usize;
        for uri in self.docs.keys() {
            let Some(session) = session_for(&self.docs, self.root.as_deref(), uri) else {
                continue;
            };
            for symbol in session.workspace_symbols(query) {
                let symbol = self.utf16_symbol(uri, symbol);
                if count > 0 {
                    body.push(',');
                }
                count += 1;
                let target = self.loc_uri(uri, &symbol.file);
                body.push_str("{\"name\":\"");
                push_escaped(&mut body, &symbol.name);
                body.push_str("\",\"kind\":");
                body.push_str(&symbol_kind(&symbol.kind).to_string());
                body.push_str(",\"location\":{\"uri\":\"");
                push_escaped(&mut body, &target);
                body.push_str("\",\"range\":");
                push_symbol_range(&mut body, &symbol);
                body.push_str("}}");
            }
        }
        body.push(']');
        body
    }

    fn prepare_rename_json(&self, params: Option<&Json>) -> String {
        let Some((session, line, col, uri)) = self.at(params) else {
            return "null".into();
        };
        let Some(pos) = session.prepare_rename(line, col) else {
            return "null".into();
        };
        let pos = self.utf16_pos(&uri, pos);
        let mut body = String::from("{\"range\":");
        push_range(
            &mut body,
            pos.line.saturating_sub(1),
            pos.col.saturating_sub(1),
            pos.line.saturating_sub(1),
            pos.end_col.saturating_sub(1),
        );
        body.push('}');
        body
    }

    fn rename_json(&self, params: Option<&Json>) -> String {
        let Some(params) = object_params(params) else {
            return "null".into();
        };
        let Some(new_name) = params.get("newName").and_then(Json::as_str) else {
            return "null".into();
        };
        let Some((session, line, col, uri)) = self.at(Some(params)) else {
            return "null".into();
        };
        let Some(edits) = session.rename(line, col, new_name) else {
            return "null".into();
        };
        let mut body = String::from("{\"changes\":{");
        let mut grouped: Vec<(String, Vec<korr_compiler::IdePos>)> = Vec::new();
        for pos in edits {
            let target = self.loc_uri(&uri, &pos.file);
            let pos = self.utf16_pos(&target, pos);
            if let Some(slot) = grouped.iter_mut().find(|(u, _)| u == &target) {
                slot.1.push(pos);
            } else {
                grouped.push((target, vec![pos]));
            }
        }
        for (i, (target, poses)) in grouped.iter().enumerate() {
            if i > 0 {
                body.push(',');
            }
            body.push('"');
            push_escaped(&mut body, target);
            body.push_str("\":[");
            for (j, pos) in poses.iter().enumerate() {
                if j > 0 {
                    body.push(',');
                }
                body.push_str("{\"range\":");
                push_range(
                    &mut body,
                    pos.line.saturating_sub(1),
                    pos.col.saturating_sub(1),
                    pos.line.saturating_sub(1),
                    pos.end_col.saturating_sub(1),
                );
                body.push_str(",\"newText\":\"");
                push_escaped(&mut body, new_name);
                body.push_str("\"}");
            }
            body.push(']');
        }
        body.push_str("}}");
        body
    }

    fn formatting_json(&self, params: Option<&Json>) -> String {
        let Some(params) = object_params(params) else {
            return "null".into();
        };
        let Some(uri) = doc_uri(params) else {
            return "null".into();
        };
        let Some(doc) = self.docs.get(&uri) else {
            return "null".into();
        };
        let next = format_source(&doc.text);
        if next == doc.text {
            return "[]".into();
        }
        let (end_line, end_char) = text_end(&doc.text);
        let mut body = String::from("[{\"range\":");
        push_range(&mut body, 0, 0, end_line, end_char);
        body.push_str(",\"newText\":\"");
        push_escaped(&mut body, &next);
        body.push_str("\"}]");
        body
    }

    fn folding_json(&self, params: Option<&Json>) -> String {
        let Some(params) = object_params(params) else {
            return "[]".into();
        };
        let Some(uri) = doc_uri(params) else {
            return "[]".into();
        };
        let Some(session) = session_for(&self.docs, self.root.as_deref(), &uri) else {
            return "[]".into();
        };
        let mut body = String::from("[");
        for (i, fold) in session.folds().iter().enumerate() {
            if i > 0 {
                body.push(',');
            }
            body.push_str("{\"startLine\":");
            body.push_str(&fold.start_line.saturating_sub(1).to_string());
            body.push_str(",\"endLine\":");
            body.push_str(&fold.end_line.saturating_sub(1).to_string());
            body.push('}');
        }
        body.push(']');
        body
    }

    fn tokens_json(&self, params: Option<&Json>) -> String {
        let Some(params) = object_params(params) else {
            return "{\"data\":[]}".into();
        };
        let Some(uri) = doc_uri(params) else {
            return "{\"data\":[]}".into();
        };
        let Some(session) = session_for(&self.docs, self.root.as_deref(), &uri) else {
            return "{\"data\":[]}".into();
        };
        let mut tokens = session.tokens();
        if let Some(source) = self.source(&uri) {
            for token in &mut tokens {
                let start = token.col.saturating_sub(1);
                let col = character_to_utf16(&source, token.line.saturating_sub(1), start);
                let end = character_to_utf16(
                    &source,
                    token.line.saturating_sub(1),
                    start.saturating_add(token.len),
                );
                token.col = col + 1;
                token.len = end.saturating_sub(col);
            }
            tokens.retain(|token| token.len > 0);
        }
        format!("{{\"data\":{}}}", encode_tokens(&tokens))
    }

    fn hints_json(&self, params: Option<&Json>) -> String {
        let Some(params) = object_params(params) else {
            return "[]".into();
        };
        let Some(uri) = doc_uri(params) else {
            return "[]".into();
        };
        let Some(session) = session_for(&self.docs, self.root.as_deref(), &uri) else {
            return "[]".into();
        };
        let mut body = String::from("[");
        for (i, hint) in session.hints().iter().enumerate() {
            if i > 0 {
                body.push(',');
            }
            body.push_str("{\"position\":{\"line\":");
            body.push_str(&hint.line.saturating_sub(1).to_string());
            body.push_str(",\"character\":");
            let col = self
                .source(&uri)
                .map(|source| {
                    character_to_utf16(
                        &source,
                        hint.line.saturating_sub(1),
                        hint.col.saturating_sub(1),
                    )
                })
                .unwrap_or_else(|| hint.col.saturating_sub(1));
            body.push_str(&col.to_string());
            body.push_str("},\"label\":\"");
            push_escaped(&mut body, &hint.label);
            body.push_str("\"}");
        }
        body.push(']');
        body
    }

    fn lenses_json(&self, params: Option<&Json>) -> String {
        let Some(params) = object_params(params) else {
            return "[]".into();
        };
        let Some(uri) = doc_uri(params) else {
            return "[]".into();
        };
        let Some(session) = session_for(&self.docs, self.root.as_deref(), &uri) else {
            return "[]".into();
        };
        let mut body = String::from("[");
        for (i, lens) in session.lenses().iter().enumerate() {
            let pos = self.utf16_pos(
                &uri,
                korr_compiler::IdePos {
                    file: String::new(),
                    line: lens.line,
                    col: lens.col,
                    end_col: lens.end_col,
                },
            );
            if i > 0 {
                body.push(',');
            }
            body.push_str("{\"range\":");
            push_range(
                &mut body,
                pos.line.saturating_sub(1),
                pos.col.saturating_sub(1),
                pos.line.saturating_sub(1),
                pos.end_col.saturating_sub(1),
            );
            body.push_str(",\"command\":{\"title\":\"Run test\",\"command\":\"korr.runTest\",\"arguments\":[\"");
            push_escaped(&mut body, &uri);
            body.push_str("\",\"");
            push_escaped(&mut body, &lens.name);
            body.push_str("\"]}}");
        }
        body.push(']');
        body
    }

    // ========================================================================
    //  POSITION RESOLUTION & CODE ACTIONS — 0-based LSP <-> 1-based compiler
    // ========================================================================

    fn source(&self, uri: &str) -> Option<std::borrow::Cow<'_, str>> {
        if let Some(doc) = self.docs.get(uri) {
            Some(std::borrow::Cow::Borrowed(&doc.text))
        } else {
            std::fs::read_to_string(uri_path(uri)?)
                .ok()
                .map(std::borrow::Cow::Owned)
        }
    }

    fn utf16_pos(&self, uri: &str, mut pos: korr_compiler::IdePos) -> korr_compiler::IdePos {
        if let Some(source) = self.source(uri) {
            let line = pos.line.saturating_sub(1);
            pos.col = character_to_utf16(&source, line, pos.col.saturating_sub(1)) + 1;
            pos.end_col = character_to_utf16(&source, line, pos.end_col.saturating_sub(1)) + 1;
        }
        pos
    }

    fn utf16_diag(&self, uri: &str, mut diag: Diag) -> Diag {
        if let Some(source) = self.source(uri) {
            diag.start_char = character_to_utf16(&source, diag.start_line, diag.start_char);
            diag.end_char = character_to_utf16(&source, diag.end_line, diag.end_char);
            if let Some(range) = &mut diag.fix_range {
                range.start_char = character_to_utf16(&source, range.start_line, range.start_char);
                range.end_char = character_to_utf16(&source, range.end_line, range.end_char);
            }
        }
        diag
    }

    fn utf16_symbol(
        &self,
        uri: &str,
        mut symbol: korr_compiler::IdeSymbol,
    ) -> korr_compiler::IdeSymbol {
        let target = self.loc_uri(uri, &symbol.file);
        if let Some(source) = self.source(&target) {
            symbol.col = character_to_utf16(
                &source,
                symbol.line.saturating_sub(1),
                symbol.col.saturating_sub(1),
            ) + 1;
            symbol.end_col = character_to_utf16(
                &source,
                symbol.end_line.saturating_sub(1),
                symbol.end_col.saturating_sub(1),
            ) + 1;
        }
        symbol.children = symbol
            .children
            .into_iter()
            .map(|child| self.utf16_symbol(uri, child))
            .collect();
        symbol
    }

    // Converts LSP's 0-based (line, character) into Korr's 1-based coordinates.
    fn at(&self, params: Option<&Json>) -> Option<(IdeSession, u32, u32, String)> {
        let params = object_params(params)?;
        let uri = doc_uri(params)?;
        let (line, character) = position_of(params)?;
        let session = session_for(&self.docs, self.root.as_deref(), &uri)?;
        Some((
            session,
            line.saturating_add(1),
            self.source(&uri)
                .map(|source| utf16_to_character(&source, line, character))
                .unwrap_or(character)
                .saturating_add(1),
            uri,
        ))
    }

    fn loc_uri(&self, current: &str, file: &str) -> String {
        if file.is_empty() {
            return current.to_string();
        }
        let Some(path) = uri_path(current) else {
            return current.to_string();
        };
        let dir = project_dir(&path, self.root.as_deref());
        path_uri(&dir.join(format!("{file}.kr")))
    }

    fn located(
        &self,
        uri: &str,
        positions: &[korr_compiler::IdePos],
    ) -> Vec<(String, korr_compiler::IdePos)> {
        positions
            .iter()
            .map(|pos| {
                let target = self.loc_uri(uri, &pos.file);
                let pos = self.utf16_pos(&target, pos.clone());
                (target, pos)
            })
            .collect()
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
}

fn object_params(params: Option<&Json>) -> Option<&Json> {
    params.filter(|value| matches!(value, Json::Object(_)))
}

fn push_quickfix(body: &mut String, uri: &str, diag: &Diag, fix: &str) {
    let title = diag.fix_title.as_deref().unwrap_or(fix);
    let (sl, sc, el, ec) = match &diag.fix_range {
        Some(r) => (r.start_line, r.start_char, r.end_line, r.end_char),
        None => (
            diag.start_line,
            diag.start_char,
            diag.end_line,
            diag.end_char,
        ),
    };
    body.push_str("{\"title\":\"");
    push_escaped(body, title);
    body.push_str("\",\"kind\":\"quickfix\",\"edit\":{\"changes\":{\"");
    push_escaped(body, uri);
    body.push_str("\":[{\"range\":");
    push_range(body, sl, sc, el, ec);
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
        body.push_str(",\"severity\":");
        body.push_str(&diag.severity.to_string());
        body.push_str(",\"code\":\"");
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

// ============================================================================
//  INCREMENTAL TEXT EDITS & JSON HELPERS — splicing & wire serialization
// ============================================================================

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

// ============================================================================
//  HAND-ROLLED JSON PARSER — because pulling serde_json for 1 file felt silly
// ============================================================================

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

    // RFC 8259 surrogate-pair decoding so emoji in comments don't crash the parser.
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
        // Last key wins, matching typical JSON object semantics.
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

// ============================================================================
//  STDIO FRAMING & UTF-16 OFFSETS — Content-Length & LSP column math
// ============================================================================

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

fn source_line(mut text: &str, line: u32) -> &str {
    for _ in 0..line {
        let (_, next) = split_line(text);
        let Some(next) = next else {
            return "";
        };
        text = next;
    }
    split_line(text).0
}

fn character_to_utf16(text: &str, line: u32, character: u32) -> u32 {
    source_line(text, line)
        .chars()
        .take(character as usize)
        .map(|ch| ch.len_utf16() as u32)
        .sum()
}

fn utf16_to_character(text: &str, line: u32, character: u32) -> u32 {
    let mut units = 0u32;
    let mut chars = 0u32;
    for ch in source_line(text, line).chars() {
        let char_units = ch.len_utf16() as u32;
        if units + char_units > character {
            break;
        }
        units += char_units;
        chars += 1;
    }
    chars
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

// LSP insists on UTF-16 code units for column offsets; Rust strings are UTF-8.
// Walk char-by-char so non-BMP characters don't shift every edit after them.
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

fn hex_val(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(u32::from(c) - u32::from('0')),
        'a'..='f' => Some(u32::from(c) - u32::from('a') + 10),
        'A'..='F' => Some(u32::from(c) - u32::from('A') + 10),
        _ => None,
    }
}

// ============================================================================
//  PROJECT SESSION & LSP WIRE SERIALIZATION — disk + unsaved buffer merge
// ============================================================================

fn root_uri(params: Option<&Json>) -> Option<PathBuf> {
    let params = object_params(params)?;
    let uri = params.get("rootUri").and_then(Json::as_str)?;
    uri_path(uri)
}

// Builds a project-wide `IdeSession` by reading sibling `.kr` files from disk
// and then overlaying any unsaved editor buffers on top.
fn session_for(docs: &HashMap<String, Doc>, root: Option<&Path>, uri: &str) -> Option<IdeSession> {
    let path = uri_path(uri)?;
    let text = docs.get(uri)?.text.clone();
    let dir = project_dir(&path, root);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let mut files: Vec<(String, String)> = Vec::new();
    if is_project(&dir) {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()) != Some("kr") {
                    continue;
                }
                let Some(name) = p.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if name == stem {
                    continue;
                }
                if let Ok(src) = std::fs::read_to_string(&p) {
                    files.push((name.to_string(), src));
                }
            }
        }
    }
    for (other_uri, doc) in docs {
        if other_uri == uri {
            continue;
        }
        let Some(other) = uri_path(other_uri) else {
            continue;
        };
        if project_dir(&other, root) != dir {
            continue;
        }
        let Some(name) = other.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if name == stem {
            continue;
        }
        if let Some(slot) = files.iter_mut().find(|(n, _)| n == name) {
            slot.1 = doc.text.clone();
        } else {
            files.push((name.to_string(), doc.text.clone()));
        }
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(n, s)| (n.as_str(), s.as_str()))
        .collect();
    Some(IdeSession::from_project(&text, &refs))
}

fn is_project(dir: &Path) -> bool {
    dir.join("main.kr").is_file() || dir.join("korr.toml").is_file()
}

fn project_dir(path: &Path, root: Option<&Path>) -> PathBuf {
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().unwrap_or(path).to_path_buf()
    };
    if is_project(&dir) {
        return dir;
    }
    if let Some(root) = root {
        if is_project(root) {
            return root.to_path_buf();
        }
    }
    dir
}

fn uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = if let Some(stripped) = rest.strip_prefix("//") {
        stripped
    } else {
        rest
    };
    Some(PathBuf::from(percent_decode(path)))
}

fn path_uri(path: &Path) -> String {
    format!("file://{}", path.display())
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn diag_from_ide(err: &korr_compiler::IdeError) -> Diag {
    Diag {
        start_line: err.line.saturating_sub(1),
        start_char: err.col.saturating_sub(1),
        end_line: err.line.saturating_sub(1),
        end_char: err.end_col.saturating_sub(1),
        severity: 1,
        code: err.code.clone(),
        message: err.message.clone(),
        fix: err.fix.clone(),
        fix_title: None,
        fix_range: None,
    }
}

fn locations_json(items: &[(String, korr_compiler::IdePos)]) -> String {
    let mut body = String::from("[");
    for (i, (uri, pos)) in items.iter().enumerate() {
        if i > 0 {
            body.push(',');
        }
        body.push_str("{\"uri\":\"");
        push_escaped(&mut body, uri);
        body.push_str("\",\"range\":");
        push_range(
            &mut body,
            pos.line.saturating_sub(1),
            pos.col.saturating_sub(1),
            pos.line.saturating_sub(1),
            pos.end_col.saturating_sub(1),
        );
        body.push('}');
    }
    body.push(']');
    body
}

fn symbols_json(symbols: &[korr_compiler::IdeSymbol]) -> String {
    let mut body = String::from("[");
    for (i, symbol) in symbols.iter().enumerate() {
        if i > 0 {
            body.push(',');
        }
        write_symbol(&mut body, symbol);
    }
    body.push(']');
    body
}

fn write_symbol(body: &mut String, symbol: &korr_compiler::IdeSymbol) {
    body.push_str("{\"name\":\"");
    push_escaped(body, &symbol.name);
    body.push_str("\",\"kind\":");
    body.push_str(&symbol_kind(&symbol.kind).to_string());
    body.push_str(",\"range\":");
    push_symbol_range(body, symbol);
    body.push_str(",\"selectionRange\":");
    push_range(
        body,
        symbol.line.saturating_sub(1),
        symbol.col.saturating_sub(1),
        symbol.line.saturating_sub(1),
        symbol.end_col.saturating_sub(1),
    );
    body.push_str(",\"children\":");
    body.push_str(&symbols_json(&symbol.children));
    body.push('}');
}

fn push_symbol_range(body: &mut String, symbol: &korr_compiler::IdeSymbol) {
    push_range(
        body,
        symbol.line.saturating_sub(1),
        0,
        symbol.end_line.saturating_sub(1),
        symbol.end_col.saturating_sub(1),
    );
}

fn completion_kind(kind: &str) -> u32 {
    match kind {
        "method" => 2,
        "function" => 3,
        "field" => 5,
        "variable" | "parameter" => 6,
        "interface" => 8,
        "module" => 9,
        "enum" => 13,
        "keyword" => 14,
        "enumMember" => 20,
        "constant" => 21,
        "struct" => 22,
        _ => 1,
    }
}

fn symbol_kind(kind: &str) -> u32 {
    match kind {
        "module" => 2,
        "field" => 8,
        "enum" => 10,
        "function" => 12,
        "enumMember" => 22,
        "struct" => 23,
        _ => 13,
    }
}

fn text_end(text: &str) -> (u32, u32) {
    if text.is_empty() {
        return (0, 0);
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let last = lines.len() - 1;
    let col = lines[last].encode_utf16().count() as u32;
    (last as u32, col)
}

// LSP semantic tokens are delta-encoded 5-tuples: (dLine, dCol, len, type, mods).
// Sort first so edits or multi-pass emitters never produce negative deltas.
fn encode_tokens(tokens: &[korr_compiler::IdeToken]) -> String {
    let mut sorted = tokens.to_vec();
    sorted.sort_by_key(|tok| (tok.line, tok.col));
    let mut body = String::from("[");
    let mut prev_line = 0u32;
    let mut prev_col = 0u32;
    for (i, tok) in sorted.iter().enumerate() {
        let line = tok.line.saturating_sub(1);
        let col = tok.col.saturating_sub(1);
        let dline = line.saturating_sub(prev_line);
        let dcol = if dline == 0 {
            col.saturating_sub(prev_col)
        } else {
            col
        };
        if i > 0 {
            body.push(',');
        }
        body.push_str(&format!("{dline},{dcol},{},{},0", tok.len, tok.ty));
        prev_line = line;
        prev_col = col;
    }
    body.push(']');
    body
}
