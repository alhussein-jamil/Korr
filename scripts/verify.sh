#!/bin/sh
# Verify Korr: compiler/runtime tests, Tier 1 JIT speed, Tier 2 native release, and LLM token benchmark.
set -eu
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo test --workspace --offline
cargo build -p korr-cli --release --offline

korr=target/release/korr
json=$("$korr" check examples/e2e)
test "$json" = '{"errors":[]}'

t0=$(date +%s%N)
"$korr" test examples/e2e
t1=$(date +%s%N)
ms=$(( (t1 - t0) / 1000000 ))
echo "tier1 korr test: ${ms}ms"
if [ "$ms" -ge 200 ]; then
  echo "tier1 korr test too slow: ${ms}ms >= 200ms" >&2
  exit 1
fi

bin=$("$korr" build --release examples/e2e | tail -n 1)
out=$("$bin")
exp=$(cat examples/e2e/expected.txt)
if [ "$out" != "$exp" ]; then
  echo "tier2 stdout mismatch: got '$out' expected '$exp'" >&2
  exit 1
fi

for ex in examples/todo_cli examples/log_analyzer; do
  json=$("$korr" check "$ex")
  test "$json" = '{"errors":[]}'
  "$korr" test "$ex"
  bin=$("$korr" build --release "$ex" | tail -n 1)
  out=$("$bin")
  exp=$(cat "$ex/expected.txt")
  if [ "$out" != "$exp" ]; then
    echo "stdout mismatch for $ex: got '$out' expected '$exp'" >&2
    exit 1
  fi
done

if [ ! -x .venv/bin/python ]; then
  uv venv .venv --python 3.12 >/dev/null
  uv pip install --python .venv/bin/python tiktoken >/dev/null
fi
.venv/bin/python scripts/token_bench.py --encoding cl100k_base
.venv/bin/python scripts/token_bench.py --encoding o200k_base
scripts/bench.sh --check

echo "verify PASS"
