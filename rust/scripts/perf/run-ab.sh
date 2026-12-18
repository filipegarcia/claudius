#!/usr/bin/env bash
# Paired A/B timing of two or more servers on one perf world: starts each on
# its own port (3196, 3197, ...), all at once, runs ab.mjs against them
# AB_RUNS times (one JSON line each), then stops every server and everything
# it spawned. A server is a Rust binary (`claudius --no-next`) or a TS
# checkout: a directory with a production build (`.next/BUILD_ID`), which
# runs `next start` from its own node_modules, e.g. main's for
# compare-main.sh. The servers run as run-backend.sh's do: through
# clean-env.sh, HOME and CLAUDE_CONFIG_DIR in the world, the updater off,
# claude = /usr/bin/false; any other variable set here reaches all of them
# (e.g. _RJEM_MALLOC_CONF). Logs go to <world>/ab-<label>.log.
# usage: run-ab.sh <world> <label>=<binary|checkout> <label>=<binary|checkout> [...]
#   AB_RUNS   paired runs (default 1)
#   ab.mjs reads PERF_QUERY, AB_ONLY, AB_CONC, AB_N_SCALE and AB_REPS (see
#   its header). Collect the lines in <results-dir>/perf-ab.jsonl;
#   summarize.mjs prints them. The first label is the one the ratios divide by.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
rust_dir="$(cd "$here/../.." && pwd -P)"
if [[ $# -lt 3 ]]; then sed -n '2,/^set -euo/{/^set -euo/d;s/^# \{0,1\}//;p;}' "$0" >&2; exit 2; fi
world=$1; shift
runs="${AB_RUNS:-1}"
if [[ ! "$runs" =~ ^[1-9][0-9]*$ ]]; then echo "AB_RUNS must be a whole number >= 1" >&2; exit 2; fi
export PATH=/opt/homebrew/opt/node@22/bin:/opt/homebrew/bin:$PATH
world="$(cd "$world" && pwd -P)"
if [[ ! -f "$world/.perf-world" ]]; then echo "not a perf world: $world" >&2; exit 1; fi
home="$world/home"
# setup-world.sh's seeded LiteLLM price cache, made fresh: both backends
# refetch LiteLLM's table from the network only when it is over 24 h old.
prices="$home/.claude/.claudius-litellm-prices.json"
if [[ -f "$prices" ]]; then touch "$prices"; else echo "warning: no $prices, so the servers fetch LiteLLM's prices (make the world with setup-world.sh)" >&2; fi
labels=(); bins=(); seen=" "
for a in "$@"; do
  label="${a%%=*}"; bin="${a#*=}"
  if [[ "$a" != *=* || ! "$label" =~ ^[A-Za-z0-9._-]+$ ]]; then echo "expected <label>=<binary|checkout> (label: letters, digits, . _ -): $a" >&2; exit 2; fi
  if [[ "$seen" == *" $label "* ]]; then echo "label used twice: $label" >&2; exit 2; fi
  if [[ -d "$bin" ]]; then
    bin="$(cd "$bin" && pwd -P)"
    [[ -x "$bin/node_modules/.bin/next" ]] || { echo "no next in $bin/node_modules" >&2; exit 1; }
    [[ -f "$bin/.next/BUILD_ID" ]] || { echo "no production build in $bin (next build)" >&2; exit 1; }
  elif [[ ! -x "$bin" ]]; then echo "no binary at $bin" >&2; exit 1; fi
  labels+=("$label"); bins+=("$bin"); seen+="$label "
done
for i in "${!labels[@]}"; do
  port=$((3196 + i))
  if curl -s -o /dev/null --max-time 1 "http://127.0.0.1:$port/"; then echo "port $port busy" >&2; exit 1; fi
done
envs=(HOME="$home" CLAUDE_CONFIG_DIR="$home/.claude" CLAUDIUS_UPDATER_DISABLED=1 CLAUDIUS_CLAUDE_BIN=/usr/bin/false)
pids=()
descendants() { local k; for k in $(pgrep -P "$1" || true); do echo "$k"; descendants "$k"; done; }
wait_gone() { local left="$*" alive k; for _ in $(seq 1 100); do [[ -z "$left" ]] && return 0; alive=""; for k in $left; do kill -0 "$k" 2>/dev/null && alive+=" $k"; done; left="${alive# }"; [[ -n "$left" ]] && sleep 0.1; done; return 0; }
# (bash 3.2 with set -u: an empty array must be expanded as ${a[@]+"${a[@]}"}.)
stop() {
  local all="" p
  for p in ${pids[@]+"${pids[@]}"}; do all+=" $p $(descendants "$p" | tr '\n' ' ')"; done
  [[ -z "${all// /}" ]] && return 0
  # shellcheck disable=SC2086
  kill $all 2>/dev/null || true
  for p in ${pids[@]+"${pids[@]}"}; do wait "$p" 2>/dev/null || true; done
  # shellcheck disable=SC2086
  wait_gone $all
}
trap stop EXIT
args=()
for i in "${!labels[@]}"; do
  port=$((3196 + i))
  if [[ -d "${bins[$i]}" ]]; then
    (cd "${bins[$i]}" && exec "$rust_dir/scripts/clean-env.sh" env "${envs[@]}" NEXT_TELEMETRY_DISABLED=1 "${bins[$i]}/node_modules/.bin/next" start -p "$port") > "$world/ab-${labels[$i]}.log" 2>&1 &
  else
    "$rust_dir/scripts/clean-env.sh" env "${envs[@]}" "${bins[$i]}" --port "$port" --no-next > "$world/ab-${labels[$i]}.log" 2>&1 &
  fi
  pids+=($!); args+=("${labels[$i]}=http://127.0.0.1:$port")
done
for i in "${!labels[@]}"; do
  until curl -fs -o /dev/null --max-time 2 "http://127.0.0.1:$((3196 + i))/api/workspaces"; do
    kill -0 "${pids[$i]}" 2>/dev/null || { echo "${labels[$i]} died" >&2; tail -20 "$world/ab-${labels[$i]}.log" >&2; exit 1; }
    sleep 0.05
  done
done
for _ in $(seq 1 "$runs"); do node "$here/ab.mjs" "${args[@]}"; done
