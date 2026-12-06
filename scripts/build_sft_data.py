#!/usr/bin/env python3
"""Build Tier-1-verified SFT training and held-out datasets for Korr Phase 4."""

from __future__ import annotations

import json
import pathlib
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
KORR = ROOT / "target" / "release" / "korr"
BASE_TRAIN = ROOT / "artifacts" / "dataset-a" / "train.jsonl"
OUT_TRAIN = ROOT / "artifacts" / "sft_train.jsonl"
OUT_HELDOUT = ROOT / "artifacts" / "sft_heldout.jsonl"

SYSTEM = (
    "You write Korr (.kr), a compact indentation-based Rust dialect. "
    "Use 2-space blocks (no braces/semicolons), explicit modes (r, w, own) in fn signatures only, "
    "NEVER write & or &mut at call sites (pass variables by name, e.g. bump(c, 3)), "
    "types int/long/uint/ulong/float/bool/String/Vec<T>, error type T!E with Ok/Err/?, "
    "inline @test functions with assert(...), and print(...) in fn main(). "
    "Output raw Korr code only, no markdown fences."
)

# Curated idiomatic full programs covering structs, enums, match, modes, T!E, loops, @test, main.
CURATED_TRAIN: list[tuple[str, str]] = [
    (
        "Write a Korr program with a struct Point(x, y), a function manhattan(a, b) returning int, a @test checking manhattan, and fn main printing manhattan of (1,2) and (4,6).",
        """struct Point
  x int
  y int

fn abs_i(n r int) int
  if n<0
    return 0-n
  n

fn manhattan(a r Point, b r Point) int
  abs_i(a.x-b.x)+abs_i(a.y-b.y)

@test
fn manhattan_ok()
  let a = Point{x:1,y:2}
  let b = Point{x:4,y:6}
  assert(manhattan(a,b)==7)

fn main()
  let a = Point{x:1,y:2}
  let b = Point{x:4,y:6}
  print(manhattan(a,b))
""",
    ),
    (
        "Write a Korr program with an enum Dir (North, South, East, West), a function step_x(d) returning int, a @test, and fn main printing step_x(East).",
        """enum Dir
  North
  South
  East
  West

fn step_x(d r Dir) int
  match d
    East => 1
    West => 0-1
    North => 0
    South => 0

@test
fn step_ok()
  assert(step_x(East)==1)
  assert(step_x(West)==0-1)

fn main()
  print(step_x(East))
""",
    ),
    (
        "Write a Korr program with safe_div(a, b) returning int!String, a caller add_div(a, b) using ?, a @test, and fn main printing the result of 20/4+1.",
        """fn safe_div(a r int, b r int) int!String
  if b==0
    return Err("zero")
  Ok(a/b)

fn add_div(a r int, b r int) int!String
  let q = safe_div(a,b)?
  Ok(q+1)

fn run_div(a r int, b r int) int
  match add_div(a,b)
    Ok(v) => v
    Err(_) => 0

@test
fn div_ok()
  assert(run_div(20,4)==6)
  assert(run_div(10,0)==0)

fn main()
  print(run_div(20,4))
""",
    ),
    (
        "Write a Korr program with a struct Counter(val), a mutable bump(c w Counter, by r int) function, a @test, and fn main printing the bumped value.",
        """struct Counter
  val int

fn bump(c w Counter, by r int)
  c.val=c.val+by

@test
fn bump_ok()
  let mut c = Counter{val:5}
  bump(c,3)
  assert(c.val==8)

fn main()
  let mut c = Counter{val:5}
  bump(c,3)
  print(c.val)
""",
    ),
    (
        "Write a Korr program with a function fact(n) computing factorial with a while loop, a @test checking fact(5)==120, and fn main printing fact(5).",
        """fn fact(n r int) int
  let mut r = 1
  let mut i = 2
  while i<=n
    r=r*i
    i=i+1
  r

@test
fn fact_ok()
  assert(fact(5)==120)
  assert(fact(1)==1)

fn main()
  print(fact(5))
""",
    ),
    (
        "Write a Korr program with a function fib(n) using a for loop, a @test checking fib(7)==13, and fn main printing fib(7).",
        """fn fib(n r int) int
  let mut a = 0
  let mut b = 1
  for i in 0..n
    let next = a+b
    a=b
    b=next
  a

@test
fn fib_ok()
  assert(fib(7)==13)
  assert(fib(0)==0)

fn main()
  print(fib(7))
""",
    ),
    (
        "Write a Korr program with a function sum_even(n) summing even numbers up to n using for and continue, a @test, and fn main printing sum_even(10).",
        """fn sum_even(n r int) int
  let mut s = 0
  for i in 1..n
    if i%2!=0
      continue
    s=s+i
  s

@test
fn sum_even_ok()
  assert(sum_even(11)==30)

fn main()
  print(sum_even(11))
""",
    ),
    (
        "Write a Korr program with a struct Rect(w, h), functions area(r) and scale(r w Rect, k r int), a @test, and fn main printing scaled area.",
        """struct Rect
  w int
  h int

fn area(r r Rect) int
  r.w*r.h

fn scale(r w Rect, k r int)
  r.w=r.w*k
  r.h=r.h*k

@test
fn rect_ok()
  let mut r = Rect{w:2,h:3}
  scale(r,2)
  assert(area(r)==24)

fn main()
  let mut r = Rect{w:2,h:3}
  scale(r,2)
  print(area(r))
""",
    ),
    (
        "Write a Korr program with a function clamp(x, lo, hi) returning int, a @test, and fn main printing clamp(15, 0, 10).",
        """fn clamp(x r int, lo r int, hi r int) int
  if x<lo
    return lo
  if x>hi
    return hi
  x

@test
fn clamp_ok()
  assert(clamp(15,0,10)==10)
  assert(clamp(0-5,0,10)==0)
  assert(clamp(5,0,10)==5)

fn main()
  print(clamp(15,0,10))
""",
    ),
    (
        "Write a Korr program with a function gcd(a, b) using Euclid's algorithm in a while loop, a @test checking gcd(48, 18)==6, and fn main printing gcd(48, 18).",
        """fn gcd(a r int, b r int) int
  let mut x = a
  let mut y = b
  while y!=0
    let t = x%y
    x=y
    y=t
  x

@test
fn gcd_ok()
  assert(gcd(48,18)==6)

fn main()
  print(gcd(48,18))
""",
    ),
]

