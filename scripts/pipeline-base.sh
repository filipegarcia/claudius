#!/usr/bin/env bash
#
# scripts/pipeline-base.sh — point the update pipelines (sdk-update +
# cc-parity, run hourly by scripts/update-pipeline.sh) at another base
# branch, or back at main. It does the steps of "Running the pipeline on
# another branch" in scripts/sdk-update/README.md in one go.
#
#   scripts/pipeline-base.sh use <branch>   # e.g. feat/rust-port-2026-11-16
#   scripts/pipeline-base.sh main           # back to main
#   scripts/pipeline-base.sh status
#
# Make targets: `make pipeline-on-port`, `make pipeline-on BRANCH=…`,
# `make pipeline-on-main`, `make pipeline-base-status`.
#
# `use <branch>`:
#   1. refuses while a pipeline run holds .claudius/run.lock.d, or with
#      uncommitted changes to tracked files;
#   2. backs up both state.json files to *.main-backup (once: an existing
#      backup is kept, so a second `use` can't overwrite main's state);
#   3. fetches origin/<branch> (adding it to a --single-branch clone's
#      fetch list when needed), checks it out and fast-forwards it;
#   4. warns when its SDK range differs from origin/main's;
#   5. runs `bun install`;
#   6. writes PIPELINE_BASE_BRANCH=<branch> into .claudius/sdk-updater/env
#      (and .claudius/cc-parity/env when that file exists), plus
#      UPDATE_AUTO_MERGE=review unless AUTO_MERGE=1 or the file already sets
#      it, plus *_SKIP_GATES=rust when cargo or node 22 is missing;
#   7. runs `make sdk-update-check` and `make cc-parity-check` against it.
#
# `main` removes every line step 6 added (they end in this script's tag)
# and any PIPELINE_BASE_BRANCH line, checks out main and fast-forwards it,
# runs `bun install`, restores the state backups when RESTORE_STATE=1, and
# runs both checks.
#
# Test hooks: PIPELINE_BASE_ROOT (the clone; default this script's repo),
# PIPELINE_BASE_NO_INSTALL=1, PIPELINE_BASE_NO_CHECKS=1,
# PIPELINE_BASE_TOOLCHAIN=present|missing.
#
# Bash 3.2 compatible (macOS /bin/bash). Everything runs inside main(),
# called on the last line together with `exit`, so checking out a branch
# that changes or removes this file can't make bash read the rest of a
# different file.

TAG="# added by scripts/pipeline-base.sh"
DEFAULT_BRANCH="main"

say() { printf '%s\n' "$*"; }
warn() { printf 'WARN %s\n' "$*" >&2; }
die() { printf 'ERROR %s\n' "$*" >&2; exit 1; }

# Same rules as isValidBranchName() in scripts/lib/base-branch.mjs and
# _valid_base_branch in scripts/update-pipeline.sh.
valid_branch() {
  (
    LC_ALL=C
    case "$1" in
      ''|-*|/*|*/|*.|*..*|*//*|.*|*/.*|*.lock|*.lock/*|HEAD) exit 1 ;;
      *[!A-Za-z0-9._/-]*) exit 1 ;;
    esac
    exit 0
  )
}

refuse_if_busy() {
  holder="$(cat .claudius/run.lock.d/holder.pid 2>/dev/null || true)"
  if [ -n "$holder" ] && kill -0 "$holder" 2>/dev/null; then
    die "a pipeline run is live (pid $holder holds .claudius/run.lock.d). Wait for it to finish (make sdk-update-status) and run this again."
  fi
  if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    git status --short --untracked-files=no >&2
    die "uncommitted changes to tracked files (above). Commit, stash or discard them first."
  fi
}

# $1 = file, $2 = VAR: true when the file assigns VAR on a line this script
# didn't add.
has_own_assignment() {
  [ -f "$1" ] && grep -E "^[[:space:]]*(export[[:space:]]+)?$2=" "$1" | grep -vqF "$TAG"
}

# $1 = file, $2 = awk filter program run per line (print to keep). Rewrites
# in place, keeping the file's mode.
rewrite() {
  tmp="$(mktemp "${TMPDIR:-/tmp}/pipeline-base.XXXXXX")" || die "mktemp failed"
  awk -v tag="$TAG" "$2" "$1" > "$tmp" && cat "$tmp" > "$1"
  rm -f "$tmp"
}

# Drop this script's lines, and every PIPELINE_BASE_BRANCH assignment.
strip_managed() {
  [ -f "$1" ] || return 0
  rewrite "$1" '
    index($0, tag) { next }
    /^[[:space:]]*(export[[:space:]]+)?PIPELINE_BASE_BRANCH=/ { next }
    { print }'
}

