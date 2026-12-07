const vscode = require("vscode");
const { spawn } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");

// ============================================================================
//  EXTENSION STATE & TOKEN LEGEND — zero npm deps, just Node + VS Code API
// ============================================================================

const collection = vscode.languages.createDiagnosticCollection("korr");
// Must match `INIT_RESULT.capabilities.semanticTokensProvider.legend.tokenTypes`
// in `crates/korr-cli/src/lsp.rs` index-for-index.
const tokenLegend = new vscode.SemanticTokensLegend(
  [
    "keyword",
    "string",
    "number",
    "comment",
    "operator",
    "function",
    "parameter",
    "variable",
    "type",
    "property",
    "enum",
    "enumMember",
    "method",
  ],
  []
);

let output = null;
let statusBar = null;
let lspProc = null;
let lspReady = false;
let lspBroken = false;
let stopping = false;
let lspBuf = Buffer.alloc(0);
let readyTimer;
let nextId = 1;
let initId = 0;
const opened = new Map();
const waiters = new Map();
const timers = new Map();
let pending = [];

// ============================================================================
//  COMPILER DISCOVERY & STATUS BAR — find `korr` and keep the user posted
// ============================================================================

function binName() {
  return process.platform === "win32" ? "korr.exe" : "korr";
}

// Search order: explicit `korr.compiler` setting -> workspace `target/{release,debug}`
// -> `~/.cargo/bin` or `~/.local/bin` -> bare `korr` on `$PATH`.
function compilerPath() {
  const configured = vscode.workspace.getConfiguration("korr").get("compiler");
  if (configured && fs.existsSync(configured)) return configured;
  const name = binName();
  const folders = vscode.workspace.workspaceFolders || [];
  for (const folder of folders) {
    for (const rel of [`target/release/${name}`, `target/debug/${name}`]) {
      const candidate = path.join(folder.uri.fsPath, rel);
      if (fs.existsSync(candidate)) return candidate;
    }
  }
  const home = os.homedir();
  for (const candidate of [
    path.join(home, ".cargo", "bin", name),
    path.join(home, ".local", "bin", name),
  ]) {
    if (fs.existsSync(candidate)) return candidate;
  }
  return "korr";
}

function log(line) {
  if (output) output.appendLine(line);
}

function updateStatusVisibility() {
  if (!statusBar) return;
  const active = vscode.window.activeTextEditor;
  const hasKorr =
    (active && active.document.languageId === "korr") ||
    vscode.workspace.textDocuments.some((doc) => doc.languageId === "korr");
  if (hasKorr) statusBar.show();
  else statusBar.hide();
}

function setStatus(state, detail) {
  if (!statusBar) return;
  if (state === "ready") {
    statusBar.text = "$(check) Korr";
    statusBar.tooltip = detail || "Korr language server ready (click for output)";
  } else if (state === "starting") {
    statusBar.text = "$(sync~spin) Korr";
    statusBar.tooltip = detail || "Starting Korr language server...";
  } else {
    statusBar.text = "$(warning) Korr";
    statusBar.tooltip = detail || "Korr LSP unavailable — using fallback checker (click for output)";
  }
  updateStatusVisibility();
}

// ============================================================================
//  LSP TRANSPORT & LIFECYCLE — raw Content-Length framing over stdio
// ============================================================================

function send(method, params, id) {
  if (!lspProc || !lspProc.stdin || !lspProc.stdin.writable) return;
  const msg = { jsonrpc: "2.0", method, params: params || {} };
  if (id !== undefined) msg.id = id;
  const body = JSON.stringify(msg);
  lspProc.stdin.write(`Content-Length: ${Buffer.byteLength(body, "utf8")}\r\n\r\n${body}`);
}

// If the LSP dies or times out, trip `lspBroken` and fall back to spawning
// `korr check -` per save/edit so squiggles never silently vanish.
function failLsp(reason) {
  if (stopping || lspBroken) return;
  lspBroken = true;
  lspReady = false;
  clearTimeout(readyTimer);
  const proc = lspProc;
  lspProc = null;
  opened.clear();
  for (const [, resolve] of waiters) resolve(null);
  waiters.clear();
  pending = [];
  if (proc) proc.kill();
  if (reason) log(`[lsp] ${reason}`);
  setStatus("fallback", reason ? `Korr LSP fallback: ${reason}` : undefined);
  for (const document of vscode.workspace.textDocuments) {
    if (document.languageId === "korr") lintWithCheck(document);
  }
}

