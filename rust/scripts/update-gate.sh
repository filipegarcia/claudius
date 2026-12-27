#!/usr/bin/env bash
# The Rust half of the sdk-update / cc-parity gate (TODO T05a). The
# orchestrator's `rust` gate step runs it whenever the tree has a rust/
# (scripts/sdk-update/orchestrate.ts `runGate`; SKIP=rust skips it):
#
#   1. sdk-diff: the installed Agent SDK against sdk-snapshot.json and
#      claudius_agent::SDK_VERSION (sdk-diff.sh; an SDK bump fails here until
#      `sdk-diff.sh --update` and the SDK_VERSION bump are committed);
#   2. goldens: re-record the SDK-stamped golden fixtures from the real TS and
#      Agent SDK, twice (rerecord-goldens.mjs --check), plus the other
#      recorders that read a file the branch changed (--changed-since, which
#      the orchestrator passes). It fails when they differ from the committed
#      fixtures or a recorder isn't deterministic, and puts the committed
#      fixtures back either way. Fixtures held back on purpose are listed in
#      PENDING_RERECORD / PENDING_TS_RERECORD
#      (crates/claudius-agent/tests/sdk_snapshot.rs);
#   3. the root workspace's gate: cargo fmt --all --check, cargo clippy
#      --workspace --all-targets -- -D warnings, cargo test --workspace.
#
#   rust/scripts/update-gate.sh [rerecord-goldens.mjs flags]
#
# The orchestrator runs `rust/scripts/update-gate.sh --changed-since
# origin/main` (rustGateArgs(); origin/<branch> when PIPELINE_BASE_BRANCH
# names another base); the same line reproduces it. Without flags only the
# SDK-stamped recorders re-record; `--all` takes every recorder.
#
# Every step runs through clean-env.sh, and every step runs even after one
# fails. A summary closes the output, so the gate's captured tail names every
# failure. A missing cargo, node 22 or bun fails at once (exit 2): on a host
# that can't run this, skip the step (SKIP=rust) instead. The GUI workspace
# (rust/app) isn't gated here; rust-app.yml checks it on the PR.
set -uo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
rust="$(dirname "$here")"
# cron's PATH is minimal: rustup's cargo and brew's node@22 go first (as in
# sdk-diff.sh); bun is on the pipeline's PATH already.
export PATH="$HOME/.cargo/bin:/opt/homebrew/opt/node@22/bin:/usr/local/opt/node@22/bin:$PATH"

die() {
  printf 'update-gate: %s\n' "$1" >&2
  printf 'update-gate: install it, or skip the Rust gate on this host with SKIP=rust.\n' >&2
  exit 2
}
command -v cargo >/dev/null 2>&1 || die "cargo not found (rustup: https://rustup.rs)"
command -v node >/dev/null 2>&1 || die "node not found; the golden recorders need node 22"
major="$(node -p 'process.versions.node.split(".")[0]')"
[ "$major" = 22 ] || die "node $(node --version) is first on PATH; the golden recorders need node 22 (brew install node@22)"
command -v bun >/dev/null 2>&1 || die "bun not found; two golden recorders run on bun"

cd "$rust" || exit 2
scratch="$(mktemp -d "${TMPDIR:-/tmp}/update-gate.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT

results=()
failed=0
step() {
  local name="$1"
  shift
  printf '\nupdate-gate: == %s: %s\n' "$name" "$*"
  local t0=$SECONDS
  if "$here/clean-env.sh" "$@"; then
    results+=("$name: ok ($((SECONDS - t0))s)")
  else
    results+=("$name: FAILED ($((SECONDS - t0))s)")
    failed=1
  fi
}

step sdk-diff scripts/sdk-diff.sh
step goldens node scripts/rerecord-goldens.mjs --check --report "$scratch/goldens.txt" "$@"
step fmt cargo fmt --all --check
step clippy cargo clippy --workspace --all-targets -- -D warnings
step test bash -c 'set -o pipefail; cargo test --workspace --no-fail-fast 2>&1 | tee "$1"' _ "$scratch/test.log"

# The summary ends the output (the gate keeps the last 80 lines), with the
# step verdicts last.
printf '\nupdate-gate: summary\n'
if [ -s "$scratch/goldens.txt" ]; then
  sed 's/^/  /' "$scratch/goldens.txt"
fi
if [ -s "$scratch/test.log" ] && grep -q -E '^test .+ \.\.\. FAILED$' "$scratch/test.log"; then
  printf '  failing tests:\n'
  grep -E '^test .+ \.\.\. FAILED$' "$scratch/test.log" | sort -u | head -15 | sed 's/^/    /'
fi
printf '  %s\n' "${results[@]}"
if [ "$failed" = 0 ]; then
  printf 'update-gate: ok\n'
else
  again=""
  [ "$#" -gt 0 ] && again="$(printf ' %q' "$@")"
  printf 'update-gate: FAILED (reproduce with rust/scripts/update-gate.sh%s)\n' "$again"
fi
exit "$failed"