# $1 = file, $2 = line to append (tagged).
add_line() {
  printf '%s %s\n' "$2" "$TAG" >> "$1"
}

ensure_env_file() {
  if [ ! -f "$1" ]; then
    mkdir -p "$(dirname "$1")"
    : > "$1"
    chmod 600 "$1"
    say "created $1"
  fi
}

sdk_range() {
  git show "$1:package.json" 2>/dev/null | grep -m1 '"@anthropic-ai/claude-agent-sdk"' | sed -E 's/.*: *"([^"]*)".*/\1/'
}

# True when cargo and node 22 are where scripts/update-gate.sh looks.
toolchain_present() {
  case "${PIPELINE_BASE_TOOLCHAIN:-}" in
    present) return 0 ;;
    missing) return 1 ;;
  esac
  cargo_ok=1
  { [ -x "$HOME/.cargo/bin/cargo" ] || command -v cargo >/dev/null 2>&1; } || cargo_ok=0
  node_ok=0
  for n in /opt/homebrew/opt/node@22/bin/node /usr/local/opt/node@22/bin/node; do
    [ -x "$n" ] && node_ok=1
  done
  if [ "$node_ok" = 0 ] && command -v node >/dev/null 2>&1; then
    case "$(node --version 2>/dev/null)" in v22.*) node_ok=1 ;; esac
  fi
  [ "$cargo_ok" = 1 ] && [ "$node_ok" = 1 ]
}

# Fetch origin/<branch> into refs/remotes/origin/<branch>. A clone whose
# fetch refspecs don't cover the branch (a --single-branch clone has only
# main's) gets it added first: without that, `git fetch origin <branch>`
# never moves origin/<branch> (update-pipeline.sh's self-sync would run
# stale code), and `git checkout <branch>` can't find it to track, even
# after a `git fetch origin <branch>:refs/remotes/origin/<branch>`.
fetch_branch() {
  if ! git config --get-all remote.origin.fetch | grep -qxF -e "+refs/heads/*:refs/remotes/origin/*" \
    -e "refs/heads/*:refs/remotes/origin/*" -e "+refs/heads/$1:refs/remotes/origin/$1" \
    -e "refs/heads/$1:refs/remotes/origin/$1"; then
    say "adding $1 to origin's fetch list (this clone fetches only some branches, e.g. --single-branch)"
    git remote set-branches --add origin "$1" || die "git remote set-branches --add origin $1 failed"
  fi
  git fetch --quiet origin "$1" || die "git fetch origin $1 failed"
  git rev-parse --verify --quiet "refs/remotes/origin/$1" >/dev/null || die "origin/$1 doesn't exist"
}

checkout_branch() {
  current="$(git rev-parse --abbrev-ref HEAD)"
  if [ "$current" != "$1" ]; then
    if git rev-parse --verify --quiet "refs/heads/$1" >/dev/null; then
      git checkout --quiet "$1" || die "git checkout $1 failed"
    else
      git checkout --quiet -b "$1" --track "origin/$1" || die "git checkout $1 failed"
    fi
  fi
  git merge --ff-only --quiet "origin/$1" || die "$1 can't fast-forward to origin/$1 (local commits on it?). Fix that by hand."
  say "on $1 at $(git rev-parse --short HEAD)"
}

install_deps() {
  if [ "${PIPELINE_BASE_NO_INSTALL:-}" = "1" ]; then
    say "bun install skipped (PIPELINE_BASE_NO_INSTALL=1)"
    return 0
  fi
  bun install || die "bun install failed"
}

# $1 = base branch for the checks ("" = main).
run_checks() {
  if [ "${PIPELINE_BASE_NO_CHECKS:-}" = "1" ]; then
    say "checks skipped (PIPELINE_BASE_NO_CHECKS=1)"
    return 0
  fi
  rc=0
  for target in sdk-update-check cc-parity-check; do
    say "── make $target ──"
    if [ -n "$1" ]; then
      PIPELINE_BASE_BRANCH="$1" make "$target" || rc=1
    else
      env -u PIPELINE_BASE_BRANCH make "$target" || rc=1
    fi
  done
  [ "$rc" = 0 ] || warn "a check failed (above): the next cron firing will likely fail the same way"
  return "$rc"
}

