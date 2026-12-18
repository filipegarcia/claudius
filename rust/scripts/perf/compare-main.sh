#!/usr/bin/env bash
# The released TS backend (main) against the Rust port, on one synthetic perf
# world, in one command. Each side is built from a clean, detached checkout,
# so the working tree's uncommitted changes (other agents' included) never
# reach either side:
#   TS    a worktree of MAIN_REV (default origin/main): bun install, a
#         production `next build`, served by `next start` (Node 22)
#   Rust  a worktree of PORT_REV (default HEAD): cargo build --release of
#         claudius-server, served as `claudius --no-next`
# Then, on the world (setup-world.sh's synthetic one, made if missing):
#   run-all.sh ... both    cold starts, the bench twice each (ABAB), the phase
#                          and head-of-line probes, the memory budget
#   run-ab.sh ts= rust=    the paired timer: both servers side by side, every
#                          timed call sent to each in turn, so the agents'
#                          load swings hit both alike (AB_RUNS runs)
# and writes <out>/summary.md (summarize.mjs) and <out>/meta.json (the two
# commits, the machine, the load). The checkouts are reused: a step is
# skipped when its stamp says it already ran for the same commit.
#
# Isolation: every server runs through clean-env.sh with HOME and
# CLAUDE_CONFIG_DIR inside the world, the updater off and no claude CLI;
# nothing reads or writes the real ~/.claude. The checkouts live next to the
# repo, outside it (Next infers its root from the nearest lockfiles), and the
# builds run niced. PERF_GUARD_PID (e.g. the desktop app's next-server) stops
# the whole run as soon as that process is gone.
#
# usage: compare-main.sh [OUT]   (default results/<date>-main-vs-port)
#   PERF_DIR       where the checkouts go (default <repo>/../claudius-perf)
#   MAIN_REV       the TS commit (default origin/main, fetched first)
#   PORT_REV       the Rust commit (default HEAD)
#   RUST_BIN       use this claudius binary instead of building PORT_REV
#   WORLD          the perf world (default rust/target/perf/world)
#   AB_RUNS        paired runs (default 2); 0 skips the paired timer
#   SKIP_ALL=1     skip run-all.sh (only the paired timer)
#   PERF_GUARD_PID abort when this process exits
#   NO_FETCH=1     don't fetch origin first
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
rust_dir="$(cd "$here/../.." && pwd -P)"
repo="$(cd "$rust_dir/.." && pwd -P)"
export PATH="/opt/homebrew/opt/node@22/bin:$HOME/.bun/bin:$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
perf_dir="${PERF_DIR:-$(cd "$repo/.." && pwd -P)/claudius-perf}"
main_dir="$perf_dir/main-ts"; port_dir="$perf_dir/port-src"
world="${WORLD:-$rust_dir/target/perf/world}"
out="${1:-$here/results/$(date +%F)-main-vs-port}"
ab_runs="${AB_RUNS:-2}"
log() { printf '\n== %s  %s\n' "$(date +%T)" "$*" >&2; }
load1() { sysctl -n vm.loadavg | awk '{print $2}'; }

for c in node bun git curl; do command -v "$c" > /dev/null || { echo "need $c on PATH" >&2; exit 1; }; done
[[ -n "${RUST_BIN:-}" ]] || command -v cargo > /dev/null || { echo "need cargo (or RUST_BIN)" >&2; exit 1; }
[[ "$(node -p 'process.versions.node.split(".")[0]')" == 22 ]] || echo "warning: node $(node --version), not 22" >&2

if [[ -n "${PERF_GUARD_PID:-}" ]]; then
  kill -0 "$PERF_GUARD_PID" 2>/dev/null || { echo "PERF_GUARD_PID $PERF_GUARD_PID isn't running" >&2; exit 1; }
  me=$$
  (
    while kill -0 "$PERF_GUARD_PID" 2>/dev/null && kill -0 "$me" 2>/dev/null; do sleep 1; done
    kill -0 "$me" 2>/dev/null || exit 0
    echo "compare-main.sh: guard process $PERF_GUARD_PID is gone; stopping the run" >&2
    tree() { local k; for k in $(pgrep -P "$1" || true); do tree "$k"; echo "$k"; done; }
    # The run's processes, children first; never this watcher itself.
    for k in $(tree "$me"); do [[ "$k" == "$BASHPID" ]] || kill -TERM "$k" 2>/dev/null || true; done
    kill -TERM "$me" 2>/dev/null || true
  ) &
fi

# A detached worktree of REV at DIR, refused if it has local changes.
checkout() {
  local dir=$1 rev=$2 sha
  sha="$(git -C "$repo" rev-parse --verify "$rev^{commit}")"
  if [[ ! -e "$dir" ]]; then
    mkdir -p "$(dirname "$dir")"
    git -C "$repo" worktree add -q --detach "$dir" "$sha"
  else
    [[ -z "$(git -C "$dir" status --porcelain --untracked-files=no)" ]] || { echo "local changes in $dir; refusing to move it" >&2; exit 1; }
    [[ "$(git -C "$dir" rev-parse HEAD)" == "$sha" ]] || git -C "$dir" checkout -q --detach "$sha"
  fi
  echo "$sha"
}
stamp_ok() { [[ -f "$1" && "$(cat "$1")" == "$2" ]]; }

