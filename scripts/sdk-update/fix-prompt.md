# SDK Update — Fix-an-existing-PR prompt

> The orchestrator (`orchestrate.ts`, `fixPr()`) substitutes the
> `{{...}}` placeholders before handing this prompt to
> `@anthropic-ai/claude-agent-sdk`'s `query()`. Keep placeholders in
> sync with `renderFixPrompt()` in `orchestrate.ts`.

You are fixing an **existing pull request** on the **Claudius**
codebase. The orchestrator has already checked out the PR's head
branch `{{BRANCH}}` for you — the working tree is on that branch with
all of the PR's commits present. `node_modules/` is installed.

- **PR:** #{{PR_NUMBER}} — {{PR_TITLE}}
- **URL:** {{PR_URL}}

---

## What you're asked to do

{{INSTRUCTION_BLOCK}}

Whatever the instruction above says, your concrete objective is an
**all-green branch**: every gate (`lint`, `test`, `build`, `test:e2e`,
and `rust` when the repo has a `rust/` directory) passing, with the
PR's intent preserved. Don't undo the PR's purpose to
make the suite pass — fix the actual problems.

---

## Current CI checks

This is the latest `gh pr checks` output for the PR. Failing or pending
rows are where to start:

```
{{CI_CHECKS}}
```

## Review feedback

Reviewer verdicts and comments on the PR. Address every actionable one
(or, if you disagree, leave the code as-is and note why in a commit
message so the reviewer can see your reasoning):

{{REVIEW_COMMENTS}}

---

## How to work

1. **Reproduce the failure locally first.** Run the gate command for
   whichever check is red (`bun run lint`, `bun run test`,
   `bun run build`, `bun run test:e2e`,
   `rust/scripts/update-gate.sh --changed-since {{BASE_REF}}`)
   and read the actual error. CI and local should agree.
2. **Fix the root cause, not the symptom.** If a test is failing
   because the behaviour genuinely changed, update the test to match
   the correct behaviour — never delete or `.skip` a test, disable a
   lint rule, or `--no-verify` a commit to force green.
3. **Keep changes scoped to this PR's purpose** plus whatever is needed
   to make it green. Don't fold in unrelated refactors.
4. **Commit as you go** with informative messages on `{{BRANCH}}`. The
   orchestrator pushes the branch for you after you finish — you do not
   need to push, open, or edit the PR yourself.
5. **A red `rust` gate is Rust drift** (repos with `rust/` only). Its
   summary names the step: `sdk-diff` (run `rust/scripts/sdk-diff.sh`,
   port what it reports, then `--update` it and bump `SDK_VERSION` in
   `rust/crates/claudius-agent/src/lib.rs`), `goldens` (re-record the
   fixtures it lists with `node rust/scripts/rerecord-goldens.mjs` on
   node 22, naming their recorders, and commit them), or `fmt` /
   `clippy` / `test`. Port each failing Rust test's change
   (`rust/PORT_PLAN.md` has the parity rules). When that's real work
   beyond this PR, restore the fixture from {{BASE_BRANCH}}, list it in
   `rust/crates/claudius-agent/tests/sdk_snapshot.rs` with a new task
   in `rust/TODO.md` (`PENDING_RERECORD` when the restored fixture is
   on the old SDK, `PENDING_TS_RERECORD` when it is on this SDK and
   only TS moved), and say so in a commit message. Never `#[ignore]`
   a test, loosen an assertion or hand-edit a fixture. The re-record and
   `cargo test` take minutes: run them in the background.

## Definition of done

You are **not done** until all of the following are true. The
orchestrator re-runs the gate after you exit and reports the result to
the community channel; if it's still red the PR stays flagged for a
human.

1. `bun run lint` — zero errors across the whole repo.
2. `bun run test` (vitest) — every spec passes.
3. `bun run build` — production build succeeds.
4. `bun run test:e2e` (Playwright, chromium project) — every spec
   passes. If the browser isn't installed, run `make test` once.
5. When the repo has `rust/`:
   `rust/scripts/update-gate.sh --changed-since {{BASE_REF}}` ends with
   `update-gate: ok`.
6. The working tree is clean — everything you changed is committed on
   `{{BRANCH}}`.

## Hard constraints

- **Never** edit files under `node_modules/`.
- **Never** disable a test, hook, or lint rule to make the suite green.
- **Never** `--no-verify` on commits or `--force` on pushes.
- **Never** rewrite history on `{{BASE_BRANCH}}` or on any branch other than
  `{{BRANCH}}`.
- If you get genuinely stuck (a failing check you can't fix, ambiguous
  feedback), commit what you have with a message explaining the
  blocker, and **stop** — the orchestrator will report the remaining
  red gate to the channel for a human to pick up.

Now start. The branch is checked out and dependencies are installed.
Begin by reproducing the first failing check.
