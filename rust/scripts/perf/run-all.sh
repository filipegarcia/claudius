#!/usr/bin/env bash
# The whole benchmark on one world, one server at a time:
#   perf-results.jsonl  5 cold starts per backend (alternating), then the
#                       full bench twice each (ABAB)
#   perf-phases.jsonl   the phase probe (memory per request kind), each backend
#   perf-hol.jsonl      the head-of-line probe, each backend
# usage: run-all.sh <world> <out-dir> [ts|rust|both]   (default both)
#   Ports: TS 3192, Rust 3193. The TS side needs `bun run build` first and must
#   run from a terminal outside the Claudius desktop app.
set -euo pipefail
P="$(cd "$(dirname "$0")" && pwd -P)"
world=$1; out=$2; which=${3:-both}
case $which in
  both) kinds=(ts rust) ;;
  ts|rust) kinds=("$which") ;;
  *) echo "backends: ts, rust or both" >&2; exit 2 ;;
esac
port() { if [[ $1 == ts ]]; then echo 3192; else echo 3193; fi; }
mkdir -p "$out"
res="$out/perf-results.jsonl"; : > "$res"
for _ in 1 2 3 4 5; do
  for k in "${kinds[@]}"; do "$P/run-backend.sh" "$k" "$world" "$(port "$k")" start >> "$res"; done
done
for _ in 1 2; do
  for k in "${kinds[@]}"; do "$P/run-backend.sh" "$k" "$world" "$(port "$k")" bench >> "$res"; done
done
echo DONE >> "$res"
: > "$out/perf-phases.jsonl"; : > "$out/perf-hol.jsonl"
for k in "${kinds[@]}"; do
  PROBE=phase-probe.mjs "$P/run-backend.sh" "$k" "$world" "$(port "$k")" bench >> "$out/perf-phases.jsonl"
done
for k in "${kinds[@]}"; do
  PROBE=hol-probe.mjs "$P/run-backend.sh" "$k" "$world" "$(port "$k")" bench >> "$out/perf-hol.jsonl"
done
echo "wrote $res $out/perf-phases.jsonl $out/perf-hol.jsonl"
