#!/usr/bin/env python3
"""Phase 4 full QLoRA fine-tuning (attention-only LoRA) + GGUF LoRA export."""

from __future__ import annotations

import glob
import json
import math
import os
import pathlib
import random
import subprocess
import sys
import time

os.environ.setdefault("HF_HOME", "/mnt/Storage/hf-korr")
os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")
os.environ.setdefault("PYTORCH_CUDA_ALLOC_CONF", "expandable_segments:True")

import bitsandbytes as bnb_mod
import torch
from peft import LoraConfig, get_peft_model
from transformers import AutoModelForCausalLM, AutoTokenizer, BitsAndBytesConfig

ROOT = pathlib.Path(__file__).resolve().parents[1]
PIVOT_MODEL = "unsloth/Qwen2.5-Coder-7B-Instruct-bnb-4bit"
SFT_PATH = ROOT / "artifacts" / "sft_train.jsonl"
ADAPTER_DIR = ROOT / "artifacts" / "adapter-peft"
GGUF_OUT = ROOT / "artifacts" / "korr-lora.gguf"
LOG_OUT = ROOT / "artifacts" / "qlora_train.json"
CONVERT_LORA = pathlib.Path.home() / ".local/share/local-llm/runtime/llama.cpp/convert_lora_to_gguf.py"


def resolve_local_snapshot(repo_id: str) -> str:
    slug = "models--" + repo_id.replace("/", "--")
    snaps = sorted(glob.glob(f"/mnt/Storage/hf-korr/hub/{slug}/snapshots/*"))
    return snaps[-1] if snaps else repo_id


def mask_prompt_labels(tok, messages: list[dict], max_len: int = 512) -> tuple[torch.Tensor, torch.Tensor]:
    """Compute input_ids and labels masking system+user tokens with -100 so loss is on Korr assistant output only."""
    full_text = tok.apply_chat_template(messages, tokenize=False, add_generation_prompt=False)
    prompt_text = tok.apply_chat_template(messages[:-1], tokenize=False, add_generation_prompt=True)
    full_ids = tok(full_text, truncation=True, max_length=max_len, add_special_tokens=False)["input_ids"]
    prompt_len = len(tok(prompt_text, truncation=True, max_length=max_len, add_special_tokens=False)["input_ids"])
    labels = [-100] * min(prompt_len, len(full_ids)) + full_ids[prompt_len:]
    return (
        torch.tensor([full_ids], dtype=torch.long, device="cuda"),
        torch.tensor([labels], dtype=torch.long, device="cuda"),
    )


