# Korr v0.4 Hardening & Freeze State

- **Branch:** `master`
- **Prior committed checkpoint:** `4da4534`
- **Language status:** v0.4 hardening in progress; not yet frozen.
- **Current work:** Workstream 4 next.

## Milestones
- [x] Baseline audit + `PLAN.md` & `STATE.md` created (`d03a520`)
- [x] Workstream 1: Compiler Modularization (`check/` split `67efdf8`; `emit/` split `54cd053`)
- [x] Workstream 2: Spec, Grammar & Formatter Alignment (`fmt_alignment.rs` + `verify.sh` gate, `4da4534`)
- [x] Workstream 3: Tier 1 vs. Tier 2 parity (JIT vector bounds fix + compiler and CLI parity suites)
- [ ] Workstream 4: Soundness, Ownership, Zero `E_RUST` Leaks & Fuzzing
- [ ] Workstream 5: Agent-Grade Diagnostics (`korr check --json` + 1-step `fix` suite)
- [ ] Final DoD Gate & Freeze Verification

## Workstream 3 Results
- `crates/korr-compiler/tests/parity.rs` covers JIT vector read (positive and negative OOB) and write bounds traps.
- `crates/korr-cli/tests/parity.rs` executes identical source through `korr test` and `korr build --release`, comparing successful stdout/exit status and trap status/diagnostic class for division by zero and vector bounds.
- JIT vector index reads and writes now explicitly check length; out-of-bounds accesses set the runtime-trap state.
- `korr test` returns exit code 101 for JIT runtime bounds traps, matching native panic exit status. Regular assertion failures retain their prior test-failure status.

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
