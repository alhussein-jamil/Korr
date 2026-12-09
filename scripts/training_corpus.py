#!/usr/bin/env python3
"""Convert, execute, deduplicate and count tokens for a standalone Rust corpus.

Inputs are executable programs. Execution is explicit: use only trusted source.
No rejected or unverified conversion enters the output JSONL.
"""
import argparse
import hashlib
import json
import math
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile


def digest(text):
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def run(command, timeout, **kwargs):
    return subprocess.run(command, capture_output=True, timeout=timeout, check=False, **kwargs)


class AtomicJsonl:
    def __init__(self, path):
        self.path = path
        self.handle = None

    def __enter__(self):
        self.handle = tempfile.NamedTemporaryFile(mode="w", encoding="utf-8",
                                                   dir=self.path.parent, delete=False)
        return self

    def write(self, record):
        self.handle.write(json.dumps(record, ensure_ascii=False) + "\n")

    def __exit__(self, kind, value, traceback):
        temporary = Path(self.handle.name)
        self.handle.close()
        if kind is None:
            temporary.replace(self.path)
        else:
            temporary.unlink(missing_ok=True)


def jsonl(path, records):
    with AtomicJsonl(path) as output:
        for record in records:
            output.write(record)


def verify(korr, source, converted, timeout):
    with tempfile.TemporaryDirectory(prefix="korr-corpus-") as temporary:
        directory = Path(temporary)
        rust_file = directory / "original.rs"
        korr_file = directory / "main.kr"
        binary = directory / ("original.exe" if os.name == "nt" else "original")
        rust_file.write_text(source, encoding="utf-8")
        korr_file.write_text(converted, encoding="utf-8")
        compile_rust = run(["rustc", "--edition=2021", "--crate-name=corpus_input",
                            str(rust_file), "-o", str(binary)], timeout)
        if compile_rust.returncode:
            raise ValueError("original Rust does not compile: " +
                             compile_rust.stderr.decode("utf-8", errors="replace"))
        build_env = dict(os.environ, XDG_CACHE_HOME=str(directory / "cache"))
        build = run([korr, "build", str(korr_file)], timeout, env=build_env)
        if build.returncode:
            raise ValueError("converted Korr does not compile: " +
                             build.stderr.decode("utf-8", errors="replace"))
        lines = build.stdout.decode("utf-8").splitlines()
        if not lines:
            raise ValueError("korr build returned no binary path")
        original = run([str(binary)], timeout, cwd=directory)
        translated = run([lines[-1]], timeout, cwd=directory)
        if original.returncode or translated.returncode:
            raise ValueError(f"execution failed: Rust={original.returncode}, "
                             f"Korr={translated.returncode}")
        if (original.stdout, original.stderr) != (translated.stdout, translated.stderr):
            raise ValueError("Rust/Korr stdout or stderr differs")
        return {"method": "native-differential", "profile": "dev", "exit_code": 0,
                "stdout_sha256": hashlib.sha256(original.stdout).hexdigest(),
                "stderr_sha256": hashlib.sha256(original.stderr).hexdigest()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="directory of trusted standalone .rs programs")
    parser.add_argument("--korr", default="target/release/korr")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--group", required=True, help="repository identity; split by group, not file")
    parser.add_argument("--license", required=True, help="caller-supplied source license provenance")
    parser.add_argument("--encoding", default="o200k_base", help="tiktoken encoding name")
    parser.add_argument("--timeout", type=float, default=60)
    args = parser.parse_args()
    if not math.isfinite(args.timeout) or args.timeout <= 0 or not args.root.is_dir():
        parser.error("root must be a directory; timeout must be positive")
    try:
        import tiktoken
        from importlib.metadata import version
        encoding = tiktoken.get_encoding(args.encoding)
    except (ImportError, ValueError) as error:
        parser.error(f"tokenizer unavailable ({error}); install scripts/requirements-training.txt")
    korr = str(Path(args.korr).resolve()) if Path(args.korr).exists() else args.korr
    try:
        compiler_path = shutil.which(korr)
        if compiler_path is None:
            raise ValueError(f"compiler not found: {korr}")
        korr = str(Path(compiler_path).resolve())
        with open(korr, "rb") as binary:
            compiler_hash = hashlib.file_digest(binary, "sha256").hexdigest()
        compiler = run([korr, "--version"], args.timeout)
        rustc = run(["rustc", "--version", "--verbose"], args.timeout)
        if rustc.returncode:
            raise ValueError("rustc --version failed")
        if compiler.returncode:
            raise ValueError("korr --version failed")
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        parser.error(str(error))
    revision = run(["git", "-C", str(args.root), "rev-parse", "HEAD"], args.timeout)
    source_revision = revision.stdout.decode("utf-8").strip() if revision.returncode == 0 else None
    status = run(["git", "-C", str(args.root), "status", "--porcelain", "--", "."], args.timeout)
    source_dirty = bool(status.stdout) if status.returncode == 0 else None
    split_bucket = int(digest(args.group)[:8], 16) % 100
    split = "test" if split_bucket < 10 else "validation" if split_bucket < 20 else "train"
    accepted_count, rejected_count, rust_total, korr_total = 0, 0, 0, 0
    seen_source, seen_target = set(), set()
    # Read every supplied Rust file. Do not select only examples that convert.
    files = sorted(args.root.rglob("*.rs"))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with AtomicJsonl(args.output) as accepted, AtomicJsonl(
            args.output.with_suffix(".rejected.jsonl")) as rejected:
        for path in files:
            relative = path.relative_to(args.root).as_posix()
            try:
                source = path.read_text(encoding="utf-8")
                source_hash = digest(source)
                if source_hash in seen_source:
                    raise ValueError("duplicate Rust source")
                seen_source.add(source_hash)
                converted = run([korr, "import-rust", "--json", str(path)], args.timeout)
                if converted.returncode:
                    raise ValueError("conversion rejected: " +
                                     converted.stderr.decode("utf-8", errors="replace"))
                target = converted.stdout.decode("utf-8")
                target_hash = digest(target)
                if target_hash in seen_target:
                    raise ValueError("duplicate Korr target")
                verification = verify(korr, source, target, args.timeout)
                seen_target.add(target_hash)
                # Treat source containing special-token spellings as ordinary source text.
                rust_tokens = len(encoding.encode(source, disallowed_special=()))
                korr_tokens = len(encoding.encode(target, disallowed_special=()))
                accepted.write({"schema": "korr.parallel.v1", "path": relative,
                                "group": args.group, "split": split, "license": args.license,
                                "source_root": str(args.root.resolve()),
                                "source_revision": source_revision, "source_dirty": source_dirty,
                                "rust": source, "korr": target,
                                "rust_sha256": source_hash, "korr_sha256": target_hash,
                                "rust_tokens": rust_tokens, "korr_tokens": korr_tokens,
                                "encoding": args.encoding, "tiktoken_version": version("tiktoken"),
                                "compiler": compiler.stdout.decode("utf-8").strip(),
                                "compiler_sha256": compiler_hash,
                                "rustc": rustc.stdout.decode("utf-8").strip(),
                                "verification": verification})
                accepted_count += 1
                rust_total += rust_tokens
                korr_total += korr_tokens
            except (OSError, UnicodeError, ValueError, subprocess.TimeoutExpired) as error:
                rejected_count += 1
                rejected.write({"path": relative, "reason": str(error)})
    summary = {"schema": "korr.parallel.v1", "group": args.group, "split": split,
               "input_files": len(files), "accepted": accepted_count, "rejected": rejected_count,
               "encoding": args.encoding, "tiktoken_version": version("tiktoken"),
               "compiler_sha256": compiler_hash,
               "rust_tokens": rust_total, "korr_tokens": korr_total,
               "reduction_percent": round(100 * (1 - korr_total / rust_total), 2)
               if rust_total else None}
    jsonl(args.output.with_suffix(".summary.jsonl"), [summary])
    print(json.dumps(summary), file=sys.stderr)
    # Partial conversion remains visible to automation.
    return 1 if rejected_count or not accepted_count else 0


if __name__ == "__main__":
    sys.exit(main())
