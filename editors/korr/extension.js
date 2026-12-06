const vscode = require("vscode");
const { spawn } = require("child_process");
const fs = require("fs");
const path = require("path");

const collection = vscode.languages.createDiagnosticCollection("korr");
let timer;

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

function lint(document) {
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
    vscode.workspace.onDidCloseTextDocument((document) => collection.delete(document.uri))
  );
  for (const document of vscode.workspace.textDocuments) kick(document);
}

function deactivate() {}

module.exports = { activate, deactivate };
