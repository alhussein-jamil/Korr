# State

Updated: 2026-12-06

## Now

- Phase: 0 docs. Not green yet.
- Branch: none until `git init`.
- Last green script: none.

## Machine

- GPU: NVIDIA GeForce RTX 3070 Ti Laptop, 8192 MiB.
- Tokenizer: `/mnt/Storage/Projects/local-llm/qwen4-uncensored-bf16/tiktoken.model`.
- Inference GGUF: `/home/ajvendetta/.local/share/local-llm/models/Qwen4-35B-A3B-Uncensored-i1-Q4_K_M.gguf`.
- llama.cpp: `/home/ajvendetta/.local/share/local-llm/runtime/llama.cpp/build/bin/`.
- Training pivot: not run. Qwen4-35B QLoRA is expected to OOM on 8 GB. Do not treat that as a finished adapter.

## Next

1. Commit these docs.
2. Phase 1: measure candidate spellings with the reference tiktoken encoder, lock `spec/korr.ebnf` only after median reduction >= 35%, run `scripts/verify_phase1.sh`.

## Decisions

- Closed dialect listed in `AGENTS.md`. No traits, async, macros, or lifetimes.
- Token gate uses reference tiktoken, not `tokenizer-compat`.
- Hugging Face cache and training artifacts go on `/mnt/Storage`.
- Tier 1 does not JIT third-party crate calls.
