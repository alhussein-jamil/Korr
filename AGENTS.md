# Korr agent resume

Korr (`.kr`) is a closed Rust-derived language. Two compilers: Tier 1 Cranelift JIT (`korr check` / `korr test`) and Tier 2 Rust emit compiled by `cargo build --release`. A `syn` transpiler builds training rows. A local QLoRA adapter is wired into llama.cpp.

Read `STATE.md` for the last green phase. Read `PLAN.md` for pass/fail gates. Do not edit `.cursor/plans/`.

## Hardware (measured)

- GPU: RTX 3070 Ti Laptop, 8192 MiB. Not an RTX 3080.
- RAM 61 GiB. Root ~95 GiB free. `/mnt/Storage` ~130 GiB free. Put Hugging Face caches and training outputs on `/mnt/Storage`.
- Rust: `rustup` may have no default. Set `rustup default stable` before cargo. Pin `cranelift-jit` to a release whose MSRV that compiler satisfies. Read that crate’s `jit-minimal.rs` before calling it. There is no `JITModule::new_function`.
- Qwen4 tokenizer: `/mnt/Storage/Projects/local-llm/qwen4-uncensored-bf16/tiktoken.model` and `tokenization_qwen4.py`. Token gates use this tiktoken BPE (`pat_str` in that file), not `tokenizer-compat/`.
- Qwen4 GGUF inference: `~/.local/share/local-llm/models/` and `models.ini`. Binaries: `~/.local/share/local-llm/runtime/llama.cpp/build/bin/llama-cli` and `llama-server`.
- Qwen4 BF16 tree is 106 GB. Do not load it raw on this GPU. Phase 4 logs a capped smoke, then pivots to the largest Qwen coder that finishes 10 QLoRA steps.

## Language boundary

In: `fn`, `let`, `if`/`else`, `loop`/`while`, `return`, `struct`, `enum`, `match`, `mod`/`use`, inherent `impl`, generics (monomorphized), modes `r` `w` `own`, `T!E`, `?`, `@test`, `bool` `i32` `i64` `u32` `u64` `f64`, `String` and `Vec` via `korr-rt`, `extern "C"`, `korr.toml` deps lowered into `Cargo.toml`.

Out: traits, trait objects, HRTB, async, macros, lifetime syntax. Transpiler and parser reject these.

Tier 1 typechecks extern-crate calls and does not JIT them. End-to-end fixtures use only the runtime.

## Layout

- `spec/korr.ebnf` normative grammar
- `crates/korr-compiler` parse, check, JSON diagnostics, Rust emit, Cranelift
- `crates/korr-rt` C ABI runtime linked into the JIT
- `crates/korr-cli` `korr check|test|build`
- `crates/korr-transpile` Rust subset to Korr (`syn` 2)
- `tests/token_pairs/` paired `.kr` / `.rs`
- `examples/e2e/` speed and native gate
- `scripts/verify_phase*.sh`, `scripts/verify_e2e.sh`

## Verify

Run the phase script. Do not accept a milestone from an ad-hoc shell chain.

```sh
scripts/verify_phase1.sh
scripts/verify_phase2.sh
scripts/verify_phase3.sh
scripts/verify_phase4.sh
scripts/verify_e2e.sh
```

Phase 1 passes only if the reference tiktoken encoder reports median reduction >= 35% versus the Rust twin.

## Rules

- Failing tests first. Do not edit tests to match a weaker implementation.
- Do not guess crate APIs or Unsloth flags. Read installed source or current docs, then code.
- After a green script: update `STATE.md`, then one commit for that milestone.
- Drop work that does not move token count, `korr test` time, or train loss.
- Training venv is `ml/.venv` via `uv`. Do not `pip install` into system Python 3.14.
