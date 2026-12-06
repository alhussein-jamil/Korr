#!/usr/bin/env python3
"""Generate or repair Korr code using the locally fine-tuned QLoRA adapter."""

from __future__ import annotations

import argparse
import glob
import os
import pathlib
import re
import sys

os.environ.setdefault("HF_HOME", "/mnt/Storage/hf-korr")
os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")

import torch
from peft import PeftModel
from transformers import AutoModelForCausalLM, AutoTokenizer, BitsAndBytesConfig

ROOT = pathlib.Path(__file__).resolve().parents[1]
PIVOT_MODEL = "unsloth/Qwen2.5-Coder-7B-Instruct-bnb-4bit"
ADAPTER_DIR = ROOT / "artifacts" / "adapter-peft"

SYSTEM = (
    "You write Korr (.kr), a compact indentation-based Rust dialect. "
    "Use 2-space blocks (no braces/semicolons), explicit modes (r, w, own) in fn signatures only, "
    "NEVER write & or &mut at call sites (pass variables by name, e.g. bump(c, 3)), "
    "write compact operators with no spaces, no blank lines between items, no space after commas (a+b, x=y, a==b, f(a,b), Box3{w:2,h:3,d:4}), "
    "types int/long/uint/ulong/float/bool/String/Vec<T>, error type T!E with Ok/Err/?, "
    "inline @test functions with assert(...), and print(...) in fn main(). "
    "Output raw Korr code only, no markdown fences."
)


def resolve_local_snapshot(repo_id: str) -> str:
    slug = "models--" + repo_id.replace("/", "--")
    snaps = sorted(glob.glob(f"/mnt/Storage/hf-korr/hub/{slug}/snapshots/*"))
    return snaps[-1] if snaps else repo_id


def strip_fences(text: str) -> str:
    text = text.strip()
    m = re.search(r"```[a-zA-Z]*\n(.*?)```", text, re.S)
    if m:
        return m.group(1).strip() + "\n"
    return text + "\n"


def load_model():
    model_src = resolve_local_snapshot(PIVOT_MODEL)
    tok = AutoTokenizer.from_pretrained(model_src, local_files_only=os.path.isdir(model_src))
    bnb = BitsAndBytesConfig(
        load_in_4bit=True,
        bnb_4bit_quant_type="nf4",
        bnb_4bit_compute_dtype=torch.bfloat16 if torch.cuda.is_bf16_supported() else torch.float16,
        bnb_4bit_use_double_quant=True,
    )
    base = AutoModelForCausalLM.from_pretrained(
        model_src,
        quantization_config=bnb,
        device_map={"": 0},
        local_files_only=os.path.isdir(model_src),
    )
    model = PeftModel.from_pretrained(base, str(ADAPTER_DIR))
    model.eval()
    return tok, model


def generate(tok, model, user_prompt: str, max_new_tokens: int = 384) -> str:
    messages = [
        {"role": "system", "content": SYSTEM},
        {"role": "user", "content": user_prompt},
    ]
    prompt = tok.apply_chat_template(messages, tokenize=False, add_generation_prompt=True)
    enc = tok(prompt, return_tensors="pt").to("cuda")
    with torch.no_grad():
        out = model.generate(
            **enc,
            max_new_tokens=max_new_tokens,
            do_sample=False,
            pad_token_id=tok.eos_token_id,
        )
    gen = out[0][enc["input_ids"].shape[1] :]
    return strip_fences(tok.decode(gen, skip_special_tokens=True))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--prompt", help="Natural language prompt")
    ap.add_argument("--fix-code", help="Path to broken .kr file")
    ap.add_argument("--fix-err", help="Tier 1 JSON error string")
    ap.add_argument("--out", help="Output .kr file path (defaults to stdout)")
    args = ap.parse_args()

    if not ADAPTER_DIR.is_dir():
        sys.exit(f"missing adapter: {ADAPTER_DIR}")
    tok, model = load_model()
    if args.fix_code:
        broken = pathlib.Path(args.fix_code).read_text()
        user_prompt = f"Fix this Korr code given the Tier 1 JSON error:\nCode:\n{broken}\nError:\n{args.fix_err}"
    elif args.prompt:
        user_prompt = args.prompt
    else:
        sys.exit("pass --prompt or --fix-code")

    code = generate(tok, model, user_prompt)
    if args.out:
        pathlib.Path(args.out).write_text(code)
    else:
        sys.stdout.write(code)


if __name__ == "__main__":
    main()
