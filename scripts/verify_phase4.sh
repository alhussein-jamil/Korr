#!/bin/sh
# Phase 4 gate: smoke log, PEFT + GGUF LoRA adapter, and one non-empty .kr completion.
set -eu
cd "$(dirname "$0")/.."

test -s artifacts/qlora_smoke.json
ml/.venv/bin/python - << 'PY'
import json, pathlib, sys
d = json.loads(pathlib.Path("artifacts/qlora_smoke.json").read_text())
assert d.get("status") == "ok", f"smoke not ok: {d}"
assert d.get("steps") == 10, f"expected 10 steps: {d}"
print("smoke ok:", d["pivot_model"], "peak_vram_mib:", d["peak_vram_mib"])
PY

test -s artifacts/adapter-peft/adapter_model.safetensors
test -s artifacts/korr-lora.gguf

out=$(ml/.venv/bin/python scripts/korr_infer.py --prompt "Write a Korr function double(n r int) int returning n+n.")
echo "$out" | grep -q "fn "
echo "phase 4 PASS"
