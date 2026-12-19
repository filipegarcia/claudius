"""Integration checks using a temporary local Git remote and a fake Codex CLI."""
from pathlib import Path
import os
import runpy
from datetime import datetime
from unittest.mock import patch
import shutil
import subprocess
import sys
import tempfile
import time
import unittest


class LoopTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.state = self.root / 'rust/target/todo-loop'
        self.script = self.root / 'rust/scripts/todo-loop.py'
        self.script.parent.mkdir(parents=True)
        shutil.copyfile(Path(__file__).with_name(self.script.name), self.script)
        self.todo = self.root / 'rust/TODO.md'
        self.todo.write_text('- [ ] **U01** First\n- [?] **U02** Decision\n')
        self.git('init', '-b', 'feat/rust-port-2026-11-16')
        self.git('config', 'user.name', 'Local Test')
        self.git('config', 'user.email', 'test@example.invalid')
        self.git('config', 'commit.gpgsign', 'false')
        self.git('config', 'core.hooksPath', '/dev/null')
        self.git('add', 'rust')
        self.git('commit', '-m', 'baseline')
        self.git('update-ref', 'refs/remotes/origin/feat/rust-port-2026-11-16', 'HEAD')
        self.fake = self.root / 'codex'
        self.fake.write_text('#!/bin/sh\nexit 0\n')
        self.fake.chmod(0o700)
        notifier = self.root / 'osascript'
        notifier.write_text('#!/bin/sh\necho notified >> notification\n')
        notifier.chmod(0o700)

    def git(self, *args):
        return subprocess.check_output(['git', *args], cwd=self.root, text=True).strip()

    def loop(self, action, check=True):
        return subprocess.run([sys.executable, self.script, action], cwd=self.root,
                              env={**os.environ, 'HOME': str(self.root),
                                   'PATH': str(self.root) + ':/usr/bin:/bin'},
                              capture_output=True, text=True, check=check, timeout=10, umask=0o022)

    def test_stalled_worker(self):
        self.assertIn('no new committed completion', self.loop('run').stdout)

        self.assertEqual(len(list(self.state.glob('*/recovery.log'))), 1)
        if sys.platform == 'darwin':
            self.assertEqual((self.root/'notification').read_text(), 'notified\n')

    def test_worker_inherits_file_modes_and_state_is_private(self):
        self.fake.write_text('#!/bin/sh\ntouch fixture\n')
        self.loop('run')
        self.assertEqual((self.root/'fixture').stat().st_mode & 0o777, 0o644)
        self.assertEqual(self.state.stat().st_mode & 0o777, 0o700)

    def test_recover_claim_then_finish(self):
        self.fake.write_text("""#!/bin/sh
set -e
if ! test -f claim; then
    echo '- [~] **U01** First' > rust/TODO.md
    touch claim
    exit 1
fi
echo "$@" | grep -q "Newly claimed IDs: .*U01"
echo '- [x] **U01** First' > rust/TODO.md
git commit -qm completed rust/TODO.md
git update-ref refs/remotes/origin/feat/rust-port-2026-11-16 HEAD
""")
        result = self.loop('run')
        self.assertIn('Recovering', result.stdout)
        self.assertIn('Batch landed', result.stdout)
        self.assertIn('Queue complete', result.stdout)

    def test_decision_pauses_without_retry(self):
        self.fake.write_text("""#!/bin/sh
while [ "$1" != "-o" ]; do shift; done
echo 'NEEDS_INPUT manual check required' > "$2"
""")
        self.assertIn('manual check required', self.loop('run').stdout)
        self.assertFalse(list(self.state.glob('*/recovery.log')))

    def test_unpushed_work(self):
        self.git('commit', '--allow-empty', '-m', 'local')
        self.assertNotEqual(self.loop('run', False).returncode, 0)
        self.assertFalse(list(self.state.glob('*/worker.log')))

    def test_consecutive_batches(self):
        self.todo.write_text(self.todo.read_text() + '- [ ] **U03** More\n')
        self.fake.write_text("""#!/bin/sh
set -e
awk '!done && /- \\[ \\]/ { sub(/\\[ \\]/, "[x]"); done=1 } { print }' rust/TODO.md > updated
mv updated rust/TODO.md
git commit -qm completed rust/TODO.md
git update-ref refs/remotes/origin/feat/rust-port-2026-11-16 HEAD
""")
        result = self.loop('run')
        self.assertEqual(result.stdout.count('Batch landed'), 2)
        self.assertIn('No unclaimed tasks', result.stdout)
        self.assertIn('[?] **U02**', self.todo.read_text())

    def supervised(self, expected):
        self.loop("start")
        self.addCleanup(self.loop, "stop")
        for _ in range(80):
            state = self.loop("status").stdout
            if expected in state:
                return state
            time.sleep(.05)
        self.fail(state)

    def test_skip_denied_batch(self):
        self.fake.write_text("""#!/bin/sh
set -e
if ! test -f denied; then
    touch denied
    while [ "$1" != "-o" ]; do shift; done
    echo 'NEEDS_INPUT blocked test' > "$2"
    exit 0
fi
echo "$@" | grep -q 'Select independent ready tasks'
echo '- [x] **U01** First' > rust/TODO.md
git commit -qm completed rust/TODO.md
git update-ref refs/remotes/origin/feat/rust-port-2026-11-16 HEAD
""")
        self.supervised("Queue complete")
        self.assertEqual(len(list(self.state.glob('*/worker.log'))), 2)
        self.assertFalse(list(self.state.glob('*/recovery.log')))

    def test_wait_for_change_after_two_blocked_batches(self):
        self.fake.write_text("""#!/bin/sh
while [ "$1" != "-o" ]; do shift; done
echo 'NEEDS_INPUT approval' > "$2"
""")
        self.supervised("Waiting for queue changes")
        self.assertEqual(len(list(self.state.glob('*/worker.log'))), 2)
        self.stop_waiting()

    def stop_waiting(self):
        self.loop("stop")
        for _ in range(30):
            state = self.loop("status").stdout
            if state.startswith("idle"):
                break
            time.sleep(.05)
        self.assertIn("Stopped during wait", state)

    def test_quota_wait_is_interruptible(self):
        self.fake.write_text("""#!/bin/sh
echo "ERROR: You've hit your usage limit. Try later or try again at 7:22 PM." >&2
exit 1
""")
        self.assertIn("retry_at", self.supervised("Waiting for usage reset"))
        self.stop_waiting()
        self.assertFalse(list(self.state.glob('*/recovery.log')))

    def test_quota_reset_after_midnight(self):
        delay = runpy.run_path(str(self.script))["quota_delay"]
        log = self.root / "worker.log"
        log.write_text("ERROR: You've hit your usage limit. try again at 12:05 AM.")
        self.assertEqual(delay(log, datetime(2026, 12, 19, 23, 55)), 665)
        log.write_text("ERROR: unrelated error")
        self.assertEqual(delay(log, datetime.now()), 0)

    def test_resume_after_another_agent_pushes(self):
        self.git("commit", "--allow-empty", "-m", "in flight")
        check = runpy.run_path(str(self.script))["check_branch"]
        waits = []

        def push_after_wait(seconds):
            waits.append(seconds)
            self.git("update-ref", "refs/remotes/origin/feat/rust-port-2026-11-16", "HEAD")

        with patch.dict(check.__globals__, wait_for=push_after_wait, report=lambda *a, **kw: None):
            check(True)
        self.assertEqual(waits, [10])

    def test_resume_after_queue_edit(self):
        wait = runpy.run_path(str(self.script))["wait_for_change"]
        waits = []

        def open_task(seconds):
            waits.append(seconds)
            self.todo.write_text("- [ ] **U03** New work")

        with patch.dict(wait.__globals__, wait_for=open_task, notify=lambda: None,
                        report=lambda *a, **kw: None):
            wait("blocked", self.root)
        self.assertEqual(waits, [30])

    def test_wait_for_push_without_pushing(self):
        self.git("commit", "--allow-empty", "-m", "in flight")
        old = self.git("rev-parse", "origin/feat/rust-port-2026-11-16")
        self.supervised("Waiting for branch sync")
        self.stop_waiting()
        self.assertEqual(old, self.git("rev-parse", "origin/feat/rust-port-2026-11-16"))
        self.assertFalse(list(self.state.glob('*/worker.log')))

    def test_lock_and_drain(self):
        self.fake.write_text("""#!/bin/sh
for i in 1 2 3 4 5; do
    if test -f rust/target/todo-loop/stop; then
        git commit -qm completed rust/TODO.md
        git update-ref refs/remotes/origin/feat/rust-port-2026-11-16 HEAD
        exit 0
    fi
    sleep 1
done
exit 1
""")
        self.loop('start')
        for _ in range(50):
            if list(self.state.glob('*/worker.log')):
                break
            time.sleep(.05)
        self.assertIn('Already running', self.loop('start', False).stderr)
        self.todo.write_text(self.todo.read_text().replace('[ ]', '[x]'))
        self.loop('stop')
        for _ in range(50):
            if self.loop('status').stdout.startswith('idle'):
                break
            time.sleep(.05)
        self.assertIn('Stopped after current batch', self.loop('status').stdout)


if __name__ == '__main__':
    unittest.main()
