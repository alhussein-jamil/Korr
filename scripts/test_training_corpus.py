"""End-to-end corpus contract: no unchecked/rejected/duplicate training rows."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
KORR = ROOT / "target" / "release" / ("korr.exe" if sys.platform == "win32" else "korr")


class CorpusTests(unittest.TestCase):
    def test_verification_deduplication_rejections_and_token_accounting(self):
        with tempfile.TemporaryDirectory(prefix="korr-corpus-test-") as temporary:
            directory = Path(temporary)
            sources = directory / "source with spaces"
            sources.mkdir()
            source = 'fn main() { assert_eq!(2 + 3, 5); }\n'
            (sources / "a.rs").write_text(source, encoding="utf-8")
            (sources / "duplicate.rs").write_text(source, encoding="utf-8")
            (sources / "unsupported.rs").write_text("async fn main() {}", encoding="utf-8")
            # Accepted by Korr conversion, invalid in original Rust: must never enter corpus.
            (sources / "invalid-original.rs").write_text(
                'fn main() { let mut n: i32 = 1; n += true; }', encoding="utf-8")
            output = directory / "pairs.jsonl"
            result = subprocess.run(
                [sys.executable, str(ROOT / "scripts/training_corpus.py"), str(sources),
                 "--korr", str(KORR), "--output", str(output),
                 "--group", "test-repository", "--license", "MIT"],
                capture_output=True, timeout=120, check=False)
            self.assertEqual(result.returncode, 1, result.stderr.decode())
            records = [json.loads(line) for line in output.read_text().splitlines()]
            rejected = [json.loads(line) for line in output.with_suffix(".rejected.jsonl").read_text().splitlines()]
            summary = json.loads(output.with_suffix(".summary.jsonl").read_text())
            self.assertEqual(len(records), 1)
            self.assertEqual(len(rejected), 3)
            self.assertTrue(any("duplicate Rust" in row["reason"] for row in rejected))
            row = records[0]
            self.assertEqual(row["verification"]["method"], "native-differential")
            self.assertEqual(row["rust"], source)
            self.assertEqual(summary["input_files"], 4)
            self.assertEqual(summary["accepted"], 1)
            self.assertEqual(summary["rejected"], 3)
            self.assertEqual(summary["rust_tokens"], row["rust_tokens"])
            self.assertEqual(summary["korr_tokens"], row["korr_tokens"])
            self.assertGreater(row["rust_tokens"], 0)
            self.assertGreater(row["korr_tokens"], 0)

    def test_empty_input_is_failure_with_complete_empty_artifacts(self):
        with tempfile.TemporaryDirectory(prefix="korr-empty-corpus-") as temporary:
            directory = Path(temporary)
            output = directory / "pairs.jsonl"
            result = subprocess.run(
                [sys.executable, str(ROOT / "scripts/training_corpus.py"), str(directory),
                 "--korr", str(KORR), "--output", str(output),
                 "--group", "empty", "--license", "MIT"],
                capture_output=True, timeout=30, check=False)
            self.assertEqual(result.returncode, 1, result.stderr.decode())
            self.assertEqual(output.read_text(), "")
            summary = json.loads(output.with_suffix(".summary.jsonl").read_text())
            self.assertEqual(summary["input_files"], 0)
            self.assertIsNone(summary["reduction_percent"])


if __name__ == "__main__":
    unittest.main()