[[ -n "${NO_FETCH:-}" ]] || { log "fetch origin"; git -C "$repo" fetch -q origin; }
main_sha="$(checkout "$main_dir" "${MAIN_REV:-origin/main}")"
log "TS: main ${main_sha:0:8} in $main_dir"
lock_sum="$(shasum -a 256 "$main_dir/bun.lock" | cut -c1-64)"
if ! stamp_ok "$main_dir/node_modules/.perf-installed" "$lock_sum"; then
  log "TS: bun install"
  (cd "$main_dir" && "$rust_dir/scripts/clean-env.sh" bun install --frozen-lockfile)
  echo "$lock_sum" > "$main_dir/node_modules/.perf-installed"
fi
if ! stamp_ok "$main_dir/.next/.perf-built-from" "$main_sha" || [[ ! -f "$main_dir/.next/BUILD_ID" ]]; then
  log "TS: next build (niced)"
  (cd "$main_dir" && nice -n 10 "$rust_dir/scripts/clean-env.sh" env -u TURBOPACK -u NEXT_DEPLOYMENT_ID \
    NODE_ENV=production NEXT_TELEMETRY_DISABLED=1 "$main_dir/node_modules/.bin/next" build)
  echo "$main_sha" > "$main_dir/.next/.perf-built-from"
fi

if [[ -n "${RUST_BIN:-}" ]]; then
  port_sha="unknown"; PERF_RUST_BIN_KIND="RUST_BIN"
else
  PERF_RUST_BIN_KIND="release build of the rev"
  port_sha="$(checkout "$port_dir" "${PORT_REV:-HEAD}")"
  log "Rust: port ${port_sha:0:8} in $port_dir"
  RUST_BIN="$port_dir/rust/target/release/claudius"
  if ! stamp_ok "$port_dir/rust/target/.perf-built-from" "$port_sha" || [[ ! -x "$RUST_BIN" ]]; then
    log "Rust: cargo build --release -p claudius-server (niced)"
    (cd "$port_dir/rust" && CARGO_INCREMENTAL=0 nice -n 10 cargo build --release -q -p claudius-server)
    echo "$port_sha" > "$port_dir/rust/target/.perf-built-from"
  fi
fi
export RUST_BIN REPO="$main_dir" PERF_RUST_BIN_KIND

if [[ ! -f "$world/.perf-world" ]]; then
  log "world: setup-world.sh $world"
  "$here/setup-world.sh" "$world"
fi
mkdir -p "$out"
load_start="$(load1)"

if [[ -z "${SKIP_ALL:-}" ]]; then
  log "run-all.sh (both backends, one at a time; about 10 min)"
  "$here/run-all.sh" "$world" "$out" both
fi
if [[ "$ab_runs" != 0 ]]; then
  log "run-ab.sh ts=main rust=port x$ab_runs (side by side)"
  AB_RUNS="$ab_runs" "$here/run-ab.sh" "$world" ts="$main_dir" rust="$RUST_BIN" > "$out/perf-ab.jsonl"
fi

node -e '
  const [out, mainSha, portSha, mainRev, portRev, l0, l1, world] = process.argv.slice(1);
  const os = require("node:os"), cp = require("node:child_process"), fs = require("node:fs");
  const sh = (c) => { try { return cp.execSync(c, { encoding: "utf8" }).trim(); } catch { return null; } };
  const meta = {
    date: new Date().toISOString(),
    ts: { rev: mainRev, commit: mainSha, next: require(process.env.REPO + "/node_modules/next/package.json").version, node: process.version },
    rust: { rev: portRev, commit: portSha, binary: process.env.PERF_RUST_BIN_KIND, bytes: fs.statSync(process.env.RUST_BIN).size },
    machine: { cpu: sh("sysctl -n machdep.cpu.brand_string") ?? os.cpus()[0]?.model, cores: os.cpus().length,
      memGiB: Math.round(os.totalmem() / 2 ** 30), os: sh("sw_vers -productVersion") ?? os.release() },
    load1: { start: Number(l0), end: Number(l1) },
    world: { transcripts: fs.existsSync(world + "/transcripts.json") ? "synthetic" : "copied" },
  };
  fs.writeFileSync(out + "/meta.json", JSON.stringify(meta, null, 2) + "\n");
' "$out" "$main_sha" "$port_sha" "${MAIN_REV:-origin/main}" "${PORT_REV:-HEAD}" "$load_start" "$(load1)" "$world"

node "$here/summarize.mjs" "$out" > "$out/summary.md"
log "wrote $out (summary.md, meta.json, perf-*.jsonl)"
if [[ -z "${SKIP_ALL:-}" ]]; then
  node "$here/check-budget.mjs" --require-ts "$out" || echo "compare-main.sh: the memory budget check FAILED (above)" >&2
fi
cat "$out/summary.md"
