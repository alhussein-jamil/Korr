#!/bin/sh
# Benchmark Korr against Rust and Python twins.
# Token counts use tiktoken encoding cl100k_base via .venv/bin/python.
# --check builds and runs each Korr program and asserts stdout matches expected.txt.
set -eu
cd "$(dirname "$0")/.."

check=0
if [ "${1:-}" = "--check" ]; then
  check=1
fi

pybin=.venv/bin/python
if [ "$check" = 0 ] && [ ! -x "$pybin" ]; then
  echo "missing $pybin (expected venv with tiktoken)" >&2
  exit 1
fi

if [ -x target/release/korr ]; then
  korr=target/release/korr
elif [ -x target/debug/korr ]; then
  korr=target/debug/korr
else
  cargo build --release -p korr-cli --offline
  korr=target/release/korr
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

count_tokens() {
  "$pybin" -c 'import pathlib,sys,tiktoken
enc = tiktoken.get_encoding("cl100k_base")
print(len(enc.encode(pathlib.Path(sys.argv[1]).read_text())))' "$1"
}

ms_of() {
  start=$(date +%s%N)
  "$@" >"$tmp/out" 2>"$tmp/err"
  end=$(date +%s%N)
  echo $(( (end - start) / 1000000 ))
}

total_kr=0
total_rs=0
total_py=0

if [ "$check" = 0 ]; then
  printf '%-10s %6s %6s %6s %8s %8s %8s %8s %8s %8s %8s\n' program kr rs py dbg inc rel irel run rust pyrun
fi

for dir in examples/bench/*; do
  [ -d "$dir" ] || continue
  name=$(basename "$dir")
  "$korr" build "$dir" >"$tmp/bin"
  bin=$(cat "$tmp/bin")
  "$bin" >"$tmp/stdout"
  if ! cmp -s "$tmp/stdout" "$dir/expected.txt"; then
    echo "stdout mismatch: $name" >&2
    diff -u "$dir/expected.txt" "$tmp/stdout" >&2 || true
    exit 1
  fi
  if [ "$check" = 1 ]; then
    continue
  fi
  kr=$(count_tokens "$dir/main.kr")
  rs=$(count_tokens "$dir/main.rs")
  py=$(count_tokens "$dir/main.py")
  total_kr=$((total_kr + kr))
  total_rs=$((total_rs + rs))
  total_py=$((total_py + py))
  rm -rf "target/korr-out/$name/target"
  dbg=$(ms_of "$korr" build "$dir")
  inc=$(ms_of "$korr" build "$dir")
  rm -rf "target/korr-out/$name/target"
  rel=$(ms_of "$korr" build --release "$dir")
  irel=$(ms_of "$korr" build --release "$dir")
  bin=$(cat "$tmp/out")
  run=$(ms_of "$bin")
  rustc --edition 2021 -A warnings -O -o "$tmp/rust-twin" "$dir/main.rs"
  rustrun=$(ms_of "$tmp/rust-twin")
  pyrun=$(ms_of python3 "$dir/main.py")
  printf '%-10s %6s %6s %6s %8s %8s %8s %8s %8s %8s %8s\n' "$name" "$kr" "$rs" "$py" "$dbg" "$inc" "$rel" "$irel" "$run" "$rustrun" "$pyrun"
done

if [ "$check" = 1 ]; then
  echo "bench check PASS"
else
  printf '%-10s %6s %6s %6s\n' "TOTAL" "$total_kr" "$total_rs" "$total_py"
  "$pybin" -c 'import sys
kr, rs, py = map(int, sys.argv[1:4])
vs_rs = (kr - rs) / rs * 100.0
vs_py = (kr - py) / py * 100.0
print(f"Korr vs Rust:   {kr}/{rs} ({kr/rs*100:.1f}%, {vs_rs:+.1f}%)")
print(f"Korr vs Python: {kr}/{py} ({kr/py*100:.1f}%, {vs_py:+.1f}%)")' "$total_kr" "$total_rs" "$total_py"
fi
