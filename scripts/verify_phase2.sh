#!/bin/sh
# Phase 2 gate: tests, Tier 1 under 200ms, Tier 2 native binary.
set -eu
cd "$(dirname "$0")/.."
cargo test --workspace --offline
cargo build --release -p korr-cli --offline
korr=target/release/korr
"$korr" check examples/e2e
start=$(date +%s%N)
"$korr" test examples/e2e
end=$(date +%s%N)
ms=$(( (end - start) / 1000000 ))
echo "korr test ${ms}ms"
if [ "$ms" -ge 200 ]; then
  echo "Tier 1 exceeded 200ms" >&2
  exit 1
fi
bin=$("$korr" build --release examples/e2e)
out=$("$bin")
exp=$(cat examples/e2e/expected.txt)
if [ "$out" != "$exp" ]; then
  echo "stdout mismatch: got [$out] want [$exp]" >&2
  exit 1
fi
echo "phase 2 PASS"
