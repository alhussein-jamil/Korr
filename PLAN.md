# Generic language and Rust training audit

The earlier v0.4 freeze plan below is historical. The current audit reopens
soundness and parity: the old green suite missed substantive failures.

1. Establish the dirty-tree baseline, preserve local examples, inspect all compiler,
   runtime, CLI, tooling, specification, distribution, and CI surfaces.
2. Reproduce semantic failures, add regression tests, then fix generic inference,
   canonical names, ownership lowering, JIT parity, parser resilience, and HTTP bounds.
3. Add a conservative Rust syntax-tree importer with atomic diagnostics and native
   differential tests. Keep unsupported Rust explicit.
4. Add a streaming, deduplicated, native-verified training corpus tool; measure
   o200k_base and cl100k_base rather than infer token savings from character counts.
5. Update grammar, language card, documentation, and CI around the verified behavior.
6. Run local formatting, clippy, workspace tests, verification, corpus regressions,
   tokenizer benchmarks, and documentation visual inspection. Push only the audit
   branch for the requested GitHub CI; do not merge or publish a release.

Design decision: retain familiar Rust structure and native lowering. Default
ownership may omit `own`; shared/mutable loans stay explicit. Future syntax
changes require measured gains and preserved semantics. Architecture risks and
remaining work are documented in `docs/audit.md`.

---

# Korr v0.4 Hardening & Freeze Plan

## Objective
Harden and freeze Korr (`.kr`) v0.4 for soundness, Tier 1/Tier 2 semantic parity, diagnostic precision, and compiler maintainability. No new flashy syntax or feature creep; focus strictly on compiler architecture, spec/formatter alignment, parity, soundness, and agent-grade JSON diagnostics.

## Baseline Audit (2026-12-08, HEAD `9895eb8`)
- `crates/korr-compiler/src/check.rs`: 8,834 lines
- `crates/korr-compiler/src/emit.rs`: 5,332 lines
- `crates/korr-compiler/src/jit.rs`: 3,120 lines
- `crates/korr-compiler/src/parse.rs`: 3,066 lines
- `crates/korr-compiler/src/ide.rs`: 4,541 lines
- `crates/korr-cli/src/main.rs`: 4,095 lines
- Verification gate: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `./scripts/verify.sh` (Tier 1 `korr test examples/e2e` < 200 ms).

## Workstreams (Executed Strictly in Order)

### Workstream 1: Compiler Modularization (Zero Behavior Change)
- Split `crates/korr-compiler/src/check.rs` into `crates/korr-compiler/src/check/`:
  - `mod.rs` — public entry points (`check`, `check_project`, `check_with_deps`, `Checked`, `Checker` struct & orchestration)
  - `ty.rs` — `Ty`, type formatting, unification, substitution, display/copy/clone/error-union helpers
  - `index.rs` — symbol tables, struct/enum/trait/impl/function/module indexing and signature checking
  - `resolve.rs` — name/path/method/builtin resolution, static constructors, typo suggestions
  - `expr.rs` — expression typechecking, calls, operators, `[T; N]` elementwise ops, closures, comprehensions, struct updates
  - `stmt.rs` — statement/block/control-flow/pattern/match checking, `defer`, `@parallel`, loops
  - `facts.rs` — ownership/mode (`r`/`w`/`own`) checking, move/alias tracking, `Checked` metadata tables
- Split `crates/korr-compiler/src/emit.rs` into `crates/korr-compiler/src/emit/`:
  - `mod.rs` — public entry points (`emit`, `emit_project`, `Out` writer, source-map markers)
  - `runtime.rs` — `PRELUDE` runtime shims and panic hook template
  - `items.rs` — structs, enums, traits, impls, error union enums, functions, statics, consts, modules, implicit `Display`
  - `stmt.rs` — statements, blocks, control flow, `for`/`@parallel`, `while`, `loop`, `defer`, `match`
  - `expr.rs` — expressions, calls, methods, binary/unary precedence, `[T; N]` ops, comprehensions, struct updates, string interpolation
- Exit gate: identical public API, zero behavioral diff, full gate green (`fmt`, `clippy -D warnings`, `cargo test --workspace`, `./scripts/verify.sh`).

