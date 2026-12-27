#!/usr/bin/env bash
# scripts/update-pipeline.sh — single cron entrypoint that runs BOTH
# update pipelines back-to-back in one firing:
#
#   1. SDK updater (scripts/sdk-update/run.sh) — bumps
#      @anthropic-ai/claude-agent-sdk. Via the orchestrator's "combined
#      mode" it ALSO absorbs a claude-code parity tag-along when both
#      have a new release, shipping them as one PR.
#   2. CC parity   (scripts/cc-parity/run.sh)  — handles a standalone
#      claude-code release when there was no SDK bump to combine with.
#
# Order matters: SDK first. When BOTH have updates the SDK half does
# them together and advances cc-parity state, so the CC half then noops
# — no double work. If the combined run FAILS (e.g. CI stays red) it
# leaves cc-parity state un-advanced, but the CC half STILL noops: its
# check.ts sees the open combined PR already carrying that claude-code
# version and defers, so the combined PR is retried/updated in place
# instead of a second cc-parity PR being opened. When only claude-code
# moved, the SDK half noops and the CC half does the work.
#
# Concurrency: each child takes the SHARED single-instance lock itself
# (scripts/lib/run-lock.sh — portable, no flock, works on macOS), so a
# firing that runs long cleanly blocks the next hour's firing. This
# wrapper holds no lock of its own; it just runs the two children in
# sequence and always runs BOTH (one failing must not skip the other).
#
# ─── Install (one cron line for both) ────────────────────────────────
#   make update-install-cron        # 0 * * * * → this script
#
# ─── Required commands on PATH ───────────────────────────────────────
#   bun, git, gh, curl. macOS-friendly — no flock needed.
#
# ─── Base branch ─────────────────────────────────────────────────────
#   Both pipelines work against `main` unless PIPELINE_BASE_BRANCH names
#   another branch (set it in .claudius/sdk-updater/env). This script reads
#   it from that env file too, before the self-sync below, and keeps the
#   checkout on that branch instead of main. See scripts/lib/base-branch.mjs
#   and "Running the pipeline on another branch" in scripts/sdk-update/README.md.

# NOT `set -e`: a non-zero exit from the first pipeline must not stop us
# from running the second. We capture and report each rc explicitly.
set -uo pipefail

# Repo root = parent of this script's directory (this file lives in
# scripts/, one level down — children live in scripts/<name>/, two down).
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# ── macOS / cron PATH ────────────────────────────────────────────────
# cron and launchd run with a minimal PATH (/usr/bin:/bin). bun lives in
# ~/.bun/bin and Homebrew tools (gh, git) in /opt/homebrew/bin (Apple
# Silicon) or /usr/local/bin (Intel). Without this the hourly cron fires
# and silently finds no `bun`, doing nothing. The children inherit this.
export PATH="$HOME/.bun/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

log() { printf '[update-pipeline %s] %s\n' "$(date -u +%FT%TZ)" "$*"; }

# ── Self-logging ─────────────────────────────────────────────────────
# EVERY firing persists its own output, whether it came from cron or
# from `make update-run` by hand. Before this, a manual run's output
# existed only in the operator's terminal scrollback: when the 0.3.224
# firing (2026-08-07) died on an API stall there was nothing on disk to
# read afterwards — `make update-logs` tailed a file that had never been
# created, and the only forensics left were the SDK transcript and the
# state JSON.
#
# Implemented as a re-exec through `tee` rather than `exec > >(tee …)`
# so the parent waits on the pipeline: process substitution can lose the
# final lines when the script exits, which is exactly the tail you need
# after a crash. PIPESTATUS preserves the real exit code.
#
# The cron line therefore no longer redirects into this file — the
# script owns it. `make update-install-cron` migrates a legacy
# `>> …/update-pipeline.log` line automatically; if you keep your own
# redirect into the same file, set UPDATE_PIPELINE_SELF_LOG=0 or every
# line lands twice. (Detecting that case from inside the script is not
# portable: on macOS `stat /dev/stdout` reports the device node, not the
# redirect target, so there is nothing reliable to compare against.)
LOG_FILE="${UPDATE_PIPELINE_LOG:-$ROOT/.claudius/logs/update-pipeline.log}"

