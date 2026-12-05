#!/usr/bin/env bash
# Perf world: a temp HOME holding Claude Code's projects dir and Claudius's
# workspaces.json, and a clone of this repo as the one workspace (a real repo
# for the git and files routes).
#
# The sessions are synthetic by default: 35 transcripts from
# gen-transcripts.mjs (seeded, byte-identical run to run; about 245 MB, one of
# 107 MB, a 1.7 MB median). --transcripts DIR copies DIR's top-level *.jsonl
# instead (a read-only source), e.g. a real project's. Nothing outside the
# world is written, and nothing under ~/.claude is read unless --transcripts
# points there.
#
# The world's LiteLLM price cache (home/.claude/.claudius-litellm-prices.json)
# is seeded from the checkout's lib/server/litellm-prices.json by
# seed-prices.mjs, so no server fetches LiteLLM's table during a run and the
# cost answers stay the same from the first call on. The run scripts touch it
# before each server starts (both backends refetch only past 24 h).
#
# usage: setup-world.sh [--transcripts DIR] [--seed S] [--scale F]
#                       [--project REPO] [--rev REV] [WORLD]
#   WORLD      default rust/target/perf/world (gitignored, survives reboots)
#   --seed     generator seed (default perf-1); --scale shrinks it (0.1 = 25 MB)
#   --project  the repo to clone as the workspace (default: this one)
#   --rev      check that commit out in the clone (default: the repo's HEAD)
#   REPO       the checkout whose lib/server/litellm-prices.json seeds the
#              price cache (default: this one, the one the binary embeds)
# Remove the world with clean-world.sh WORLD.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
rust_dir="$(cd "$here/../.." && pwd -P)"
transcripts=""; seed="perf-1"; scale="1"; project=""; rev=""; world=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --transcripts) transcripts="$2"; shift 2 ;;
    --seed) seed="$2"; shift 2 ;;
    --scale) scale="$2"; shift 2 ;;
    --project) project="$2"; shift 2 ;;
    --rev) rev="$2"; shift 2 ;;
    -h|--help) sed -n '2,/^set -euo/{/^set -euo/d;s/^# \{0,1\}//;p;}' "$0"; exit 0 ;;
    -*) echo "unknown option: $1" >&2; exit 2 ;;
    *) world="$1"; shift ;;
  esac
done
world="${world:-$rust_dir/target/perf/world}"
if [[ -e "$world" ]]; then echo "exists: $world (remove it with clean-world.sh)" >&2; exit 1; fi
if [[ -n "$transcripts" ]] && ! compgen -G "$transcripts/*.jsonl" > /dev/null; then
  echo "no *.jsonl in $transcripts" >&2; exit 1
fi
project="${project:-$(git -C "$here" rev-parse --show-toplevel)}"
prices_src="${REPO:-$rust_dir/..}/lib/server/litellm-prices.json"
if [[ ! -f "$prices_src" ]]; then echo "no price snapshot at $prices_src" >&2; exit 1; fi
export PATH="/opt/homebrew/opt/node@22/bin:$PATH"

mkdir -p "$world"; world="$(cd "$world" && pwd -P)"
touch "$world/.perf-world"
done_ok=0
trap '[[ $done_ok == 1 ]] || rm -rf "$world"' EXIT

proj="$world/proj"; home="$world/home"
git clone -q --no-hardlinks "$project" "$proj"
if [[ -n "$rev" ]]; then git -C "$proj" checkout -q "$rev"; fi
mkdir -p "$home/.claude/.claudius"
# The SDK's project dir name (every non-alphanumeric char a dash); past 200
# chars it is hashed, which the search route's name never is.
encoded="$(printf '%s' "$proj" | sed 's/[^a-zA-Z0-9]/-/g')"
if (( ${#encoded} > 200 )); then echo "world path too long (over 200 chars encoded): $proj" >&2; exit 1; fi
sessions="$home/.claude/projects/$encoded"
mkdir -p "$sessions"
if [[ -n "$transcripts" ]]; then
  cp "$transcripts"/*.jsonl "$sessions/"
  source_kind="copied from $transcripts"
else
  branch="$(git -C "$proj" rev-parse --abbrev-ref HEAD)"
  node "$here/gen-transcripts.mjs" --out "$sessions" --cwd "$proj" --seed "$seed" --scale "$scale" --branch "$branch" > "$world/transcripts.json"
  source_kind="synthetic (seed $seed, scale $scale; stats in $world/transcripts.json)"
fi

id=wks_be0c4be0c4be; now=$(($(date +%s) * 1000))
cat > "$home/.claude/.claudius/workspaces.json" <<JSON
{"version":1,"activeId":"$id","workspaces":[{"id":"$id","name":"perf","rootPath":"$proj","icon":{"kind":"letter","letter":"P","color":"#d97757"},"createdAt":$now,"updatedAt":$now,"lastOpenedAt":$now,"defaults":{"permissionMode":"default","model":"haiku"}}]}
JSON
prices="$(node "$here/seed-prices.mjs" "$prices_src" "$home/.claude/.claudius-litellm-prices.json")"
done_ok=1
bytes=$(find "$sessions" -maxdepth 1 -name '*.jsonl' -exec stat -f %z {} + | awk '{s += $1} END {print s}')
echo "world=$world proj=$proj sessions=$(find "$sessions" -maxdepth 1 -name '*.jsonl' | wc -l | tr -d ' ') bytes=$bytes files=$(git -C "$proj" ls-files | wc -l | tr -d ' ') transcripts: $source_kind; prices: $prices"
