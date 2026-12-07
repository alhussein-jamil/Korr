# Changelog

## 0.1.3

- Add extension icon (`icon.png`), dark gallery banner, Marketplace metadata, README, and license.
- Add dedicated **Korr** OutputChannel for run/test output and LSP logs, plus `Korr: Show Output` command.
- Add live status bar indicator for `korr lsp` state and auto-restart when `korr.compiler` changes.
- Auto-save dirty `.kr` files before running `Korr: Run`, `Korr: Test`, and `@test` CodeLens actions.
- Fix per-document debounce timers so multiple open `.kr` files sync independently.
- Fix `impl` snippet (`self r` syntax) and add `main`, `loop`, `while`, `for`, `fnerr` snippets.
- Add `loop` indentation/on-enter rules and `korr.inlayHints.enabled` setting.
- Support syntax-highlighted hover tooltips, LSP diagnostic severities, inlay hint kinds, and Windows/cargo/local binary discovery.

## 0.1.2

- Package Korr language extension with full LSP client support, snippets, CodeLens test runner, and `Seti (Korr)` icon theme.