if [ "${UPDATE_PIPELINE_SELF_LOG:-1}" != "0" ] && [ -z "${UPDATE_PIPELINE_TEEING:-}" ]; then
  mkdir -p "$(dirname "$LOG_FILE")"
  touch "$LOG_FILE" 2>/dev/null || true
  # One rotation at 16MB so an unattended host can't grow this forever.
  _log_bytes="$(wc -c < "$LOG_FILE" 2>/dev/null | tr -d ' ')"
  if [ "${_log_bytes:-0}" -gt 16777216 ]; then
    mv -f "$LOG_FILE" "$LOG_FILE.1" 2>/dev/null || true
    touch "$LOG_FILE" 2>/dev/null || true
  fi
  export UPDATE_PIPELINE_TEEING=1
  "$0" "$@" 2>&1 | tee -a "$LOG_FILE"
  exit "${PIPESTATUS[0]}"
fi

# ── Stale-process reaper ─────────────────────────────────────────────
# The gate steps now self-timeout (shStreamCapture), but a stall OUTSIDE
# a gate — a wedged git/gh/network call, or an orchestrate the OS froze
# across a sleep — can still leave a process running for hours. The
# run-lock only reclaims DEAD holders; an alive-but-wedged holder blocks
# every later firing, so nothing recovers (this is exactly what stranded
# cc-parity 2.1.197: a hung Playwright held the lock ~10h). This runs
# FIRST, before the lock is contended, and kills any of OUR pipeline
# processes older than RUN_STALL_MAX_AGE_SEC (default 6h — the same
# wall-clock budget the orchestrator gives Claude, so a healthy run is
# never near it). Portable: no GNU `timeout`, macOS bash-3.2 clean.
RUN_STALL_MAX_AGE_SEC="${RUN_STALL_MAX_AGE_SEC:-21600}"

_etime_to_secs() {
  # $1 = ps etime; formats: SS, MM:SS, HH:MM:SS, DD-HH:MM:SS
  awk -v e="$1" 'BEGIN{
    n=split(e, a, /[-:]/); s=0
    if (n==1) s=a[1]
    else if (n==2) s=a[1]*60+a[2]
    else if (n==3) s=a[1]*3600+a[2]*60+a[3]
    else if (n==4) s=a[1]*86400+a[2]*3600+a[3]*60+a[4]
    printf "%d", s
  }'
}

reap_stalled_pipeline() {
  victims=""
  while read -r pid pgid etime cmd; do
    case "$pid" in ''|*[!0-9]*) continue ;; esac
    [ "$pid" = "$$" ] && continue      # never reap this firing…
    [ "$pid" = "$PPID" ] && continue   # …or its launcher
    case "$cmd" in
      *scripts/sdk-update/orchestrate.ts*|*scripts/cc-parity/orchestrate.ts*|\
*scripts/sdk-update/run.sh*|*scripts/cc-parity/run.sh*|\
*scripts/update-pipeline.sh*|*"playwright test"*|*"run test:e2e"*) ;;
      *) continue ;;
    esac
    secs="$(_etime_to_secs "$etime")"
    [ "${secs:-0}" -gt "$RUN_STALL_MAX_AGE_SEC" ] || continue
    log "reaping STALLED pipeline pid=$pid pgid=$pgid age=${secs}s (>${RUN_STALL_MAX_AGE_SEC}s): $cmd"
    victims="$victims ${pid}:${pgid}"
  done <<EOF
$(ps -axo pid=,pgid=,etime=,command= 2>/dev/null)
EOF
  [ -z "$victims" ] && return 0
  # SIGTERM the whole process GROUP of each victim (children spawn as
  # detached groups, e.g. bun→bash→node→chromium), grace, then SIGKILL.
  for v in $victims; do kill -TERM "-${v#*:}" 2>/dev/null || true; done
  sleep 3
  for v in $victims; do
    p="${v%:*}"; pg="${v#*:}"
    if kill -0 "$p" 2>/dev/null; then
      kill -KILL "-${pg}" 2>/dev/null || kill -KILL "$p" 2>/dev/null || true
    fi
  done
  # If we just freed a wedged lock holder, drop the now-orphaned lock dir
  # so this firing can acquire it instead of skipping.
  lockdir="$ROOT/.claudius/run.lock.d"
  if [ -d "$lockdir" ]; then
    lockpid="$(cat "$lockdir/holder.pid" 2>/dev/null || true)"
    if [ -z "$lockpid" ] || ! kill -0 "$lockpid" 2>/dev/null; then
      rm -rf "$lockdir" 2>/dev/null || true
      log "cleared stale run-lock after reaping its holder"
    fi
  fi
}