def main() -> None:
    epochs = int(os.environ.get("KORR_EPOCHS", "3"))
    grad_accum = int(os.environ.get("KORR_GRAD_ACCUM", "4"))
    lr = float(os.environ.get("KORR_LR", "2e-4"))
    seed = 42
    random.seed(seed)
    torch.manual_seed(seed)

    if not torch.cuda.is_available():
        sys.exit("CUDA not available")
    free_mib = torch.cuda.mem_get_info()[0] // (1024 * 1024)
    if free_mib < 5000:
        sys.exit(f"only {free_mib} MiB free VRAM (need >= 5000 MiB)")

    model_src = resolve_local_snapshot(PIVOT_MODEL)
    tok = AutoTokenizer.from_pretrained(model_src, local_files_only=os.path.isdir(model_src))
    if tok.pad_token is None:
        tok.pad_token = tok.eos_token

    bnb = BitsAndBytesConfig(
        load_in_4bit=True,
        bnb_4bit_quant_type="nf4",
        bnb_4bit_compute_dtype=torch.bfloat16 if torch.cuda.is_bf16_supported() else torch.float16,
        bnb_4bit_use_double_quant=True,
    )
    model = AutoModelForCausalLM.from_pretrained(
        model_src,
        quantization_config=bnb,
        device_map={"": 0},
        local_files_only=os.path.isdir(model_src),
    )
    model.config.use_cache = False
    model.gradient_checkpointing_enable(gradient_checkpointing_kwargs={"use_reentrant": False})
    model.enable_input_require_grads()
    lora = LoraConfig(
        r=16,
        lora_alpha=16,
        lora_dropout=0.0,
        bias="none",
        task_type="CAUSAL_LM",
        target_modules=["q_proj", "k_proj", "v_proj", "o_proj"],
    )
    model = get_peft_model(model, lora)
    model.train()

    rows = [json.loads(l) for l in SFT_PATH.read_text().splitlines()]
    total_opt_steps = max(1, (len(rows) * epochs) // grad_accum)
    opt = bnb_mod.optim.PagedAdamW8bit(model.parameters(), lr=lr)

    torch.cuda.reset_peak_memory_stats()
    t0 = time.time()
    step = 0
    opt_step = 0
    epoch_losses: list[float] = []
    for ep in range(epochs):
        random.shuffle(rows)
        running = 0.0
        for row in rows:
            input_ids, labels = mask_prompt_labels(tok, row["messages"])
            if (labels != -100).sum().item() == 0:
                continue
            out = model(input_ids=input_ids, labels=labels)
            loss = out.loss / grad_accum
            loss.backward()
            running += float(out.loss.item())
            step += 1
            if step % grad_accum == 0:
                # Cosine decay
                prog = opt_step / max(1, total_opt_steps)
                cur_lr = lr * 0.5 * (1.0 + math.cos(math.pi * min(1.0, prog)))
                for pg in opt.param_groups:
                    pg["lr"] = max(cur_lr, 1e-5)
                torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
                opt.step()
                opt.zero_grad(set_to_none=True)
                opt_step += 1
        avg = round(running / max(1, len(rows)), 4)
        epoch_losses.append(avg)
        print(f"epoch {ep + 1}/{epochs} avg_loss={avg} elapsed={time.time() - t0:.1f}s", flush=True)

    ADAPTER_DIR.mkdir(parents=True, exist_ok=True)
    model.save_pretrained(str(ADAPTER_DIR))
    tok.save_pretrained(str(ADAPTER_DIR))
    peak_vram_mib = torch.cuda.max_memory_allocated() // (1024 * 1024)

    gguf_ok = False
    gguf_err = ""
    if CONVERT_LORA.is_file():
        import shutil
        import tempfile

        with tempfile.TemporaryDirectory() as td:
            base = pathlib.Path(td)
            cfg = json.loads((pathlib.Path(model_src) / "config.json").read_text())
            cfg.pop("quantization_config", None)
            (base / "config.json").write_text(json.dumps(cfg, indent=2))
            for fn in ("tokenizer.json", "tokenizer_config.json", "vocab.json", "merges.txt", "added_tokens.json", "special_tokens_map.json"):
                src_f = pathlib.Path(model_src) / fn
                if src_f.is_file():
                    shutil.copy2(src_f, base / fn)
            res = subprocess.run(
                [
                    sys.executable,
                    str(CONVERT_LORA),
                    "--base",
                    str(base),
                    "--outfile",
                    str(GGUF_OUT),
                    "--outtype",
                    "f16",
                    str(ADAPTER_DIR),
                ],
                capture_output=True,
                text=True,
            )
            gguf_ok = res.returncode == 0 and GGUF_OUT.is_file()
            if not gguf_ok:
                gguf_err = (res.stdout + "\n" + res.stderr)[-500:]

    summary = {
        "status": "ok",
        "model": PIVOT_MODEL,
        "rows": len(rows),
        "epochs": epochs,
        "opt_steps": opt_step,
        "epoch_losses": epoch_losses,
        "train_sec": round(time.time() - t0, 2),
        "peak_vram_mib": peak_vram_mib,
        "adapter_dir": str(ADAPTER_DIR),
        "gguf_out": str(GGUF_OUT) if gguf_ok else None,
        "gguf_err": gguf_err,
    }
    LOG_OUT.write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