function onLspMessage(msg) {
  if (lspBroken || stopping || !msg || typeof msg !== "object") return;
  if (msg.id !== undefined && waiters.has(msg.id)) {
    const resolve = waiters.get(msg.id);
    waiters.delete(msg.id);
    resolve(msg.result === undefined ? null : msg.result);
  }
  if (msg.id === initId && msg.result && msg.result.capabilities) {
    lspReady = true;
    clearTimeout(readyTimer);
    send("initialized", {});
    setStatus("ready");
    const jobs = pending.splice(0, pending.length);
    for (const job of jobs) job();
  }
  if (msg.method === "textDocument/publishDiagnostics" && msg.params) {
    applyLspDiagnostics(msg.params);
  }
}

function toSeverity(sev) {
  if (sev === 2) return vscode.DiagnosticSeverity.Warning;
  if (sev === 3) return vscode.DiagnosticSeverity.Information;
  if (sev === 4) return vscode.DiagnosticSeverity.Hint;
  return vscode.DiagnosticSeverity.Error;
}

function applyLspDiagnostics(params) {
  let uri;
  try {
    uri = vscode.Uri.parse(params.uri);
  } catch {
    return;
  }
  const diagnostics = (params.diagnostics || []).map((d) => {
    const item = new vscode.Diagnostic(toRange(d.range), d.message || "error", toSeverity(d.severity));
    item.source = "korr";
    if (typeof d.code === "string") item.code = d.code;
    else if (d.code && typeof d.code.value === "string") item.code = d.code.value;
    return item;
  });
  collection.set(uri, diagnostics);
}

// Byte-slice framing (not string length!) because UTF-8 != UTF-16 code units.
function drainLsp() {
  while (true) {
    const headerEnd = lspBuf.indexOf("\r\n\r\n");
    if (headerEnd < 0) return;
    const header = lspBuf.slice(0, headerEnd).toString("utf8");
    const match = /Content-Length:\s*(\d+)/i.exec(header);
    if (!match) {
      lspBuf = lspBuf.slice(headerEnd + 4);
      continue;
    }
    const len = Number(match[1]);
    const start = headerEnd + 4;
    if (lspBuf.length < start + len) return;
    const body = lspBuf.slice(start, start + len).toString("utf8");
    lspBuf = lspBuf.slice(start + len);
    try {
      onLspMessage(JSON.parse(body));
    } catch {
      /* skip a bad frame and keep the session */
    }
  }
}

function startLsp() {
  if (lspBroken) return false;
  if (lspProc) return true;
  const bin = compilerPath();
  if (bin !== "korr" && !fs.existsSync(bin)) {
    setStatus("fallback", `Korr binary not found: ${bin}`);
    return false;
  }
  let child;
  try {
    child = spawn(bin, ["lsp"], { stdio: ["pipe", "pipe", "pipe"] });
  } catch (err) {
    log(`[lsp] failed to spawn ${bin}: ${err.message}`);
    setStatus("fallback", `Failed to spawn ${bin}`);
    return false;
  }
  lspProc = child;
  lspBuf = Buffer.alloc(0);
  lspReady = false;
  setStatus("starting", `Starting ${bin} lsp...`);
  log(`[lsp] started ${bin} lsp`);
  child.stderr.on("data", (chunk) => {
    const text = chunk.toString("utf8").trimEnd();
    if (text) log(`[lsp stderr] ${text}`);
  });
  child.stdout.on("data", (chunk) => {
    lspBuf = Buffer.concat([lspBuf, chunk]);
    drainLsp();
  });
  child.stdin.on("error", (err) => failLsp(`stdin error: ${err.message}`));
  child.on("error", (err) => failLsp(`process error: ${err.message}`));
  child.on("close", (code) => {
    lspProc = null;
    lspReady = false;
    if (!stopping) failLsp(`exited with code ${code}`);
  });
  const folder = vscode.workspace.workspaceFolders && vscode.workspace.workspaceFolders[0];
  initId = nextId++;
  send(
    "initialize",
    {
      processId: process.pid,
      rootUri: folder ? folder.uri.toString() : null,
      capabilities: {
        textDocument: {
          synchronization: { didSave: true },
          completion: { completionItem: { snippetSupport: true } },
        },
      },
    },
    initId
  );
  clearTimeout(readyTimer);
  readyTimer = setTimeout(() => {
    if (!lspReady) failLsp("initialize timed out");
  }, 4000);
  return true;
}