reap_stalled_pipeline

# ── Base branch (PIPELINE_BASE_BRANCH) ───────────────────────────────
# The children load their env files themselves, after this point, so read
# the one setting the self-sync needs here: what sdk-update/run.sh will see
# after it sources .claudius/sdk-updater/env (the file wins over an inherited
# value, as it does there). Only this variable is taken, in a subshell, so
# nothing else from the file leaks into this script's environment. Unset
# means `main`; a set but empty or unsafe value stops the firing, the same
# rules as scripts/lib/base-branch.mjs.
SDK_ENV_FILE="$ROOT/.claudius/sdk-updater/env"
CC_ENV_FILE="$ROOT/.claudius/cc-parity/env"

# $1 = env file. Prints PIPELINE_BASE_BRANCH as seen after sourcing the file
# (when present) over the current env: its value (possibly empty, which the
# check below rejects), or `main` when it is unset.
_base_branch_after() {
  (
    set +eu
    if [ -f "$1" ]; then
      set -a
      # shellcheck disable=SC1090
      . "$1" >/dev/null 2>&1
      set +a
    fi
    if [ -n "${PIPELINE_BASE_BRANCH+x}" ]; then
      printf '%s' "$PIPELINE_BASE_BRANCH"
    else
      printf 'main'
    fi
  )
}

# $1 = branch name. Same rules as isValidBranchName() in base-branch.mjs.
_valid_base_branch() {
  (
    LC_ALL=C
    case "$1" in
      ''|-*|/*|*/|*.|*..*|*//*|.*|*/.*|*.lock|*.lock/*|HEAD) exit 1 ;;
      *[!A-Za-z0-9._/-]*) exit 1 ;;
    esac
    exit 0
  )
}

PIPELINE_BASE_BRANCH="$(_base_branch_after "$SDK_ENV_FILE")"
if ! _valid_base_branch "$PIPELINE_BASE_BRANCH"; then
  log "ERROR PIPELINE_BASE_BRANCH='$PIPELINE_BASE_BRANCH' is not a branch name the pipeline accepts (letters, digits and . _ / - only; no leading '-' or '/', no '..', '//', trailing '/' or '.', component starting with '.' or ending in '.lock'). Fix or unset it in $SDK_ENV_FILE. Not running."
  exit 1
fi
# Exported so the cc-parity half inherits it when .claudius/cc-parity/env
# exists (its run.sh then sources only that file, not the SDK one).
export PIPELINE_BASE_BRANCH
if [ -f "$CC_ENV_FILE" ]; then
  _cc_base="$(_base_branch_after "$CC_ENV_FILE")"
  if [ "$_cc_base" != "$PIPELINE_BASE_BRANCH" ]; then
    log "WARN $CC_ENV_FILE sets PIPELINE_BASE_BRANCH='$_cc_base' but $SDK_ENV_FILE gives '$PIPELINE_BASE_BRANCH': the cc-parity half will work against '$_cc_base'. Set the same value in both files (or drop it from the cc-parity one)."
  fi
fi
if [ "$PIPELINE_BASE_BRANCH" != "main" ]; then
  log "base branch: $PIPELINE_BASE_BRANCH (PIPELINE_BASE_BRANCH) — branches are cut from and PRs opened into origin/$PIPELINE_BASE_BRANCH"
fi

