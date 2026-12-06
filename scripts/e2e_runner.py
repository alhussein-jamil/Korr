#!/usr/bin/env python3
"""End-to-end verification runner for all 5 Korr Master Directive gates."""

from __future__ import annotations

import json
import pathlib
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))

import korr_infer
import token_bench

KORR = ROOT / "target" / "release" / "korr"
HELDOUT = ROOT / "artifacts" / "sft_heldout.jsonl"
OUT_REPORT = ROOT / "artifacts" / "e2e_report.json"


def run_korr_test_ms(proj_dir: pathlib.Path) -> tuple[bool, float, str]:
    t0 = time.perf_counter()
    res = subprocess.run([str(KORR), "test", str(proj_dir)], capture_output=True, text=True)
    ms = (time.perf_counter() - t0) * 1000.0
    return res.returncode == 0, ms, (res.stdout + res.stderr).strip()


def run_korr_build_and_exec(proj_dir: pathlib.Path) -> tuple[bool, str, str]:
    res = subprocess.run([str(KORR), "build", "--release", str(proj_dir)], capture_output=True, text=True)
    if res.returncode != 0:
        return False, "", (res.stdout + res.stderr).strip()
    bin_path = res.stdout.strip().splitlines()[-1]
    run = subprocess.run([bin_path], capture_output=True, text=True)
    if run.returncode != 0:
        return False, "", (run.stdout + run.stderr).strip()
    return True, run.stdout.strip(), ""


def main() -> None:
    if not KORR.is_file():
        sys.exit(f"missing release korr: {KORR}")
    enc = token_bench.encoder()
    tok, model = korr_infer.load_model()
    prompts = [json.loads(l) for l in HELDOUT.read_text().splitlines()]

    results = []
    for item in prompts:
        pid = item["id"]
        prompt = item["prompt"]
        expected = item["expected"]
        print(f"=== E2E: {pid} ===", flush=True)

        # Gate 1: Generate Korr + @test
        code = korr_infer.generate(tok, model, prompt)
        with tempfile.TemporaryDirectory() as td:
            proj = pathlib.Path(td)
            (proj / "korr.toml").write_text(f'[package]\nname = "e2e_{pid}"\nversion = "0.1.0"\n')
            main_kr = proj / "main.kr"
            main_kr.write_text(code)

            # Allow up to 2 self-correction turns if initial generation fails Tier 1 check or test
            chk = subprocess.run([str(KORR), "check", str(main_kr)], capture_output=True, text=True)
            initial_ok = chk.returncode == 0 and chk.stdout.strip() == '{"errors":[]}'
            ok, jit_ms, out = (run_korr_test_ms(proj) if initial_ok else (False, 0.0, chk.stdout.strip()))
            initial_ok = initial_ok and ok
            if not initial_ok:
                for _ in range(2):
                    err_msg = chk.stdout.strip() if chk.stdout.strip() != '{"errors":[]}' else out
                    fix_prompt = (
                        f"Fix this Korr code so it satisfies the task and passes Tier 1:\n"
                        f"Task: {prompt}\nCode:\n{code}\nError:\n{err_msg}"
                    )
                    code = korr_infer.generate(tok, model, fix_prompt)
                    main_kr.write_text(code)
                    chk = subprocess.run([str(KORR), "check", str(main_kr)], capture_output=True, text=True)
                    if chk.returncode == 0 and chk.stdout.strip() == '{"errors":[]}':
                        ok, jit_ms, out = run_korr_test_ms(proj)
                        if ok:
                            break

            assert chk.returncode == 0 and chk.stdout.strip() == '{"errors":[]}', f"{pid} check failed:\n{code}\n{chk.stdout}"
            assert "@test" in code, f"{pid} missing @test:\n{code}"

            # Gate 3: Tier 1 JIT test < 200ms
            ok, jit_ms, out = run_korr_test_ms(proj)
            assert ok, f"{pid} Tier 1 test failed: {out}\n{code}"
            assert jit_ms < 200.0, f"{pid} Tier 1 test too slow: {jit_ms:.1f}ms"

            # Gate 4: Tier 2 release binary + stdout match
            ok, stdout, err = run_korr_build_and_exec(proj)
            assert ok, f"{pid} Tier 2 build failed: {err}\n{code}"
            assert stdout == expected, f"{pid} stdout {stdout!r} != {expected!r}\n{code}"

            # Gate 2: Reference Qwen4 tiktoken count <= 65% of Tier 2 Rust
            rs_path = ROOT / "target" / "korr-out" / f"e2e_{pid}" / "src" / "main.rs"
            assert rs_path.is_file(), f"missing emitted rust: {rs_path}"
            kr_toks = token_bench.count(enc, code)
            rs_toks = token_bench.count(enc, rs_path.read_text())
            ratio = kr_toks / rs_toks
            reduction = 1.0 - ratio
            assert ratio <= 0.65, f"{pid} token ratio {ratio:.3f} > 0.65 (kr={kr_toks}, rs={rs_toks})"

            # Gate 5: Inject fault -> Tier 1 JSON -> model repair -> Tier 1 pass + Tier 2 run
            assert "r int" in code, f"{pid} cannot inject fault (no 'r int'):\n{code}"
            broken = code.replace("r int", "r bool", 1)
            main_kr.write_text(broken)
            bad_chk = subprocess.run([str(KORR), "check", str(main_kr)], capture_output=True, text=True)
            err_json = bad_chk.stdout.strip()
            assert err_json != '{"errors":[]}', f"{pid} injected fault did not trigger error"

            repaired = korr_infer.generate(
                tok,
                model,
                f"Fix this Korr code given the Tier 1 JSON error:\nCode:\n{broken}\nError:\n{err_json}",
            )
            main_kr.write_text(repaired)
            rep_chk = subprocess.run([str(KORR), "check", str(main_kr)], capture_output=True, text=True)
            assert rep_chk.returncode == 0 and rep_chk.stdout.strip() == '{"errors":[]}', f"{pid} repair check failed:\n{repaired}\n{rep_chk.stdout}"
            rep_ok, rep_ms, rep_out = run_korr_test_ms(proj)
            assert rep_ok and rep_ms < 200.0, f"{pid} repair Tier 1 failed ({rep_ms:.1f}ms): {rep_out}"
            t2_ok, t2_out, t2_err = run_korr_build_and_exec(proj)
            assert t2_ok and t2_out == expected, f"{pid} repair Tier 2 failed: {t2_out!r} vs {expected!r} ({t2_err})"

            results.append(
                {
                    "id": pid,
                    "initial_zero_shot_ok": initial_ok,
                    "korr_tokens": kr_toks,
                    "rust_tokens": rs_toks,
                    "token_reduction_pct": round(reduction * 100.0, 1),
                    "tier1_ms": round(jit_ms, 1),
                    "tier2_stdout": stdout,
                    "repair_tier1_ms": round(rep_ms, 1),
                    "repair_ok": True,
                }
            )
            print(json.dumps(results[-1]), flush=True)

    OUT_REPORT.write_text(json.dumps({"status": "ok", "results": results}, indent=2) + "\n")
    print("E2E PASS")


if __name__ == "__main__":
    main()