function restartLsp() {
  stopping = true;
  clearTimeout(readyTimer);
  const proc = lspProc;
  lspProc = null;
  lspReady = false;
  opened.clear();
  for (const [, resolve] of waiters) resolve(null);
  waiters.clear();
  pending = [];
  if (proc) proc.kill();
  stopping = false;
  lspBroken = false;
  log("[lsp] restarting...");
  for (const document of vscode.workspace.textDocuments) {
    if (document.languageId === "korr") schedule(document);
  }
}

function request(method, params) {
  return new Promise((resolve) => {
    const run = () => {
      if (!lspProc || !lspReady) {
        resolve(null);
        return;
      }
      const id = nextId++;
      waiters.set(id, resolve);
      send(method, params, id);
      setTimeout(() => {
        if (waiters.has(id)) {
          waiters.delete(id);
          resolve(null);
        }
      }, 8000);
    };
    if (!startLsp()) {
      resolve(null);
      return;
    }
    if (lspReady) run();
    else pending.push(run);
  });
}

function syncDocument(document) {
  if (!lspProc || !lspReady || document.languageId !== "korr") return;
  const uri = document.uri.toString();
  const text = document.getText();
  if (!opened.has(uri)) {
    opened.set(uri, document.version);
    send("textDocument/didOpen", {
      textDocument: { uri, languageId: "korr", version: document.version, text },
    });
  } else if (opened.get(uri) !== document.version) {
    opened.set(uri, document.version);
    send("textDocument/didChange", {
      textDocument: { uri, version: document.version },
      contentChanges: [{ text }],
    });
  }
}

function ensureDoc(document) {
  return new Promise((resolve) => {
    const run = () => {
      syncDocument(document);
      resolve();
    };
    if (!startLsp()) {
      resolve();
      return;
    }
    if (lspReady) run();
    else pending.push(run);
  });
}

// ============================================================================
//  FALLBACK LINTER & DEBOUNCER — when the LSP is down or still waking up
// ============================================================================

function toRange(range) {
  const start = (range && range.start) || { line: 0, character: 0 };
  const end = (range && range.end) || { line: start.line || 0, character: (start.character || 0) + 1 };
  return new vscode.Range(start.line || 0, start.character || 0, end.line || 0, end.character || 0);
}

function toLocation(loc) {
  if (!loc || !loc.uri) return null;
  return new vscode.Location(vscode.Uri.parse(loc.uri), toRange(loc.range));
}

function docUri(document) {
  return { textDocument: { uri: document.uri.toString() } };
}

function posParams(document, position) {
  return {
    textDocument: { uri: document.uri.toString() },
    position: { line: position.line, character: position.character },
  };
}

function wordEnd(text, col) {
  let i = Math.max(0, col);
  if (i >= text.length) return text.length;
  while (i < text.length && /[A-Za-z0-9_]/.test(text[i])) i += 1;
  return i === col ? Math.min(text.length, col + 1) : i;
}

function lintWithCheck(document) {
  if (document.languageId !== "korr") return;
  const bin = compilerPath();
  const child = spawn(bin, ["check", "-"], { cwd: path.dirname(document.uri.fsPath || ".") });
  let stdout = "";
  let stderr = "";
  child.stdout.on("data", (chunk) => {
    stdout += chunk;
  });
  child.stderr.on("data", (chunk) => {
    stderr += chunk;
  });
  child.on("error", () => {
    const item = new vscode.Diagnostic(
      new vscode.Range(0, 0, 0, 1),
      `Korr compiler not found (${bin}). Set korr.compiler.`,
      vscode.DiagnosticSeverity.Warning
    );
    item.source = "korr";
    collection.set(document.uri, [item]);
  });
  child.on("close", () => {
    let payload;
    try {
      payload = JSON.parse(stdout);
    } catch {
      if (stderr.trim()) {
        const item = new vscode.Diagnostic(new vscode.Range(0, 0, 0, 1), stderr.trim(), vscode.DiagnosticSeverity.Error);
        item.source = "korr";
        collection.set(document.uri, [item]);
      }
      return;
    }
    const diagnostics = (payload.errors || []).map((error) => {
      const line = Math.max(0, (error.line || 1) - 1);
      const col = Math.max(0, (error.col || 1) - 1);
      const text = document.lineAt(Math.min(line, document.lineCount - 1)).text;
      const end = wordEnd(text, col);
      const item = new vscode.Diagnostic(new vscode.Range(line, col, line, end), error.message || "error", vscode.DiagnosticSeverity.Error);
      item.source = "korr";
      item.code = error.code;
      return item;
    });
    collection.set(document.uri, diagnostics);
  });
  child.stdin.write(document.getText());
  child.stdin.end();
}

