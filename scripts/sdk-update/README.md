# SDK updater

Hourly pipeline that watches npm for new `@anthropic-ai/claude-agent-sdk`
releases, lets Claude do the upgrade end-to-end, opens a PR against
`main`, monitors CI, and announces the result on the community
channel. Designed to be installed as a cron on a long-lived host you
control (a Linux server or a Mac — locking is portable, no `flock`).

`main` and `origin/main` in this README mean the pipelines' **base
branch**: `main` unless `PIPELINE_BASE_BRANCH` names another branch. See
[Running the pipeline on another branch](#running-the-pipeline-on-another-branch).

The recommended entrypoint runs BOTH this pipeline and the cc-parity
reviewer from **one** cron line — see
[scripts/update-pipeline.sh](../update-pipeline.sh) and
`make update-install-cron`. The per-pipeline targets below still work
for one-off manual runs.

The repo's TypeScript is deliberately thin. Everything that needs
judgment (which changelog items to ship, how to migrate call sites,
how to wire the UI, how to debug a red test) is delegated to one
`query()` call against the Agent SDK. The scripts handle the
deterministic plumbing: version arithmetic, git, `gh pr create`,
`gh pr checks --watch`, and the HTTP POST to chat-server.

---

## Layout

```
scripts/sdk-update/
├── README.md          # this file
├── check.ts           # npm probe + state file + decision logic
├── orchestrate.ts     # the pipeline (branch → bump → Claude → gate → PR → announce → CI → announce); also `fixPr()`
├── prompt.md          # the upgrade prompt Claude runs with (placeholders substituted)
├── fix-prompt.md      # the fix-an-existing-PR prompt (used by `make sdk-update-fix-pr`)
├── pr-template.md     # PR body template
└── run.sh             # cron entrypoint with portable-lock guard (also `run.sh fix-pr <n>`)
```

The combined entrypoint and the portable lock helper live one level up:

```
scripts/
├── update-pipeline.sh    # ONE cron → runs sdk-update then cc-parity (macOS-friendly PATH)
└── lib/run-lock.sh       # portable single-instance lock (mkdir + PID; no flock)
```

State lives outside the scripts dir, alongside other Claudius local state:

```
.claudius/
├── run.lock.d         # SHARED portable lock dir — held while either pipeline
│                      # runs. The cc-parity sibling (scripts/cc-parity/) takes
│                      # the same lock so the two updaters block each other on
│                      # purpose, whether run back-to-back or separately.
└── sdk-updater/
    ├── env                # secrets (chmod 600). Optional; falls back to inherited env.
    ├── state.json         # lastCheckedAt, lastSeenVersion, lastCompletedVersion, inFlight, skipped
    ├── logs/cron.log      # stdout/stderr from every cron firing
    └── run-notes/<v>.md   # Claude writes one per upgrade — orchestrator parses into PR body
```

Everything under `.claudius/` is already gitignored. Only `run-notes/<v>.md` is
tracked (added with `git add -f` by its exact path). Nothing else under it may
be committed: the hooks and the orchestrator refuse it (see
`scripts/lib/runtime-state.mjs`, issue #383).

---

## Operating modes

The SDK updater and its cc-parity sibling run independently on
offset crons, but the SDK firing **opportunistically absorbs the CC
parity work** when both pipelines have new versions on the same
firing. That gives operators three distinct flow shapes:

- **Standalone SDK** (no new CC version, SDK cron firing): SDK
  pipeline runs alone, opens one PR. This is today's behaviour and
  the only flow that fires on the typical hour where only the SDK
  has released.

- **Standalone CC** (no new SDK version, CC cron firing): cc-parity
  pipeline runs alone, opens one PR. The cc-parity README has the
  details — it's the flow that exists specifically for the
  product-surface (bucket B) features the SDK doesn't carry.

- **Combined** (both pipelines have new versions, SDK cron firing):
  the SDK orchestrator runs its migration first, then asks
  `decideCcCombinedRun` whether the cc-parity baseline is behind the
  published claude-code version. If yes, it dynamically imports the
  CC orchestrator and runs `runCcParityOnExistingBranch` on the
  same branch. One PR carries both halves; the SDK and CC state
  files both get bumped on a green ship.

  When the CC half fails locally (gate red, run-notes incomplete, or
  the CC core throws), the SDK still ships full — the spec is
  explicit about that. The orchestrator peels the CC commits off via
  `git reset --hard <anchor>`, cherry-picks them onto a fresh
  `cc-parity/<cc-v>-detached-from-sdk-<sdk-v>` branch off
  `origin/main`, and opens that as a **draft + needs-human** PR
  alongside the SDK PR. The channel hears the split via
  `buildDraftDetachedAnnouncement` (both URLs + reason). CC state
  IS still bumped in this case so the standalone cron doesn't
  refire on the same CC version while a human is already looking
  at the detached draft.

  If the cherry-pick itself fails (conflict, push rejection, etc.),
  CC is dropped from this firing entirely — SDK still ships, CC
  state stays untouched, the standalone cron will retry the CC
  version on its next tick. The channel hears the drop via
  `buildCcDroppedAnnouncement` and a process issue is filed for
  the permanent record.

  Operators reading this: **a single SDK-cron firing can produce
  two PRs** — the SDK PR (ready or draft per the SDK CI outcome)
  and a separate `cc-parity/<v>-detached-from-sdk-<v>` draft when
  the CC half went red mid-flight. Both PRs are announced.

The standalone CC cron stays installed so a green-then-red CC
recovery (the dropped path above) or a CC-only release on an hour
when there's no new SDK still gets handled — combined mode is purely
additive on top of the standalone flows.

---

## How a firing flows

1. **Cron** invokes `scripts/sdk-update/run.sh` at the top of every hour.
2. **`run.sh`** takes the portable lock (no overlapping firings), sources
   `.claudius/sdk-updater/env`, then runs `check.ts`.
3. **`check.ts`** GETs `registry.npmjs.org/@anthropic-ai/claude-agent-sdk/latest`,
   compares against `package.json`, and emits one JSON line:
   - `noop` — installed is at-or-newer than latest.
   - `in-flight` — `state.json.inFlight` is non-null (another run is going).
   - `skip` — jump exceeds `SDK_UPDATE_MAX_MINOR_JUMP`; recorded in
     `state.skipped` so we don't re-flag it every hour.
   - `run` — do the upgrade.
4. If `run`, **`orchestrate.ts`** takes over:
   1. Pre-flight: `ANTHROPIC_API_KEY` set, `gh` authed, working tree
      clean. Refuses to start otherwise.
   2. `git fetch origin`, then pick the working branch:
      - **Continuation** — if an `sdk-update/*` PR is still **open** (a
        newer release shipped before the human merged the prior one),
        reuse that PR's existing branch so the new bump *stacks* onto the
        prior work and lands in **one** PR. `main` is merged in first
        (the existing resume path), the dep bump goes on top, and the
        same PR is retitled `<prev> → <newest>` with a changelog spanning
        the full range. The branch keeps its original name
        (`sdk-update/<first-version>`) because GitHub ties a PR to its
        head ref — renaming would orphan the PR; the PR *title* tracks the
        real target. If somehow more than one is open, the
        **highest-version** one is chosen and the rest are logged for a
        human to close (never auto-closed). See `findOpenSdkUpdatePr` /
        `pickContinuationPr`.
      - **Fresh** — otherwise create `sdk-update/<version>` off
        `origin/main` (a stale local branch with the same name is deleted).
      Continuation detection is skipped under `--dry-run`.
   3. **Announce** "🆕 New claude-agent-sdk release: PREV → NEW.
      Starting upgrade on branch …" to `<CHAT_SERVER_URL>/admin/announce`
      so the channel hears about the run within seconds — not minutes
      later when the PR opens. Suppressed under `--dry-run`.
   4. Rewrite the SDK line in `package.json`, run `bun install`,
      commit `chore(deps): bump claude-agent-sdk to <version>`.
   5. Extract the changelog (local CHANGELOG.md → `gh api compare` →
      stub URL fallback).
   6. **Announce** the upstream changelog body (clipped to fit the
      chat-server's 2000-char cap; full text always one URL away).
   6b. **Diff the type surface** (`fetchTypeSurfaceDiff`): `npm pack`
      the *previous* version into a temp dir and `git diff --no-index`
      its `.d.ts` files against the freshly-installed `node_modules/`
      copy. Produces (a) a list of every added declaration, with
      `@internal` and nested inner fields flagged, and (b) the raw
      diff with long JSDoc lines clipped. The top-level, non-internal
      identifiers become the coverage gate in step 12. Best-effort:
      any failure logs and yields an empty identifier list, so a
      network hiccup can never turn into a false red gate.
   7. Render `prompt.md` with `{{PREVIOUS_VERSION}}`,
      `{{NEW_VERSION}}`, `{{CHANGELOG_BLOCK}}`,
      `{{TYPE_SURFACE_BLOCK}}`.
   8. Call `query()` from `@anthropic-ai/claude-agent-sdk` with
      `permissionMode: 'bypassPermissions'`,
      `allowDangerouslySkipPermissions: true`,
      `maxTurns` and a wall-clock guard. Streams agent messages and
      logs one line per turn. Aborts on budget exhaustion.
   9. **Announce** the Summary section Claude wrote into the run-notes
      file ("here's what I did"). Degrades to a one-liner if the
      section is still the stub placeholder (the validator/gate path
      will surface the empty-run-notes case below). Prefixed with
      "⚠️ Claude was stopped before completing" when a turn-budget
      (`SDK_UPDATE_MAX_TURNS`, default 200), wall-clock
      (`SDK_UPDATE_MAX_WALL_MIN`, default 360), or idle
      (`SDK_UPDATE_MAX_IDLE_MIN`, default 15) limit tripped — or when
      the run ended in an **error result** (see below).
      - Transient failures — a dropped API stream, a dead tool-execution
        stream, an empty iterator — are **retried in place**
        (`SDK_UPDATE_MAX_API_RETRIES`, default 2, so 3 attempts) with a
        doubling backoff, all sharing the one wall-clock budget and one
        transcript file. Attempt boundaries show up in the transcript as
        `{"type":"orchestrator","subtype":"retry"}` lines.
      - A retry **resumes the cut-off session** (`options.resume`) rather
        than replaying the prompt, so a stall 300 turns into a long run
        doesn't throw those turns away. If the resume yields 0 messages
        (session not in the CLI's store) the next attempt falls back to a
        cold replay of the full prompt, which always works because
        `prompt.md` re-reads git state first.
      - Never retried: deterministic stops (turn budget, wall clock, idle
        watchdog) and **credential/quota failures** — an expired OAuth
        session or an empty credit balance needs a human, and retrying
        only delays that report.
      - The SDK reports API/transport failures in the terminal `result`
        envelope rather than by throwing — `is_error: true` with
        `terminal_reason: "api_error"`, and (as seen on 0.3.224)
        `subtype` still reading `"success"`. The orchestrator classifies
        that envelope explicitly; a run that dies this way is never
        mistaken for a clean finish.
   10. **Announce** "🧪 running local gates" right before the gate
       starts, so the channel sees the handoff from agent work to
       automated checks.
   11. Gate: `bun run lint`, `bun run test`, `bun run build`,
       `bun run test:e2e`, and `rust/scripts/update-gate.sh` when the
       tree has the Rust port (`rust/`; see [The Rust gate](#the-rust-gate)).
   12. **Announce** the gate verdict — "✅ green: lint, unit, build,
       e2e, rust. Opening draft PR next" on the happy path, or
       "❌ Local gates failed: <steps>. <cause>. Not pushing." on a
       red run. Always fires so a test failure reaches the channel
       immediately, not minutes later via the process-issue post.
   13. `git push -u --force-with-lease origin sdk-update/<version>`.
   14. `gh pr create --base main` with a body rendered from
       `pr-template.md` + the run-notes file Claude wrote. If a PR
       already exists for this branch (re-run case), edits the
       existing body in place instead of failing.
   15. POST `{roomSlug, body, pin: false}` to
       `<CHAT_SERVER_URL>/admin/announce` **the moment the PR exists** —
       for both full and draft PRs. The draft message includes the
       reason it couldn't reach green. This post is best-effort: a
       chat-server hiccup logs a warning but never aborts the run.
   16. `gh pr checks <url> --watch --fail-fast` (full PRs only). A check
       on the allowed-failure list (`PIPELINE_CI_ALLOWED_FAILURES`; by
       default the two `continue-on-error` jobs `rust-app (ubuntu-latest)`
       and `rust-app (windows-latest)`) can fail without making CI red.
       Each such failure is logged once, and while one is failing the
       watch polls every 30 s instead of `--fail-fast` (which would return
       at once on it).
   17. If CI is green, a **second** announce with `pin: true` marks the
       version shipped.
   18. **Auto-merge or ask.** Merging a green PR is a release (every
       push to `main` runs `auto-tag.yml` → `release.yml`), so CI green
       is necessary but not sufficient. See [Auto-merge](#auto-merge).

The five progress posts (3, 6, 9, 10, 12) are suppressed under
`--dry-run` so local prompt iteration doesn't spam the channel.

If anything between step 8 and step 14 leaves the suite red, OR the
budget runs out, the PR is opened as **draft** with the `needs-human`
label and a warning banner in the body. The draft is still announced
(step 15) so the channel knows a human is needed; only the pinned
"shipped" message (step 17) is withheld until CI is green.

### Auto-merge

`autoMergeOrEscalate` in `orchestrate.ts`, with the decision logic in
`merge-gate.ts`. Both pipelines call it once CI is green. The PR is
merged (`gh pr merge --merge --match-head-commit <sha>`) only when
both layers pass:

1. **Deterministic blockers**, which no review can override:
   - The PR head isn't the tree this run gated.
   - CI on the head isn't green.
   - GitHub reports a conflict, or the merge state isn't `CLEAN`.
     `UNSTABLE` is accepted when the only failing checks are on the
     allowed-failure list and every other check passed.
   - The PR is a draft, or a reviewer requested changes.
   - The PR has the `needs-human` or `no-automerge` label.
   - The body still has run-note placeholders.
   - The PR targets a branch other than the base branch.
   - The PR touches `.github/`, the update pipeline itself
     (`scripts/sdk-update|cc-parity|lib/`, `update-pipeline.sh`), a
     SQLite migration, or the Electron main process / packaging.
   - `package.json` changes anything besides `version` and the SDK
     dependency.
2. **A read-only Claude review** (`merge-review-prompt.md`). It gets
   `Read` / `Grep` / `Glob` only, has no workflows, and has a 30 min
   budget. It answers with a JSON-schema verdict, checking the PR
   body's claims against the diff for phantom "shipped" items, false
   skip rationales and weakened tests, and checking whether any
   "Risks / follow-ups" item has to be decided before release. Its
   transcript and prompt land in
   `.claudius/sdk-updater/run-notes/merge-review-pr-<n>.*`.

The facts are re-read after the review, so a push or a `no-automerge`
label added mid-review still stops the merge. Anything unreadable, a
crashed or unparseable review, or a failed `gh pr merge` counts as
**not safe**.

When the PR isn't safe to merge, the orchestrator puts a
**🧑‍⚖️ Decision needed** block at the very top of the PR body. The
block has the question, two to four options, the bot's recommendation
and the reasons. The orchestrator also labels the PR `needs-human` and
posts the question to the channel. The block sits between
`<!-- merge-decision:* -->` markers, so the next firing that touches
the PR replaces it instead of stacking another. To keep the bot from
ever merging a PR, add the `no-automerge` label. The pipeline never
removes it.

The standalone `fix-pr` mode never auto-merges. It only re-gates
locally and doesn't watch CI.

### The Rust gate

When the tree has the Rust port (`rust/Cargo.toml`), the gate's last
step, `rust`, runs
[`rust/scripts/update-gate.sh --changed-since origin/main`](../../rust/scripts/update-gate.sh)
(`RUST_GATE_ARGS` in `orchestrate.ts`).
Both pipelines run it, after the agent and again in every `fix-pr`
re-gate. A tree without `rust/` logs the step as skipped. The script
runs four things, each through `rust/scripts/clean-env.sh`, and keeps
going after a failure so one run names every problem:

1. `rust/scripts/sdk-diff.sh`: the installed SDK against the port's
   `sdk-snapshot.json` and `claudius_agent::SDK_VERSION`. An SDK bump
   fails here until the run ports what it reports, `--update`s the
   snapshot and bumps `SDK_VERSION`.
2. `node rust/scripts/rerecord-goldens.mjs --check --changed-since origin/main`:
   re-records every SDK-stamped golden fixture (`rust/scripts/*-golden.mjs`
   whose fixture carries `sdkVersion`, about 40) from the real TS and
   SDK, twice, and with them every other recorder that reads a file the
   branch changed since its merge base with `origin/main` (commits,
   uncommitted edits and new files): see
   [Which recorders a change reaches](#which-recorders-a-change-reaches).
   It fails when a recorder isn't deterministic or a fixture differs
   from the committed one, prints the changed fixtures with the first
   JSON paths that differ, and puts the committed fixtures back. Two
   lists in `rust/crates/claudius-agent/tests/sdk_snapshot.rs` hold
   fixtures back on purpose, each entry with the open `rust/TODO.md`
   task that re-records it: `PENDING_RERECORD` (still on an older SDK;
   the recorder doesn't run) and `PENDING_TS_RERECORD` (on this SDK,
   behind a TS change: the recorder runs, and its drift is reported as
   deferred, as is its failure or nondeterminism when everything it
   writes is deferred; the entry fails the run once the fixture
   re-records with no drift).
3. `cargo fmt --all --check` and
   `cargo clippy --workspace --all-targets -- -D warnings`.
4. `cargo test --workspace`, which replays every committed fixture
   against the Rust code.

So an SDK bump, or a parity change to TS the port mirrors, shows its
Rust drift in the same PR, instead of weeks later. `prompt.md` and
`fix-prompt.md` tell the agent what to do with a red `rust` step: port
the change in Rust, or, for a fixture whose port is real work, keep the
old fixture, list it in `PENDING_RERECORD` or `PENDING_TS_RERECORD`
and add a `rust/TODO.md` task. Never weaken a test. `sdk_snapshot.rs`
rejects an entry whose task id isn't an open `rust/TODO.md` task, a
`PENDING_TS_RERECORD` fixture that doesn't exist or is on another SDK,
and a fixture in both lists.

- **Runtime.** About 40 recorders run twice each (tens of minutes; see
  the summary line), plus the few a branch's changes add (most take
  seconds), clippy and `cargo test --workspace`. The first firing on a
  host also builds the workspace from cold. The cap is
  `GATE_TIMEOUT_RUST_MIN` (default 120).
- **Tools.** `cargo` (rustup), node 22 and `bun`. The script puts
  `~/.cargo/bin` and Homebrew's `node@22` first on `PATH` itself. A
  missing tool fails the step at once with a message saying which; it
  never skips silently. Some recorders need `git` and `python3`; the
  three macOS-only recorders (`binary`, `reader`, `managed-settings`)
  are skipped, with a note, on Linux.
- **Skipping.** `SKIP=rust` (or `--skip-gates=rust`) skips it, like any
  other step, on a host that can't run it.
- **Reproducing.** `rust/scripts/update-gate.sh --changed-since origin/main`
  (`origin/<base>` with `PIPELINE_BASE_BRANCH` set) from the repo root
  runs exactly what the gate ran (its failure line
  repeats the flags). `node rust/scripts/rerecord-goldens.mjs` without
  `--check` re-records and leaves the fixtures for you to commit;
  `--list` shows the set (with `--changed-since`, each recorder a
  change reaches is tagged `changed:` with the file), `--all` takes
  every recorder, and names pick some (`rerecord-goldens.mjs models
  fork`).
- **Merge gate.** A PR that edits `update-gate.sh` or
  `rerecord-goldens.mjs` counts as touching the pipeline itself, so it
  never auto-merges.

#### Which recorders a change reaches

`rerecord-goldens.mjs` maps each recorder to the repo files it reads,
statically, in about a second:

1. the `lib/`, `app/` and `components/` paths its source spells out (an
   import, a `join(repo, ...)`, a comment). A directory counts through
   the sub-paths the recorder's other string literals name under it
   (`join(api, "[id]/route.ts")`, a `` `.../${r}/route.ts` `` template
   with `["stage", ...]`), or whole when none does;
2. everything those files import, transitively: `@/` and relative
   specifiers of `import`, `export ... from`, `import()` and `require()`
   (the imports TypeScript's `preProcessFile` finds), minus type-only
   imports, which never run;
3. the recorder's own source and the helpers it imports, and its
   fixtures (a changed fixture brings its recorder in, so a hand edit
   can't pass);
4. three tables in the script for what a static scan can't see:
   `EXTRA_READS` (theme-golden.mjs's Tailwind scan reads every source
   file), `RUNTIME_READS` (`lib/server/db.ts` applies
   `lib/server/db-migrations/*.sql`), and `NO_TS_READS` (recorders of
   node's own behaviour, which read no source).

`--deps` prints the mapping, one `recorder file` pair a line
(`--deps --all | grep ' lib/server/git.ts$'` lists who reads a file),
and fails on a recorder that is neither mapped, SDK-stamped nor in
`NO_TS_READS`. `node --test rust/scripts/rerecord-goldens.test.mjs`
checks the mapping, the deferral and that every recorder in the tree is
mapped; CI runs it in `rust.yml`.

### Fixing a PR after the fact

When a run lands a draft (or a reviewer asks for changes), re-run
Claude against the existing PR by number:

```bash
make sdk-update-fix-pr PR=123
make sdk-update-fix-pr PR=123 MSG="address the review note about session.ts"
make sdk-update-fix-pr PR=123 SKIP=e2e        # skip slow gate steps
```

This checks out the PR's head branch, gathers the failing CI checks +
review comments as context, runs Claude with `fix-prompt.md`, re-runs
the gate, pushes, and — if everything goes green — marks the PR ready
and drops the `needs-human` label. It posts a **"working on PR #N"**
message when it starts and a **result** message when it finishes, so
each interaction with the PR is visible on the community channel.
Neither fix message is pinned. Runs under the same lock as the cron
path, so it won't overlap an in-flight upgrade.

---

## Setup (Linux server or macOS)

You need a long-lived host with internet access to npm, GitHub, your
chat-server, and the Anthropic API. A Linux server is the typical
deploy, but macOS works too — the lock is portable and needs no `flock`.

### 1. Required commands

`bun`, `git`, `gh` (≥ 2.30, for `pr checks --watch --fail-fast`). No
`flock` required — locking is a portable `mkdir`+PID lock
([scripts/lib/run-lock.sh](../lib/run-lock.sh)). Once the tree has the
Rust port, the [Rust gate](#the-rust-gate) also needs `cargo` (rustup)
and node 22 (`brew install node@22` on a Mac), or `SKIP=rust`.

> **macOS notes (two gotchas that cause silent no-ops):**
>
> 1. **PATH.** cron/launchd run with a minimal `PATH` (`/usr/bin:/bin`),
>    which won't find `bun` (`~/.bun/bin`) or Homebrew's `gh`
>    (`/opt/homebrew/bin` on Apple Silicon, `/usr/local/bin` on Intel).
>    `scripts/update-pipeline.sh` prepends those before running the
>    pipelines, so install the **combined** cron (step 7) on a Mac rather
>    than the per-pipeline lines. If your tools live elsewhere, edit the
>    `export PATH=…` line at the top of `update-pipeline.sh`.
> 2. **Full Disk Access.** Since macOS Catalina, `/usr/sbin/cron` has no
>    Full Disk Access by default, so a cron job's reads of protected
>    paths fail silently — including `~/.claude/.credentials.json` (the
>    SDK's default auth). Grant it once: **System Settings → Privacy &
>    Security → Full Disk Access → add `/usr/sbin/cron`** (⌘⇧G to type
>    the path). Without this the hourly run fires and quietly does
>    nothing. (Alternatively put `ANTHROPIC_API_KEY` in the env file so
>    no protected-path read is needed.)

### 2. Clone + install

```bash
cd /srv
git clone https://github.com/<owner>/claudius.git
cd claudius
bun install
```

### 3. Authenticate `gh`

Either:

```bash
gh auth login        # interactive — one-time
```

or put a `GH_TOKEN` in the env file below. The token needs `repo`
scope (push, open PRs, read checks) and `read:org` if the repo is
under an org.

### 4. Authenticate Claude

You only need ONE of these — the Agent SDK accepts any of them:

- **Recommended on a host where you've already got Claude Code:** just
  run `claude /login` once as the cron user. The SDK reads
  `~/.claude/.credentials.json` automatically. Nothing else to do.
- **Or:** put `ANTHROPIC_API_KEY=sk-ant-…` in the env file below.
- **Or:** put `CLAUDE_CODE_OAUTH_TOKEN=…` in the env file below.

### 5. Drop the env file

```bash
mkdir -p .claudius/sdk-updater/logs
cat > .claudius/sdk-updater/env <<'EOF'
# Claude auth — uncomment ONE if not using `claude /login`:
# ANTHROPIC_API_KEY=sk-ant-...
# CLAUDE_CODE_OAUTH_TOKEN=...

GH_TOKEN=ghp_...                          # optional if gh auth login was used
CHAT_SERVER_URL=https://chat.your-host.tld
CHAT_SERVER_ADMIN_TOKEN=...               # matches your chat-server's admin token
SDK_UPDATE_ROOM_SLUG=sdk-update
# Tunables (defaults shown):
# SDK_UPDATE_MODEL=sonnet
# SDK_UPDATE_MAX_TURNS=200
# SDK_UPDATE_MAX_WALL_MIN=360
# SDK_UPDATE_MAX_MINOR_JUMP=1
# Both pipelines (this file is sourced by bash: quote values with spaces):
# PIPELINE_BASE_BRANCH=main
# PIPELINE_CI_ALLOWED_FAILURES="rust-app (ubuntu-latest),rust-app (windows-latest)"
EOF
chmod 600 .claudius/sdk-updater/env
```

### 6. Create the announcement room (one-time)

The orchestrator assumes the room already exists on your chat-server.
Create it once:

```bash
curl -X POST "$CHAT_SERVER_URL/admin/rooms" \
  -H "X-Admin-Token: $CHAT_SERVER_ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"slug":"sdk-update","name":"SDK updates","description":"Auto-posted by the SDK updater."}'
```

### 7. Install the cron line

**Recommended — one cron that runs both pipelines:**

```bash
make update-install-cron
```

This appends a single hourly `0 * * * *` entry that runs
`scripts/update-pipeline.sh` (sdk-update, then cc-parity). Idempotent;
inspect with `crontab -l`, remove with `make update-uninstall-cron`.
This is also the right choice on macOS (it sets a cron-safe `PATH`).

<details>
<summary>Or install just this pipeline's own cron line</summary>

```bash
make sdk-update-install-cron
```

Appends one hourly entry for sdk-update only. If you also install
`make cc-parity-install-cron`, the two fire at offset minutes
(`0` / `15`) and block each other via the shared lock. Prefer the
combined line above unless you specifically want them split.
</details>

### 8. Smoke-test

```bash
make sdk-update-check    # dry-run: prints decision JSON
make sdk-update-status   # shows state.json + lock state
make sdk-update-logs     # tails .claudius/sdk-updater/logs/cron.log
```

If `check` says `skip` because the minor jump is too large, either
pre-bump the SDK in `package.json` toward the latest version
manually, or temporarily set `SDK_UPDATE_MAX_MINOR_JUMP` higher.

---

## Day-to-day operation

| Make target | What it does |
| --- | --- |
| `make sdk-update-check` | Version probe only. Prints decision JSON, updates `state.lastCheckedAt`. Doesn't touch git. |
| `make sdk-update-run` | One-shot manual firing — same code path as the cron line. **Will** create a branch, push, and open a PR if a new version is out. |
| `make sdk-update-fix-pr PR=<n>` | Re-run Claude against an existing PR by number to fix it (gate failures / review feedback). **Will** push to the PR's branch. Optional `MSG="…"` instruction and `SKIP=lint,e2e`. Posts start + result messages to the community channel. |
| `make sdk-update-dry-run` | Same as `sdk-update-run` through the gate, then stops **before** push/PR/CI/announce. Branch + Claude's commits stay on disk for inspection. Pass `SKIP=e2e` (or any comma-separated subset of `lint,unit,build,e2e,rust`) to skip slow gate steps — the typical fast-feedback combo is `SKIP=e2e,rust make sdk-update-dry-run`. |
| `make sdk-update-status` | Prints `state.json` and tells you if the shared lock (`run.lock.d`) is currently held. |
| `make sdk-update-logs` | Tails the cron log. `make sdk-update-logs FOLLOW=1` for `tail -f`. |
| `make sdk-update-install-cron` | Adds the hourly entry to the current user's crontab. Idempotent. |
| `make sdk-update-uninstall-cron` | Removes the entry. |

---

## Running the pipeline on another branch

Both pipelines work against `main` by default. `PIPELINE_BASE_BRANCH`
points them at another branch, for example the Rust port branch
`feat/rust-port-2026-11-16`, to try them there before that branch
merges into main. Unset, nothing changes.

**What follows the base branch** (`<base>` below):

- `check.ts` reads the installed SDK range from `origin/<base>:package.json`.
- A run fetches `origin/<base>` and cuts its branch from it, or resumes
  an existing one and merges `origin/<base>` into it. It diffs and gates
  against it (`rust/scripts/update-gate.sh --changed-since origin/<base>`),
  and the prompts tell Claude to do the same.
- PRs open with `gh pr create --base <base>`. A run only stacks onto an
  open update PR **into `<base>`**, and cc-parity only defers to a
  combined PR into `<base>`.
- Branch names gain `-on-<base, with / as ->`:
  `sdk-update/0.3.360-on-feat-rust-port-2026-11-16`,
  `cc-parity/2.1.360-on-feat-rust-port-2026-11-16`. So a run against
  one base never resumes, pushes to or edits the PR of a run against the
  other base for the same version.
- The merge gate wants the PR to target `<base>`, and an auto-merge
  into a branch other than main is announced as "No release".
- A successful run leaves the working tree on `<base>`, and
  `update-pipeline.sh` fast-forwards `<base>` from `origin/<base>` before
  each firing (only while HEAD is on `<base>`; otherwise it runs the
  checkout as it is).

**What stays main-only, or shared:**

- **Releases.** `auto-tag.yml` (tag, then `release.yml`), `pages.yml`
  and `releases.yml` run on pushes to `main` only, and CodeQL scans only
  PRs into `main`. A pipeline PR merged into `<base>` ships nothing until
  `<base>` reaches main. CI still runs: `ci.yml`, `rust.yml` and
  `rust-app.yml` run on every PR, and `port-branch-ci.yml` on pushes to
  `feat/rust-port-**`.
- **Auto-merge is on** (`UPDATE_AUTO_MERGE=1`): a PR that passes the
  merge gate is merged into `<base>`. Set `UPDATE_AUTO_MERGE=review` in
  the env file while testing to get the decision block without merges.
- **Announcements still post** to the same room (start, changelog, PR
  opened, shipped, auto-merged), and run issues are filed as usual.
  Tell the channel, or point `SDK_UPDATE_ROOM_SLUG` at a test room.
- **State is shared.** `.claudius/sdk-updater/state.json` and
  `.claudius/cc-parity/state.json` don't depend on the base. A version
  completed against `<base>` counts as done when you switch back to main
  (main then waits for the next release; cc-parity's next run diffs from
  that version). Back them up before switching and restore them after if
  main should redo those versions itself (steps below). Run-notes and
  `docs/sdk-updates/<version>/` are per version, so if both bases do the
  same version their copies conflict when `<base>` merges into main.
- The daily heartbeat lists pipeline PRs into any base.
- `make sdk-update-check` and `make cc-parity-check` run `check.ts`
  directly and don't read the env file: pass `PIPELINE_BASE_BRANCH` on
  the command line, as below. With it set, `sdk-update-check` logs
  `base=origin/<base>` on stderr.

### Testing on `feat/rust-port-2026-11-16`

**First, the port branch should be at main's SDK version** (merge main
into it and push). `check.ts` compares `origin/<base>`'s SDK range with
npm's latest and with the shared `state.json`. On a branch behind main it
either noops with `already completed <v> — waiting on merge` (npm's
latest is the version main already did) or runs one bump across every
version main already took, which repeats main's work and conflicts at
the next merge of main into the branch. Step 3 below checks this.

**The short way.** On the update host, in the clone the cron runs from,
with no run live (`make sdk-update-status`):

```bash
git remote set-branches --add origin feat/rust-port-2026-11-16 \
  && git fetch origin feat/rust-port-2026-11-16 \
  && git checkout feat/rust-port-2026-11-16 && make pipeline-on-port
```

The first line puts the branch in origin's fetch list: a clone made with
`--single-branch` fetches only main, so `git checkout` couldn't track the
branch and a plain fetch would never move `origin/<branch>` again (in a
full clone the line is redundant and harmless).

`make pipeline-on-port` (`scripts/pipeline-base.sh use …`; any branch:
`make pipeline-on BRANCH=…`) does steps 1 to 6 below: it refuses while a
run is live or with uncommitted changes, backs up both `state.json` files
once, fast-forwards the branch, warns if its SDK range differs from main's,
runs `bun install`, writes `PIPELINE_BASE_BRANCH` and
`UPDATE_AUTO_MERGE=review` (not with `AUTO_MERGE=1`, nor over a line you
set) into the env file (and cc-parity's, if it exists), adds the
`*_SKIP_GATES=rust` lines when cargo or node 22 is missing, and runs both
checks. Its lines end in `# added by scripts/pipeline-base.sh`.
`make pipeline-base-status` shows the current base.

**By hand**, in the clone the cron runs from (`/srv/claudius` here):

```bash
cd /srv/claudius

# 1. Nothing running, nothing uncommitted.
make sdk-update-status          # "run.lock.d is currently HELD" = a run is live: wait
git status --short              # must print nothing

# 2. Keep main's pipeline state to restore later (optional, see "State is shared").
cp -p .claudius/sdk-updater/state.json .claudius/sdk-updater/state.json.main-backup
cp -p .claudius/cc-parity/state.json   .claudius/cc-parity/state.json.main-backup

# 3. Switch the checkout to the port branch and install its dependencies.
git fetch origin feat/rust-port-2026-11-16
git checkout feat/rust-port-2026-11-16
git merge --ff-only origin/feat/rust-port-2026-11-16
git rev-parse --abbrev-ref HEAD   # must print feat/rust-port-2026-11-16
git fetch origin main
git show origin/main:package.json | grep '"@anthropic-ai/claude-agent-sdk"'
git show HEAD:package.json        | grep '"@anthropic-ai/claude-agent-sdk"'   # same range as main
bun install

# 4. The port branch has rust/, so the gate's `rust` step runs. It needs
#    cargo (rustup), node 22 and bun; update-gate.sh puts ~/.cargo/bin and
#    Homebrew's node@22 on PATH itself.
~/.cargo/bin/cargo --version
/opt/homebrew/opt/node@22/bin/node --version   # Intel Mac: /usr/local/opt/node@22; Linux: node 22 on PATH
#    No Rust toolchain on this host? Uncomment the two *_SKIP_GATES=rust
#    lines in step 5 to skip the step instead.

# 5. Point both pipelines at the branch. update-pipeline.sh hands it to the
#    cc-parity half too. If .claudius/cc-parity/env exists, add the same line
#    there as well, for `make cc-parity-run` or a cc-parity-only cron.
cat >> .claudius/sdk-updater/env <<'EOF'
PIPELINE_BASE_BRANCH=feat/rust-port-2026-11-16
# Optional while testing:
# UPDATE_AUTO_MERGE=review
# SDK_UPDATE_SKIP_GATES=rust
# CC_PARITY_SKIP_GATES=rust
EOF

# 6. Dry checks: no branch, commit or PR (sdk-update-check only fetches the
#    base), but they do update state.json (lastCheckedAt; cc-parity also
#    counts a `run` decision as an attempt).
PIPELINE_BASE_BRANCH=feat/rust-port-2026-11-16 make sdk-update-check
PIPELINE_BASE_BRANCH=feat/rust-port-2026-11-16 make cc-parity-check
```

`git checkout feat/rust-port-2026-11-16` must create a branch tracking
`origin/feat/rust-port-2026-11-16`. If it says no such branch exists,
the clone was made with `--single-branch`: run
`git remote set-branches --add origin feat/rust-port-2026-11-16` and
fetch again.

The cron line doesn't change. From the next firing (or
`make update-dry-run` / `make update-run` by hand), when there is a new
release, a run:

- fetches `origin/feat/rust-port-2026-11-16` and creates
  `sdk-update/<version>-on-feat-rust-port-2026-11-16` (or
  `cc-parity/<version>-on-feat-rust-port-2026-11-16`) from it,
- runs Claude and the gates (lint, unit, build, e2e, rust) on that branch,
- pushes it and opens the PR **into `feat/rust-port-2026-11-16`**,
- watches CI, ignoring the allowed failures, then auto-merges into
  `feat/rust-port-2026-11-16` or escalates (no release either way),
- and checks `feat/rust-port-2026-11-16` back out.

Each firing logs `base branch: feat/rust-port-2026-11-16
(PIPELINE_BASE_BRANCH) …` near its start in
`.claudius/logs/update-pipeline.log` (`make update-logs`).

### Switching back to main

`make pipeline-on-main` (with `RESTORE_STATE=1` to restore the state
backups) removes the script's lines and `PIPELINE_BASE_BRANCH` from both
env files, checks out and fast-forwards main, runs `bun install` and both
checks. By hand:

```bash
cd /srv/claudius
make sdk-update-status          # wait until no run is live
git status --short              # must print nothing

# Remove the PIPELINE_BASE_BRANCH line (and any testing-only lines) from
# .claudius/sdk-updater/env, and from .claudius/cc-parity/env if you added it there.
sed -i.bak '/^PIPELINE_BASE_BRANCH=/d' .claudius/sdk-updater/env

git fetch origin main
git checkout main
git merge --ff-only origin/main
bun install

# Optional: undo the test runs' effect on main's pipeline state.
cp -p .claudius/sdk-updater/state.json.main-backup .claudius/sdk-updater/state.json
cp -p .claudius/cc-parity/state.json.main-backup   .claudius/cc-parity/state.json

make sdk-update-check
make cc-parity-check
```

PRs the test opened into the port branch that are still open stay open
there; merge or close them by hand. Their branches carry the `-on-feat-rust-port-2026-11-16`
suffix, so the main pipeline never picks them up.

---

## Configuration

All env vars are optional unless flagged otherwise.

### Required

| Var | What it does |
| --- | --- |
| Claude auth — pick one | `ANTHROPIC_API_KEY` env, *or* `CLAUDE_CODE_OAUTH_TOKEN` env, *or* a logged-in `claude /login` on the host (the Agent SDK reads `~/.claude/.credentials.json` automatically). The orchestrator's pre-flight accepts any of these. |
| `CHAT_SERVER_URL` | Base URL of the chat-server, e.g. `https://chat.your-host.tld`. |
| `CHAT_SERVER_ADMIN_TOKEN` | Matches the admin token configured on the chat-server. |
| `GH_TOKEN` *or* an interactive `gh auth login` | Either is sufficient; the orchestrator just shells out to `gh`. |

### Tunables

| Var | Default | What it does |
| --- | --- | --- |
| `SDK_UPDATE_MODEL` | `sonnet` | Claude model alias for the upgrade run. |
| `SDK_UPDATE_MAX_TURNS` | `200` | Maximum agentic round-trips before the SDK stops the run. |
| `SDK_UPDATE_MAX_WALL_MIN` | `360` | Wall-clock budget in minutes. Orchestrator-side guard layered on top of the SDK's own ceiling. |
| `SDK_UPDATE_MAX_IDLE_MIN` | `15` | Idle watchdog: if no SDK message arrives in this many minutes, the orchestrator assumes a tool subprocess hung and aborts to a draft PR. Comfortably exceeds the slowest expected tool (Playwright e2e at ~7 min) so legitimate long-running steps don't trip it. A half-way warning is logged at half this threshold. |
| `SDK_UPDATE_MAX_API_RETRIES` | `2` | How many times the agent leg is re-issued after a *transient* failure (dropped API stream, dead tool-execution stream, empty iterator) before the run is handed to the draft-PR / needs-human path. `0` restores the old one-shot behaviour. Retries share the one wall-clock budget and never fire for deterministic stops (turn budget, wall clock, idle watchdog); a retry is also skipped when under 15 min of the budget remains. |
| `SDK_UPDATE_RETRY_BACKOFF_SEC` | `30` | Delay before the first retry; doubles for each subsequent attempt. |
| `SDK_UPDATE_MAX_MINOR_JUMP` | `1` | Refuse to upgrade if `latest - installed` is more minors than this. Stops the first cron firing from trying to absorb a year of changes in one PR. |
| `SDK_UPDATE_STALE_INFLIGHT_HOURS` | `24` | Self-heal threshold. If `state.inFlight` is older than this, the next firing reclaims it instead of returning `in-flight` forever. Stops a SIGKILL/OOM/host-reboot from bricking the cron. |
| `SDK_UPDATE_ROOM_SLUG` | `sdk-update` | Which chat-server room to post into when CI goes green. |
| `UPDATE_AUTO_MERGE` | `1` | Applies to both pipelines. `1` merges a green PR when the [merge gate](#auto-merge) finds it safe. `review` runs the gate and writes the decision block but never merges. `0` skips the step, which leaves the PR ready for review as before. |
| `UPDATE_MERGE_REVIEW_MODEL` | `claude-opus-5-5` | Model for the read-only merge review. |
| `UPDATE_MERGE_REVIEW_EFFORT` | `high` | Effort for the merge review. |
| `UPDATE_MERGE_REVIEW_MAX_MIN` | `30` | Wall-clock budget for the merge review. Running out escalates to a human. |
| `PIPELINE_BASE_BRANCH` | `main` | Applies to both pipelines and `update-pipeline.sh`. The branch runs are cut from, diffed and gated against, and open their PRs into. Letters, digits and `. _ / -` only (no leading `-`, no `..`); a set but empty or invalid value stops the run instead of falling back to `main`. `update-pipeline.sh` reads it from this env file too, before its self-sync. See [Running the pipeline on another branch](#running-the-pipeline-on-another-branch). |
| `PIPELINE_CI_ALLOWED_FAILURES` | `rust-app (ubuntu-latest),rust-app (windows-latest)` | Applies to both pipelines. Comma-separated PR check names (exact, as `gh pr checks` prints them) whose failure doesn't make CI red: the CI watch, the fix prompt's check table and the merge gate skip over them. A listed check that is still running is waited for. Quote the value in the env file (it has spaces and parentheses). Set it empty (`PIPELINE_CI_ALLOWED_FAILURES=`) to count every check. |

---

## Failure modes

The orchestrator has one bite at the gate. After Claude exits, if any
of `bun run lint`, `bun run test`, `bun run build`, `bun run test:e2e`,
`rust/scripts/update-gate.sh` fails, OR if the wall-clock/turn budget
runs out, the PR opens as **draft** with the label `needs-human` and
a warning banner. There is no automatic Claude re-invocation after a
red gate — Claude already had the full budget upfront and the prompt
instructs it to iterate until green.

| Symptom | Likely cause | What to do |
| --- | --- | --- |
| PR opens but is `draft` with `needs-human` | Budget exhausted or gate red | Open the PR, read the warning banner + run-notes section, fix the remaining issues by hand or with `claude` locally on that branch, then mark ready. |
| `check.ts` keeps emitting `skip` for the same version | Jump exceeds `SDK_UPDATE_MAX_MINOR_JUMP` | Pre-bump manually toward latest, or raise the limit. Skipped versions live in `state.skipped` — the entry is removed automatically the moment `decide()` makes a `run` choice. |
| Lock is held but no orchestrator is running | Previous firing was killed mid-run | The portable lock self-clears: the next firing sees the holder PID is dead and reclaims it. To force it, `rm -rf .claudius/run.lock.d`. `state.inFlight` self-heals after `SDK_UPDATE_STALE_INFLIGHT_HOURS` (default 24h); set the var lower or `rm state.json` to short-circuit. |
| `check.ts` keeps returning `in-flight` after a previous crash | `state.inFlight` was never cleared (SIGKILL / OOM / host reboot) | Wait for the 24h self-heal, OR `rm .claudius/sdk-updater/state.json` for immediate recovery (it's rebuilt with defaults on next run). |
| PR is `draft` with "run-notes never mention N newly-added SDK type-surface identifier(s)" | Claude reasoned from the prose changelog and skipped the `.d.ts` diff — the failure the type-surface gate exists to catch (see `prompt.md`, "The third failure mode") | Open the PR, read the "## Type-surface diff" block in the archived prompt (`.claudius/sdk-updater/run-notes/<v>.prompt.md`), and take a position on each named field. Most resolve to a one-line `[skipped — reason]`; the point is that the decision is on the record. |
| Type-surface block reads `_(type-surface diff unavailable: …)_` | `npm pack` of the previous version failed (offline runner, registry blip) or `node_modules/` wasn't installed | Harmless by design — the coverage gate no-ops rather than going falsely red, and the prompt tells Claude to read `sdk.d.ts` directly and say so in the run-notes. Re-run if you want the diff. |
| Draft PR whose failed steps include `rust` | Rust drift: the summary at the end of the step's tail says which part failed (`sdk-diff`, `goldens` with the changed fixtures, `fmt`, `clippy`, `test` with the failing tests) | `rust/scripts/update-gate.sh --changed-since origin/main` reproduces it. Port the change, or defer the fixture through `PENDING_RERECORD` (older SDK) or `PENDING_TS_RERECORD` (TS drift) with a `rust/TODO.md` task, or `make sdk-update-fix-pr PR=<n>`. See [The Rust gate](#the-rust-gate). |
| `rust` step fails with `update-gate: cargo not found` (or node 22 / bun) | The host lacks the Rust toolchain or node 22 | Install it (`rustup`, `brew install node@22`), or run the pipeline with `SKIP=rust`. |
| Two PRs appear (one from this updater, one from Dependabot) | Both bots have npm-ecosystem updates enabled | Exclude `@anthropic-ai/claude-agent-sdk` from `.github/dependabot.yml`, or accept the duplication and close one. |
| Green PR has a "🧑‍⚖️ Decision needed" block at the top and `needs-human` | The [merge gate](#auto-merge) found a blocker, or the review wasn't confident | Answer the question in the block: merge, push a fix, or close. The reasons list says which check stopped it. The review's prompt + transcript are in `.claudius/sdk-updater/run-notes/merge-review-pr-<n>.*`. |
| PR was announced but no pinned "shipped" message | CI failed | The PR-open announce (step 15) always fires; the pinned "shipped" message (step 17) is deliberately withheld until CI is green. Look at the PR's checks tab, then `make sdk-update-fix-pr PR=<n>`. |
| PR opened but nothing posted to the channel at all | chat-server unreachable, or `CHAT_SERVER_URL` / token wrong | Announce is best-effort — check the cron log for a `WARN community announce failed` line. The PR is unaffected; fix the chat-server config and the next run/fix will post. |
| `git checkout --detach origin/main` fails every hour: "local changes to … `.claudius/sdk-updater/state.json` would be overwritten" (#383) | the checked-out branch tracks runtime state, after an agent ran `git add -f .claudius` | Fixed automatically now: preflight untracks it and detaches HEAD onto the same tree without it, and the poisoned branch is retired as `backup/<branch>-runtime-state-<ts>`, never resumed or pushed. Cherry-pick any real work off the backup; the files on disk are untouched. |
| Cron silently does nothing | lock held, env file missing, `check.ts` exited non-zero, or (macOS) `bun`/`gh` not on cron's `PATH` | `make sdk-update-status` + `make sdk-update-logs`. On macOS use the combined `make update-install-cron` so `PATH` is set for cron. |

---

## Security model

- The env file contains four secrets. `chmod 600` it; do not commit it.
  `.claudius/` is already gitignored.
- The Anthropic auth (`~/.claude/.credentials.json` or env-var key) is
  exposed only to the orchestrator process, which runs as the same
  user as cron. Cron itself runs detached; there's no shell session
  for an unrelated user to attach to.
- The orchestrator uses the SDK's `canUseTool` callback to
  auto-approve every tool call, instead of
  `permissionMode: 'bypassPermissions'` + `--dangerously-skip-permissions`.
  That has two consequences:
  1. The bundled CLI's hard-coded "no `--dangerously-skip-permissions`
     as root" check doesn't fire — the orchestrator works under any
     user, root included.
  2. There's a single chokepoint (`autoApprove` in `runClaude`)
     where future policy could go (e.g. "refuse writes outside the
     repo cwd"). Today it allows everything.
- **Strongly recommended: run the cron as a dedicated non-root user**
  (e.g. `useradd -m -s /bin/bash claudius`), even though it now works
  as root. A misconfigured prompt or compromised SDK release lets the
  agent run arbitrary `bash` with cron-user privileges; you want that
  blast radius narrow. The agent already needs no root capabilities
  — only repo write, network out, and access to `~/.claude/`.
- Compensating guardrails the orchestrator still has:
  Claude can only push to `sdk-update/<version>` (force-with-lease
  refuses to clobber `main`), the PR opens against `main` for human
  review, and CI runs before any announcement is fired.
- The chat-server admin endpoint is gated by the admin token in
  `X-Admin-Token`. Treat that token like a deploy key.

---

## Editing the prompt

`prompt.md` is the contract with Claude. Tune it freely — the
placeholders (`{{PREVIOUS_VERSION}}`, `{{NEW_VERSION}}`,
`{{CHANGELOG_BLOCK}}`, `{{TYPE_SURFACE_BLOCK}}`) are substituted by
`renderPrompt()` in `orchestrate.ts`, so keep them present and keep
their spelling.

Things you might reasonably want to change:

- **Scope of "user-facing capability."** Currently scoped to "things
  a Claudius user can now do, see, or configure". Tighten or loosen
  it if Claude generates too many or too few components.
- **Test scope.** The "Definition of done" lists the gates. If
  you add new test suites (e.g. a separate API contract suite),
  list them so Claude includes them in its own iteration loop.
- **Commit cadence.** The suggested breakdown is informational, not
  enforced. If you want squashed commits, say so.
- **Type-surface gate strictness.** `MAX_GATED_IDENTIFIERS` (40) caps
  how many new fields one run must account for; `extractDeclarationChanges`
  decides what counts as a declaration. Loosening either weakens the
  guard that caught the 0.3.245 empty-PR run — prefer adding an
  `@internal` marker upstream to widening the cap.

After editing the prompt, you don't need to redeploy anything — the
next cron firing picks up the new file.

---

## Editing the PR template

`pr-template.md` placeholders match what `renderPrBody()` in
`orchestrate.ts` substitutes:

| Placeholder | Source |
| --- | --- |
| `{{NEW_VERSION}}` / `{{PREVIOUS_VERSION}}` | npm registry + `package.json` |
| `{{CHANGELOG_URL}}` | `https://github.com/anthropics/claude-agent-sdk-typescript/compare/v…` |
| `{{CHANGELOG_BODY}}` | Same source the prompt got |
| `{{NOTES_SUMMARY}}` / `{{NOTES_SDK}}` / `{{NOTES_CODE}}` / `{{NOTES_UI}}` / `{{NOTES_TESTS}}` / `{{NOTES_RISKS}}` | The matching `## Section` block in `.claudius/sdk-updater/run-notes/<version>.md` (which Claude writes) |
| `{{SCREENSHOTS_BLOCK}}` | One `![…](raw.githubusercontent.com/…)` line per file under `docs/sdk-updates/<version>/` |
| `{{BUDGET_STATUS}}` | Empty on clean runs; warning banner on draft/needs-human runs |

The screenshot URLs reference the PR's head branch — they render in
GitHub immediately, no separate upload step.

---

## Local development

You can iterate on the orchestrator without a cron. Run a probe:

```bash
make sdk-update-check
```

Or kick off a manual upgrade on a throwaway branch:

```bash
ANTHROPIC_API_KEY=sk-ant-... \
CHAT_SERVER_URL=http://localhost:8787 \
CHAT_SERVER_ADMIN_TOKEN=... \
SDK_UPDATE_MAX_WALL_MIN=30 \
make sdk-update-run
```

Use a `chat-server` instance you control. The `--force-with-lease`
push will refuse to clobber a branch that diverged on the remote, so
you can't accidentally trash an existing `sdk-update/<version>` PR.

If you want to test the orchestrator's logic without spending tokens
on a real upgrade, point `SDK_UPDATE_MODEL` at a small model (still
`sonnet` is the cheapest sensible option here — `haiku` won't finish
this task well) and set `SDK_UPDATE_MAX_TURNS=3` to make it bail
into the draft-PR path quickly.
