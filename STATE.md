# Korr v0.4 Hardening & Freeze State

- **Branch:** `master`
- **Baseline commit:** `9895eb8`
- **Current status:** Workstream 2 complete (`./scripts/verify.sh` PASS, Tier 1: 7 ms). Waiting on Workstream 3 (`parity.rs`).

## Milestones
- [x] Baseline audit + `PLAN.md` & `STATE.md` created (`d03a520`)
- [x] Workstream 1: Compiler Modularization (`check/` 9 modules `67efdf8`, `emit/` 5 modules `54cd053`)
- [x] Workstream 2: Spec, Grammar & Formatter Alignment (`fmt_alignment.rs` + `verify.sh` fmt gate)
- [ ] Workstream 3: Tier 1 vs. Tier 2 Semantic Parity (`parity.rs`)
- [ ] Workstream 4: Soundness, Ownership, Zero `E_RUST` Leaks & Fuzzing
- [ ] Workstream 5: Agent-Grade Diagnostics (`korr check --json` + 1-step `fix` suite)
- [ ] Final DoD Gate & Freeze Verification

## Intentional `JIT_FALLBACK` Boundaries
*(To be audited and finalized in Workstream 3.)*