cmd_use() {
  branch="$1"
  [ -n "$branch" ] || die "usage: scripts/pipeline-base.sh use <branch>"
  valid_branch "$branch" || die "'$branch' is not a branch name the pipeline accepts (letters, digits and . _ / - only)"
  [ "$branch" != "$DEFAULT_BRANCH" ] || die "use 'scripts/pipeline-base.sh main' to go back to main"
  refuse_if_busy

  sdk_env=".claudius/sdk-updater/env"
  cc_env=".claudius/cc-parity/env"

  for f in .claudius/sdk-updater/state.json .claudius/cc-parity/state.json; do
    if [ -f "$f" ] && [ ! -f "$f.main-backup" ]; then
      cp -p "$f" "$f.main-backup"
      say "backed up $f to $f.main-backup"
    fi
  done

  fetch_branch "$branch"
  checkout_branch "$branch"

  git fetch --quiet origin "$DEFAULT_BRANCH" 2>/dev/null || true
  main_sdk="$(sdk_range "origin/$DEFAULT_BRANCH")"
  head_sdk="$(sdk_range HEAD)"
  if [ -n "$main_sdk" ] && [ "$main_sdk" != "$head_sdk" ]; then
    warn "$branch asks for claude-agent-sdk $head_sdk but main asks for $main_sdk: merge main into $branch first, or a run repeats main's bumps (README, \"Testing on …\")"
  fi

  install_deps

  ensure_env_file "$sdk_env"
  strip_managed "$sdk_env"
  add_line "$sdk_env" "PIPELINE_BASE_BRANCH=$branch"
  if [ "${AUTO_MERGE:-}" = "1" ]; then
    say "auto-merge stays on (AUTO_MERGE=1): passing PRs merge into $branch"
  elif has_own_assignment "$sdk_env" UPDATE_AUTO_MERGE; then
    say "keeping the UPDATE_AUTO_MERGE line already in $sdk_env"
  else
    add_line "$sdk_env" "UPDATE_AUTO_MERGE=review"
  fi
  if ! toolchain_present; then
    warn "cargo or node 22 is missing: the gate's rust step is skipped (install rustup and node@22, then run this again to drop the skip)"
    for v in SDK_UPDATE_SKIP_GATES CC_PARITY_SKIP_GATES; do
      if has_own_assignment "$sdk_env" "$v"; then
        warn "$sdk_env already sets $v: add rust to it yourself"
      else
        add_line "$sdk_env" "$v=rust"
      fi
    done
  fi
  if [ -f "$cc_env" ]; then
    strip_managed "$cc_env"
    add_line "$cc_env" "PIPELINE_BASE_BRANCH=$branch"
    say "also set in $cc_env"
  fi

  say ""
  say "── $sdk_env (this script's lines) ──"
  grep -F "$TAG" "$sdk_env" | sed "s| $TAG||"
  say ""
  run_checks "$branch"
  rc=$?
  say ""
  say "The pipelines now work against $branch. The cron line is unchanged: on the"
  say "next release a firing branches from origin/$branch, opens its PR into it and"
  say "never cuts a release. Logs: make update-logs. Back to main: make pipeline-on-main"
  return "$rc"
}

cmd_main() {
  refuse_if_busy
  for f in .claudius/sdk-updater/env .claudius/cc-parity/env; do
    if [ -f "$f" ]; then
      strip_managed "$f"
      say "removed this script's lines and PIPELINE_BASE_BRANCH from $f"
    fi
  done
  fetch_branch "$DEFAULT_BRANCH"
  checkout_branch "$DEFAULT_BRANCH"
  install_deps
  for f in .claudius/sdk-updater/state.json .claudius/cc-parity/state.json; do
    [ -f "$f.main-backup" ] || continue
    if [ "${RESTORE_STATE:-}" = "1" ]; then
      cp -p "$f.main-backup" "$f" && rm -f "$f.main-backup"
      say "restored $f from $f.main-backup"
    else
      say "kept $f (versions done on the other branch count as done here); RESTORE_STATE=1 restores $f.main-backup"
    fi
  done
  say ""
  run_checks ""
}

cmd_status() {
  say "checkout: $(git rev-parse --abbrev-ref HEAD) at $(git rev-parse --short HEAD)"
  for f in .claudius/sdk-updater/env .claudius/cc-parity/env; do
    [ -f "$f" ] || continue
    line="$(grep -E '^[[:space:]]*(export[[:space:]]+)?PIPELINE_BASE_BRANCH=' "$f" | tail -1)"
    say "$f: ${line:-PIPELINE_BASE_BRANCH unset (main)}"
    grep -F "$TAG" "$f" | grep -v PIPELINE_BASE_BRANCH | sed "s| $TAG||;s|^|  also: |"
  done
  for f in .claudius/sdk-updater/state.json .claudius/cc-parity/state.json; do
    [ -f "$f.main-backup" ] && say "backup: $f.main-backup"
  done
  return 0
}

main() {
  root="${PIPELINE_BASE_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}"
  cd "$root" || die "can't cd to $root"
  case "${1:-}" in
    use) cmd_use "${2:-}" ;;
    main) cmd_main ;;
    status) cmd_status ;;
    *) say "usage: scripts/pipeline-base.sh use <branch> | main | status"; return 2 ;;
  esac
}

main "$@"; exit $?
