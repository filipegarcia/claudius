# Terminal runbook (steps only the user can run)

Some checks can't run inside the Claudius desktop app: Playwright, `next dev` / `next build` and
Electron restart the app's own server, which kills its live chats. This file lists them in order.
Run them from a normal terminal (Terminal.app, iTerm), not from a Claudius chat.

Each step writes its log under `rust/target/runbook/`. Afterwards, just say "step N done" or
"step N failed"; the loop reads the log. Tasks waiting on a step are marked
`[!] waiting: runbook step N` in `rust/TODO.md`.

## Before you start

```sh
cd ~/Projects/claudius
export PATH=/opt/homebrew/opt/node@22/bin:$HOME/.bun/bin:$HOME/.cargo/bin:$PATH
mkdir -p rust/target/runbook
git pull --ff-only    # the branch is feat/rust-port-2026-11-16
```

- Let the two port loops finish their current merge first if you can. Step 8 (perf) needs both loops
  paused: timings swing by about 40% under agent load.
- If a step fails, stop there and report. Later steps assume the earlier ones passed.

## 1. Border colours in the browser (T08c)

Needs T08c merged (the `@layer base` move in `app/globals.css`).

```sh
bun run test:e2e -- tests/e2e/prompt-color.spec.ts tests/e2e/composer-picker-key-select.spec.ts \
  tests/e2e/sdk-update-0.3.287-prompt-queue.spec.ts tests/e2e/cc-parity-2.1.275-send-all-queued.spec.ts \
  tests/e2e/customization-synthwave.spec.ts 2>&1 | tee rust/target/runbook/1-t08c-e2e.log
```

## 2. Static export and the Rust static UI (N04, N05a)

`bun run build:export` writes the export to `out/`, checks it, and clears its working files out of `.next/`. Don't run
it while `bun start` or `make up` runs from this checkout: like `bun run build`, Next clears `.next/` first.

```sh
bun run build:export 2>&1 | tee rust/target/runbook/2a-n04-export.log   # writes out/, checks it, clears .next/
diff <(cd out && find . -type f ! -path './_next/*' | sort) \
     <(cd rust/crates/claudius-server/tests/fixtures/static-export && find . -type f ! -path './_next/*' | sort) \
  | tee rust/target/runbook/2b-n05a-filelist.diff
(cd rust && cargo build --release -p claudius-server && \
  target/release/claudius --ui-dir ../out --no-next --port 3300 & sleep 5; \
  curl -sI localhost:3300/ ; curl -sI localhost:3300/_next/static/ ; kill %1) 2>&1 \
  | tee rust/target/runbook/2c-n05a-smoke.log
(cd rust && cargo build --release -p claudius-server --features embed-ui) 2>&1 \
  | tail -5 | tee rust/target/runbook/2d-n05a-embed.log
bun run build 2>&1 | tail -3 | tee rust/target/runbook/2e-normal-build.log   # a normal build back in .next/
```

In 2b, lines only in `out/` are expected (the fixture is a subset: about 50 more pages, their segment files, `public/`'s
SVGs). A line only in the fixture (`>`) means N05 guessed a file name wrong: report it.

## 3. Full e2e on the Rust server (N07)

Rust in front of Next today. The Rust-only run (no Next, `--ui-dir`) follows once step 2 passes.

```sh
bun run test:e2e:rust 2>&1 | tee rust/target/runbook/3-n07-e2e-rust.log
```

## 4. Marketing screenshots

After steps 1 and 3 are green. This one overwrites `site/screenshots/`; border colours now show
app-wide, so they need refreshing.

```sh
bun run test:e2e:update-screenshots -- tests/e2e/site-screenshots.spec.ts 2>&1 \
  | tee rust/target/runbook/4-screenshots.log
git status --short site/screenshots | head
```

## 5. The daemon (N12, N12a)

Use a free port (here 3300) so it doesn't clash with a running app.

```sh
{ PORT=3300 make up && make status && make logs | tail -20 && make down;
  CLAUDIUS_BACKEND=ts PORT=3300 make up && make status && make down; } 2>&1 \
  | tee rust/target/runbook/5-n12-daemon.log
```

