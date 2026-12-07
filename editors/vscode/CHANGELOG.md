# Changelog

## 0.2.0

- **Pylance-grade autocompletion**: Ranked completions (`sortText`), inline parameter snippets (`insertTextFormat: 2`), documentation tooltips, complete `.` method coverage across all stdlib types (`String`, `Vec`, `HashMap`, `HashSet`, `Option`, `Result`, `Json`, `TcpListener`, `TcpStream`, `HttpResponse`, `Sender`, `Receiver`, `Handle`, `Iter`, numerics, fixed arrays), `impl`/`trait` methods, `::` constructors/variants/module items, and full prelude builtins.
- **Live lint warnings & quick fixes**: `W_UNUSED_VAR` (`Prefix with _`), `W_UNUSED_MUT` (`Remove mut`), `W_UNREACHABLE`, `W_REDUNDANT_BOOL` (`Simplify boolean comparison`), and `W_UNUSED_IMPORT` surfaced as LSP warnings (`severity: 2`).
- **Debugger (DAP) support**: Added `Korr: Debug` (`korr.debug`) editor title action and `"korr"` launch configuration provider building DWARF debug binaries via `korr build` and launching with CodeLLDB or C/C++.
- **Syntax grammar**: Added `dyn`, `static`, `HttpResponse`, `r"..."` raw strings, `"""..."""` multi-line strings, and `@repr(C)` support.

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
