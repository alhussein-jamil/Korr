# Korr for VS Code & Cursor

Language support for [Korr](https://github.com/alhussein-jamil/Korr) (`.kr`) powered by `korr lsp`.

![Korr syntax highlighting, inlay hints, hover, CodeLens, and Output channel](https://raw.githubusercontent.com/alhussein-jamil/Korr/master/editors/vscode/images/editor-overview.png)

## Features

- **Syntax highlighting & semantic tokens** — TextMate grammar plus compiler-backed semantic tokens and `.kr` file icons (`Seti (Korr)` icon theme).
- **Live diagnostics & quick fixes** — Instant type, ownership mode (`r` / `w` / `own`), syntax checks, and smart lint warnings (`W_UNUSED_VAR`, `W_UNUSED_MUT`, `W_UNREACHABLE`, `W_REDUNDANT_BOOL`, `W_UNUSED_IMPORT`) with one-click quick-fix code actions.
- **Navigation & refactoring** — Hover signatures, go to definition, find all references, workspace/document symbols, and rename.
- **Pylance-grade autocompletion** — Ranked prefix completions, snippet insertion (`$1`, `$2`), documentation tooltips, complete dot-completion for all stdlib/user/trait types, and `::` completion (`Json::`, `Vec::`, `Enum::`, `mod::`).
- **Built-in Run, Debug & Test** — Editor title **Run**, **Debug** (`korr build` + CodeLLDB / C/C++ DAP), and **Test** buttons, `@test` CodeLens actions, and a dedicated **Korr** Output channel.

### Live Diagnostics & Quick Fixes

![Korr live ownership-mode diagnostics and LSP Quick Fixes](https://raw.githubusercontent.com/alhussein-jamil/Korr/master/editors/vscode/images/diagnostics-quickfix.png)

```korr
struct Counter
  n int

fn bump(c w Counter, d r int) int!Error
  if d < 0
    return Err("neg")
  c.n += d
  Ok(c.n)

@test
fn works()
  let mut c = Counter{n: 1}
  assert((bump(c, 2) ?? 0) == 3)
```

## Requirements

Install the `korr` CLI:

```sh
curl -fsSL https://raw.githubusercontent.com/alhussein-jamil/Korr/master/install.sh | sh
```

The extension automatically looks for `korr` in:
1. `korr.compiler` setting (if configured)
2. Workspace `target/release/korr` or `target/debug/korr`
3. `~/.cargo/bin/korr` or `~/.local/bin/korr`
4. `korr` on `PATH`

## Commands

- **Korr: Run** — Save and run the active `.kr` file
- **Korr: Debug** — Build a debug binary with DWARF symbols and start a debug session (CodeLLDB or C/C++)
- **Korr: Test** — Run `@test` functions via Tier 1 Cranelift JIT
- **Korr: Check** — Run diagnostics on the active file
- **Korr: Format** — Format the active `.kr` file
- **Korr: Restart Language Server** — Restart `korr lsp`
- **Korr: Show Output** — Open the Korr output channel

## Settings

| Setting | Default | Description |
|---|---|---|
| `korr.compiler` | `""` | Custom path to the `korr` binary |
| `korr.inlayHints.enabled` | `true` | Enable or disable inline inlay hints |