### Workstream 2: Spec, Grammar & Formatter Alignment (Freeze Language)
- Audit `spec/korr.ebnf`, `SPEC` in `crates/korr-cli/src/main.rs`, `lex.rs`, and `parse.rs` for every mismatch; fix discrepancies and prune/document any ambiguity.
- Verify `korr fmt` is 100% idempotent (`fmt(fmt(x)) == fmt(x)`) and semantics-preserving across every `.kr` file in `examples/` (excluding untracked local scratch) and `crates/korr-compiler/tests/fixtures/`.
- Add an automated test (`crates/korr-cli/tests/` or `crates/korr-compiler/tests/`) and `./scripts/verify.sh` check that fails if any tracked fixture or example fails `korr fmt --check` or idempotency.

### Workstream 3: Tier 1 (Cranelift JIT) vs. Tier 2 (Rust/LLVM) Semantic Parity
- Audit every `JIT_FALLBACK` site in `crates/korr-compiler/src/jit.rs` and expand native Cranelift JIT coverage for core constructs where clean and bounded (without bloating `jit.rs`).
- Build differential parity test suite `crates/korr-compiler/tests/parity.rs` executing identical Korr programs through both Tier 1 (Cranelift JIT) and Tier 2 (`korr build --release` native binary), asserting identical stdout, exit codes, and runtime trap behavior (division by zero, out-of-bounds indexing, `assert`/`assert_eq` failures).
- Keep `korr test examples/e2e` well under the 200 ms CI gate.

**Progress:** Differential coverage now checks stdout and exit-code parity for a shared loop program, plus division-by-zero and vector-bounds traps. JIT vector get/set indexing now reports bounds traps rather than silently accepting runtime-helper zero/default behavior. JIT bounds traps use the same process exit code as native runtime panics; ordinary assertion failures retain their existing status. Intentional JIT fallback boundaries are recorded in `STATE.md`.

### Workstream 4: Soundness, Ownership (`r`/`w`/`own`) & Edge-Case Hardening
- Write TDD regression tests (`crates/korr-compiler/tests/soundness_hardening.rs`) covering:
  - Ownership & borrowing: aliasing `w` + `r`, use-after-move (`own`), partial moves, `defer` with `return`/`?`, `move` closures.
  - Type system: generic structs/enums + trait bounds + `T!(E1|E2)` error union lifting + `?` + `??` + `|>`.
  - Zero `E_RUST` leaks: programs passing `korr check` MUST compile cleanly in Tier 2 (`cargo build --release`) without triggering `E_RUST`. Fix every leak found.
- Expand `crates/korr-compiler/tests/fuzz_stress.rs` to fuzz parser + checker + formatter on malformed/deeply nested inputs with zero panics.

**Progress:** Added parser/checker/formatter panic fuzz coverage and native compile/run regressions for partial moves, move closures, `defer` across `?`, and a combined generic struct/enum + trait-bound + error-union + coalesce + pipe pipeline. These tests exposed and fixed generic type inference being discarded for struct literals/updates and enum variant constructors.

### Workstream 5: Agent-Grade Diagnostics (`korr check --json`)
- Audit all diagnostic codes (`E_PARSE`, `E_TYPE`, `E_MODE`, `E_UNDEF`, `E_RUST`) for exact 1-based `line`, `col`, `file`, concise `message`, and unambiguous `fix` hints.
- Add automated test suite verifying that programmatically applying the suggested `fix` on common mistakes (typos, missing `mut`, wrong `r`/`w` mode, Rust-isms like `->` or `&x` at call sites, `let x: T = ...`, `def`/`var`/`function`) resolves the error in 1 step.

**Progress:** `korr check --json` now includes the source file path for entry and imported-module diagnostics. CLI regressions check 1-based positions and one-step correction for typos, missing `mut`, wrong `own`/`r` mode, `->`, call-site `&`, Rust-style type annotations, `var`, `def`, and `function`. E_RUST mapping now reports Korr source locations when breadcrumbs exist and generated Rust coordinates otherwise, without fabricating a column when rustc omits one. Diagnostic workstream gates pass.

### Final Definition of Done
- `cargo fmt --all -- --check` passes.
- `cargo clippy --workspace --all-targets -- -D warnings` passes.
- `cargo test --workspace` passes 100%.
- `./scripts/verify.sh` passes end-to-end with Tier 1 < 200 ms.
- `STATE.md` records frozen v0.4 status and all intentional `JIT_FALLBACK` boundaries.
