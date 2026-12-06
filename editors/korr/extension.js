const vscode = require("vscode");
const { spawn } = require("child_process");
const fs = require("fs");
const path = require("path");

const collection = vscode.languages.createDiagnosticCollection("korr");
let timer;
let lspProc = null;
let lspReady = false;
let lspBroken = false;
let stopping = false;
let lspBuf = Buffer.alloc(0);
let readyTimer;
let nextId = 1;
let initId = 0;
const opened = new Map();
let pending = [];

function compilerPath() {
  const configured = vscode.workspace.getConfiguration("korr").get("compiler");
  if (configured && fs.existsSync(configured)) return configured;
  const folders = vscode.workspace.workspaceFolders || [];
  for (const folder of folders) {
    for (const rel of ["target/release/korr", "target/debug/korr"]) {
      const candidate = path.join(folder.uri.fsPath, rel);
      if (fs.existsSync(candidate)) return candidate;
    }
  }
  return "korr";
}

function wordEnd(text, col) {
  let i = Math.max(0, col);
  if (i >= text.length) return text.length;
  while (i < text.length && /[A-Za-z0-9_]/.test(text[i])) i += 1;
  return i === col ? Math.min(text.length, col + 1) : i;
}

function send(method, params, id) {
  if (!lspProc || !lspProc.stdin || !lspProc.stdin.writable) return;
  const msg = { jsonrpc: "2.0", method, params };
  if (id !== undefined) msg.id = id;
  const body = JSON.stringify(msg);
  lspProc.stdin.write(`Content-Length: ${Buffer.byteLength(body, "utf8")}\r\n\r\n${body}`);
}

function failLsp() {
  if (stopping || lspBroken) return;
  lspBroken = true;
  lspReady = false;
  clearTimeout(readyTimer);
  const proc = lspProc;
  lspProc = null;
  opened.clear();
  pending = [];
  if (proc) proc.kill();
  for (const document of vscode.workspace.textDocuments) {
    if (document.languageId === "korr") lintWithCheck(document);
  }
}

function onLspMessage(msg) {
  if (lspBroken || stopping || !msg || typeof msg !== "object") return;
  if (msg.id === initId && msg.result && msg.result.capabilities) {
    lspReady = true;
    clearTimeout(readyTimer);
    send("initialized", {});
    const jobs = pending.splice(0, pending.length);
    for (const job of jobs) job();
  }
  if (msg.method === "textDocument/publishDiagnostics" && msg.params) {
    applyLspDiagnostics(msg.params);
  }
}

function applyLspDiagnostics(params) {
  let uri;
  try {
    uri = vscode.Uri.parse(params.uri);
  } catch {
    return;
  }
  const diagnostics = (params.diagnostics || []).map((d) => {
    const start = (d.range && d.range.start) || { line: 0, character: 0 };
    const end = (d.range && d.range.end) || {
      line: start.line || 0,
      character: (start.character || 0) + 1,
    };
    const item = new vscode.Diagnostic(
      new vscode.Range(start.line || 0, start.character || 0, end.line || 0, end.character || 0),
      d.message || "error",
      vscode.DiagnosticSeverity.Error
    );
    item.source = "korr";
    if (typeof d.code === "string") item.code = d.code;
    else if (d.code && typeof d.code.value === "string") item.code = d.code.value;
    return item;
  });
  collection.set(uri, diagnostics);
}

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
  if (bin !== "korr" && !fs.existsSync(bin)) return false;
  let child;
  try {
    child = spawn(bin, ["lsp"], { stdio: ["pipe", "pipe", "pipe"] });
  } catch {
    return false;
  }
  lspProc = child;
  lspBuf = Buffer.alloc(0);
  lspReady = false;
  child.stderr.on("data", () => {});
  child.stdout.on("data", (chunk) => {
    lspBuf = Buffer.concat([lspBuf, chunk]);
    drainLsp();
  });
  child.stdin.on("error", () => failLsp());
  child.on("error", () => failLsp());
  child.on("close", () => {
    lspProc = null;
    lspReady = false;
    if (!stopping) failLsp();
  });
  initId = nextId++;
  send(
    "initialize",
    { processId: process.pid, rootUri: null, capabilities: {} },
    initId
  );
  clearTimeout(readyTimer);
  readyTimer = setTimeout(() => {
    if (!lspReady) failLsp();
  }, 4000);
  return true;
}

function syncDocument(document) {
  if (!lspProc || !lspReady) return;
  const uri = document.uri.toString();
  const text = document.getText();
  if (!opened.has(uri)) {
    opened.set(uri, 1);
    send("textDocument/didOpen", {
      textDocument: { uri, languageId: "korr", version: 1, text },
    });
  } else {
    const version = opened.get(uri) + 1;
    opened.set(uri, version);
    send("textDocument/didChange", {
      textDocument: { uri, version },
      contentChanges: [{ text }],
    });
  }
}

function lint(document) {
  if (document.languageId !== "korr") return;
  if (!startLsp()) {
    lintWithCheck(document);
    return;
  }
  const job = () => syncDocument(document);
  if (lspReady) job();
  else pending.push(job);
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
        const item = new vscode.Diagnostic(
          new vscode.Range(0, 0, 0, 1),
          stderr.trim(),
          vscode.DiagnosticSeverity.Error
        );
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
      const item = new vscode.Diagnostic(
        new vscode.Range(line, col, line, end),
        error.message || "error",
        vscode.DiagnosticSeverity.Error
      );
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
  clearTimeout(timer);
  timer = setTimeout(() => lint(document), 200);
}

function activate(context) {
  context.subscriptions.push(collection);
  const kick = (document) => {
    if (document.languageId === "korr") schedule(document);
  };
  context.subscriptions.push(vscode.workspace.onDidOpenTextDocument(kick));
  context.subscriptions.push(vscode.workspace.onDidChangeTextDocument((event) => kick(event.document)));
  context.subscriptions.push(
    vscode.workspace.onDidCloseTextDocument((document) => {
      collection.delete(document.uri);
      const uri = document.uri.toString();
      opened.delete(uri);
      if (lspReady && lspProc) {
        send("textDocument/didClose", { textDocument: { uri } });
      }
    })
  );
  for (const document of vscode.workspace.textDocuments) kick(document);
}

function deactivate() {
  stopping = true;
  clearTimeout(timer);
  clearTimeout(readyTimer);
  const proc = lspProc;
  lspProc = null;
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
