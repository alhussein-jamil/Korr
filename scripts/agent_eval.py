#!/usr/bin/env python3

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
import textwrap
import time
import urllib.error
import urllib.request
from pathlib import Path

CHECK_OK = '{"errors":[]}'
SYSTEM = (
    "You write Korr (.kr) programs. "
    "Reply with the program only. "
    "Include every requested function, fn main, and @test functions whose assertions pass."
)


def kr(text):
    return textwrap.dedent(text).strip() + "\n"


TASKS = [
    {
        "name": "arith",
        "stdout": "11\n",
        "prompt": (
            "Write a Korr program. fn mix(a r int, b r int) int returns (a+b)*2-b. "
            "fn main() prints mix(4, 3). "
            "@test fn checks() asserts mix(4, 3)==11 and mix(1, 5)==7."
        ),
        "source": kr(
            """
            fn mix(a r int, b r int) int
              (a+b)*2-b

            fn main()
              print(mix(4, 3))

            @test
            fn checks()
              assert(mix(4, 3)==11)
              assert(mix(1, 5)==7)
            """
        ),
    },
    {
        "name": "coalesce",
        "stdout": "3\n",
        "prompt": (
            "Write a Korr program. fn pick(o own Option<int>) int returns o ?? 7. "
            "fn pick_res(v own int!String) int returns v ?? 1. "
            "fn main() prints pick(Some(3)). "
            "@test fn checks() asserts pick(Some(3))==3, pick(None)==7, "
            "pick_res(Ok(4))==4, and pick_res(Err(\"no\"))==1."
        ),
        "source": kr(
            """
            fn pick(o own Option<int>) int
              o ?? 7

            fn pick_res(v own int!String) int
              v ?? 1

            fn main()
              print(pick(Some(3)))

            @test
            fn checks()
              assert(pick(Some(3))==3)
              assert(pick(None)==7)
              assert(pick_res(Ok(4))==4)
              assert(pick_res(Err("no"))==1)
            """
        ),
    },
    {
        "name": "map",
        "stdout": "3\n",
        "prompt": (
            "Write a Korr program. fn score() int builds the map literal {\"a\": 1, \"b\": 2} "
            "and returns m.get(\"a\").unwrap_or(0)+m.get(\"b\").unwrap_or(0). "
            "fn main() prints score(). @test fn checks() asserts score()==3."
        ),
        "source": kr(
            """
            fn score() int
              let m = {"a": 1, "b": 2}
              m.get("a").unwrap_or(0)+m.get("b").unwrap_or(0)

            fn main()
              print(score())

            @test
            fn checks()
              assert(score()==3)
            """
        ),
    },
    {
        "name": "tuple",
        "stdout": "6\n",
        "prompt": (
            "Write a Korr program. fn sum3(p own (int, int, int)) int destructures p into "
            "(a, b, c) and returns a+b+c. fn main() prints sum3((1, 2, 3)). "
            "@test fn checks() asserts sum3((1, 2, 4))==7."
        ),
        "source": kr(
            """
            fn sum3(p own (int, int, int)) int
              let (a, b, c) = p
              a+b+c

            fn main()
              print(sum3((1, 2, 3)))

            @test
            fn checks()
              assert(sum3((1, 2, 4))==7)
            """
        ),
    },
    {
        "name": "exec",
        "stdout": "korr\n\n",
        "prompt": (
            "Write a Korr program. fn shout() String returns "
            "exec(\"/bin/echo\", [\"korr\"]).unwrap_or(\"bad\"). "
            "fn main() prints shout(). "
            "@test fn checks() asserts shout()==\"korr\\n\"."
        ),
        "source": kr(
            """
            fn shout() String
              exec("/bin/echo", ["korr"]).unwrap_or("bad")

            fn main()
              print(shout())

            @test
            fn checks()
              assert(shout()=="korr\\n")
            """
        ),
    },
    {
        "name": "vec",
        "stdout": "6\n",
        "prompt": (
            "Write a Korr program. fn total(xs r Vec<int>) int sums xs with a while loop "
            "and xs.get(i).unwrap_or(0). fn main() prints total([1, 2, 3]). "
            "@test fn checks() asserts total([1, 2, 3])==6 and total([])==0."
        ),
        "source": kr(
            """
            fn total(xs r Vec<int>) int
              let mut t = 0
              let mut i = 0
              while i<xs.len()
                t=t+xs.get(i).unwrap_or(0)
                i=i+1
              t

            fn main()
              print(total([1, 2, 3]))

            @test
            fn checks()
              assert(total([1, 2, 3])==6)
              assert(total([])==0)
            """
        ),
    },
    {
        "name": "match",
        "stdout": "1\n",
        "prompt": (
            "Write a Korr program with enum Flag { Off, On }. "
            "fn bit(f r Flag) int matches Off => 0 and On => 1. "
            "fn main() prints bit(On). "
            "@test fn checks() asserts bit(On)==1 and bit(Off)==0."
        ),
        "source": kr(
            """
            enum Flag
              Off
              On

            fn bit(f r Flag) int
              match f
                Off => 0
                On => 1

            fn main()
              print(bit(On))

            @test
            fn checks()
              assert(bit(On)==1)
              assert(bit(Off)==0)
            """
        ),
    },
    {
        "name": "struct",
        "stdout": "7\n",
        "prompt": (
            "Write a Korr program with struct Point { x int, y int }. "
            "fn manhattan(p r Point) int returns p.x+p.y. "
            "fn main() prints manhattan(Point{x: 3, y: 4}). "
            "@test fn checks() asserts manhattan(Point{x: 3, y: 4})==7."
        ),
        "source": kr(
            """
            struct Point
              x int
              y int

            fn manhattan(p r Point) int
              p.x+p.y

            fn main()
              print(manhattan(Point{x: 3, y: 4}))

            @test
            fn checks()
              assert(manhattan(Point{x: 3, y: 4})==7)
            """
        ),
    },
    {
        "name": "interp",
        "stdout": "hi ada\n",
        "prompt": (
            "Write a Korr program. fn greet(name r String) String returns \"hi {name}\". "
            "fn main() prints greet(\"ada\"). "
            "@test fn checks() asserts greet(\"ada\")==\"hi ada\"."
        ),
        "source": kr(
            """
            fn greet(name r String) String
              "hi {name}"

            fn main()
              print(greet("ada"))

            @test
            fn checks()
              assert(greet("ada")=="hi ada")
            """
        ),
    },
    {
        "name": "strings",
        "stdout": "2\n",
        "prompt": (
            "Write a Korr program. fn width(s r String) int returns s.trim().len(). "
            "fn main() prints width(\" ab \"). "
            "@test fn checks() asserts width(\" ab \")==2 and \"korr\".contains(\"ko\")."
        ),
        "source": kr(
            """
            fn width(s r String) int
              s.trim().len()

            fn main()
              print(width(" ab "))

            @test
            fn checks()
              assert(width(" ab ")==2)
              assert("korr".contains("ko"))
            """
        ),
    },
]


