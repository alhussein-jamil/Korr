# State

Updated: 2026-12-06

## Now

- Phase: 3 green. Language surface extended (`for`, `break`, `continue`, `xs[i]`). Editor icon installed. Phase 4 training not started.
- Branch: master.
- Last green script: `scripts/verify_phase3.sh`. Compiler suite 25 tests green after the surface extension.
- Icon: `editors/install.sh` installs `korr.korr` into Cursor/Grok Build and VS Code and selects the `korr-seti` icon theme. Reload the window to see `.kr` icons.

## Machine

- GPU: NVIDIA GeForce RTX 3070 Ti Laptop, 8192 MiB.
- Tokenizer: `/mnt/Storage/Projects/local-llm/qwen4-uncensored-bf16/tiktoken.model`.
- Inference GGUF: `/home/ajvendetta/.local/share/local-llm/models/Qwen4-35B-A3B-Uncensored-i1-Q4_K_M.gguf`.
- llama.cpp: `/home/ajvendetta/.local/share/local-llm/runtime/llama.cpp/build/bin/`.
- Training pivot: not run. Qwen4-35B QLoRA is expected to OOM on 8 GB. Do not treat that as a finished adapter.

## Next

Phase 4 is not started. Qwen4 full load stays skipped (shard bytes vs 8 GB). Training waits until asked.

## Phase 1

- Grammar: `spec/korr.ebnf` (offside, modes `r`/`w`/`own`, `T!E`, `@test`).
- Types `int long uint ulong float` are one Qwen4 token; they lower to `i32 i64 u32 u64 f64`.
- Tier 1 `korr test` on `examples/e2e` is 4ms in release. Tier 2 binary prints `21`.

## Decisions

- Closed dialect listed in `AGENTS.md`. No traits, async, macros, or lifetimes.
- Token gate uses reference tiktoken, not `tokenizer-compat`.
- Hugging Face cache and training artifacts go on `/mnt/Storage`.
- Tier 1 does not JIT third-party crate calls.