## 6. Live smoke flake (I37)

20 fresh worlds, each opening the app once. No prompt is sent, so there's no API spend. If none of
the 20 fail, I37 closes as not reproducible.

```sh
rust/target/par/tools/i37-loop.sh "$PWD" 20 2>&1 | tee rust/target/runbook/6-i37.log
```

## 7. Electron with the Rust backend (N08a)

Needs N08 merged. Two terminals.

```sh
# terminal 1
bun run dev
# terminal 2
(cd rust && cargo build --release -p claudius-server)
PORT=3000 CLAUDIUS_BACKEND=rust bun run electron:open 2>&1 | tee rust/target/runbook/7a-n08a-electron.log
```

Check, and note the results in `rust/target/runbook/7b-n08a-checks.txt`:
- the log shows `[electron/rust] claudius … at http://localhost:3100 in front of http://localhost:3000`;
- `curl -s localhost:3100/api/rust/health` shows a `pid`;
- after Cmd+Q, `pgrep -fl target/release/claudius` prints nothing;
- `kill -9 <electron main pid>` takes the binary down within seconds;
- `CLAUDIUS_RS_BIN=/nonexistent CLAUDIUS_BACKEND=rust bun run electron:open` logs why and runs on TS;
- without `CLAUDIUS_BACKEND` there are no `[electron/rust]` lines.

## 8. Performance (F01b, F06, F07)

Pause both loops first. One synthetic world serves all three.

```sh
bun run build && cd rust && cargo build --release -p claudius-server && scripts/perf/setup-world.sh
D=scripts/perf/results/$(date +%F)-synthetic
scripts/perf/run-all.sh target/perf/world $D both 2>&1 | tee ../rust/target/runbook/8a-f01b.log
for i in 1 2 3; do scripts/perf/run-combo.sh target/perf/world; done > $D/perf-combo.jsonl   # F06
PROBE=phase-probe.mjs scripts/perf/run-backend.sh ts target/perf/world 3192 bench >> $D/perf-phases.jsonl  # F07: TS footprint + held 30 s
node scripts/perf/summarize.mjs $D | tee ../rust/target/runbook/8b-summary.txt
node scripts/perf/check-budget.mjs --require-ts $D 2>&1 | tee ../rust/target/runbook/8c-f07-budget.log   # F07: must end in a "PASS:" line
scripts/perf/clean-world.sh
cd ..
```

## 9. Packaging dry run (N09)

Start the release workflow by hand on this branch with the new input on. A manual dispatch builds
without attaching to a release. `--ref` is required: `main`'s `release.yml` has no such input, and
GitHub refuses it there (422).

```sh
gh workflow run release.yml --ref feat/rust-port-2026-11-16 -f bundle_rust_backend=true
sleep 10; RUN=$(gh run list --workflow release.yml --branch feat/rust-port-2026-11-16 --event workflow_dispatch \
  --limit 1 --json databaseId --jq '.[0].databaseId')
gh run watch "$RUN" --exit-status 2>&1 | tee rust/target/runbook/9-n09-dispatch.log
gh run view "$RUN" --json jobs --jq '.jobs[] | "\(.name): \(.conclusion)"' | tee -a rust/target/runbook/9-n09-dispatch.log
gh run view "$RUN" --log | grep -E 'Rust backend' | grep -E 'health:|flags=| bytes$|::warning|::error|valid on disk' \
  | tee -a rust/target/runbook/9-n09-dispatch.log
```

What passes: both mac jobs green within 75 minutes; "Sign and stage" shows the right arch, `valid on disk`, and `claudius`
plus `licenses/jemalloc-COPYING`; the "with the Rust backend" package step ran and the plain one was skipped; each smoke's
"Check the bundled Rust backend" shows `flags=0x10002(adhoc,runtime)`, `valid on disk` and `health: {"ok":true,"backend":"rust",…}`
(report any `App seal` warning); the Playwright smokes still green; `macos-manifest-merge` and `release-latest` skipped, no
release touched; the zips about 12–15 MB bigger; Linux unchanged.
