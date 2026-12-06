# State

Updated: 2026-12-06

## Now

- Phase: **All phases (1–4) + End-to-End gate GREEN.**
- Branch: `master`.
- Last green script: `scripts/verify_e2e.sh` (`verify_e2e PASS`).
- Icon: `editors/install.sh` installs `korr.korr` into Cursor/Grok Build and VS Code and selects the `korr-seti` icon theme. Reload the window to see `.kr` icons.

## Machine

- GPU: NVIDIA GeForce RTX 3070 Ti Laptop, 8192 MiB.
- Tokenizer: `/mnt/Storage/Projects/local-llm/qwen4-uncensored-bf16/tiktoken.model`.
- Inference GGUF: `/home/ajvendetta/.local/share/local-llm/models/Qwen4-35B-A3B-Uncensored-i1-Q4_K_M.gguf`.
- llama.cpp: `/home/ajvendetta/.local/share/local-llm/runtime/llama.cpp/build/bin/`.
- Training pivot: Qwen4-35B BF16 tree is 105.84 GiB vs 7842 MiB VRAM (logged in `artifacts/qlora_smoke.json`). Pivoted to `unsloth/Qwen2.5-Coder-7B-Instruct-bnb-4bit` cached on `/mnt/Storage/hf-korr`.

## Measured Gates

- **Phase 1 (`scripts/verify_phase1.sh`):** PASS — median **38.8%** Qwen4 tiktoken reduction across 18 pairs (`min 21.1%`).
- **Phase 2 (`scripts/verify_phase2.sh`):** PASS — 25/25 compiler + 4/4 transpiler tests, Tier 1 Cranelift JIT `korr test` **5 ms** on `examples/e2e`, Tier 2 release binary prints `21`.
- **Phase 3 (`scripts/verify_phase3.sh`):** PASS — deterministic `syn` pipeline (`206` train, `38` heldout, byte-stable, all 85 unique programs pass Tier 1).
- **Phase 4 (`scripts/verify_phase4.sh`):** PASS — 10-step smoke (`5948 MiB` peak VRAM, `6.48s`), 2-epoch attention-only QLoRA (`225` Tier-1-verified SFT rows, loss `0.2731 -> 0.0554`, `6528 MiB` peak VRAM, `220s`), exported PEFT adapter (`artifacts/adapter-peft`, 39 MB) + GGUF LoRA (`artifacts/korr-lora.gguf`, 20.2 MB, 224 tensors).
- **End-to-End (`scripts/verify_e2e.sh`):** PASS on unseen held-out prompt `box_volume`:
  1. Zero-shot valid Korr + `@test` (`initial_zero_shot_ok: true`).
  2. Qwen4 tiktoken: **115 vs 182 Rust tokens (36.8% reduction, <= 65% gate)**.
  3. Tier 1 Cranelift JIT `korr test`: **1.8 ms** (`< 200 ms` gate).
  4. Tier 2 `korr build --release` native binary stdout: `"48"` (exact match).
  5. Fault-injection repair loop (`r int -> r bool` -> Tier 1 JSON -> model fix -> Tier 1 PASS in **1.6 ms** + Tier 2 stdout `"48"`).

## Decisions

- Closed dialect listed in `AGENTS.md`. No traits, async, macros, or lifetimes.
- Token gate uses reference tiktoken, not `tokenizer-compat`.
- Hugging Face cache and training artifacts go on `/mnt/Storage` (and local `artifacts/` gitignored).
- Tier 1 does not JIT third-party crate calls.
- Attention-only QLoRA (`q_proj`, `k_proj`, `v_proj`, `o_proj`, `r=16`) without `prepare_model_for_kbit_training` fp32 upcast of `embed_tokens`/`lm_head` fits cleanly in 6.5 GiB on RTX 3070 Ti.
