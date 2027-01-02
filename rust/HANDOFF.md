# Rust port: where the work stopped (2027-01-02)

Temporary file for carrying on from another machine. Delete it when the branches below are merged.

## Branches

| Branch | What it holds | State |
|---|---|---|
| `feat/rust-port-2026-11-16` | The port, at `8c75bebd6` | Pushed and checked. On GitHub everything passed except one faulty Ubuntu app test, fixed in the next branch. |
| `wip/rust-port-next` | The next push: 39 todos, PORT_PLAN lines, this file | Code frozen at `37dc768b7`. Full check **not finished**, no failure so far. |
| `wip/rust-port-pane-header` | GF1125, GF269, GF165, GP10 | Last commit is unchecked work in progress. |
| `wip/rust-port-keyboard` | GF1127, GP03, GF161 | Last commit is unchecked work in progress. |
| `wip/rust-port-size` | GP11, GP12, GP14, GF928 | One unchecked work-in-progress commit. |

The last three were not reviewed. The `wip/` names don't start the port's CI; `feat/rust-port-**` does.

```sh
git fetch origin
git switch wip/rust-port-next
```

## 1. Finish the next push

fmt and clippy are clean in both workspaces at `37dc768b7`. Tests still to run:

- **Native (`rust/app`)**: 17 of 42 packages passed, `claudius-a11y` to `claudius-hooks` in alphabetical order. Left: `claudius-keybindings` and everything after it, and `claudius-app`.
- **Server (`rust`)**: `claudius-agent` passed, and part of `claudius-core` (15 of 30 groups in all). Simplest: run the workspace again.

```sh
cd rust && scripts/clean-env.sh cargo test --workspace
cd rust/app && ../scripts/clean-env.sh cargo test -p <package>
```

`cargo test --workspace` in `rust/app` needs more than 50 GB of disk; go package by package on a small one. Timing tests can fail on a busy machine: run a failure again alone before believing it.

When all passes:

1. In `TODO-PARITY.md` mark these `[x]`, with the date and the commits (`git log --grep=GFnnn`): GP04 GP05 GP06 GP08 GP09, GF11 GF12 GF26 GF30 GF51 GF61 GF91 GF134 GF158 GF167 GF236 GF272 GF277 GF386 GF400 GF468 GF492 GF505 GF538 GF608 GF609 GF618 GF657 GF662 GF698 GF854 GF935 GF955, GA103 GA121.
2. Mark these `[-]`: GF421 (the message shows at once, and a shorter wait could swap two messages), GF949 (a revision number can miss a change), GF610 (no web previews on Linux), GF992 (nothing found by reading; needs Windows or Linux).
3. Fast-forward `feat/rust-port-2026-11-16` to it and watch GitHub. New there: the "web pages (WebKit)" step in `rust-app.yml`, and node in `rust.yml` for tests that run both sides.

## 2. Work in progress

- **`wip/rust-port-pane-header`**
  - GF165 (two recorder cases, `49d6a566d`) and GF269 (error texts in page headers, `8a1fba09a`) are committed.
  - GF1125: the session header with goal and Cmd+Opt+T rename in the split pane and the pop-outs is in the last commit, unfinished. A rename or goal in one pane must leave the others alone, and closing a pane must drop its state.
  - GP10: no result yet. Measure the server routes against `rust/scripts/perf/results`, as paired runs of both builds.
- **`wip/rust-port-keyboard`**
  - GP03 is partly done (`b243c3887`: a finished subagent's conversation is held in the database only); so is GF161 (`e6a1f9ce9`).
  - GF1127: fewer Tab presses from the message box to a card, in the last commit, unfinished (`claudius-app/tests/keyboard_only.rs`).
- **`wip/rust-port-size`**: size limits for CI (`rust/scripts/size_limits.py`), smaller binaries, and web previews for VoiceOver (GF928: needs a person with VoiceOver to confirm).

For each: finish, run fmt, clippy and the tests of the crates touched, review the diff, then merge into the next push. `chat_window.rs`, `composer_host.rs`, `shell.rs`, `split_view.rs` and the composer's `view.rs` are changed by both of the first two, so expect conflicts.

## 3. Todos not started

- **Measurements on a quiet Mac**: GP01 (native baseline) and GP02 (long sessions). Compare with the Rust versions of December 2026 (server Dec 18, native preview Dec 28), not with the TS.
- **Native or server**: GF22 (host-run tool calls in transcripts; needs a recording), GF714 (folders whose names differ only in punctuation share data; needs a migration), GP17 (smaller native updates), GF849 (needs a vendored wry), GF348 (check on Linux or Windows), GF600 (needs headphones and a real Mac).
- **Need a person**: GA19, the hands-on test of the native app.
- **Security, details not in this repo**: GF173 GF245 GF315 GF389 GF450 GF460 GF472 GF681 GF899 GF900. The owner decides.
- **Only the web app, Electron, CI or scripts**: GF253 GF371 GF424 GF471 GF491 GF529 GF605 GF718 GF1095, GP16 GP18 GP19 GP20 GP21 GP22, and the audits GA74 GA98 GA177. Proposed: close without a change, as the port leaves those parts alone. Waiting for the owner's answer.

Free numbers: GF1128, GA179, GP44.

## Rules that apply

- The TS, web, Electron and non-Rust scripts are not changed. Rust copies what they do, or improves on it; PORT_PLAN.md names each difference.
- This repo is public: nothing about an unfixed security problem goes into commits, comments, tests or todos.
- One commit per todo, number in the title. Never force-push.
- The rest is in `CLAUDE.md` ("Rust port") and in PORT_PLAN's parity rules.