# ── Self-update: run the base branch's current pipeline code ─────────
# Every script below runs from THIS checkout, and nothing else moves the
# local base branch (`main` unless PIPELINE_BASE_BRANCH says otherwise)
# forward: the orchestrators branch off origin/<base> and only switch back
# to the local base branch when they finish. So the hourly job kept running
# whatever was last pulled by hand. On 2026-11-13 local main sat 18 commits
# behind, and merged pipeline fixes (#365's version rules) would never have
# run. Fast-forward the local base branch to origin/<base> first, then
# re-exec, so the rest of this firing runs the new copy. bash reads a script
# lazily from disk, so carrying on after the file changed underneath it is
# unsafe.
#
# Best-effort and conservative:
#   - only when HEAD is the base branch and no live run holds the shared lock;
#   - `--ff-only`, so it never resets, stashes, or creates a merge commit;
#   - any failure (offline, local commits on the base branch, dirty files the
#     update touches) logs a WARN and the firing carries on with the current code.
# The decision itself doesn't depend on this: check.ts / orchestrate.ts read
# the SDK range from origin/<base> either way (readMainInstalledRange).
self_sync_base() {
  [ -n "${UPDATE_PIPELINE_SYNCED:-}" ] && return 0
  base="$PIPELINE_BASE_BRANCH"
  if [ "$(git rev-parse --abbrev-ref HEAD 2>/dev/null)" != "$base" ]; then
    log "self-sync: HEAD is not $base — skipping (running this checkout's code as-is)"
    return 0
  fi
  holder="$(cat "$ROOT/.claudius/run.lock.d/holder.pid" 2>/dev/null || true)"
  if [ -n "$holder" ] && kill -0 "$holder" 2>/dev/null; then
    log "self-sync: a run is live (pid $holder) — skipping"
    return 0
  fi
  if ! git fetch --quiet origin "$base" 2>/dev/null; then
    log "WARN self-sync: git fetch origin $base failed — running the current checkout's code"
    return 0
  fi
  before="$(git rev-parse HEAD)"
  if ! out="$(git merge --ff-only --quiet "origin/$base" 2>&1)"; then
    log "WARN self-sync: could not fast-forward $base to origin/$base — running STALE pipeline code: $(printf '%s' "$out" | tr '\n' ' ' | cut -c1-300)"
    return 0
  fi
  after="$(git rev-parse HEAD)"
  [ "$before" = "$after" ] && return 0
  log "self-sync: fast-forwarded $base ${before:0:8} → ${after:0:8}; re-executing on the new code"
  export UPDATE_PIPELINE_SYNCED=1
  exec "$ROOT/scripts/update-pipeline.sh" "$@"
}

self_sync_base "$@"

# ── e2e web-server forensics (issue #128) ────────────────────────────
# The gate's Playwright `next dev` server has now died mid-run twice,
# each time taking the rest of the suite with it in a connection-refused
# cascade that reads like dozens of test regressions (2026-08-18: 36
# "failures", every one of them after the server stopped answering).
# scripts/e2e-webserver.sh exists to record the missing cause — exit
# code, timestamps, a memory trail — but playwright.config.ts only
# routes the webServer through it when CLAUDIUS_E2E_WEBSERVER_LOG is
# set, and the env file its comment pointed at
# (.claudius/sdk-updater/env) was never created on this host. So the
# instrumentation added for #128 had never actually run, and the
# recurrence again left nothing behind.
#
# Default it ON here — the one place both pipelines pass through — so a
# cron firing and a hand-run `make update-run` are instrumented alike.
# The children inherit it through their gate spawns. Operators can point
# it elsewhere by exporting their own value, or opt out entirely with
# CLAUDIUS_E2E_WEBSERVER_LOG= (set-but-empty is falsy in the config).
if [ -z "${CLAUDIUS_E2E_WEBSERVER_LOG+x}" ]; then
  export CLAUDIUS_E2E_WEBSERVER_LOG="$ROOT/.claudius/logs/e2e-webserver.log"
fi
if [ -n "${CLAUDIUS_E2E_WEBSERVER_LOG:-}" ]; then
  mkdir -p "$(dirname "$CLAUDIUS_E2E_WEBSERVER_LOG")"
  # Same one-rotation-at-16MB rule as the pipeline log above.
  _ws_bytes="$(wc -c < "$CLAUDIUS_E2E_WEBSERVER_LOG" 2>/dev/null | tr -d ' ')"
  if [ "${_ws_bytes:-0}" -gt 16777216 ]; then
    mv -f "$CLAUDIUS_E2E_WEBSERVER_LOG" "$CLAUDIUS_E2E_WEBSERVER_LOG.1" 2>/dev/null || true
  fi
  log "e2e web-server forensics → $CLAUDIUS_E2E_WEBSERVER_LOG"
fi

log "starting combined update run (sdk-update → cc-parity)"

sdk_rc=0
log "── sdk-update ─────────────────────────────────────"
scripts/sdk-update/run.sh || sdk_rc=$?
log "sdk-update finished (rc=$sdk_rc)"

cc_rc=0
log "── cc-parity ──────────────────────────────────────"
scripts/cc-parity/run.sh || cc_rc=$?
log "cc-parity finished (rc=$cc_rc)"

log "combined update run done (sdk-update rc=$sdk_rc, cc-parity rc=$cc_rc)"

# Surface a non-zero exit if EITHER half failed — but only after both ran.
if [ "$sdk_rc" -ne 0 ] || [ "$cc_rc" -ne 0 ]; then
  exit 1
fi
exit 0
