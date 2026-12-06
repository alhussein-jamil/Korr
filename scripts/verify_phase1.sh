#!/bin/sh
# Phase 1 gate: reference Qwen4 tiktoken, median reduction >= 35%.
set -eu
cd "$(dirname "$0")/.."
if [ ! -x ml/.venv/bin/python ]; then
  uv venv ml/.venv --python 3.12
  uv pip install --python ml/.venv/bin/python -r ml/requirements.txt
fi
exec ml/.venv/bin/python scripts/token_bench.py
