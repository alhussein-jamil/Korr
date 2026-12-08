# Korr v0.4 Hardening & Freeze State

- **Branch:** `master`
- **Baseline commit:** `9895eb8`
- **Current status:** Starting Workstream 1 (Compiler Modularization)

## Milestones
- [x] Baseline audit + `PLAN.md` & `STATE.md` created
- [ ] Workstream 1: Compiler Modularization (`check/` and `emit/`)
- [ ] Workstream 2: Spec, Grammar & Formatter Alignment
- [ ] Workstream 3: Tier 1 vs. Tier 2 Semantic Parity (`parity.rs`)
- [ ] Workstream 4: Soundness, Ownership, Zero `E_RUST` Leaks & Fuzzing
- [ ] Workstream 5: Agent-Grade Diagnostics (`korr check --json` + 1-step `fix` suite)
- [ ] Final DoD Gate & Freeze Verification

## Intentional `JIT_FALLBACK` Boundaries
*(To be audited and finalized in Workstream 3.)*
