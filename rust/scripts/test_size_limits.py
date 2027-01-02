"""Tests of size_limits.py, with files of made-up sizes: no build."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import size_limits


class SizeLimits(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.program = Path(directory.name) / "program"

    def check(self, *args):
        script = Path(__file__).resolve().with_name("size_limits.py")
        return subprocess.run([sys.executable, script, *args], capture_output=True, text=True)

    def of_size(self, size):
        # A sparse file: it takes no room on the disk.
        with open(self.program, "wb") as f:
            f.truncate(size)
        return str(self.program)

    def test_each_program_passes_at_its_limit_and_fails_a_byte_above(self):
        for program, limits in size_limits.LIMITS.items():
            for arch, limit in limits.items():
                fine = self.check(program, self.of_size(limit), "--arch", arch)
                self.assertEqual(fine.returncode, 0, fine.stdout + fine.stderr)
                self.assertNotIn("::error", fine.stdout)
                big = self.check(program, self.of_size(limit + 1), "--arch", arch)
                self.assertEqual(big.returncode, 1, big.stdout + big.stderr)

    def test_the_message_says_how_much_and_what_to_do(self):
        limit = size_limits.LIMITS["server"]["arm64"]
        out = self.check("server", self.of_size(limit + 3_000_000), "--arch", "arm64").stdout
        for part in ("::error", "server (arm64)", f"limit {limit / 1e6:.1f} MB", "3.0 MB too big",
                     "raise LIMITS in rust/scripts/size_limits.py"):
            self.assertIn(part, out)
        self.assertEqual(out.count("\n"), 1, "one line, or GitHub cuts it")

    def test_a_missing_program_is_not_a_pass(self):
        self.assertEqual(self.check("server", str(self.program), "--arch", "arm64").returncode, 2)

    def test_the_limits_can_be_listed(self):
        out = self.check("--list")
        self.assertEqual(out.returncode, 0)
        self.assertIn("native (x86_64):", out.stdout)


if __name__ == "__main__":
    unittest.main()
