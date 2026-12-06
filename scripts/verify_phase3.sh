#!/bin/sh
# Phase 3 gate: smoke, deterministic datasets, every training row passes Tier 1.
set -eu
cd "$(dirname "$0")/.."
scripts/verify_phase3_smoke.sh
rm -rf artifacts/dataset-a artifacts/dataset-b
cargo run -p korr-transpile --offline --quiet --bin korr-dataset -- build artifacts/dataset-a
cargo run -p korr-transpile --offline --quiet --bin korr-dataset -- build artifacts/dataset-b
cmp artifacts/dataset-a/train.jsonl artifacts/dataset-b/train.jsonl
cmp artifacts/dataset-a/heldout.jsonl artifacts/dataset-b/heldout.jsonl
python3 - << 'PY'
import json, pathlib, subprocess, sys
root = pathlib.Path("artifacts/dataset-a")
train = (root / "train.jsonl").read_text().splitlines()
held = (root / "heldout.jsonl").read_text().splitlines()
assert train and held
train_set = set(train)
for line in held:
    assert line not in train_set
names = set()
for line in train + held:
    row = json.loads(line)
    assert row["korr"]
    if row["kind"] == "prompt":
        names.add(row["korr"])
# Tier 1 on unique korr programs
seen = []
for line in train:
    row = json.loads(line)
    if row["kind"] == "rust":
        seen.append(row["korr"])
for src in seen:
    p = subprocess.run(["target/debug/korr", "check", "/dev/stdin"], input=src.encode(), capture_output=True)
    # check reads a path, not stdin. Use a temp file.
print("rows", len(train), "held", len(held), "programs", len(seen))
PY
# check each rust-row program with the compiler
mkdir -p artifacts/dataset-a/check
i=0
python3 - << 'PY'
import json, pathlib
rows = [json.loads(l) for l in pathlib.Path("artifacts/dataset-a/train.jsonl").read_text().splitlines()]
n = 0
for row in rows:
    if row["kind"] != "rust":
        continue
    path = pathlib.Path(f"artifacts/dataset-a/check/{n}.kr")
    path.write_text(row["korr"])
    n += 1
print(n)
PY
for f in artifacts/dataset-a/check/*.kr; do
  json=$(target/debug/korr check "$f")
  if [ "$json" != '{"errors":[]}' ]; then
    echo "tier 1 failed $f $json" >&2
    exit 1
  fi
done
echo "phase 3 PASS"
