#!/usr/bin/env bash
# Start one backend on a perf world, time it to its first API answer, then
# (mode=bench) run a probe against it, or (mode=start) just stop it. Prints
# one JSON line per step. The server gets HOME and CLAUDE_CONFIG_DIR inside
# the world, the updater off and the agent env stripped (clean-env.sh), so it
# never reads or writes the real ~/.claude.
# usage: run-backend.sh <ts|rust> <world> <port> <bench|start>
#   PROBE     the probe for mode=bench: bench.mjs (default), phase-probe.mjs,
#             hol-probe.mjs
#   RUST_BIN  the claudius binary (default rust/target/release/claudius)
#   REPO      the checkout `next start` serves (default: this repo; it needs
#             a production build first, `bun run build`)
set -euo pipefail
kind=$1; world=$2; port=$3; mode=$4
here="$(cd "$(dirname "$0")" && pwd -P)"
rust_dir="$(cd "$here/../.." && pwd -P)"
REPO="${REPO:-$(cd "$rust_dir/.." && pwd -P)}"
RUST_BIN="${RUST_BIN:-$rust_dir/target/release/claudius}"
export PATH=/opt/homebrew/opt/node@22/bin:$HOME/.bun/bin:/opt/homebrew/bin:$PATH
world="$(cd "$world" && pwd -P)"
if [[ ! -f "$world/.perf-world" ]]; then echo "not a perf world: $world" >&2; exit 1; fi
home="$world/home"
# setup-world.sh's seeded LiteLLM price cache, made fresh: both backends
# refetch LiteLLM's table from the network only when it is over 24 h old.
prices="$home/.claude/.claudius-litellm-prices.json"
if [[ -f "$prices" ]]; then touch "$prices"; else echo "warning: no $prices, so the server fetches LiteLLM's prices (make the world with setup-world.sh)" >&2; fi
if curl -s -o /dev/null --max-time 1 "http://127.0.0.1:$port/"; then echo "port $port busy" >&2; exit 1; fi
case $kind in
  ts) [[ -x "$REPO/node_modules/.bin/next" ]] || { echo "no next in $REPO/node_modules" >&2; exit 1; } ;;
  rust) [[ -x "$RUST_BIN" ]] || { echo "no binary at $RUST_BIN (cargo build --release -p claudius-server)" >&2; exit 1; } ;;
  *) echo "kind must be ts or rust" >&2; exit 2 ;;
esac
# No request here starts a session; a claude that did would fail, not run.
envs=(HOME="$home" CLAUDE_CONFIG_DIR="$home/.claude" NEXT_TELEMETRY_DISABLED=1 CLAUDIUS_UPDATER_DISABLED=1)
t0=$(perl -MTime::HiRes=time -e 'printf "%d\n", time*1000')
if [[ $kind == ts ]]; then
  (cd "$REPO" && exec "$rust_dir/scripts/clean-env.sh" env "${envs[@]}" "$REPO/node_modules/.bin/next" start -p "$port") > "$world/$kind.log" 2>&1 &
else
  "$rust_dir/scripts/clean-env.sh" env "${envs[@]}" CLAUDIUS_CLAUDE_BIN=/usr/bin/false "$RUST_BIN" --port "$port" --no-next > "$world/$kind.log" 2>&1 &
fi
pid=$!
descendants() { local k; for k in $(pgrep -P "$1" || true); do echo "$k"; descendants "$k"; done; }
wait_gone() { local left="$*" alive k; for _ in $(seq 1 100); do [[ -z "$left" ]] && return 0; alive=""; for k in $left; do kill -0 "$k" 2>/dev/null && alive+=" $k"; done; left="${alive# }"; [[ -n "$left" ]] && sleep 0.1; done; return 0; }
flushes() { pgrep -f "next/dist/telemetry/detached-flush.js" | sort || true; }
stop() {
  local tree old
  tree=$(descendants "$pid"); old=$(flushes)
  # shellcheck disable=SC2086
  kill "$pid" $tree 2>/dev/null || true; wait "$pid" 2>/dev/null || true
  # shellcheck disable=SC2086
  wait_gone "$pid" $tree
  # shellcheck disable=SC2046
  wait_gone $(comm -13 <(echo "$old") <(flushes))
}
trap stop EXIT
until curl -fs -o /dev/null --max-time 2 "http://127.0.0.1:$port/api/workspaces"; do
  kill -0 $pid 2>/dev/null || { echo "server died" >&2; tail -20 "$world/$kind.log" >&2; exit 1; }
  sleep 0.01
done
t1=$(perl -MTime::HiRes=time -e 'printf "%d\n", time*1000')
echo "{\"kind\":\"$kind\",\"readyMs\":$((t1 - t0))}"
if [[ $mode == bench ]]; then node "$here/${PROBE:-bench.mjs}" "http://127.0.0.1:$port" "$pid" "$kind"; fi