function schedule(document) {
  const key = document.uri.toString();
  const prev = timers.get(key);
  if (prev) clearTimeout(prev);
  timers.set(
    key,
    setTimeout(() => {
      timers.delete(key);
      if (!startLsp()) {
        lintWithCheck(document);
        return;
      }
      const job = () => syncDocument(document);
      if (lspReady) job();
      else pending.push(job);
    }, 150)
  );
}

// ============================================================================
//  LSP KIND MAPPINGS & CLI RUNNER — numeric protocol enums & `korr` subprocess
// ============================================================================

function completionKind(kind) {
  const map = {
    2: vscode.CompletionItemKind.Method,
    3: vscode.CompletionItemKind.Function,
    5: vscode.CompletionItemKind.Field,
    6: vscode.CompletionItemKind.Variable,
    8: vscode.CompletionItemKind.Interface,
    9: vscode.CompletionItemKind.Module,
    13: vscode.CompletionItemKind.Enum,
    14: vscode.CompletionItemKind.Keyword,
    20: vscode.CompletionItemKind.EnumMember,
    21: vscode.CompletionItemKind.Constant,
    22: vscode.CompletionItemKind.Struct,
  };
  return map[kind] || vscode.CompletionItemKind.Text;
}

function symbolKind(kind) {
  const map = {
    2: vscode.SymbolKind.Module,
    8: vscode.SymbolKind.Field,
    10: vscode.SymbolKind.Enum,
    12: vscode.SymbolKind.Function,
    13: vscode.SymbolKind.Variable,
    22: vscode.SymbolKind.EnumMember,
    23: vscode.SymbolKind.Struct,
  };
  return map[kind] || vscode.SymbolKind.Variable;
}

function toDocumentSymbol(symbol) {
  const item = new vscode.DocumentSymbol(
    symbol.name || "",
    "",
    symbolKind(symbol.kind),
    toRange(symbol.range),
    toRange(symbol.selectionRange || symbol.range)
  );
  item.children = (symbol.children || []).map(toDocumentSymbol);
  return item;
}

function runTool(args, cwd) {
  const started = Date.now();
  return new Promise((resolve) => {
    const bin = compilerPath();
    const child = spawn(bin, args, { cwd: cwd || undefined });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (chunk) => {
      stdout += chunk;
    });
    child.stderr.on("data", (chunk) => {
      stderr += chunk;
    });
    child.on("error", () =>
      resolve({ code: 1, stdout, stderr: `Korr compiler not found (${bin})`, elapsedMs: Date.now() - started })
    );
    child.on("close", (code) => resolve({ code: code || 0, stdout, stderr, elapsedMs: Date.now() - started }));
  });
}

function activeKorr() {
  const editor = vscode.window.activeTextEditor;
  if (!editor || editor.document.languageId !== "korr") return null;
  return editor;
}

async function saveIfDirty(document) {
  if (document && document.isDirty) {
    await document.save();
  }
}

function reportToolOutput(title, result, revealOnSuccess) {
  if (output) {
    output.appendLine(`\n=== ${title} (${result.elapsedMs}ms) ===`);
    if (result.stdout.trim()) output.appendLine(result.stdout.trimEnd());
    if (result.stderr.trim()) output.appendLine(result.stderr.trimEnd());
    if (result.code !== 0 || revealOnSuccess) output.show(true);
  }
}

// ============================================================================
//  LANGUAGE PROVIDERS — wiring VS Code's UI directly to our LSP requests
// ============================================================================

