#!/bin/sh
# Verify Korr: compiler tests, Tier 1 JIT speed, and Tier 2 native release.
set -eu
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo test --workspace --offline
cargo build -p korr-cli --release --offline

korr=target/release/korr
for kr in $(find examples crates/korr-compiler/tests/fixtures \( -path examples/myTest -o -path '*/target' \) -prune -o -name '*.kr' -print | sort); do
  "$korr" fmt --check "$kr"
done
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

echo "verify PASS"