def repo_root():
    return Path(__file__).resolve().parent.parent


def find_korr(root):
    env = os.environ.get("KORR", "").strip()
    if env:
        return env
    release = root / "target" / "release" / "korr"
    if release.is_file():
        return str(release)
    return "korr"


def run_cmd(cmd, timeout):
    return subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )


def write_source(directory, name, source):
    path = directory / f"{name}.kr"
    path.write_text(source, encoding="utf-8")
    return path


def check_source(korr, path):
    try:
        proc = run_cmd([korr, "check", str(path)], 60)
    except subprocess.TimeoutExpired:
        return False, "korr check timed out"
    except OSError as exc:
        return False, str(exc)
    text = proc.stdout.strip()
    if proc.returncode == 0 and text == CHECK_OK:
        return True, text
    detail = text or proc.stderr.strip() or f"korr check exit {proc.returncode}"
    return False, detail


def test_source(korr, path):
    started = time.perf_counter()
    try:
        proc = run_cmd([korr, "test", str(path)], 180)
    except subprocess.TimeoutExpired:
        return None, False, "korr test timed out"
    except OSError as exc:
        return None, False, str(exc)
    elapsed = (time.perf_counter() - started) * 1000
    if proc.returncode == 0:
        return elapsed, True, ""
    detail = (proc.stderr or proc.stdout or f"korr test exit {proc.returncode}").strip()
    return elapsed, False, detail


