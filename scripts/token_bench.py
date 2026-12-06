#!/usr/bin/env python3
"""Benchmark LLM token reduction of Korr (.kr) vs equivalent Rust (.rs) in tests/token_pairs."""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

import tiktoken

ROOT = Path(__file__).resolve().parents[1]
PAIRS = ROOT / "tests" / "token_pairs"


def load_encoder(encoding: str) -> tiktoken.Encoding:
    return tiktoken.get_encoding(encoding)


def count(enc: tiktoken.Encoding, text: str) -> int:
    return len(enc.encode(text.strip() + "\n"))


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--encoding", default="cl100k_base", help="tiktoken encoding (default: cl100k_base)")
    ap.add_argument("--min-median", type=float, default=0.25, help="minimum median reduction (default: 0.25)")
    args = ap.parse_args()

    enc = load_encoder(args.encoding)
    kr_files = sorted(PAIRS.glob("*.kr"))
    if not kr_files:
        sys.exit(f"no .kr files in {PAIRS}")

    ratios: list[float] = []
    tot_k = 0
    tot_r = 0
    print(f"encoding {args.encoding}")
    for kr in kr_files:
        rs = kr.with_suffix(".rs")
        if not rs.is_file():
            sys.exit(f"missing rust twin: {rs}")
        nk = count(enc, kr.read_text())
        nr = count(enc, rs.read_text())
        if nr <= 0:
            sys.exit(f"empty rust pair: {rs}")
        tot_k += nk
        tot_r += nr
        red = (nr - nk) / nr
        ratios.append(red)
        print(f"{kr.stem:16} korr {nk:4} rust {nr:4} {red:7.1%}")

    ratios.sort()
    median = ratios[len(ratios) // 2]
    total_red = (tot_r - tot_k) / tot_r
    print(f"total            korr {tot_k:4} rust {tot_r:4} {total_red:7.1%}")
    print(f"median {median:.1%} min {ratios[0]:.1%} pairs {len(ratios)}")
    if median < args.min_median:
        sys.exit(f"median reduction {median:.1%} < {args.min_median:.0%}")
    print("PASS")


if __name__ == "__main__":
    main()