function registerProviders(context) {
  const sel = { language: "korr" };
  context.subscriptions.push(
    vscode.languages.registerHoverProvider(sel, {
      async provideHover(document, position) {
        await ensureDoc(document);
        const result = await request("textDocument/hover", posParams(document, position));
        if (!result || !result.contents) return null;
        const isMarkdown = typeof result.contents === "object" && result.contents.kind === "markdown";
        const text = typeof result.contents === "string" ? result.contents : result.contents.value;
        if (!text) return null;
        const md = isMarkdown ? new vscode.MarkdownString(text) : new vscode.MarkdownString().appendCodeblock(text, "korr");
        return new vscode.Hover(md);
      },
    }),
    vscode.languages.registerDefinitionProvider(sel, {
      async provideDefinition(document, position) {
        await ensureDoc(document);
        const result = await request("textDocument/definition", posParams(document, position));
        return toLocation(result);
      },
    }),
    vscode.languages.registerReferenceProvider(sel, {
      async provideReferences(document, position) {
        await ensureDoc(document);
        const result = await request("textDocument/references", {
          ...posParams(document, position),
          context: { includeDeclaration: true },
        });
        if (!Array.isArray(result)) return [];
        return result.map(toLocation).filter(Boolean);
      },
    }),
    vscode.languages.registerCompletionItemProvider(
      sel,
      {
        async provideCompletionItems(document, position) {
          await ensureDoc(document);
          const result = await request("textDocument/completion", posParams(document, position));
          const items = (result && result.items) || [];
          return items.map((item) => {
            const done = new vscode.CompletionItem(item.label || "", completionKind(item.kind));
            done.detail = item.detail || "";
            if (item.sortText) done.sortText = item.sortText;
            if (item.documentation) {
              const docText = typeof item.documentation === "string"
                ? item.documentation
                : (item.documentation && item.documentation.value) || "";
              if (docText) done.documentation = new vscode.MarkdownString(docText);
            }
            if (item.insertText) {
              done.insertText = item.insertTextFormat === 2
                ? new vscode.SnippetString(item.insertText)
                : item.insertText;
            }
            return done;
          });
        },
      },
      ".",
      ":"
    ),
    vscode.languages.registerSignatureHelpProvider(
      sel,
      {
        async provideSignatureHelp(document, position) {
          await ensureDoc(document);
          const result = await request("textDocument/signatureHelp", posParams(document, position));
          if (!result || !Array.isArray(result.signatures) || result.signatures.length === 0) return null;
          const help = new vscode.SignatureHelp();
          help.signatures = result.signatures.map((sig) => {
            const item = new vscode.SignatureInformation(sig.label || "");
            item.parameters = (sig.parameters || []).map((param) => new vscode.ParameterInformation(param.label || ""));
            return item;
          });
          help.activeSignature = result.activeSignature || 0;
          help.activeParameter = result.activeParameter || 0;
          return help;
        },
      },
      "(",
      ","
    ),
    vscode.languages.registerDocumentSymbolProvider(sel, {
      async provideDocumentSymbols(document) {
        await ensureDoc(document);
        const result = await request("textDocument/documentSymbol", docUri(document));
        if (!Array.isArray(result)) return [];
        return result.map(toDocumentSymbol);
      },
    }),
    vscode.languages.registerWorkspaceSymbolProvider({
      async provideWorkspaceSymbols(query) {
        const result = await request("workspace/symbol", { query: query || "" });
        if (!Array.isArray(result)) return [];
        return result
          .map((symbol) => {
            const loc = toLocation(symbol.location);
            if (!loc) return null;
            return new vscode.SymbolInformation(symbol.name || "", symbolKind(symbol.kind), "", loc);
          })
          .filter(Boolean);
      },
    }),
    vscode.languages.registerRenameProvider(sel, {
      async prepareRename(document, position) {
        await ensureDoc(document);
        const result = await request("textDocument/prepareRename", posParams(document, position));
        if (!result || !result.range) throw new Error("This symbol cannot be renamed");
        return { range: toRange(result.range), placeholder: document.getText(toRange(result.range)) };
      },
      async provideRenameEdits(document, position, newName) {
        await ensureDoc(document);
        const result = await request("textDocument/rename", { ...posParams(document, position), newName });
        if (!result) throw new Error("This symbol cannot be renamed");
        const edit = new vscode.WorkspaceEdit();
        const changes = result.changes || {};
        for (const [uri, edits] of Object.entries(changes)) {
          for (const change of edits) {
            edit.replace(vscode.Uri.parse(uri), toRange(change.range), change.newText || "");
          }
        }
        return edit;
      },
    }),
    vscode.languages.registerDocumentFormattingEditProvider(sel, {
      async provideDocumentFormattingEdits(document) {
        await ensureDoc(document);
        const result = await request("textDocument/formatting", docUri(document));
        if (!Array.isArray(result)) return [];
        return result.map((edit) => vscode.TextEdit.replace(toRange(edit.range), edit.newText || ""));
      },
    }),
    vscode.languages.registerFoldingRangeProvider(sel, {
      async provideFoldingRanges(document) {
        await ensureDoc(document);
        const result = await request("textDocument/foldingRange", docUri(document));
        if (!Array.isArray(result)) return [];
        return result.map(
          (fold) => new vscode.FoldingRange(fold.startLine || 0, fold.endLine || 0, vscode.FoldingRangeKind.Region)
        );
      },
    }),
    vscode.languages.registerDocumentSemanticTokensProvider(
      sel,
      {
        async provideDocumentSemanticTokens(document) {
          await ensureDoc(document);
          const result = await request("textDocument/semanticTokens/full", docUri(document));
          const data = (result && result.data) || [];
          const builder = new vscode.SemanticTokensBuilder(tokenLegend);
          let line = 0;
          let character = 0;
          for (let i = 0; i + 4 < data.length; i += 5) {
            const dline = data[i];
            line += dline;
            character = dline === 0 ? character + data[i + 1] : data[i + 1];
            builder.push(line, character, data[i + 2], data[i + 3], data[i + 4] || 0);
          }
          return builder.build();
        },
      },
      tokenLegend
    ),
    vscode.languages.registerInlayHintsProvider(sel, {
      async provideInlayHints(document, range) {
        if (!vscode.workspace.getConfiguration("korr").get("inlayHints.enabled", true)) return [];
        await ensureDoc(document);
        const result = await request("textDocument/inlayHint", {
          ...docUri(document),
          range: {
            start: { line: range.start.line, character: range.start.character },
            end: { line: range.end.line, character: range.end.character },
          },
        });
        if (!Array.isArray(result)) return [];
        return result.map((hint) => {
          const pos = hint.position || { line: 0, character: 0 };
          const kind = hint.kind === 1 ? vscode.InlayHintKind.Type : vscode.InlayHintKind.Parameter;
          return new vscode.InlayHint(new vscode.Position(pos.line || 0, pos.character || 0), hint.label || "", kind);
        });
      },
    }),
    vscode.languages.registerCodeActionsProvider(sel, {
      async provideCodeActions(document, range, actionContext) {
        await ensureDoc(document);
        const diagnostics = ((actionContext && actionContext.diagnostics) || []).map((d) => ({
          range: {
            start: { line: d.range.start.line, character: d.range.start.character },
            end: { line: d.range.end.line, character: d.range.end.character },
          },
          message: d.message,
          code: d.code,
        }));
        const result = await request("textDocument/codeAction", {
          ...docUri(document),
          range: {
            start: { line: range.start.line, character: range.start.character },
            end: { line: range.end.line, character: range.end.character },
          },
          context: { diagnostics },
        });
        if (!Array.isArray(result)) return [];
        return result.map((action) => {
          const item = new vscode.CodeAction(action.title || "Fix", vscode.CodeActionKind.QuickFix);
          if (action.edit && action.edit.changes) {
            item.edit = new vscode.WorkspaceEdit();
            for (const [uri, edits] of Object.entries(action.edit.changes)) {
              for (const change of edits) {
                item.edit.replace(vscode.Uri.parse(uri), toRange(change.range), change.newText || "");
              }
            }
          }
          return item;
        });
      },
    }),
    vscode.languages.registerCodeLensProvider(sel, {
      async provideCodeLenses(document) {
        await ensureDoc(document);
        const result = await request("textDocument/codeLens", docUri(document));
        if (!Array.isArray(result)) return [];
        return result.map((lens) => {
          const cmd = lens.command || {};
          return new vscode.CodeLens(toRange(lens.range), {
            title: cmd.title || "Run test",
            command: cmd.command || "korr.runTest",
            arguments: cmd.arguments || [],
          });
        });
      },
    })
  );
}