# Unseen held-out prompt (never in CURATED_TRAIN) for verify_e2e.sh.
HELDOUT_PROMPTS: list[dict[str, str]] = [
    {
        "id": "box_volume",
        "prompt": (
            "Write a Korr program with a struct Box3(w, h, d), a function vol(b r Box3) int returning b.w*b.h*b.d, "
            "a function widen(b w Box3, k r int) that sets b.w=b.w*k (leaving h and d unchanged), "
            "a function demo() int that creates Box3{w:2,h:3,d:4}, calls widen(b, 2), and returns vol(b), "
            "a @test asserting demo()==48, and fn main() printing demo()."
        ),
        "expected": "48",
    },
]


def verify_korr(src: str, run_test: bool = False) -> tuple[bool, str]:
    with tempfile.TemporaryDirectory() as td:
        p = pathlib.Path(td) / "main.kr"
        p.write_text(src)
        (pathlib.Path(td) / "korr.toml").write_text('[package]\nname = "chk"\nversion = "0.1.0"\n')
        res = subprocess.run([str(KORR), "check", str(p)], capture_output=True, text=True)
        if res.returncode != 0 or res.stdout.strip() != '{"errors":[]}':
            return False, res.stdout.strip() or res.stderr.strip()
        if run_test:
            t = subprocess.run([str(KORR), "test", str(td)], capture_output=True, text=True)
            if t.returncode != 0:
                return False, t.stdout + t.stderr
    return True, ""


def make_msg(user: str, assistant: str) -> dict:
    return {
        "messages": [
            {"role": "system", "content": SYSTEM},
            {"role": "user", "content": user},
            {"role": "assistant", "content": assistant},
        ]
    }


def main() -> None:
    if not KORR.is_file():
        sys.exit(f"missing release korr binary: {KORR}")
    if not BASE_TRAIN.is_file():
        sys.exit(f"missing phase 3 dataset: {BASE_TRAIN}")

    rows: list[dict] = []
    # 1. Phase 3 deterministic dataset rows
    for line in BASE_TRAIN.read_text().splitlines():
        r = json.loads(line)
        kind = r["kind"]
        if kind == "prompt":
            rows.append(make_msg(r["prompt"], r["korr"]))
        elif kind == "rust":
            rows.append(make_msg(f"Translate this Rust code to Korr:\n{r['rust']}", r["korr"]))
        elif kind == "fix":
            rows.append(
                make_msg(
                    f"Fix this Korr code given the Tier 1 JSON error:\nCode:\n{r['broken']}\nError:\n{r['error']}",
                    r["korr"],
                )
            )

    # 2. Curated full programs with @test + main (Tier 1 verified, plus injected fault repair pairs)
    for prompt, code in CURATED_TRAIN:
        ok, err = verify_korr(code, run_test=True)
        if not ok:
            sys.exit(f"curated program failed Tier 1:\n{code}\n{err}")
        rows.append(make_msg(prompt, code))
        # Generate a deterministic repair pair by injecting a type fault (r int -> r bool) if present.
        if "r int" in code:
            broken = code.replace("r int", "r bool", 1)
            with tempfile.TemporaryDirectory() as td:
                p = pathlib.Path(td) / "main.kr"
                p.write_text(broken)
                err_json = subprocess.run([str(KORR), "check", str(p)], capture_output=True, text=True).stdout.strip()
            if err_json != '{"errors":[]}':
                rows.append(
                    make_msg(
                        f"Fix this Korr code given the Tier 1 JSON error:\nCode:\n{broken}\nError:\n{err_json}",
                        code,
                    )
                )

    OUT_TRAIN.parent.mkdir(parents=True, exist_ok=True)
    OUT_TRAIN.write_text("\n".join(json.dumps(r) for r in rows) + "\n")
    OUT_HELDOUT.write_text("\n".join(json.dumps(h) for h in HELDOUT_PROMPTS) + "\n")
    print(f"wrote {len(rows)} SFT rows to {OUT_TRAIN} and {len(HELDOUT_PROMPTS)} heldout prompts to {OUT_HELDOUT}")


if __name__ == "__main__":
    main()
