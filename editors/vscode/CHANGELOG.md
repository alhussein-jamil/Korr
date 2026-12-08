# Changelog

## 0.3.0

- **Language & expressiveness**: Added `@parallel` / `@parallel(n)` range `for` loops, the `|>` pipe operator, list comprehensions (`[expr for pat in iter if cond]`), struct update syntax (`Name{field: val, ..base}`), elementwise `[T; N]` SIMD vector arithmetic (`+`, `-`, `*`, `/`, scalar `*`), and implicit `Display` interpolation.
- **Systems & HTTP stdlib**: Added `cpu_count()`, `par_map(xs, f)`, `spawn_process` / `Child`, `Mutex<T>`, `AtomicInt`, `http_serve` / `HttpRequest` / `HttpResponse::ok|json|with_status`, CLI flags (`flag_str`, `flag_int`, `flag_bool`), and structured logging (`log_info`, `log_warn`, `log_err`).
- **Tier 1 JIT & CLI**: Native Cranelift JIT support for `Option`/`Result` matching, `Vec` `for-in` loops, and string interpolation; added `korr build --release --native --strip`, `--target <triple>`, `korr test --watch`, and `korr bindgen`.
- **Syntax & snippets**: Highlight `@parallel`, `|>`, new stdlib types (`HttpRequest`, `Child`, `Mutex`, `AtomicInt`), and new builtins; added `parfor`, `comp`, and `http_serve` snippets.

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
