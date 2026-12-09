# Korr Audit State

- **Prior v0.4 freeze:** historical; this audit reopened soundness and parity after finding gaps in the earlier suite.
- **Current branch:** `feature/generic-rust-training`
- **Current work:** implementation and local verification complete; GitHub CI not yet run.
- **Audit:** [`docs/audit.md`](docs/audit.md)

## Current Audit Results

- Added a conservative Rust AST importer and native-verified training corpus pipeline. Unsupported constructs fail closed.
- Added regression coverage for generic rigidity, scoped names, ownership lowering, JIT parity, parser limits, HTTP bounds, LSP Unicode positions, and importer behavior.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `./scripts/verify.sh` pass. Tier 1 e2e: 5 ms.
- Training pipeline regressions pass; all 10 checked-in Rust corpus files pass native differential verification. Measured source token reduction: 16.5% (`o200k_base`) and 16.45% (`cl100k_base`). This small regression corpus is not representative.
- GitHub billing API returned 404; repository is public. Hosted CI result remains pending.

## Historical v0.4 Freeze

The following records the earlier freeze and its boundaries; it is not a claim that the current audit has proven complete soundness.

## Milestones
- [x] Baseline audit + `PLAN.md` & `STATE.md` created (`d03a520`)
- [x] Workstream 1: Compiler Modularization (`check/` split `67efdf8`; `emit/` split `54cd053`)
- [x] Workstream 2: Spec, Grammar & Formatter Alignment (`fmt_alignment.rs` + `verify.sh` gate, `4da4534`)
- [x] Workstream 3: Tier 1 vs. Tier 2 parity (JIT vector bounds fix + compiler and CLI parity suites)
- [x] Workstream 4: Soundness, Ownership, Zero `E_RUST` Leaks & Fuzzing
- [x] Workstream 5: Agent-Grade Diagnostics (`korr check --json` + 1-step `fix` suite)
- [x] Final DoD Gate & Freeze Verification

## Workstream 3 Results
- `crates/korr-compiler/tests/parity.rs` covers JIT vector read (positive and negative OOB) and write bounds traps.
- `crates/korr-cli/tests/parity.rs` executes identical source through `korr test` and `korr build --release`, comparing successful stdout/exit status and trap status/diagnostic class for division by zero and vector bounds.
- JIT vector index reads and writes now explicitly check length; out-of-bounds accesses set the runtime-trap state.
- `korr test` returns exit code 101 for JIT runtime bounds traps, matching native panic exit status. Regular assertion failures retain their prior test-failure status.

## Workstream 4 Results
- `soundness_hardening.rs` compiles emitted Rust and executes focused partial-move, move-closure, `defer`/`?`, generic-struct/enum, trait-bound, error-union, `??`, and `|>` cases.
- Generic struct literal/update inference and generic enum payload inference now retain concrete type arguments; this fixes false trait-bound diagnostics and generated type mismatches.
- `fuzz_stress.rs` now sends all malformed and deeply nested generated inputs through formatter idempotent invocation under panic capture.
- Workstream 4 focused tests pass.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `./scripts/verify.sh` pass. Verify reports Tier 1 e2e at 5 ms.

## Workstream 5 Progress
- CLI JSON diagnostics now include the resolved file path while retaining line, column, message, and optional fix fields.
- Regression coverage exercises entry/module file attribution, 1-based positions, and one-step fixes for typo, `mut`, `own`/`r`, Rust `->`, `&`, type-colon, `var`, `def`, and `function` syntax.
- `E_RUST` diagnostics now retain mapped Korr locations where markers exist; otherwise they report generated Rust file/coordinates, omitting unavailable columns.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `./scripts/verify.sh` pass. Verify reports Tier 1 e2e at 7 ms.
- Diagnostic milestone passed all required gates; the v0.4 language freeze is complete with the fallback boundaries below documented.

## Intentional `JIT_FALLBACK` Boundaries
- Trait declarations/implementations, trait calls, dynamic trait boxes, trait-bounded generics, error-union lifting/wrapping, and generic signatures containing error unions.
- `unsafe` and `select` statements, parallel range loops, and `for-in` patterns/iterables outside the supported `Vec` + bind/wildcard subset.
- Tuple/or/range/struct match patterns; variant patterns with more than one field; compound assignment on fixed arrays.
- Closure/tuple/map/coalesce/let/range/list-comprehension expressions and `if` expressions.
- Unsupported runtime types: unions, tuples, iterators, closures/function values, byte, JSON, dynamic values, pointers, inference-only types, plus runtime/network/concurrency handles.
- Host-heavy stdlib calls not explicitly lowered by the JIT. HashMap support remains limited to the key/value combinations recognized by `supported_map`; generic functions without trait bounds are monomorphized.

## Verification
- Baseline `./scripts/verify.sh` passed after Workstreams 1–2; Tier 1 `examples/e2e`: 15 ms.
- Workstream 3: formatting, clippy, workspace tests, and `./scripts/verify.sh` all pass; final Tier 1 `examples/e2e`: 8 ms.
- Final: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `./scripts/verify.sh` pass. Tier 1 `examples/e2e`: 7 ms (<200 ms).