def dry_run(root):
    if len(TASKS) != 10:
        print(f"expected 10 tasks, found {len(TASKS)}", file=sys.stderr)
        return 1
    korr = find_korr(root)
    passed = 0
    with tempfile.TemporaryDirectory(prefix="korr-agent-eval-") as tmp:
        directory = Path(tmp)
        for task in TASKS:
            path = write_source(directory, task["name"], task["source"])
            ok, detail = check_source(korr, path)
            if not ok:
                print(f"{task['name']}: check failed: {detail}", file=sys.stderr)
                continue
            _elapsed, test_ok, detail = test_source(korr, path)
            if not test_ok:
                print(f"{task['name']}: test failed: {detail}", file=sys.stderr)
                continue
            print(f"{task['name']}: ok")
            passed += 1
    print(f"dry-run {passed}/10")
    return 0 if passed == 10 else 1


def extract_source(text):
    cleaned = re.sub(r"<think>.*?</think>", "", text, flags=re.DOTALL).strip()
    lines = cleaned.splitlines()
    captured = []
    in_fence = False
    saw_fence = False
    for line in lines:
        if line.strip().startswith("```"):
            if in_fence:
                break
            in_fence = True
            saw_fence = True
            continue
        if in_fence:
            captured.append(line)
    body = "\n".join(captured) if saw_fence else cleaned
    return body.strip() + "\n"


def chat_url(base):
    base = base.rstrip("/")
    if base.endswith("/chat/completions"):
        return base
    return base + "/chat/completions"


def reply_text(payload):
    try:
        content = payload["choices"][0]["message"]["content"]
    except (KeyError, IndexError, TypeError) as exc:
        raise RuntimeError("model reply missing choices[0].message.content") from exc
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        parts = []
        for part in content:
            if isinstance(part, str):
                parts.append(part)
            elif isinstance(part, dict) and isinstance(part.get("text"), str):
                parts.append(part["text"])
        if parts:
            return "".join(parts)
    raise RuntimeError("model reply content is empty")


