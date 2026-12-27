# Claude Code parity pipeline

Hourly pipeline that watches npm for new `@anthropic-ai/claude-code`
releases (the CLI npm package), reviews the changelog for features
Claudius should reimplement in the browser, and opens a PR. Sibling
to the SDK updater under `scripts/sdk-update/`. Designed to run from
cron on a long-lived host you control — a Linux server or a Mac
(locking is portable, no `flock`).

**Recommended: one cron for both.** `scripts/update-pipeline.sh` runs
the SDK updater and this reviewer back-to-back in a single firing (SDK
first — its combined mode absorbs a claude-code release when both moved,
so this half then noops). Install it with `make update-install-cron`.

The two pipelines share `.claudius/run.lock.d` so they block each other
on purpose: whether run back-to-back by the combined entrypoint or as
two separate firings, a long-running one makes the other back off
cleanly.

`main` and `origin/main` in this README mean the pipelines' **base
branch**: `main` unless `PIPELINE_BASE_BRANCH` names another branch. See
[Running the pipeline on another branch](#running-the-pipeline-on-another-branch).

---

## Operating modes

cc-parity runs in two distinct shapes — standalone (its own cron
firing) and combined (the SDK updater opportunistically taking it
along on the same branch when both pipelines have new versions on
the same hour). Operators should expect to see PRs from either flow:

- **Standalone CC** (no new SDK, CC cron firing): cc-parity runs
  alone. One branch `cc-parity/<v>`, one PR with the A/B/C
  classification + bucket-B implementation, marked ready when CI
  is green. Today's behaviour and the default mode for the typical
  hour when only Claude Code has shipped a release.

- **Standalone SDK** (no new CC version, SDK cron firing): cc-parity
  isn't touched. The SDK orchestrator's combined-mode probe sees
  the CC baseline is at-or-ahead of latest and noops out.

- **Combined** (both pipelines have new versions, SDK cron firing):
  the SDK orchestrator runs its migration first, then dynamically
  imports `runCcParityOnExistingBranch` and runs the CC parity work
  on the same branch. The CC core gets a `combinedWith` argument
  pointing at the SDK migration so the prompt's
  `{{COMBINED_PREAMBLE}}` tells Claude to skip bucket-A items the
  SDK pipeline already handled.

  When both halves are green, one PR carries both halves; both state
  files (`.claudius/sdk-updater/state.json` and
  `.claudius/cc-parity/state.json`) get `lastCompletedVersion`
  bumped on a green ship.

  When the CC half fails locally, the SDK still ships full and the
  CC commits are peeled (`git reset --hard <anchor>`) and
  cherry-picked onto a separate
  `cc-parity/<cc-v>-detached-from-sdk-<sdk-v>` branch off
  `origin/main`. That branch is opened as a **draft + needs-human**
  PR alongside the SDK PR. Both PR URLs are announced.

  - **Cherry-pick succeeded → draft PR**: CC state IS bumped, so
    the standalone cc-parity cron does NOT refire on the same
    version while a human is already looking at the detached draft.
  - **Cherry-pick failed → CC dropped**: CC state stays untouched.
    The standalone cron will retry the CC version on its next tick.
    A process issue is filed for the permanent record.

**What operators see:** a single SDK-cron firing in combined mode
can produce two PRs — one SDK PR and one detached cc-parity draft.
This is expected. The standalone cc-parity cron stays installed and
keeps watching: it's what catches the dropped-cherry-pick case
above, and what handles the CC-only release hours.

---

## The A/B/C bucketing model — read this first

The cc-parity pipeline classifies every substantive Claude Code
changelog entry into one of three buckets and ships only one of them.
Understanding the buckets is the entire point of reviewing one of
these PRs:

### Bucket A — engine features exposed via the SDK

The feature lands in Claudius automatically when the SDK updater bumps
`@anthropic-ai/claude-agent-sdk` to the version that exposes it.
Examples: new permission modes (`acceptEdits`, `bypassPermissions`),
new `query()` options (session resume, MCP transports, hooks), new
event types streamed from the agent, new tool surfaces baked into the
SDK.

**The cc-parity pipeline marks these `[skip — already via SDK updater]`
and does NOT implement them.** Doing the work here too would duplicate
effort with the SDK updater and risk merge conflicts when its PR lands.

### Bucket B — product-surface features Claudius reimplements

The feature exists outside the SDK and is something a Claudius user
should be able to do in the browser. Examples:

- new settings (`autoCompact`, `disableAutoUpdater`, …) — Claudius
  reads them from its own settings store, not from the CLI's config
  file.
- new slash commands the CLI ships (`/agents`, `/memory`, `/usage`,
  `/cost`).
- new UI affordances (status indicators, panes, keyboard shortcuts).
- changed defaults (default model, default permission mode, default
  thinking budget).

**This is what the pipeline ships.** Every bucket-B item is wired
through end-to-end: server-side handling, SSE events if needed, client
hook, React component, settings persistence, e2e spec, screenshot.

### Bucket C — terminal/CLI-only

The feature only makes sense in a terminal context. Examples:
statusline rendering (`/statusline`), key chords (`Ctrl+R` for
history), shell integration (zsh/bash completion), terminal output
styles (`--style`), streaming JSON output formats.

**The pipeline marks these `[skip — CLI/terminal only]` and does NOT
implement them.** Claudius is a browser app; there is no terminal to
integrate with.

---

## The "feature-generation" caveat — read this twice

The cc-parity pipeline produces **design proposals**, not finished
work. Gates downstream of Claude (lint / test / build / e2e) prove
that **nothing broke**, NOT that the implementation matches Claudius's
intended UX. A green run with a wrong-shape bucket-B implementation
is still a wrong implementation — the gate has no way to know.

**Every PR this pipeline opens must be reviewed as a design proposal.**
The single highest-leverage review action is the **Changelog
classification** section in the PR body: confirm or correct the bot's
A/B/C bucketing for each substantive entry. A misclassified entry
(bucket B treated as bucket A, or vice versa) is the most common way
this pipeline ships the wrong thing.

The PR body banner repeats this warning at the top of every cc-parity
PR. The "Risks / follow-ups" section in the run-notes is where the bot
documents alternative shapes it considered and rejected — read it to
see what trade-offs the bot made.

---

## PR volume — be ready for the firehose

Claude Code releases roughly **daily**. After filtering pure bug-fix
releases, expect **2–5 substantive cc-parity PRs per week** under
default settings. Most will land bucket-B implementations (settings,
slash commands, small UI surfaces); some will be all-bucket-A (every
entry already covered by the SDK updater) and the PR body will be
mostly skip markers + a "no code changes required" note.

If the volume is too high for your review bandwidth, the
straightforward fix today is to edit the crontab and change `15 * * * *`
to a less-frequent schedule (e.g. `15 8 * * *` for "once a day at
08:15"). A `CC_PARITY_MIN_HOURS_BETWEEN_RUNS` env var is reserved for
the same purpose but **not yet wired up** in the orchestrator — setting
it today is a silent no-op. Implementing it properly needs a new
state field (`lastRunStartedAt`, distinct from `lastCheckedAt` which
updates on every probe), so it's deferred until the throttle is
actually needed.

---

## Layout

```
scripts/cc-parity/
├── README.md          # this file
├── check.ts           # npm probe + state file + decision logic
├── orchestrate.ts     # the pipeline (branch → Claude → gate → PR → announce → CI → announce); also `fixPr()`
├── prompt.md          # the review prompt Claude runs with
├── fix-prompt.md      # the fix-an-existing-PR prompt
├── pr-template.md     # PR body template
└── run.sh             # cron entrypoint with portable-lock guard (shared lock)
```

State lives alongside other Claudius local state:

```
.claudius/
├── run.lock.d              # SHARED portable lock dir — same lock the sdk-update pipeline uses
└── cc-parity/
    ├── env                     # optional secrets; falls back to .claudius/sdk-updater/env
    ├── state.json              # lastCheckedAt, lastSeenVersion, lastCompletedVersion, inFlight, skipped
    ├── logs/cron.log           # stdout/stderr from every cron firing
    └── run-notes/<v>.md        # Claude writes one per review — orchestrator parses into PR body
```

Everything under `.claudius/` is already gitignored.

---

## How a firing flows

1. **Cron** invokes `scripts/cc-parity/run.sh` at 15 past every hour.
2. **`run.sh`** takes the SHARED portable lock (no overlap with sdk-update),
   sources `.claudius/cc-parity/env` (or falls back to
   `.claudius/sdk-updater/env`), then runs `check.ts`.
3. **`check.ts`** GETs
   `registry.npmjs.org/@anthropic-ai/claude-code/latest`,
   compares against `state.lastCompletedVersion ?? state.lastSeenVersion`,
   and emits one JSON line:
   - `noop` — baseline already at-or-newer than latest, or no baseline
     yet (first ever run records `lastSeenVersion = latest` and noops),
     or the upstream CHANGELOG slice contains only bug-fix entries.
   - `in-flight` — `state.json.inFlight` is non-null.
   - `skip` — jump exceeds `CC_PARITY_MAX_MINOR_JUMP`, or the target
     version burned `CC_PARITY_MAX_RUN_ATTEMPTS` consecutive failed runs.
     Recorded in `state.skipped`.
   - `run` — start the review. When the backlog is larger than
     `CC_PARITY_MAX_CATCHUP_RELEASES`, `newVersion` is an INTERMEDIATE
     release, not `latest`; successive firings walk the rest forward.

   **The baseline only moves on success.** `lastSeenVersion` is advanced
   only by probes that did NOT start a run. This is load-bearing: it used
   to be written on every probe, before any work happened, and because
   `lastCompletedVersion` is null for any pipeline that hasn't shipped
   recently, `lastSeenVersion` *is* the baseline. A run that started and
   then failed therefore advanced the baseline past its own range, and the
   next probe diffed from there — the intervening changelog was never
   classified by anything, ever, while the pipeline reported `rc=0`.
   Between 2026-08-05 and 2026-08-20 that silently dropped
   2.1.223 → 2.1.234 (~12 releases, including the `selection:clear`
   keybinding, the GitLab MR badge, "continue automatically at usage
   limit", markdown rendering for user prompts, and `@`-mentioning another
   session). A failed run is now retried; after
   `CC_PARITY_MAX_RUN_ATTEMPTS` it is parked in `skipped`, which pauses
   the hourly retry **without** advancing the baseline, so the range is
   folded back into the next release's diff.
4. If `run`, **`orchestrate.ts`** takes over:
   1. Pre-flight: auth, `gh`, working tree.
   2. `git fetch origin` and create `cc-parity/<version>` fresh off
      `origin/main` (with `PIPELINE_BASE_BRANCH` set:
      `cc-parity/<version>-on-<base, / as ->` off `origin/<base>`).
   3. **Announce** "🆔 New claude-code release: PREV → NEW. Starting
      parity review on branch …" — the 🆔 emoji differs from the SDK
      updater's 🆕 so the channel can tell the two pipelines apart.
   4. **Do NOT bump any package.json dependency.** Claudius doesn't
      depend on `@anthropic-ai/claude-code`. The upstream changelog
      is sourced over the network for analysis only.
   5. Extract the changelog (`gh api` at the new tag → `curl` on
      `main` → `gh api compare` commit list — three layers of
      fallback).
   6. **Announce** the changelog body (clipped to 1700 chars).
   7. Pre-create the run-notes stub at
      `.claudius/cc-parity/run-notes/<v>.md` with the cc-parity
      section list (Summary / Changelog classification / Implemented
      (bucket B) / New UI surfaces / Tests / Risks / follow-ups).
   8. Render `prompt.md` and call `runClaude` (reused from
      `scripts/sdk-update/orchestrate.ts`). Auto-approve every tool
      call via `canUseTool`. Permission mode "default". Workflows
      enabled.
   9. **Announce** the Summary section Claude wrote.
   10. **Announce** "🧪 running local gates".
   11. Gate: `bun run lint`, `bun run test`, `bun run build`,
       `bun run test:e2e`, and, when the tree has the Rust port,
       `rust/scripts/update-gate.sh --changed-since origin/main`: the
       same `rust` step as the SDK updater
       ([The Rust gate](../sdk-update/README.md#the-rust-gate)). It
       re-records the SDK-stamped golden fixtures and every other
       recorder that reads a `lib/`, `app/` or `components/` file the
       run changed (mapped through the TS imports), then runs the root
       cargo workspace's fmt / clippy / test, so a parity change the
       Rust port doesn't mirror yet shows up in the PR. The prompt has
       the run re-record what its change reaches
       (`rerecord-goldens.mjs --changed-since origin/main --list` names
       those recorders) and port the difference, or defer a fixture
       whose port is real work through `PENDING_TS_RERECORD` with a
       `rust/TODO.md` task. `SKIP=rust` skips the step.
   12. **Announce** the gate verdict.
   13. If green: line Claudius's `version` up with the SDK the branch
       depends on (`syncClaudiusVersionToSdk`, shared with the SDK
       pipeline). It follows Claude Code's numbering (SDK 0.3.N ships
       with Claude Code 2.1.N), so it only ever becomes a real SDK
       version: never past it, never lower. Usually that's a no-op
       and nothing is committed. A cc-parity release needs no version
       change of its own, because auto-tag cuts `v<version>.<N>` for
       every push to main. (This step used to add one to the patch,
       minting versions like 0.3.320 that Claude Code never had, which
       collided with the next real SDK release.)
   14. Push, open the draft PR via `openPr()`, retitle to
       `feat(cc-parity): claude-code <prev> → <new>`, announce.
   15. Watch CI (a failing check on the allowed-failure list,
       `PIPELINE_CI_ALLOWED_FAILURES`, doesn't count; see the SDK
       updater's step 16). On green, mark ready, drop `needs-human`, post the
       pinned "shipped" announce. Update `state.json`:
       `lastCompletedVersion = newVersion`, clear `inFlight`.
   16. Auto-merge or ask, through the same merge gate as the SDK
       updater (see `scripts/sdk-update/README.md#auto-merge`). The
       PR merges only when the deterministic blockers are clear and a
       read-only Claude review confirms the notes' claims match the
       diff. Otherwise the decision for the human goes at the top of
       the PR body.

The progress announces are suppressed under `--dry-run` so local
prompt iteration doesn't spam the channel.

### Fixing a PR after the fact

When a run lands a draft (or a reviewer asks for changes), re-run
Claude against the existing PR by number:

```bash
make cc-parity-fix-pr PR=123
make cc-parity-fix-pr PR=123 MSG="address the review note on the slash command"
make cc-parity-fix-pr PR=123 SKIP=e2e
make cc-parity-fix-pr PR=123 SKIP=e2e,rust   # also skip the Rust gate
```

Same flow as the SDK updater's `fix-pr` mode but with cc-parity
wording on the start + result messages. Runs under the SHARED lock,
so it won't overlap an in-flight SDK update either.

---

## Setup (Linux server or macOS)

If you already have the SDK updater installed, most of the setup is
done. No extra Anthropic credentials, gh tokens, or chat-server tokens
needed — the cc-parity pipeline reads from
`.claudius/sdk-updater/env` if `.claudius/cc-parity/env` is missing.

### 1. Required commands

`bun`, `git`, `gh` (≥ 2.30), `curl`. No `flock` — the lock is portable
([scripts/lib/run-lock.sh](../lib/run-lock.sh)), so this runs on macOS too.

> **macOS:** install the combined cron (`make update-install-cron`) so
> cron gets a working `PATH`, and grant `/usr/sbin/cron` **Full Disk
> Access** (System Settings → Privacy & Security) or the run silently
> no-ops on credential reads. See the sdk-update README's macOS notes
> for the full explanation.

### 2. Optional cc-parity env file

```bash
mkdir -p .claudius/cc-parity/logs
cat > .claudius/cc-parity/env <<'EOF'
# Same room as sdk-update — emojis disambiguate.
CC_PARITY_ROOM_SLUG=sdk-update
# Tunables (defaults shown):
# CC_PARITY_MODEL=sonnet
# CC_PARITY_MAX_TURNS=200
# CC_PARITY_MAX_WALL_MIN=360
# CC_PARITY_MAX_MINOR_JUMP=1
# CC_PARITY_MAX_RUN_ATTEMPTS=3           # failed runs before a version is parked
# CC_PARITY_MAX_CATCHUP_RELEASES=5       # releases per run when catching up (0 = no chunking)
# CC_PARITY_MIN_HOURS_BETWEEN_RUNS=0     # RESERVED, not yet honored
# Both pipelines; keep these the same as in .claudius/sdk-updater/env
# (bash-sourced: quote values with spaces):
# PIPELINE_BASE_BRANCH=main
# PIPELINE_CI_ALLOWED_FAILURES="rust-app (ubuntu-latest),rust-app (windows-latest)"
EOF
chmod 600 .claudius/cc-parity/env
```

If you skip this file the SDK updater's env gets used and the
defaults take effect — no further setup needed.

`PIPELINE_BASE_BRANCH` (default `main`: the branch runs are cut from and
open PRs into) and `PIPELINE_CI_ALLOWED_FAILURES` (default
`rust-app (ubuntu-latest),rust-app (windows-latest)`: PR checks whose
failure doesn't make CI red) are shared with the SDK updater; they're
described in its [Tunables](../sdk-update/README.md#tunables). Under
`update-pipeline.sh` this pipeline gets the base branch from
`.claudius/sdk-updater/env` even when this file exists, unless this file
sets a different one (the firing logs a WARN then). If this file exists,
`make cc-parity-run` and a cc-parity-only cron read only it, so give it
the same `PIPELINE_BASE_BRANCH` line.

> Note: most of the `CC_PARITY_*` tunables aren't actually
> separately honoured today (the orchestrator reuses
> `runClaude` from the SDK updater, which reads `SDK_UPDATE_*` env
> vars for model/turns/wall/idle budgets). If you want separate
> per-pipeline ceilings, add `CC_PARITY_*` reads to `runClaude` —
> the env-var prefix is reserved here for that future split.

### 3. Install the cron line

**Recommended — one cron for both pipelines** (and required on macOS,
where it sets a cron-safe `PATH`):

```bash
make update-install-cron
```

This installs a single `0 * * * *` entry running
`scripts/update-pipeline.sh`, which runs sdk-update then cc-parity in
one firing. No separate cc-parity line needed.

<details>
<summary>Or install just this pipeline's own cron line</summary>

```bash
make cc-parity-install-cron
```

Appends a `15 * * * *` entry (offset from the sdk-update line at `0`)
so a normal-length sdk-update finishes before this fires, and a
long-running one cleanly blocks it via the shared lock. Prefer the
combined line above unless you specifically want them split.
</details>

### 4. Smoke-test

```bash
make cc-parity-check    # dry-run: prints decision JSON
make cc-parity-status   # shows state.json + shared lock state
make cc-parity-logs     # tails .claudius/cc-parity/logs/cron.log
```

The first time `cc-parity-check` runs it noops with "no baseline yet"
and records `lastSeenVersion = latest`. The second firing (next cron
tick) starts comparing against that baseline — no giant catch-up
review on day one.

---

## Running the pipeline on another branch

`PIPELINE_BASE_BRANCH` points both pipelines at a branch other than
`main`, e.g. `feat/rust-port-2026-11-16` to try them on the Rust port
before it merges into main. The host steps (switching the checkout,
`bun install`, the Rust toolchain or `SKIP=rust`, the env line, dry
checks, and switching back) and what stays main-only (releases, auto-merge
on by default, announcements, the shared `state.json`) are in the SDK
updater's README:
[Running the pipeline on another branch](../sdk-update/README.md#running-the-pipeline-on-another-branch).

For this pipeline, with the base set:

- `check.ts` only defers to an open combined SDK+CC PR **into the base
  branch**.
- A run creates `cc-parity/<version>-on-<base, / as ->` off
  `origin/<base>` (so `cc-parity/2.1.360-on-feat-rust-port-2026-11-16`),
  gates with `--changed-since origin/<base>`, and opens its PR into the
  base branch.
- `make cc-parity-check` doesn't read the env file and doesn't look at
  git for its decision; run it as
  `PIPELINE_BASE_BRANCH=feat/rust-port-2026-11-16 make cc-parity-check`
  anyway, so the combined-PR lookup uses the right base.
- `make cc-parity-fix-pr PR=<n>` logs a WARN when PR `<n>` targets a
  branch other than the configured base.

---

## Day-to-day operation

| Make target | What it does |
| --- | --- |
| `make cc-parity-check` | Version probe + CHANGELOG slice. Prints decision JSON, updates `state.lastCheckedAt` (and `state.lastSeenVersion` only when the decision is *not* `run`). Bumps `state.attempts[target]` on a `run`. Doesn't touch git. |
| `make cc-parity-run` | One-shot manual firing — same code path as the cron line. **Will** create a branch, push, and open a PR if a substantive release is out. |
| `make cc-parity-fix-pr PR=<n>` | Re-run Claude against an existing PR by number. **Will** push to the PR's branch. Optional `MSG="…"` instruction and `SKIP=lint,e2e`. |
| `make cc-parity-dry-run` | Same as `cc-parity-run` through the gate, then stops before push/PR/CI/announce. Pass `SKIP=e2e` (or `SKIP=e2e,rust`; any subset of `lint,unit,build,e2e,rust`) for fast iteration. |
| `make cc-parity-status` | Prints `state.json` and tells you if the SHARED lock (`run.lock.d`) is currently held. |
| `make cc-parity-logs` | Tails the cron log. `FOLLOW=1` for `tail -f`. |
| `make cc-parity-install-cron` | Adds the `15 * * * *` entry to the current user's crontab. Idempotent. |
| `make cc-parity-uninstall-cron` | Removes the entry. |

---

## Failure modes

The cc-parity pipeline shares most of its failure modes with the SDK
updater. The ones unique to cc-parity:

| Symptom | Likely cause | What to do |
| --- | --- | --- |
| `cc-parity-check` keeps emitting `noop` even though there's a new release | Bug-fix-only filter triggered, or your baseline already covers it | Inspect the slice: `bun run scripts/cc-parity/check.ts 2>&1 \| tail` shows the decision reason. The filter only fires when EVERY meaningful line in the slice looks like a bug fix; an empty slice falls through to "run". |
| First firing returns `noop` with "no baseline yet" | This is normal — there's no `lastSeenVersion` in state | The probe records `lastSeenVersion = latest`. The next firing starts comparing. No action needed. |
| PR opens with classification all `[A]` and no shipped items | This release was pure engine — bucket A is correct | Confirm the bucketing in the PR body and merge if you agree. The SDK updater will absorb the engine changes when its corresponding PR lands. |
| PR opens with the wrong bucketing | The bot misclassified an entry | Comment on the PR, then `make cc-parity-fix-pr PR=<n> MSG="treat entry X as bucket B, ship it as a setting"`. |
| Two PRs touch the same `package.json:version` field | Both pipelines bumped on overlapping merges | The cc-parity pipeline bumps **patch**; sdk-update bumps to match the SDK (also patch within a minor line, but minor when SDK minors). Conflicts are 1-line and trivial to resolve in either PR. |

For shared failure modes (lock held, gh not authed, etc.), see
`scripts/sdk-update/README.md#failure-modes`.

---

## Security model

Same as the SDK updater — the chokepoints (auto-approve `canUseTool`,
push only to `cc-parity/<version>`, PR opens against `main` for human
review, CI runs before any announcement) are reused unchanged.
Strongly recommended: run the cron as a dedicated non-root user.

The env file `.claudius/cc-parity/env` should be `chmod 600` if you
create it. The pipeline never writes secrets to logs.

---

## Editing the prompt

`prompt.md` is the contract with Claude. The placeholders
(`{{PREVIOUS_VERSION}}`, `{{NEW_VERSION}}`, `{{CHANGELOG_BLOCK}}`) are
substituted by `renderPrompt()` in `orchestrate.ts`.

Things you might reasonably want to tune:

- **Bucket definitions.** If you find the bot consistently miscategorising
  a particular kind of entry, sharpen the bucket text with a worked
  example.
- **Conservative defaults principle.** Currently set to "settings
  first, UI under follow-ups". Loosen if you want richer first-pass
  PRs.
- **Workflow fan-out cap.** The prompt warns "a handful of agents per
  phase, not dozens"; raise if budgets allow.

After editing the prompt, the next cron firing picks up the new file.