// ============================================================================
//  EDITOR COMMANDS — palette actions & CodeLens test runner
// ============================================================================

function registerCommands(context) {
  context.subscriptions.push(
    vscode.commands.registerCommand("korr.restart", () => restartLsp()),
    vscode.commands.registerCommand("korr.showOutput", () => {
      if (output) output.show(true);
    }),
    vscode.commands.registerCommand("korr.check", async () => {
      const editor = activeKorr();
      if (!editor) return;
      await ensureDoc(editor.document);
      if (!lspReady) lintWithCheck(editor.document);
    }),
    vscode.commands.registerCommand("korr.test", async () => {
      const editor = activeKorr();
      if (editor) await saveIfDirty(editor.document);
      const folder = editor ? path.dirname(editor.document.uri.fsPath) : undefined;
      const target = editor ? editor.document.uri.fsPath : ".";
      const result = await runTool(["test", target], folder);
      reportToolOutput(`korr test ${path.basename(target)}`, result, false);
      const text = (result.stderr || result.stdout || "ok").trim();
      if (result.code === 0) vscode.window.showInformationMessage(`Korr tests passed (${result.elapsedMs}ms)`);
      else vscode.window.showErrorMessage(text.split("\n")[0] || "Korr tests failed");
    }),
    vscode.commands.registerCommand("korr.run", async () => {
      const editor = activeKorr();
      if (!editor) return;
      await saveIfDirty(editor.document);
      const target = editor.document.uri.fsPath;
      const folder = path.dirname(target);
      const result = await runTool(["run", target], folder);
      reportToolOutput(`korr run ${path.basename(target)}`, result, true);
      const text = (result.stdout || result.stderr || "").trim();
      if (result.code === 0) {
        const firstLine = text.split("\n")[0];
        vscode.window.showInformationMessage(firstLine || "Korr run finished");
      } else {
        vscode.window.showErrorMessage(text.split("\n")[0] || "Korr run failed");
      }
    }),
    vscode.commands.registerCommand("korr.format", () => {
      const editor = activeKorr();
      if (!editor) return;
      return vscode.commands.executeCommand("editor.action.formatDocument");
    }),
    vscode.commands.registerCommand("korr.runTest", async (uri, name) => {
      const target = typeof uri === "string" ? vscode.Uri.parse(uri).fsPath : uri;
      if (!target || !name) return;
      const doc = vscode.workspace.textDocuments.find((d) => d.uri.fsPath === target);
      if (doc) await saveIfDirty(doc);
      const result = await runTool(["test", target, name], path.dirname(target));
      reportToolOutput(`korr test ${name}`, result, false);
      const text = (result.stderr || result.stdout || "").trim();
      if (result.code === 0) vscode.window.showInformationMessage(`${name} passed (${result.elapsedMs}ms)`);
      else vscode.window.showErrorMessage(text.split("\n")[0] || `${name} failed`);
    }),
    vscode.commands.registerCommand("korr.debug", async () => {
      const editor = activeKorr();
      if (!editor) {
        vscode.window.showInformationMessage("Open a .kr file to start debugging.");
        return;
      }
      await saveIfDirty(editor.document);
      const folder = vscode.workspace.getWorkspaceFolder(editor.document.uri);
      await vscode.debug.startDebugging(folder, {
        type: "korr",
        name: "Korr: Debug",
        request: "launch",
        program: editor.document.uri.fsPath,
      });
    })
  );
}

