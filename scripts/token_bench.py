#!/usr/bin/env python3
"""Median Qwen4 tiktoken reduction of tests/token_pairs against equivalent Rust."""

from __future__ import annotations

import sys
from pathlib import Path

from tiktoken.load import load_tiktoken_bpe
import tiktoken

ROOT = Path(__file__).resolve().parents[1]
MODEL = Path("/mnt/Storage/Projects/local-llm/qwen4-uncensored-bf16/tiktoken.model")
PAIRS = ROOT / "tests" / "token_pairs"
# tokenization_qwen4.py: 248044 mergeable ranks. Specials are not in source text.
EXPECTED_BASE = 248044
PAT = (
    r"(?i:'s|'t|'re|'ve|'m|'ll|'d)"
    r"|[^\r\n\p{L}\p{N}]?[\p{L}\p{M}]+"
    r"|\p{N}"
    r"| ?[^\s\p{L}\p{M}\p{N}]+[\r\n]*"
    r"|\s*[\r\n]+"
    r"|\s+(?!\S)"
    r"|\s+"
)


def encoder() -> tiktoken.Encoding:
    if not MODEL.is_file():
        sys.exit(f"missing reference tiktoken model: {MODEL}")
    ranks = load_tiktoken_bpe(str(MODEL))
    if len(ranks) != EXPECTED_BASE:
        sys.exit(f"base vocab {len(ranks)} != {EXPECTED_BASE} ({MODEL})")
    return tiktoken.Encoding(
        name="qwen4",
        pat_str=PAT,
        mergeable_ranks=ranks,
        special_tokens={},
    )


def count(enc: tiktoken.Encoding, text: str) -> int:
    body = text.strip() + "\n"
    return len(enc.encode(body))


def main() -> None:
    enc = encoder()
    kr_files = sorted(PAIRS.glob("*.kr"))
    if len(kr_files) < 12:
        sys.exit(f"need at least 12 pairs, found {len(kr_files)}")
    ratios: list[float] = []
    print(f"encoder {MODEL} base {EXPECTED_BASE}")
    for kr in kr_files:
        rs = kr.with_suffix(".rs")
        if not rs.is_file():
            sys.exit(f"missing rust twin: {rs}")
        nk = count(enc, kr.read_text())
        nr = count(enc, rs.read_text())
        if nr <= 0:
            sys.exit(f"empty rust pair: {rs}")
        red = (nr - nk) / nr
        ratios.append(red)
        print(f"{kr.stem:16} korr {nk:4} rust {nr:4} {red:7.1%}")
    ratios.sort()
    median = ratios[len(ratios) // 2]
    print(f"median {median:.1%} min {ratios[0]:.1%} pairs {len(ratios)}")
    if median < 0.35:
        sys.exit(f"median reduction {median:.1%} < 35%")
    print("PASS")


if __name__ == "__main__":
    main()
