#!/usr/bin/env bash
# Today's shippable shape: the Rust front door (:3195) with `next start`
# serving the pages (:3194), both under one parent so bench.mjs sums their
# RSS and CPU. The bench runs through the Rust port. Also times a page load
# (/<wks>) through each port. Prints JSON lines (perf-combo.jsonl).
# usage: run-combo.sh <world>
#   RUST_BIN, REPO as in run-backend.sh. Needs `bun run build` first, and a
#   terminal outside the Claudius desktop app.
set -euo pipefail
world=$1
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
for port in 3194 3195; do
  if curl -s -o /dev/null --max-time 1 "http://127.0.0.1:$port/"; then echo "port $port busy" >&2; exit 1; fi
done
envs=(HOME="$home" CLAUDE_CONFIG_DIR="$home/.claude" NEXT_TELEMETRY_DISABLED=1 CLAUDIUS_UPDATER_DISABLED=1)
# shellcheck disable=SC2016
"$rust_dir/scripts/clean-env.sh" env "${envs[@]}" CLAUDIUS_RUST_SCHEDULER=1 CLAUDIUS_CLAUDE_BIN=/usr/bin/false REPO="$REPO" RUST_BIN="$RUST_BIN" bash -c '
  (cd "$REPO" && exec ./node_modules/.bin/next start -p 3194) &
  "$RUST_BIN" --port 3195 --next http://127.0.0.1:3194 &
  wait' > "$world/combo.log" 2>&1 &
pid=$!
descendants() { local k; for k in $(pgrep -P "$1" || true); do echo "$k"; descendants "$k"; done; }
wait_gone() { local left="$*" alive k; for _ in $(seq 1 100); do [[ -z "$left" ]] && return 0; alive=""; for k in $left; do kill -0 "$k" 2>/dev/null && alive+=" $k"; done; left="${alive# }"; [[ -n "$left" ]] && sleep 0.1; done; return 0; }
flushes() { pgrep -f "next/dist/telemetry/detached-flush.js" | sort || true; }
stop() {
  local tree old
  tree=$(descendants "$pid"); old=$(flushes)
  # shellcheck disable=SC2086
  kill $tree "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true
  # shellcheck disable=SC2086
  wait_gone "$pid" $tree
  # shellcheck disable=SC2046
  wait_gone $(comm -13 <(echo "$old") <(flushes))
}
trap stop EXIT
until curl -fs -o /dev/null --max-time 2 http://127.0.0.1:3195/api/workspaces && curl -fs -o /dev/null --max-time 2 http://127.0.0.1:3194/api/workspaces; do
  kill -0 $pid 2>/dev/null || { echo "servers died" >&2; tail -20 "$world/combo.log" >&2; exit 1; }
  sleep 0.05
done
node "$here/bench.mjs" http://127.0.0.1:3195 "$pid" "rust+next(pages)"
for port in 3194 3195; do
  ts=$(for _ in $(seq 1 30); do curl -s -o /dev/null -w "%{time_total}\n" "http://127.0.0.1:$port/wks_be0c4be0c4be"; done | sort -n | sed -n 15p)
  echo "{\"page\":\"/wks_be0c4be0c4be via :$port\",\"medianSec\":$ts}"
done
