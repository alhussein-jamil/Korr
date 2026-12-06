#!/usr/bin/env python3
"""Phase 4 QLoRA 10-step smoke test & VRAM/RAM profiler (attention-only LoRA)."""

from __future__ import annotations

import glob
import json
import os
import pathlib
import resource
import sys
import time

os.environ.setdefault("HF_HOME", "/mnt/Storage/hf-korr")
os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")
os.environ.setdefault("PYTORCH_CUDA_ALLOC_CONF", "expandable_segments:True")

import torch
from peft import LoraConfig, get_peft_model
from transformers import AutoModelForCausalLM, AutoTokenizer, BitsAndBytesConfig

ROOT = pathlib.Path(__file__).resolve().parents[1]
QWEN4_DIR = pathlib.Path("/mnt/Storage/Projects/local-llm/qwen4-uncensored-bf16")
PIVOT_MODEL = "unsloth/Qwen2.5-Coder-7B-Instruct-bnb-4bit"
SFT_PATH = ROOT / "artifacts" / "sft_train.jsonl"
OUT_JSON = ROOT / "artifacts" / "qlora_smoke.json"


def qwen4_profile() -> dict:
    shards = sorted(QWEN4_DIR.glob("*.safetensors"))
    total_bytes = sum(p.stat().st_size for p in shards)
    vram_total_mib = torch.cuda.get_device_properties(0).total_memory // (1024 * 1024) if torch.cuda.is_available() else 0
    return {
        "path": str(QWEN4_DIR),
        "shard_count": len(shards),
        "bf16_gib": round(total_bytes / (1024**3), 2),
        "gpu_vram_mib": vram_total_mib,
        "decision": "skip_full_load_oom",
        "reason": f"BF16 tree is {total_bytes / (1024**3):.1f} GiB vs {vram_total_mib} MiB VRAM; pivoted to {PIVOT_MODEL}",
    }


def resolve_local_snapshot(repo_id: str) -> str:
    slug = "models--" + repo_id.replace("/", "--")
    snaps = sorted(glob.glob(f"/mnt/Storage/hf-korr/hub/{slug}/snapshots/*"))
    return snaps[-1] if snaps else repo_id


def main() -> None:
    if not torch.cuda.is_available():
        sys.exit("CUDA not available")
    if not SFT_PATH.is_file():
        sys.exit(f"missing {SFT_PATH}; run scripts/build_sft_data.py first")

    free_b, total_b = torch.cuda.mem_get_info()
    free_mib = free_b // (1024 * 1024)
    total_mib = total_b // (1024 * 1024)
    profile: dict = {
        "gpu_name": torch.cuda.get_device_name(0),
        "vram_total_mib": total_mib,
        "vram_free_before_mib": free_mib,
        "qwen4_check": qwen4_profile(),
        "pivot_model": PIVOT_MODEL,
        "steps": 10,
    }
    if free_mib < 5000:
        profile["status"] = "blocked_vram"
        profile["error"] = f"only {free_mib} MiB free VRAM (need >= 5000 MiB for 4-bit 7B QLoRA)"
        OUT_JSON.parent.mkdir(parents=True, exist_ok=True)
        OUT_JSON.write_text(json.dumps(profile, indent=2) + "\n")
        sys.exit(profile["error"])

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
    t0 = time.time()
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

    import bitsandbytes as bnb_mod
    opt = bnb_mod.optim.PagedAdamW8bit(model.parameters(), lr=2e-4)

    rows = [json.loads(l) for l in SFT_PATH.read_text().splitlines()[:10]]
    losses: list[float] = []
    torch.cuda.reset_peak_memory_stats()
    step_t0 = time.time()
    for i, row in enumerate(rows):
        text = tok.apply_chat_template(row["messages"], tokenize=False, add_generation_prompt=False)
        enc = tok(text, return_tensors="pt", truncation=True, max_length=512).to("cuda")
        out = model(**enc, labels=enc["input_ids"])
        loss = out.loss
        loss.backward()
        opt.step()
        opt.zero_grad(set_to_none=True)
        losses.append(round(float(loss.item()), 4))
    step_sec = time.time() - step_t0

    peak_vram_mib = torch.cuda.max_memory_allocated() // (1024 * 1024)
    rss_mib = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss // 1024
    profile.update(
        {
            "status": "ok",
            "load_sec": round(time.time() - t0 - step_sec, 2),
            "ten_step_sec": round(step_sec, 2),
            "peak_vram_mib": peak_vram_mib,
            "peak_rss_mib": rss_mib,
            "losses": losses,
        }
    )
    OUT_JSON.parent.mkdir(parents=True, exist_ok=True)
    OUT_JSON.write_text(json.dumps(profile, indent=2) + "\n")
    print(json.dumps(profile, indent=2))


if __name__ == "__main__":
    main()