// ============================================================================
//  DEBUGGER (DAP) — build debug binary w/ DWARF symbols & hand off to LLDB/CPP
// ============================================================================

function expandDebugVars(value, folder, activeFile) {
  if (typeof value !== "string") return value;
  const ws = folder ? folder.uri.fsPath : (activeFile ? path.dirname(activeFile) : ".");
  return value
    .replace(/\$\{workspaceFolder\}/g, ws)
    .replace(/\$\{file\}/g, activeFile || "");
}

function registerDebugger(context) {
  const provider = {
    provideDebugConfigurations() {
      return [
        {
          type: "korr",
          request: "launch",
          name: "Debug Korr file",
          program: "${file}",
          args: [],
          cwd: "${workspaceFolder}",
        },
      ];
    },
    async resolveDebugConfiguration(folder, config) {
      const cfg = config && Object.keys(config).length > 0 ? { ...config } : {
        type: "korr",
        request: "launch",
        name: "Korr: Debug",
        program: "${file}",
      };
      const editor = activeKorr();
      const activeFile = editor ? editor.document.uri.fsPath : "";
      const target = expandDebugVars(cfg.program || "${file}", folder, activeFile);
      if (!target) {
        vscode.window.showErrorMessage("No Korr file specified to debug.");
        return undefined;
      }
      const openDoc = vscode.workspace.textDocuments.find((d) => d.uri.fsPath === target);
      if (openDoc) await saveIfDirty(openDoc);

      const buildDir = fs.existsSync(target) && fs.statSync(target).isDirectory()
        ? target
        : path.dirname(target);
      const result = await runTool(["build", target], buildDir);
      reportToolOutput(`korr build ${path.basename(target)}`, result, false);
      if (result.code !== 0) {
        const msg = (result.stderr || result.stdout || "Korr build failed").trim().split("\n")[0];
        vscode.window.showErrorMessage(`Build failed: ${msg}`);
        return undefined;
      }

      const lines = result.stdout
        .split(/\r?\n/)
        .map((l) => l.trim())
        .filter(Boolean);
      const binPath = lines[lines.length - 1];
      if (!binPath || !fs.existsSync(binPath)) {
        vscode.window.showErrorMessage("korr build did not output a runnable binary path.");
        return undefined;
      }

      const cwd = expandDebugVars(cfg.cwd || "", folder, activeFile) || buildDir;
      const args = Array.isArray(cfg.args) ? cfg.args : [];

      if (vscode.extensions.getExtension("vadimcn.vscode-lldb")) {
        return {
          type: "lldb",
          request: "launch",
          name: cfg.name || "Korr: Debug",
          program: binPath,
          args,
          cwd,
        };
      }
      if (vscode.extensions.getExtension("ms-vscode.cpptools")) {
        return {
          type: "cppdbg",
          request: "launch",
          name: cfg.name || "Korr: Debug",
          program: binPath,
          args,
          cwd,
          MIMode: process.platform === "darwin" ? "lldb" : "gdb",
        };
      }

      const choice = await vscode.window.showErrorMessage(
        "Debugging Korr requires CodeLLDB (vadimcn.vscode-lldb) or C/C++ (ms-vscode.cpptools).",
        "Install CodeLLDB"
      );
      if (choice === "Install CodeLLDB") {
        await vscode.commands.executeCommand("workbench.extensions.installExtension", "vadimcn.vscode-lldb");
      }
      return undefined;
    },
  };
  context.subscriptions.push(vscode.debug.registerDebugConfigurationProvider("korr", provider));
}

