#!/usr/bin/env bash
# The marketing shots don't depend on the machine's time zone (T07b2e1):
# build claudius-app's `site_shots` example, draw every shot under two zones
# far apart, and compare the PNGs byte for byte. The example pins its own
# zone (UTC) and every clock it draws, so the two runs must match; without
# that, chat.png's greeting, the transcripts' stamps, sessions.png's untitled
# rows and cost.png's days follow the machine.
#
#   rust/scripts/site-shots-zones.sh [out-dir] [scene]
#
# out-dir (default: a new temp dir) gets one sub-dir per zone, kept for a
# look; scene keeps only the shots whose name starts with it, as the
# example's own argument does. Exits 1 if any PNG differs or a run drew
# none. A shot that differs is drawn again under both zones (up to 3 times)
# before it fails: sessions.png has a run-to-run flake of its own (one
# pixel, one level, from time to time in either zone), which never matches
# again where a zone shows. Metal draws the shots offscreen: macOS only, no
# window opens. From a shell inside Claudius or a Claude Code session, run
# it through rust/scripts/clean-env.sh.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
app="$here/../app"
out="${1:-$(mktemp -d)}"
scene="${2:-}"
zones=(America/Los_Angeles Asia/Tokyo)
mkdir -p "$out"
out="$(cd "$out" && pwd)"

cd "$app"
cargo build -p claudius-app --example site_shots
bin="$(cd "$app/target/debug/examples" && pwd)/site_shots"

dirs=()
for zone in "${zones[@]}"; do
  dir="$out/${zone//\//-}"
  rm -rf "$dir"
  echo "site-shots-zones: TZ=$zone -> $dir" >&2
  TZ="$zone" "$bin" "$dir" ${scene:+"$scene"} > /dev/null
  dirs+=("$dir")
done

first="${dirs[0]}"
shopt -s nullglob
shots=("$first"/*.png)
if [ "${#shots[@]}" -eq 0 ]; then
  echo "site-shots-zones: TZ=${zones[0]} drew no PNG" >&2
  exit 1
fi
status=0
for other in "${dirs[@]:1}"; do
  # The same names on both sides.
  if ! diff <(cd "$first" && ls -1 ./*.png) <(cd "$other" && ls -1 ./*.png) > /dev/null; then
    echo "site-shots-zones: the runs drew different shots ($first, $other)" >&2
    status=1
  fi
  for png in "${shots[@]}"; do
    name="$(basename "$png")"
    cmp -s "$png" "$other/$name" && continue
    # Again, that shot alone, under both zones.
    matched=""
    for try in 1 2 3; do
      for zone in "${zones[0]}" "$(basename "$other" | tr - /)"; do
        rm -rf "$out/retry-$try-${zone//\//-}"
        TZ="$zone" "$bin" "$out/retry-$try-${zone//\//-}" "${name%.png}" > /dev/null
      done
      if cmp -s "$out/retry-$try-${zones[0]//\//-}/$name" "$out/retry-$try-$(basename "$other")/$name"; then
        matched="$try"
        break
      fi
    done
    if [ -n "$matched" ]; then
      echo "site-shots-zones: $name differed once, then matched (draw $matched again): a run-to-run flake, not the zone" >&2
    else
      echo "site-shots-zones: $name differs between ${zones[0]} and $(basename "$other" | tr - /)" >&2
      status=1
    fi
  done
done
if [ "$status" -eq 0 ]; then
  echo "site-shots-zones: ${#shots[@]} PNGs byte-identical under ${zones[*]}"
fi
exit "$status"
