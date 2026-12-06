# State

Updated: 2026-12-06

## Now

- Phase: 1 green. Phase 2 not started.
- Branch: master.
- Last green script: `scripts/verify_phase1.sh` (median 38.8%, 18 pairs, base vocab 248044).

## Machine

- GPU: NVIDIA GeForce RTX 3070 Ti Laptop, 8192 MiB.
- Tokenizer: `/mnt/Storage/Projects/local-llm/qwen4-uncensored-bf16/tiktoken.model`.
- Inference GGUF: `/home/ajvendetta/.local/share/local-llm/models/Qwen4-35B-A3B-Uncensored-i1-Q4_K_M.gguf`.
- llama.cpp: `/home/ajvendetta/.local/share/local-llm/runtime/llama.cpp/build/bin/`.
- Training pivot: not run. Qwen4-35B QLoRA is expected to OOM on 8 GB. Do not treat that as a finished adapter.

## Next

Phase 2: failing compiler tests, then parser, checker, Rust emit, Cranelift JIT, CLI. `scripts/verify_phase2.sh`.

## Phase 1

- Grammar: `spec/korr.ebnf` (offside, modes `r`/`w`/`own`, `T!E`, `@test`).
- Types `int long uint ulong float` are one Qwen4 token; they lower to `i32 i64 u32 u64 f64`.
- Median reduction 38.8%. Minimum pair 21.1% (`own` generics versus bare Rust by-value).

## Decisions

- Closed dialect listed in `AGENTS.md`. No traits, async, macros, or lifetimes.
- Token gate uses reference tiktoken, not `tokenizer-compat`.
- Hugging Face cache and training artifacts go on `/mnt/Storage`.
- Tier 1 does not JIT third-party crate calls.