// ============================================================================
//  ACTIVATION & SHUTDOWN — hook document events and exit cleanly
// ============================================================================

function activate(context) {
  output = vscode.window.createOutputChannel("Korr");
  statusBar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 100);
  statusBar.command = "korr.showOutput";
  context.subscriptions.push(collection, output, statusBar);

  const kick = (document) => {
    if (document.languageId === "korr") {
      updateStatusVisibility();
      schedule(document);
    }
  };
  context.subscriptions.push(vscode.workspace.onDidOpenTextDocument(kick));
  context.subscriptions.push(vscode.workspace.onDidChangeTextDocument((event) => kick(event.document)));
  context.subscriptions.push(
    vscode.workspace.onDidSaveTextDocument((document) => {
      if (document.languageId !== "korr" || !lspReady) return;
      send("textDocument/didSave", { textDocument: { uri: document.uri.toString() }, text: document.getText() });
    })
  );
  context.subscriptions.push(
    vscode.workspace.onDidCloseTextDocument((document) => {
      collection.delete(document.uri);
      const uri = document.uri.toString();
      const pendingTimer = timers.get(uri);
      if (pendingTimer) {
        clearTimeout(pendingTimer);
        timers.delete(uri);
      }
      opened.delete(uri);
      if (lspReady && lspProc) send("textDocument/didClose", { textDocument: { uri } });
      updateStatusVisibility();
    })
  );
  context.subscriptions.push(
    vscode.window.onDidChangeActiveTextEditor(() => updateStatusVisibility())
  );
  context.subscriptions.push(
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (event.affectsConfiguration("korr.compiler")) restartLsp();
    })
  );
  registerProviders(context);
  registerCommands(context);
  registerDebugger(context);
  updateStatusVisibility();
  for (const document of vscode.workspace.textDocuments) kick(document);
}

// Polite LSP shutdown (`shutdown` + `exit` in one write) so `korr lsp` doesn't
// linger as an orphan process after VS Code closes.
function deactivate() {
  stopping = true;
  for (const [, handle] of timers) clearTimeout(handle);
  timers.clear();
  clearTimeout(readyTimer);
  const proc = lspProc;
  lspProc = null;
  for (const [, resolve] of waiters) resolve(null);
  waiters.clear();
  if (!proc) return;
  try {
    const shutdown = JSON.stringify({ jsonrpc: "2.0", id: nextId++, method: "shutdown" });
    const exit = JSON.stringify({ jsonrpc: "2.0", method: "exit" });
    const payload =
      `Content-Length: ${Buffer.byteLength(shutdown)}\r\n\r\n${shutdown}` +
      `Content-Length: ${Buffer.byteLength(exit)}\r\n\r\n${exit}`;
    proc.stdin.write(payload, () => {
      try {
        proc.stdin.end();
      } catch {
        proc.kill();
      }
    });
  } catch {
    proc.kill();
  }
}

module.exports = { activate, deactivate };