def post_chat(url, key, model, messages, timeout=120):
    body = json.dumps({"model": model, "messages": messages}).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=body,
        headers={
            "Authorization": f"Bearer {key}",
            "Content-Type": "application/json",
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8")
    except urllib.error.HTTPError as exc:
        detail = exc.read().decode("utf-8", "replace")[:800]
        raise RuntimeError(f"HTTP {exc.code}: {detail}") from exc
    return reply_text(json.loads(raw))


def count_tokens(encoder, text):
    return len(encoder.encode(text))


def tier2(korr, path, expected):
    try:
        proc = run_cmd([korr, "build", "--release", str(path)], 300)
    except subprocess.TimeoutExpired:
        return "", False, "korr build timed out"
    except OSError as exc:
        return "", False, str(exc)
    if proc.returncode != 0:
        detail = (proc.stdout or proc.stderr or "korr build failed").strip()
        return "", False, detail
    lines = [line.strip() for line in proc.stdout.splitlines() if line.strip()]
    if not lines:
        return "", False, "korr build printed no binary path"
    try:
        ran = run_cmd([lines[-1]], 30)
    except subprocess.TimeoutExpired:
        return "", False, "binary timed out"
    except OSError as exc:
        return "", False, str(exc)
    return ran.stdout, ran.stdout == expected, ""


def score_task(korr, directory, task, ask, encoder, system_prompt):
    messages = [
        {"role": "system", "content": system_prompt},
        {"role": "user", "content": task["prompt"]},
    ]
    prompt_tokens = count_tokens(encoder, system_prompt) + count_tokens(encoder, task["prompt"])
    completion_tokens = 0
    row = {
        "name": task["name"],
        "pass_at_1": False,
        "repaired": False,
        "repair_pass": None,
        "tier1_ms": None,
        "tier2_stdout": None,
        "tier2_ok": None,
        "prompt_tokens": prompt_tokens,
        "completion_tokens": 0,
        "error": None,
    }
    try:
        reply = ask(messages)
    except (RuntimeError, urllib.error.URLError, TimeoutError, json.JSONDecodeError, OSError) as exc:
        row["error"] = str(exc)
        return row
    completion_tokens += count_tokens(encoder, reply)
    source = extract_source(reply)
    path = write_source(directory, task["name"], source)
    ok, detail = check_source(korr, path)
    final_ok = ok
    if ok:
        elapsed, test_ok, test_detail = test_source(korr, path)
        row["tier1_ms"] = elapsed
        row["pass_at_1"] = test_ok
        if not test_ok:
            row["error"] = test_detail
    else:
        row["repaired"] = True
        repair_user = (
            "korr check failed. JSON follows. Fix the program and reply with source only.\n"
            + detail
        )
        messages.append({"role": "assistant", "content": reply})
        messages.append({"role": "user", "content": repair_user})
        prompt_tokens += count_tokens(encoder, repair_user)
        try:
            repair_reply = ask(messages)
        except (RuntimeError, urllib.error.URLError, TimeoutError, json.JSONDecodeError, OSError) as exc:
            row["error"] = str(exc)
            row["prompt_tokens"] = prompt_tokens
            row["completion_tokens"] = completion_tokens
            return row
        completion_tokens += count_tokens(encoder, repair_reply)
        source = extract_source(repair_reply)
        path = write_source(directory, task["name"] + "-repair", source)
        final_ok, final_detail = check_source(korr, path)
        if final_ok:
            elapsed, test_ok, test_detail = test_source(korr, path)
            row["tier1_ms"] = elapsed
            row["repair_pass"] = test_ok
            if not test_ok:
                row["error"] = test_detail
        else:
            row["repair_pass"] = False
            row["error"] = final_detail
    if final_ok:
        stdout, match, err = tier2(korr, path, task["stdout"])
        row["tier2_stdout"] = stdout
        row["tier2_ok"] = match
        if err and not match:
            row["error"] = err
    row["prompt_tokens"] = prompt_tokens
    row["completion_tokens"] = completion_tokens
    return row


def live(root, args):
    missing = [
        flag
        for flag, value in (
            ("--base-url", args.base_url),
            ("--model", args.model),
            ("--api-key-env", args.api_key_env),
        )
        if not value
    ]
    if missing:
        print("live mode requires " + ", ".join(missing), file=sys.stderr)
        return 2
    key = os.environ.get(args.api_key_env, "")
    if not key:
        print(
            f"missing API key: environment variable {args.api_key_env} is unset or empty",
            file=sys.stderr,
        )
        return 1
    try:
        import tiktoken
    except ImportError:
        print("tiktoken is required for live mode", file=sys.stderr)
        return 1
    encoder = tiktoken.get_encoding("cl100k_base")
    korr = find_korr(root)
    url = chat_url(args.base_url)
    spec_proc = run_cmd([korr, "--spec"], 30)
    spec = spec_proc.stdout.strip() if spec_proc.returncode == 0 else ""
    system_prompt = f"{SYSTEM}\n\n{spec}" if spec else SYSTEM

    selected = TASKS
    if args.tasks:
        want = {t.strip() for t in args.tasks.split(",") if t.strip()}
        selected = [t for t in TASKS if t["name"] in want]
        if not selected:
            print(f"no tasks matched --tasks {args.tasks}", file=sys.stderr)
            return 2

    def ask(messages):
        return post_chat(url, key, args.model, messages, timeout=args.timeout)

    rows = []
    with tempfile.TemporaryDirectory(prefix="korr-agent-eval-") as tmp:
        directory = Path(tmp)
        for task in selected:
            rows.append(score_task(korr, directory, task, ask, encoder, system_prompt))
    passed = sum(1 for row in rows if row["pass_at_1"])
    repaired_passed = sum(1 for row in rows if row["pass_at_1"] or row["repair_pass"])
    summary = {
        "pass_at_1": f"{passed}/{len(selected)}",
        "pass_after_repair": f"{repaired_passed}/{len(selected)}",
        "model": args.model,
        "tasks": rows,
    }
    print(json.dumps(summary, indent=2))
    if all(row["error"] and not row["repaired"] and not row["pass_at_1"] for row in rows):
        return 1
    return 0


def main():
    parser = argparse.ArgumentParser(
        description="Korr agent eval. --dry-run checks embedded references and does not use the network."
    )
    parser.add_argument("--base-url", default="")
    parser.add_argument("--model", default="")
    parser.add_argument("--api-key-env", default="")
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--tasks", default="", help="Comma-separated subset of task names")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()
    root = repo_root()
    if args.dry_run:
        return dry_run(root)
    return live(root, args)


if __name__ == "__main__":
    sys.exit(main())
