#!/usr/bin/env bash
# Remove a perf world that setup-world.sh made (it must hold the .perf-world
# marker, so a wrong path is refused rather than deleted).
# usage: clean-world.sh [WORLD]   (default rust/target/perf/world)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
rust_dir="$(cd "$here/../.." && pwd -P)"
world="${1:-$rust_dir/target/perf/world}"
if [[ ! -e "$world" ]]; then echo "no world at $world"; exit 0; fi
if [[ ! -f "$world/.perf-world" ]]; then echo "not a perf world (no .perf-world marker): $world" >&2; exit 1; fi
rm -rf "$world"
echo "removed $world"
