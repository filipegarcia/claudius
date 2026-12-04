#!/bin/sh
# U01l: re-record the chat client's acceptance fixtures, after a change to the
# server (what it sends) or to use-session.ts (what the hook does with it).
#
#   rust/scripts/client-acceptance-record.sh
#
# 1. crates/claudius-server/tests/client_acceptance.rs, with
#    CLIENT_ACCEPTANCE_RECORD=1, runs every scenario twice on the real
#    `claudius` binary with the fake CLI (temp worlds, the updater off) and
#    writes the normalized SSE logs, with the server's replies to the hook's
#    requests, to crates/claudius-client/tests/fixtures/client_acceptance_sse.json
#    (the two recordings must agree byte for byte).
# 2. client-session-golden.mjs acceptance feeds those logs to the real
#    `useSession` (react-dom 19 in node 22, twice) and writes
#    crates/claudius-client/tests/fixtures/client_acceptance_golden.json.
# 3. client_session_golden.rs's `replays_the_server_recorded_sessions`
#    replays that through `ChatState`, comparing everything after each step.
#
# Runs through clean-env.sh, so no parent session's CLAUDE_* settings reach the
# server or the CLI. Needs cargo and node@22 on PATH (Homebrew's keg first).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
rust=$(dirname "$here")
cd "$rust"
PATH="/opt/homebrew/opt/node@22/bin:$HOME/.cargo/bin:$PATH"
export PATH
"$here/clean-env.sh" env CLIENT_ACCEPTANCE_RECORD=1 \
  cargo test -p claudius-server --test client_acceptance
"$here/clean-env.sh" node "$here/client-session-golden.mjs" acceptance
"$here/clean-env.sh" cargo test -p claudius-client --test client_session_golden
