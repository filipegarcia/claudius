"""Regression tests for the two-backend Chromium report."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


class ParityReport(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def report(self, rust, ts, full=True):
        for name, cases in (("rust", rust), ("ts", ts)):
            specs = [{"title": title, "tests": [{"status": status}]} for title, status in cases]
            (self.root / name).write_text(json.dumps({"suites": [{"file": "a.spec.ts", "specs": specs}]}))
        return subprocess.run(
            [sys.executable, Path(__file__).resolve().with_name("parity-report.py"),
             "rust", "--baseline", "ts", "--out", "report.md", *(["--full"] if full else [])],
            cwd=self.root, capture_output=True, text=True,
        )

    def test_baseline_failure_and_skip_are_visible(self):
        result = self.report([("a|b", "expected"), ("c", "skipped")],
                             [("a|b", "unexpected"), ("c", "skipped")])
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads((self.root / "report.json").read_text())
        self.assertEqual(report["baseline"], {"unexpected": 1, "skipped": 1})
        self.assertEqual(report["failures"], [])
        self.assertEqual([row["title"] for row in report["exceptions"]], ["a|b", "c"])
        self.assertIn(r"a\|b | unexpected | expected", (self.root / "report.md").read_text())

    def test_scoped_baseline_still_categorizes_shared_failure(self):
        failed = ("a", "unexpected")
        result = self.report([failed, ("b", "expected")], [failed], full=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads((self.root / "report.json").read_text())
        self.assertEqual(report["failures"][0]["cat"], "pre-existing")
        self.assertNotIn("baseline", report)

    def test_invalid_inventory_preserves_previous_report(self):
        case = ("a", "expected")
        output = self.root / "report.md"
        output.write_text("previous")
        for rust, ts in [([], []), ([case, case], [case]), ([case], [("b", "expected")])]:
            with self.subTest(rust=rust, ts=ts):
                self.assertNotEqual(self.report(rust, ts).returncode, 0)
                self.assertEqual(output.read_text(), "previous")


if __name__ == "__main__":
    unittest.main()
