# Korr plan

Pass/fail gates for a fresh session. Narrative lives in the approved plan; this file is the checklist.

## Phase 1

- `spec/korr.ebnf` matches the compiler.
- `scripts/verify_phase1.sh` encodes `tests/token_pairs/` with `/mnt/Storage/Projects/local-llm/qwen4-uncensored-bf16/tiktoken.model` using the `pat_str` from `tokenization_qwen4.py`.
- Fail if that file is not the encoder, or if median `(rust - korr) / rust` is under 0.35.

## Phase 2

Workspace crates: `korr-compiler`, `korr-rt`, `korr-cli`.

Tier 1: parse, types, explicit modes, JSON diagnostics, Cranelift JIT of monomorphized functions, `@test` in-process via `korr-rt`.

Tier 2: deterministic Rust + `Cargo.toml`, then `cargo build --release`. `extern "C"` and `korr.toml` dependencies included. Third-party calls are typechecked and not JIT-executed.

`scripts/verify_phase2.sh` runs workspace tests, release `korr test`, and `korr build --release` on `examples/e2e/`.

Cranelift entry points to re-read after the version pin: `JITBuilder::new` or `with_isa`, `JITModule::new`, `declare_function`, `define_function`, `finalize_definitions`, `get_finalized_function`.

## Phase 3

`korr-transpile` uses `syn` 2. Unsupported Rust is a reason code, not a guess.

Smoke 100 files, then a pinned MIT/Apache-2.0 crate list. Keep a row only when Korr parses, checks, and Tier 1 passes.

JSONL: prompt to Korr (template from item name and doc comment), Rust to Korr, error JSON to fixed Korr (one injected fault). Held-out split by crate-name hash, fixed seed.

`scripts/verify_phase3.sh` checks byte-stable output and that every training row passes Tier 1. Do not download The Stack.

## Phase 4

`scripts/qlora_smoke.py`: 10 steps, batch 1, attention-only LoRA. Log VRAM/RAM to `artifacts/qlora_smoke.json`.

Do not load the 106 GB BF16 tree if the 4-bit estimate exceeds ~50 GiB RAM. Record shard bytes versus 8192 MiB, then a capped CUDA load so an out-of-memory error is the profile.

Pivot: first Hub id that finishes 10 steps, cache on `/mnt/Storage`. Confirm the id exists before download. Start at `unsloth/Qwen2.5-Coder-7B-Instruct-bnb-4bit`, then a smaller Qwen2.5-Coder 4-bit id. Attention projections only, seq 512, 8-bit paged Adam.

Export GGUF LoRA with `~/.local/share/local-llm/runtime/llama.cpp/convert_lora_to_gguf.py`. `scripts/verify_phase4.sh` requires the smoke log, the adapter file, and one non-empty `.kr` completion.

## End to end

`scripts/verify_e2e.sh` on a held-out prompt:

1. Adapter emits Korr with `@test`.
2. Reference tiktoken count of that Korr is <= 65% of the Tier 2 Rust.
3. Release `korr test` passes in under 200 ms.
4. `korr build --release` stdout matches the expected file.
5. Script injects one mode or type fault, checks Tier 1 JSON, asks the model to repair, then requires Tier 1 pass and Tier 2 run.
