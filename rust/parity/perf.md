# Backend performance: baselines and targets (5P, F01)

This file records the perf harness's figures. It compares the TS backend (`next start`) with the Rust one (`claudius --no-next`), and holds the targets that F02–F07 (rust/TODO.md, section 5P) are measured against. The scripts are in [`rust/scripts/perf/`](../scripts/perf/README.md), and the raw results of each run are in `rust/scripts/perf/results/<date>…/perf-*.jsonl`. `node rust/scripts/perf/summarize.mjs <dir>` prints the tables below from a results dir.

There are two baselines:

- **A, 23 Nov 2026:** real data, TS against Rust. This is the run the 5P tasks came from.
- **B, 5 Dec 2026:** the synthetic world, Rust only. This is the world the F tasks are measured on from now on.

Re-run after each F task and add a section below. Name the task, the commit, and the machine's load.

## What each figure is

**Start-up:** the time from spawning the server to its first 200 on `GET /api/workspaces`. The figure is the median of 7 cold starts per backend: 5 start-only runs and the start of each of the 2 bench rounds. For TS this is `next start` on a production build. It is not `next dev`, and not the desktop app's launch.

**Requests, one at a time** (`bench.mjs`). Each request is sent back to back over keep-alive HTTP from a Node `fetch` client on the same machine, and its body is read in full:

- **first:** the first call on a freshly started server, before any in-process cache is warm. The OS file cache is warm from earlier runs. This is round 1's figure.
- **warm-up:** then 2 warm-up calls, or 1 for the full 107 MB transcript, the search and the cost overview.
- **p50 / p95:** then *n* timed calls. The p50 and p95 are the mean of the 2 rounds.
- **CPU ms:** the server's CPU time per timed call, the mean of the 2 rounds. Unlike p50 and p95, it barely depends on the machine's load; see "CPU per request" under Method. Baselines A and B predate it.
- **response:** the body's size.

| Request | Route | *n* | What it exercises |
|---|---|---|---|
| workspaces | `GET /api/workspaces` | 300 | a tiny JSON answer: the floor |
| session list (32) | `GET /api/sessions/all?dir=<proj>&limit=200` | 50 | `listSessions`: the 64 KiB head and tail of each of the 35 transcripts. 32 are listed. |
| transcript, median (1.7 MB) | `GET /api/sessions/transcript/<id>?dir=` | 20 | the whole `getSessionMessages` pipeline on the median listed file |
| transcript page of 50, median | `GET /api/sessions/<id>/transcript?limit=50&dir=` | 30 | the same pipeline, but only the last 50 messages are returned |
| transcript page of 50, largest (107 MB) | as above, on the largest file | 10 | parsing all 107 MB to return 50 messages |
| transcript, largest (107 MB) | as above, the whole chain | 5 | parsing all 107 MB and returning the chain after the last compact boundary |
| search all sessions | `GET /api/sessions/search?q=useEffect&dir=` | 10 | reading every transcript whole, with the first match per file |
| git status | `GET /api/workspaces/<id>/git/status` | 30 | `git status` on the cloned repo |
| files, repo root | `GET /api/workspaces/<id>/files?path=` | 100 | one directory listing |
| files, name search | `GET /api/workspaces/<id>/files?search=route` | 20 | a walk of the repo's file names |
| cost overview | `GET /api/cost/overview` | 10 | every workspace's transcripts through `.claudius-cost-cache.json`. "first" is cold in memory; the cache file may already exist. |

**Requests, many at once:** *c* clients send back-to-back requests for 5 s. req/s counts 200s only; p50 and p95 are per request. CPU ms is the server's CPU time over the 5 s divided by the requests answered.

**Memory and CPU over the bench:**

- **RSS:** the summed RSS of the server's process tree, sampled every 250 ms. "At start" is before the first request, "after" is after the concurrent part, and "peak" is the highest sample.
- **CPU:** the tree's user + system CPU time over the bench, and again over 15 s with no requests. The bench figure is not a cost per request. Each concurrent part serves as many requests as the machine allows in its 5 s, so the total moves with the load: 14.7, 17.9 and 32.1 s in the three rounds of the CPU check below. To compare work, use CPU ms.
- **Footprint:** macOS's `footprint` figure matched RSS within 1% on 23 Nov.

**Memory per step** (`phase-probe.mjs`): one fresh server runs these steps in this order. RSS is sampled every 50 ms. "peak" is the step's highest sample, and "after" is the RSS 1.5 s after the step ends. Memory the allocator keeps shows up as a flat "after" that never falls.

**A tiny request under load** (`hol-probe.mjs`): `GET /api/workspaces` back to back, alone for 4 s, then for 12 s while 2 other clients keep loading the largest transcript. "Heavy loads done" counts the large loads that finished in those 12 s.

**Combo** (`run-combo.sh`): the shape the first release would ship. The Rust front door (`--next`) answers the API, and `next start` with `CLAUDIUS_RUST_SCHEDULER=1` serves the pages. Both run under one parent, so RSS and CPU are their sum. The page figure is the median of 30 loads of `/<wks>` through each port.

## Method

- **Isolation:** each world is a temp HOME. `HOME` and `CLAUDE_CONFIG_DIR` point into it, the servers run through `rust/scripts/clean-env.sh`, and the updater is off. The real `~/.claude` is neither read nor written, apart from copying transcripts in on 23 Nov. The workspace is a `git clone` of this repo.
- **Scheduling:** one server runs at a time, started fresh. Backends alternate: 5 cold starts each, then 2 bench rounds each (TS, Rust, TS, Rust). The phase probe and the head-of-line probe each start one more fresh server per backend.
- **Ports:** 3192 (TS), 3193 (Rust), 3194/3195 (combo).
- **Not measured:** running a Claude session (the `claude` CLI's time; both backends start it the same way), live streaming (SSE), and the UI (the same React app on both).
- **Noise:** timings depend on the machine's load, so record `uptime` with each run. Memory figures depend on the data and the allocator, and barely on load. So does CPU ms per request; on a busy machine, judge a speed-up by it.

### CPU per request

For each timed series, `bench.mjs` reads the user + system CPU time of the server's process tree just before the series and just after it. The difference, divided by the series' request count, is `cpuMs` in each `seq` and `conc` row. A `seq` series is the *n* timed calls, after the first call and the warm-up. A `conc` series is the 5 s of back-to-back requests. On macOS the time comes from `ps -o time=`, which counts centiseconds. On Linux it comes from `/proc/<pid>/stat` (utime + stime), because Linux's `ps` prints whole seconds. `summarize.mjs` adds a CPU ms column only when the rows carry the field, so older results print as before.

**Why it holds under load:** wall-clock time counts every moment the server and the client spent ready to run but waiting for a core. With the load average several times the core count, that wait can be most of a request's time, and it changes from minute to minute. CPU time counts only the time the server actually ran, so it measures the request's work. F02 found this first: under the agents' load, wall-clock p50s swung ±40% while the CPU per search stayed within ±3%.

**The check (5 Dec 2026):** `run-all.sh … rust` ran on a `--scale 0.1` synthetic world (25 MB; the largest file is 11 MB). The binary was a release `claudius` from F05's work in progress, and the workspace a clone of `989ec1ec`. The load average was 98 at the start and 135 at the end, on 18 cores. A third round ran 1 min later, at a load average of 123, falling to 77. The raw results are in `rust/scripts/perf/results/2026-12-05-cpu-check-rust/`; the third round is `perf-round3.jsonl`.

| request | *n* | wall p50, rounds 1 / 2 | CPU ms, rounds 1 / 2 | round 3 wall p50 / CPU ms |
|---|---|---|---|---|
| session list (32) | 50 | 98.1 / 125.7 | 25.2 / 25.6 | 58.3 / 24 |
| transcript page of 50, largest (11 MB) | 10 | 303.7 / 613.3 | 93 / 96 | 121.9 / 91 |
| transcript, largest (11 MB) | 5 | 252.6 / 318.1 | 96 / 96 | 100.4 / 90 |
| search all sessions | 10 | 61.1 / 57.3 | 96 / 95 | 46.2 / 93 |
| files, name search | 20 | 109.6 / 124.9 | 49 / 50.5 | 82.2 / 71.5 |
| session list, 8 clients | 5 s | 422.9 / 173.5 | 23.64 / 24 | 76.6 / 24 |
| files, repo root, 16 clients | 5 s | 4.8 / 3.9 | 0.95 / 0.96 | 3.9 / 1.06 |
| workspaces, 32 clients | 5 s | 12.1 / 9.2 | 0.22 / 0.23 | 6.2 / 0.2 |

Between rounds 1 and 2, the wall-clock p50s moved by up to 2.4×, while the CPU ms of every row over 20 ms moved by under 4%. Round 3 kept the parse-bound rows within 7% of the first two. The limits:

- **Resolution:** `ps` counts in 10 ms steps per process, so a row is exact to 10 / *n* ms. That's 0.03 ms for workspaces (*n* = 300), 0.5 ms for the median transcript (*n* = 20) and 2 ms for the 107 MB transcript (*n* = 5). The light rows' round-to-round differences (workspaces 0.30 / 0.33, median transcript 2.5 / 3.0, git status 4.33 / 4.0) are one step each. Sub-millisecond requests read better from the concurrent rows, which hold thousands of requests.
- **Short-lived children aren't counted:** a child process that starts and exits inside a series isn't counted, because `ps` sees only live processes (macOS's `ps -S` doesn't add exited children either). So git status counts only the server's own share, about 4 ms, and not git's.
- **Background work is counted:** everything the server runs inside the window counts, including work an earlier call started. Round 1's cost overview, the first one on the new world, cost 9 ms a call; rounds 2 and 3 cost 2.
- **System time still feels contention:** time spent in the kernel (`readdir`, `stat`) grows when other processes keep the file system busy. Files, name search is about one third user time and two thirds system time. Three back-to-back runs of a separate diagnostic (not kept) held its user time at 19.0 ms while its system time ran 34–37 ms, and it reached 71.5 ms in round 3. The parse-bound rows (transcripts, search, session list) are mostly user time and are the steadiest.
- **Parallel work:** a request that fans out over threads can cost more CPU than its wall time. Search did here: about 95 ms of CPU in 46–61 ms of wall time.

## Baseline A: 23 Nov 2026, real data, TS vs Rust

- **Machine:** Apple M5 Max (18 cores), 64 GB.
- **TS:** Next 16.4.6 production build, `next start` on Node 22.
- **Rust:** the release `claudius` from the rust-port worktree's uncommitted state that morning.
- **World:** a copy of this project's 35 real transcripts: 245 MB, the largest 107 MB. The median is 1.7 MB over the 32 the list shows, or 1.3 MB over all 35. The workspace was a clone of the repo, 3,083 files.
- **Results:** `rust/scripts/perf/results/2026-11-23/`, from `rust/target/par/tools/perf/`. The HTML report is `rust/target/par/status/perf-2026-11-23.html`. `node rust/scripts/perf/build-report.mjs <out.html>` rebuilds it byte for byte, apart from the line that names the scripts' folder.
- **HOL probe:** it ran on a freshly set-up copy of the same data.

**Start-up** (median of 7 cold starts)

| backend | median ms | all runs |
| --- | --- | --- |
| ts | 993 | 1104, 993, 890, 954, 993, 911, 1300 |
| rust | 49 | 50, 48, 46, 53, 48, 49, 49 |

**Requests, one at a time** (ms)

| request | response | ts p50 | ts p95 | ts first | rust p50 | rust p95 | rust first |
| --- | --- | --- | --- | --- | --- | --- | --- |
| workspaces | 0.3 KB | 1.2 | 2.3 | 50.2 | 0.3 | 0.5 | 1.4 |
| session list (32) | 12.4 KB | 44.3 | 82.3 | 48 | 28.7 | 63.6 | 28.2 |
| transcript, median (1.7 MB) | 670.1 KB | 26.2 | 69.4 | 59.3 | 12.6 | 51.2 | 14.5 |
| transcript page of 50, median | 144.2 KB | 11.1 | 13.3 | 14.3 | 9.5 | 10.4 | 56.4 |
| transcript page of 50, largest (107 MB) | 88.3 KB | 468.2 | 499.3 | 597.7 | 635.9 | 695.1 | 805 |
| transcript, largest (107 MB) | 1.37 MB | 508.6 | 555.9 | 465.6 | 634.7 | 655.7 | 595.2 |
| search all sessions | 3.3 KB | 463.3 | 522.5 | 523 | 205.7 | 253.3 | 190.7 |
| git status | 0.1 KB | 62.3 | 125.4 | 904.9 | 53.8 | 91.3 | 106.8 |
| files, repo root | 3.8 KB | 2.1 | 2.9 | 14.8 | 0.5 | 0.6 | 7.4 |
| files, name search | 20.4 KB | 40.9 | 81.2 | 47.3 | 21.1 | 55.1 | 20.5 |
| cost overview | 5.3 KB | 17.5 | 36.4 | 1223.1 | 57.2 | 86.5 | 192.3 |

Two of the "first" figures need context:

- **TS's first git status (0.9 s)** also paid for git refreshing the fresh clone's index; Rust ran after it.
- **Rust's first cost overview (0.19 s)** most likely found the `.claudius-cost-cache.json` files that TS had just written: TS's round ran first on the same world, and the two write the same cache. Baseline B measures Rust's own cold path, with no cache file: 2.8 s under load. F05 should time both.

**Requests, many at once** (5 s)

| request | clients | ts req/s | ts p50 ms | ts p95 ms | rust req/s | rust p50 ms | rust p95 ms |
| --- | --- | --- | --- | --- | --- | --- | --- |
| workspaces | 32 | 1712 | 14.2 | 57.4 | 10434 | 2.5 | 3.9 |
| session list | 8 | 34 | 250.3 | 273.3 | 172 | 38.9 | 95.8 |
| files, repo root | 16 | 1162 | 11.2 | 49.3 | 7795 | 1.3 | 2.7 |

**Memory and CPU over the bench** (MiB)

| backend | RSS at start | RSS after | peak RSS | CPU s (bench) | CPU s (15 s idle) |
| --- | --- | --- | --- | --- | --- |
| ts | 163.7 | 1065.2 | 1549.7 | 46.6 | 0.15 |
| rust | 11.9 | 780.6 | 2567.2 | 68.5 | 0.01 |

**Memory per step** (MiB)

| step | ts after | ts peak | rust after | rust peak |
| --- | --- | --- | --- | --- |
| idle | 180 | 180 | 16 | 16 |
| session list ×10 | 201 | 201 | 17 | 17 |
| every transcript once (32) | 651 | 652 | 710 | 840 |
| 107 MB transcript ×3 | 660 | 660 | 817 | 817 |
| 107 MB page of 50 ×3 | 659 | 660 | 819 | 819 |
| search ×3 | 1286 | 1485 | 2262 | 2262 |
| session list, 8 at once for 3 s | 898 | 1512 | 2263 | 2263 |
| 107 MB transcript, 4 at once | 1553 | 1559 | 2385 | 3097 |
| cost overview ×3 | 1552 | 1560 | 2464 | 2464 |

**A tiny request while two clients load the 107 MB transcript** (ms)

| backend | when | n | p50 | p95 | p99 | max | over 100 ms | heavy loads done |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| ts | quiet, 4 s | 4729 | 0.7 | 1.6 | 2.2 | 5.1 | 0 |  |
| ts | loaded, 12 s | 706 | 10.8 | 39.2 | 54.3 | 117.8 | 3 | 28 |
| rust | quiet, 4 s | 27123 | 0.1 | 0.2 | 0.4 | 3.3 | 0 |  |
| rust | loaded, 12 s | 78872 | 0.1 | 0.2 | 0.4 | 29.8 | 0 | 22 |

**Combo, Rust front door + `next start` for pages** (one run):

- **Memory and CPU:** RSS was 176.9 MiB at start, 1,376 after and 2,720 at peak. CPU was 41.7 s, over 3 processes.
- **Page loads:** `/<wks>` had a median of 5.4 ms through Next's port and 6.9 ms through Rust's.

| request | p50 | p95 | first | Rust alone p50 |
| --- | --- | --- | --- | --- |
| workspaces | 0.3 | 0.6 | 160.7 | 0.3 |
| session list (32) | 28.5 | 179 | 28.1 | 28.7 |
| transcript, median (1.7 MB) | 11.9 | 174.5 | 14 | 12.6 |
| transcript page of 50, median | 10.2 | 163.3 | 9.7 | 9.5 |
| transcript page of 50, largest (107 MB) | 828.7 | 1361.6 | 929.7 | 635.9 |
| transcript, largest (107 MB) | 751.5 | 1018.4 | 955.6 | 634.7 |
| search all sessions | 384.4 | 642.6 | 345.4 | 205.7 |
| git status | 236.1 | 323.2 | 237.2 | 53.8 |
| files, repo root | 0.7 | 2.7 | 1.3 | 0.5 |
| files, name search | 187.3 | 293.6 | 24.6 | 21.1 |
| cost overview | 195 | 237.8 | 231 | 57.2 |

## Targets for F02–F07

All of these are measured on the F01 world (baseline B's), with the harness above. The "23 Nov" columns are baseline A.

| Task | Figure | 23 Nov TS | 23 Nov Rust | Target |
|---|---|---|---|---|
| F02 search memory | phase probe, "search ×3": held memory added over the step before | +627 MiB (659 → 1286) | +1,443 MiB (819 → 2262) | ≤ +100 MB |
| F02 | search all sessions, p50 | 463 ms | 206 ms | ≤ 206 ms, no slower than today |
| F03 transcript loads | transcript, largest (107 MB), p50 | 509 ms | 635 ms | ≤ 500 ms |
| F03 | transcript page of 50, largest, p50 (warm) | 468 ms | 636 ms | ≤ 50 ms |
| F03 | one 107 MB load's peak, above idle | not isolated | ≈ 800 MiB (the TODO's figure: 817 MiB after the probe's "107 MB transcript ×3", from 16 MiB idle, after every transcript once) | ≤ 300 MB, on a fresh server with one load (the phase probe doesn't isolate it; F03 adds that step) |
| F03 | phase probe, "107 MB transcript, 4 at once" peak | 1,559 MiB | 3,097 MiB | ≤ TS's (F07) |
| F04 give memory back | held 30 s after the phase probe (the probe's last "after" is the closest figure today) | 1,552 MiB; one step fell to 898 | 2,464 MiB | F07's budget; request p50s no more than 5% slower; record binary size, arm64 and x64 |
| F05 cost overview | cost overview, p50 (warm) | 17.5 ms | 57.2 ms | ≤ 17 ms |
| F05 | cost overview, first call (cold) | 1,223 ms | 192 ms with TS's cache file (2.8 s from scratch in B) | no slower than today |
| F06 combo | combo p50s against Rust alone: search, git status, file name search, cost overview | n/a | 384 / 236 / 187 / 195 ms against 206 / 54 / 21 / 57 | re-run 3× with per-process memory; if the slowdown holds, find and stop Next's duplicate work. The TODO sets no number; Rust-alone medians are the natural one. |
| F06 | combo, RSS after the bench (two processes) | n/a | 1,376 MiB | (record per process) |
| F07 memory budget | phase probe, RSS after the full sequence | 1,552 MiB (1.52 GiB) | 2,464 MiB | ≤ 50% of TS's: ≤ 760 MB |
| F07 | phase probe, peak at any step (incl. four 107 MB loads at once) | 1,560 MiB | 3,097 MiB | ≤ TS's peak, 1.56 GB |
| F07 | idle RSS | 180 MiB | 16 MiB | ≤ 20 MB |

F07 adds the phase probe with these thresholds as a check that fails loudly, and runs it before T01.

## Baseline B: 5 Dec 2026, synthetic world, Rust only

- **Machine and build:** the same Mac, macOS 27.0. The release `claudius` was built from the root workspace at `52dabed6`, with no uncommitted changes under `rust/crates`. Rust 1.99.1, `lto = "thin"`.
- **Load:** the machine was busy with other agents' builds and tests. `uptime` gave a load average of 24.6 / 41.9 / 46.5 at the start and 20.1 / 30.5 / 40.7 at the end, on 18 cores. Request times are 1.5–2.7× baseline A's on every row. That includes requests that don't depend on the data (workspaces p50 0.8 against 0.3 ms), so most of the gap is load. Read them as an upper bound. The memory figures barely depend on load.
- **World:** `setup-world.sh` with the defaults, seed `perf-1` and scale 1. The workspace is a clone of `52dabed6` (3,758 files).
- **Results:** `rust/scripts/perf/results/2026-12-05-synthetic-rust/`, from `run-all.sh target/perf/world <dir> rust`.

The synthetic world:

- **Files:** 35, 245,476,165 bytes in all.
- **Sizes:** the largest is 107,012,539 bytes, 45,815 lines (the real 107 MB transcript has 45,490). The median is 1,701,608 bytes, both over the 32 the session list shows and over all 35. The smallest listed file is 112 KB.
- **The 3 unlisted files:**
  - an `agent-<id>.jsonl` subagent transcript, 2.9 MB, every line a sidechain;
  - a session whose first line is a sidechain "Warmup", 2.6 MB;
  - a session holding only a file-history snapshot, 236 bytes.
- **Formats:**
  - 21 files are in the CC 2.1.3xx format, with api-request / -blob / -shape lines (15,586 in all), attachments, queue operations and title metadata.
  - 14 files are in the CC 2.0.x format, with 630 progress lines and 3,442 in-file sidechain entries.
- **Compact boundaries:** 36 in all. The 107 MB file has 25, and the 34, 22, 7.8 and 7.5 MB files have 6, 3, 1 and 1. 16 of the 35 boundaries in the 2.1.3xx files carry preservedSegment + preservedMessages relinks.
- **Long chain:** the 15.5 MB file has no boundary. Its chain runs 2,982 entries back to the root (the real 15.5 MB file's runs 2,886), and its full load returns 6.4 MB. The 107 MB file holds 27,286 chain entries, and 587 of them are after its last boundary.
- **Search hits:** 17 files contain `useEffect` in a plain line, so the search returns 17 matches. Every 2.1.3xx session also has it inside api-request lines, which the search must skip.
- **Response sizes against baseline A's real data:**

  | Response | Synthetic | Real (A) |
  |---|---|---|
  | median transcript | 716 KB | 670 KB |
  | median page of 50 | 97 KB | 144 KB |
  | 107 MB transcript | 1.45 MB | 1.37 MB |
  | 107 MB page of 50 | 109 KB | 88 KB |
  | search | 3.1 KB | 3.3 KB |
  | session list | 20.6 KB | 12.4 KB |
  | cost overview | 7.4 KB | 5.3 KB |

- **Deterministic:** three generations with the same arguments (the world's own and two more) gave byte-identical files and identical mtimes. The bench didn't change them. The content depends on `--cwd`, which every entry carries. With `--cwd /x/proj` and the defaults, the sha256 of the files' `shasum -a 256 *.jsonl` list is `3e36cb16…1be78d`.

**Start-up** (median of 7 cold starts)

| backend | median ms | all runs |
| --- | --- | --- |
| rust | 72 | 63, 60, 73, 66, 87, 82, 72 |

**Requests, one at a time** (ms)

| request | response | rust p50 | rust p95 | rust first |
| --- | --- | --- | --- | --- |
| workspaces | 0.4 KB | 0.8 | 3.1 | 42.2 |
| session list (32) | 20.6 KB | 43.5 | 89.4 | 39.2 |
| transcript, median (1.7 MB) | 715.9 KB | 23.8 | 74.4 | 96.7 |
| transcript page of 50, median | 96.6 KB | 17.8 | 42.6 | 24.8 |
| transcript page of 50, largest (107 MB) | 108.9 KB | 973.1 | 1830.6 | 1234.4 |
| transcript, largest (107 MB) | 1.45 MB | 920.6 | 1134.6 | 1404 |
| search all sessions | 3.1 KB | 393.5 | 671 | 412.4 |
| git status | 0.2 KB | 106.7 | 218.5 | 536.2 |
| files, repo root | 3.9 KB | 1.2 | 3.2 | 5.2 |
| files, name search | 20.9 KB | 52.5 | 89.2 | 82.9 |
| cost overview | 7.4 KB | 139.8 | 184.3 | 2806.4 |

The first cost overview (2.8 s) is Rust's cold path with no cache file on disk: it parses all 245 MB and writes `.claudius-cost-cache.json`. Round 2's first call took the warm-file path.

**Requests, many at once** (5 s)

| request | clients | rust req/s | rust p50 ms | rust p95 ms |
| --- | --- | --- | --- | --- |
| workspaces | 32 | 5744 | 4.2 | 12 |
| session list | 8 | 122 | 48.7 | 207 |
| files, repo root | 16 | 4400 | 2.4 | 8.4 |

**Memory and CPU over the bench** (MiB)

| backend | RSS at start | RSS after | peak RSS | CPU s (bench) | CPU s (15 s idle) |
| --- | --- | --- | --- | --- | --- |
| rust | 12.5 | 1861.1 | 2904.1 | 75.9 | 0 |

**Memory per step** (MiB). These are the figures F02, F03, F04 and F07 are judged on.

| step | rust after | rust peak | 23 Nov rust after / peak |
| --- | --- | --- | --- |
| idle | 16 | 16 | 16 / 16 |
| session list ×10 | 17 | 17 | 17 / 17 |
| every transcript once (32) | 745 | 912 | 710 / 840 |
| 107 MB transcript ×3 | 857 | 857 | 817 / 817 |
| 107 MB page of 50 ×3 | 857 | 857 | 819 / 819 |
| search ×3 | 2317 | 2317 | 2262 / 2262 |
| session list, 8 at once for 3 s | 2318 | 2318 | 2263 / 2263 |
| 107 MB transcript, 4 at once | 2888 | 4552 | 2385 / 3097 |
| cost overview ×3 | 3006 | 3006 | 2464 / 2464 |

The synthetic world reproduces the real one's memory shape step by step: search adds about 1.46 GB and nothing is given back. Four parallel 107 MB loads peak higher here (4.55 GB against 3.10), and the cost step adds 118 MiB against 79. Both runs had a cost cache file on disk by then (6 MB here).

**A tiny request while two clients load the 107 MB transcript** (ms)

| backend | when | n | p50 | p95 | p99 | max | over 100 ms | heavy loads done |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| rust | quiet, 4 s | 13281 | 0.2 | 0.6 | 1.1 | 43.4 | 0 |  |
| rust | loaded, 12 s | 28550 | 0.3 | 0.8 | 1.8 | 89.7 | 0 | 18 |

**Run-to-run noise.** A second identical run 4 minutes later is not kept in `results/`. Its load average was 13.6 at the start and 16.7 at the end.

- **Memory:** every phase step was within 2% of the first run's. The 4-at-once peak was within 4% (4,373 MiB), and the RSS after the sequence was 3,047 MiB.
- **Request times:** the p50s moved by up to ±35%:

  | request | run 1 p50 | run 2 p50 |
  |---|---|---|
  | 107 MB page of 50 | 973 ms | 787 ms |
  | median transcript | 23.8 ms | 17.4 ms |
  | search | 394 ms | 397 ms |
  | git status | 107 ms | 146 ms |
  | cost overview | 140 ms | 128 ms |

On this machine under this load, a timing target therefore needs a margin of about 35%, or a quiet machine. A memory target needs about 5%.

### The TS side of baseline B (not run here)

`next build` and `next start` can't run inside the desktop app's session, because they restart its server. To fill in TS's columns on the same synthetic world, run this from a terminal outside the app, in the repo root:

```sh
bun run build && cd rust && cargo build --release -p claudius-server \
  && scripts/perf/setup-world.sh \
  && scripts/perf/run-all.sh target/perf/world scripts/perf/results/$(date +%F)-synthetic both \
  && scripts/perf/run-combo.sh target/perf/world > scripts/perf/results/$(date +%F)-synthetic/perf-combo.jsonl \
  && node scripts/perf/summarize.mjs scripts/perf/results/$(date +%F)-synthetic; \
  scripts/perf/clean-world.sh
```

It takes about 15–20 minutes, builds included. It writes only into `rust/target/perf/world` (deleted at the end) and the results dir. Add the tables here as "Baseline B, TS".

## F02: session search memory (5 Dec 2026)

The synthetic world, the pre-change and the final release binaries run back to back, alternating, 3 runs each (load average 66–170 on 18 cores). Held memory per phase-probe step, MiB, median of 3:

| step | before: after-step | before: peak | after: after-step | after: peak |
|---|---|---|---|---|
| idle | 17 | 17 | 17 | 17 |
| every transcript once (32) | 755 | 890 | 756 | 942 |
| 107 MB transcript ×3 | 760 | 862 | 755 | 864 |
| **search ×3** | **2,114 (+1,312)** | **2,114** | **747 (+0)** | **841** |
| session list, 8 at once | 1,119 | 2,114 | 641 | 747 |
| 107 MB transcript, 4 at once | 2,784 | 3,093 | 2,688 | 3,187 |

Steps after the search are noisy (macOS reclaimed pages under memory pressure in both runs). Search, the bench's row: p50 median 548 → 157 ms (final binary 139); server CPU per search 917–961 → 282–289 ms, steady to about ±3% between runs. Both targets met (≤ 100 MB added, ≤ 206 ms).

## F03: transcript loads (5 Dec 2026)

Release build, the claudius-core bench (`tests/transcript_perf.rs`, ignored; a fresh process per phase; "cold" = first call with the file in the OS page cache), load average 17–28, before → after:

| target | compacted 107.5 MB | long chain 107.2 MB (47 MB body) | F01 world 107.0 MB | F01 long 15.5 MB |
|---|---|---|---|---|
| full load ≤ 500 ms (cold / warm) | 683 / 609 → 78 / 5.0 | 1020 / 981 → 210 / 131 | 932 / 886 → 94 / 7.3 | 224 / 156 → 49 / 34 |
| warm page of 50 ≤ 50 ms | 580 → 2.2 | 659 → 1.4 | 790 → 1.0 | 127 → 1.1 |
| page with `before=` | 595 → 0.9 | 517 → 2.5 | 824 → 1.4 | 128 → 1.0 |
| cold page | 855 → 76 | 811 → 122 | 957 → 90 | 154 → 15 |
| one load's peak above idle ≤ 300 MB | +605 → +124 MiB | +709 → +217 | +858 → +147 | +173 → +42 |
| four cold loads at once (time, peak) | 1441 ms, +2300 → 82 ms, +129 | 1258, +2829 → 319, +492 | 1952, +3329 → 106, +152 | 333, +646 → 51, +84 |

TS (baseline A): 509 ms full, 468 ms for the last 50. The bench's `same` phase checks the full body and the `before=` pages against the old pipeline on every world.

## F05: the cost overview, warm and cold (5 Dec 2026, Rust only)

- **Machine and build:** the same Mac. Both binaries are release builds of the root workspace at W's `1e3ff977`: "before" without F05's changes, "after" with them. The load average was 53–62 (1 min) on 18 cores, from other agents' builds.
- **World:** `setup-world.sh` with the defaults (seed `perf-1`, scale 1). The project's `.claudius-cost-cache.json` is 5,944,555 bytes; the transcripts hold 32,573 API calls.
- **Method:** each run starts a fresh server on the world, then times `GET /api/cost/overview` over keep-alive HTTP from Node (as `bench.mjs` does): the first call, 1 warm-up, then 10 timed calls (the p50). "No cache file" deletes the file before the server starts; "cache file on disk" leaves the one the previous run wrote. 3 rounds, the two binaries alternating in each; the figures are the medians of the 3 rounds, all runs in brackets. With the harness, the same runs are `run-backend.sh rust <world> <port> bench`, after `rm <world>/home/.claude/projects/*/.claudius-cost-cache.json` for the cold one.
- **Note on fresh worlds:** a world starts without `home/.claude/.claudius-litellm-prices.json`, so the first server prices with the bundled table and fetches LiteLLM's in the background (from the network); later answers are priced with the fetched one. Every run below came after that file existed.

| figure | before | after |
| --- | --- | --- |
| warm p50, cache file on disk at start | 146.7 ms (150.4, 146.7, 142.9) | **5.1 ms** (4.6, 6.4, 5.1) |
| warm p50, after a start with no cache file | 141.0 ms (141.0, 150.6, 132.1) | **6.0 ms** (6.4, 6.0, 5.8) |
| first call, no cache file (parses all 245 MB, writes the file) | 3,336 ms (3417, 3184, 3336) | **741 ms** (748, 741, 735) |
| first call, cache file on disk (parses the 6 MB file) | 224 ms (228, 224, 197) | **158 ms** (158, 195, 156) |
| RSS after the run, no cache file at start | 528.5 MiB (528.5, 528.0, 548.3) | 174.2 MiB (174.2, 175.9, 173.9) |
| RSS after the run, cache file at start | 390.2 MiB (388.9, 391.2, 390.2) | 94.5 MiB (94.5, 94.6, 94.0) |

- **Targets:** warm ≤ 17 ms is met (TS answered in 17.5 ms in baseline A, on a quieter machine). The cold path is 4.5× faster than before, and under this load already below TS's 1,223 ms first call in baseline A (TS wasn't re-run here).
- **Same output:** the response (7,403 bytes) is byte-identical between the two binaries, cold and warm, with `generatedAt` masked; so is the cache file each writes from scratch.
- **Before, warm:** about 70% of the time went to reading and parsing the 6 MB cache file on every call (the V8-faithful parse's UTF-16 validation pass, the infinity rewrite, the `serde_json::Value` tree), then building each summary twice; most of the rest was SipHash in the per-row dedup set and day maps. Each call also left 100+ MiB of freed parse memory with the allocator.
- **What changed:**
  - Each project dir's cache is kept in memory, as a read of the file gives it, with the file's stamp (device, inode, size, mtime and ctime). A call answers from it when the stamp is unchanged and every transcript matches its entry's `mtimeMs` and `size`, with none new or gone; otherwise it takes the TS path and remembers what it read or wrote. TS itself keeps no parsed cache: it re-reads the file on every call, and keeps only the in-flight promise, `cwdMemo` and the LiteLLM table.
  - Cold: a line is parsed only if it can hold an API call (`"assistant"` and `"usage"` spelled out, or any `\u` escape): 80.8 of the 245.5 MB. Files of 512 KB and up are cut at line ends and parsed on up to 8 threads.
  - The row loop prices each model once per call, hashes with FxHash, and copies a key only when it is new.

## F04: the allocator (5 Dec 2026)

**Choice:** the `claudius` binary now runs on jemalloc (`tikv-jemallocator` 0.7, jemalloc 5.3.1) with `dirty_decay_ms:10000,muzzy_decay_ms:0`, plus a purge of every arena once requests go quiet (`crates/claudius-server/src/allocator.rs`). After the phase probe it holds 117 MiB instead of 3,025 MiB, and its peak falls from 4,560 MiB to 2,794 MiB. Request medians are unchanged, apart from search (+14%; see below). The binary grows by 0.65 MB.

- **Machine and build:** the same Mac, release builds of the root workspace at `1e3ff977` (`lto = "thin"`, Rust 1.99.1). Each variant was built separately; the arm64 binaries were measured, and x64 was cross-built to check that it compiles and for its size.
- **Load:** other agents kept the machine busy, with a load average of 15 to 185 on 18 cores across the runs. A load spike at about 11:15 and a two-hour pause in the session also stretched the sequential bench. Memory decided first, as it barely depends on load. Times come from a paired run instead of the bench: both binaries run side by side on the same world, each timed call goes to each in turn (order rotating), and the figure is the median of the per-call ratios. A load swing then hits both alike.
- **World:** `setup-world.sh` defaults (seed `perf-1`, scale 1), as in baseline B.
- **Probes:** two probes in the F04 clone's scratch, not in the harness. `phase30.mjs` is `phase-probe.mjs` plus macOS's `phys_footprint` (`footprint <pid>`) after each step, and RSS and footprint 5 s and 30 s after the last step. `ab.mjs` is the paired timer, with the requests and *n* of `bench.mjs`. Three phase probes per variant, round-robin; three paired runs (two for the final build).

### Why `phys_footprint` too

On macOS RSS counts pages an allocator has handed back with `MADV_FREE_REUSABLE` until the kernel takes them, so it can stay high after the memory was given back. `phys_footprint` is what Activity Monitor's "Memory" column and the kernel's memory limits count. The two disagree for the system allocator and mimalloc:

- **The system allocator** gave memory back only in the first round, when the machine was short of free memory. That round's footprint 30 s after the probe was 35 MiB, with RSS still at 2.5 GiB. In the other two rounds memory was free, and it held 1.34 GiB of footprint and 3.0 GiB of RSS 30 s later. What a user sees therefore depends on the rest of the machine. Calling `malloc_zone_pressure_relief` ourselves didn't give back what that memory shortage did (the second row below).
- **mimalloc** marks its freed pages the same way, so RSS stays at 2.9 GiB.
- **jemalloc's purge** unmaps the pages, so both figures fall.

### Memory, phase probe (MiB, median of 3)

| variant | RSS after the probe | RSS 30 s later | footprint after | footprint 30 s later | peak RSS | peak footprint |
| --- | --- | --- | --- | --- | --- | --- |
| system allocator (today) | 3025 | 3025 | 1340 | 1339 | 4560 | 3978 |
| system + `malloc_zone_pressure_relief` when quiet | 3013 | 3013 | 1329 | 1328 | 4557 | 3977 |
| mimalloc 0.1.52 (v3) | 2944 | 2944 | 435 | 126 | 2944 | 2885 |
| mimalloc + `mi_collect(true)` when quiet | 2929 | 2929 | 215 | 89 | 2929 | 2867 |
| jemalloc, 1 s decay, no purge | 1325 | 91 | 1314 | 80 | 2793 | 2788 |
| jemalloc, 1 s decay + purge when quiet | 266 | 88 | 255 | 76 | 2792 | 2783 |
| **jemalloc, 10 s decay + purge when quiet (shipped)** | **117** | **90** | **107** | **79** | **2794** | **2784** |

"When quiet" is the same hook in every measured variant: once no request had started or ended for 1 s (or every 30 s of a stretch that never goes quiet), a blocking task called the allocator's release function. The shipped build's hook also waits for handlers still running. A purge took up to 119 ms under load, and `malloc_zone_pressure_relief` under 2 ms.

Per step, RSS after / RSS peak / footprint after (MiB, median of 3):

| step | system (today) | jemalloc + purge (shipped) | 23 Nov rust after / peak |
| --- | --- | --- | --- |
| idle | 17 / 17 / 7 | 21 / 21 / 10 | 16 / 16 |
| session list ×10 | 17 / 17 / 7 | 21 / 22 / 11 | 17 / 17 |
| every transcript once (32) | 753 / 941 / 332 | 60 / 750 / 50 | 710 / 840 |
| 107 MB transcript ×3 | 862 / 862 / 277 | 68 / 731 / 58 | 817 / 817 |
| 107 MB page of 50 ×3 | 862 / 862 / 278 | 79 / 720 / 69 | 819 / 819 |
| search ×3 | 2324 / 2324 / 1740 | 76 / 462 / 63 | 2262 / 2262 |
| session list, 8 at once for 3 s | 2325 / 2325 / 1741 | 57 / 88 / 47 | 2263 / 2263 |
| 107 MB transcript, 4 at once | 2891 / 4560 / 1208 | 116 / 2794 / 106 | 2385 / 3097 |
| cost overview ×3 | 3025 / 3025 / 1340 | 117 / 315 / 107 | 2464 / 2464 |

- **Idle:** jemalloc's idle RSS is 21 MiB against 17. That is 1 MiB over F07's 20 MB idle budget, which F07 has to settle: a smaller arena count, or a budget that allows jemalloc's own few MB.
- **Against F07's budgets:**
  - RSS after the sequence: 117 MiB, against a budget of 760 MB.
  - Peak: 2,794 MiB, against a budget of TS's 1.56 GB. The four parallel 107 MB loads are F03's to bring down: the peak is live data, not held memory.
- **Search:** the search step's peak fell from 2.3 GiB to 462 MiB without F02, because the purge returns each file's buffers as soon as the request finishes.

### Request medians, paired (final build against the system allocator)

Two paired runs, ms, with *n* as in `bench.mjs`. The load average was 29–63.

| request | system p50 | jemalloc p50 | jemalloc / system | per run |
| --- | --- | --- | --- | --- |
| workspaces | 1.0 | 1.0 | −1.5% | −1.9%, −1.1% |
| session list (32) | 54.5 | 54.0 | +0.8% | 0%, +1.5% |
| transcript, median (1.7 MB) | 30.9 | 29.7 | −0.2% | −11.8%, +11.5% |
| transcript page of 50, median | 29.1 | 22.5 | −20.3% | −19.7%, −20.8% |
| transcript page of 50, largest (107 MB) | 2937 | 2825 | +3.5% | 0%, +7.1% |
| transcript, largest (107 MB) | 2306 | 2461 | −0.2% | +5.3%, −5.6% |
| search all sessions | 956 | 1169 | **+13.8%** | +10.3%, +17.3% |
| git status | 120.3 | 119.5 | +0.5% | +1.1%, −0.1% |
| files, repo root | 1.1 | 1.1 | −4.6% | −3.3%, −5.9% |
| files, name search | 79.5 | 65.9 | −15.3% | −7.7%, −22.9% |
| cost overview | 285 | 262 | −2.2% | +6.9%, −11.2% |

- **Concurrent throughput** (req/s, 8 alternations of 2 s windows, two runs): workspaces ×32 at 1.00 and 1.19 of the system's, the session list ×8 at 1.00 and 1.02, files ×16 at 0.85 and 1.27. Within noise.
- **Search, +10% to +18% in every paired run:**
  - **Cause:** `Limits::read_utf8` reads each file into a `Vec::new()` that doubles as it grows, and `encode_utf16().collect()` grows its `Vec<u16>` the same way. For the 107 MB file that's about 25 reallocations of tens to hundreds of MB. macOS's allocator grows large blocks by remapping pages; jemalloc copies them.
  - **Check:** with both buffers sized up front (two lines), jemalloc's search was −1.1% against the system's (two paired runs, n = 20; system 409 ms, jemalloc 476 ms, jemalloc with the pre-sized buffers 399 ms).
  - **Fix:** F02 replaces both buffers with bounded chunks, which removes the cause. If F04 lands first, the two-line pre-size is the stopgap.
- **Decay:** jemalloc's default 10 s decay, rather than the 1 s the TODO suggested.
  - In three 3-way paired runs, a 1 s decay made the 107 MB loads 4–14% slower: freed pages went back to the OS between back-to-back loads and were faulted in again.
  - The 10 s decay ran at −6% to +12% (median −1% / −2%) on the same loads.
  - The purge when quiet does the giving back either way. The shipped build also held less right after the probe (117 against 266 MiB, both down to about 90 MiB 30 s later). Its quiet test also differs (the measured build ignored handlers still running), so the two effects aren't separated.

### Binary size (bytes)

| variant | arm64 | arm64 stripped (`strip -x`) | x64 | x64 stripped |
| --- | --- | --- | --- | --- |
| system (today) | 28,347,584 | 22,498,288 | 29,137,848 | 23,485,072 |
| system + pressure-relief hook | 28,460,512 | 22,548,480 | 29,249,576 | 23,534,832 |
| mimalloc | 28,548,480 | 22,669,888 | 29,325,504 | 23,639,192 |
| jemalloc (measured build) | 28,999,344 | 23,066,064 | 29,794,112 | 24,056,152 |
| **jemalloc (shipped)** | **28,998,384** | 23,066,040 | 29,769,488 | 24,031,408 |

jemalloc adds 630–650 KB per architecture (+2.2–2.3%), or 550–570 KB stripped. The `lipo` universal binary of the shipped build is 58,784,496 bytes, against 57,494,720 for today's (+1.29 MB).

### The other options

- **`background_thread` doesn't exist on macOS.** jemalloc's `configure.ac` defines `JEMALLOC_BACKGROUND_THREAD` only when the ABI isn't Mach-O. Asking for `background_thread:true` prints `<jemalloc>: option background_thread currently supports pthread only` at start-up and changes nothing. jemalloc's decay advances only on allocator calls, so an idle server keeps what it freed until something allocates again. In the "no purge" row it held 1.3 GiB after the probe, and the server's own background work let it decay within 30 s. Hence the purge when quiet.
- **`malloc_zone_pressure_relief`** freed almost nothing: the same RSS and footprint as without it, and each call took under 2 ms.
- **mimalloc** returns pages with `MADV_FREE_REUSABLE`, so its footprint falls but RSS stays at 2.9 GiB. Its heaps are per thread, so `mi_collect` on one thread can't release what the tokio workers' heaps hold.

### Build and licence

- **Cross-compiling:** `tikv-jemalloc-sys` runs jemalloc's own `configure` and `make` with the system clang. Both `aarch64-apple-darwin` and `x86_64-apple-darwin` built from this arm64 Mac (`rustup target add x86_64-apple-darwin`). The x64 binary served `/api/rust/health` under Rosetta, and `lipo -create` made a universal binary.
- **Linking:** jemalloc is linked statically, with no new dylib in `otool -L`. Electron never loads this binary, so the re2 / Electron ABI trap doesn't apply.
- **Licences:** jemalloc is BSD-2-Clause and `tikv-jemallocator` is MIT / Apache-2.0. N09's packaging should carry jemalloc's copyright notice with the other third-party notices.
- **MSVC:** the jemalloc dependencies are `cfg(not(target_env = "msvc"))`. A Windows build keeps the system allocator, and the purge does nothing there.

## F01f and F04b: a seeded price table, footprint in the phase probe, the paired timer (5 Dec 2026)

### F01f: the world's LiteLLM price cache

- **Why:** both backends price cost answers with the bundled `lib/server/litellm-prices.json` overlaid with `~/.claude/.claudius-litellm-prices.json`, and fetch LiteLLM's table from GitHub in the background when that file is missing or its mtime is more than 24 h old (`REFRESH_TTL_MS`). A fresh world had no file, so the first cost call started a fetch, later calls priced with LiteLLM's current table, and the run needed the network (found by F05).
- **What:** `setup-world.sh` writes the file with `seed-prices.mjs`: `JSON.stringify(filterToClaude(normalizeTable(raw)))` of the checkout's snapshot, what the TS's `persistTable` writes after a fetch (219 models, 42,739 bytes). The prices are the bundle's. `run-backend.sh`, `run-combo.sh` and `run-ab.sh` touch the file before each server starts, so it is fresh for 24 h from every start, however old the world is; they warn on a world without it.
- **TS reader** (the real `lib/server/litellm-pricing.ts` under node 22 with `--experimental-transform-types`, `fetch` stubbed and counted; a scratch check, not the Next server): `refreshPricing()` with a fetch answering the bundled snapshot writes a file byte-identical to `seed-prices.mjs`'s (sha256 `d7c5e26b…`). With the seeded file, three `getPricingTable()` calls made no fetch and returned the bundle's table, key order included; `getPricingStatus()` said `cache`, 219 models. The file 23 h old: no fetch, first call or memoised; 25 h old: one fetch each way; no file: one fetch.
- **Rust reader** (the release binary through the harness, `prices-probe.mjs`): the server's outbound HTTPS went through a local proxy that logs every request and refuses it (`NODE_USE_ENV_PROXY=1 HTTPS_PROXY=…`), so it had no network.

  | world | price status (before / after) | the two overviews (7,367 bytes each, `generatedAt` masked) | proxy saw |
  | --- | --- | --- | --- |
  | seeded (fresh `setup-world.sh`) | `cache`, 219 / `cache`, 219 | identical, sha256 `84b4d8fa…` | nothing |
  | the file removed (control) | `bundle`, 219 / `bundle`, 219 | identical, sha256 `84b4d8fa…` | `CONNECT raw.githubusercontent.com:443`, once per call |

  The control's answers match the seeded world's because the seed is the bundle's prices and the fetch failed; with the network up, the control's later answers would use LiteLLM's table.

### F04b: the phase probe's footprint and held figures, and the paired timer

F04's two scratch probes are now in the harness. `phase-probe.mjs` records, per step, its time and macOS's `phys_footprint` 1.5 s after it (`footprint <pid>`) next to the RSS figures, the process's `phys_footprint_peak` so far, and `held`: RSS and footprint 5 s and 30 s after the last step (`PERF_HOLD_S`). The step names and the old fields are unchanged, so `summarize.mjs` prints old results byte-identically and `build-report.mjs` rebuilds the 23 Nov report unchanged. `ab.mjs` (with `run-ab.sh`, which starts the binaries side by side) is F04's paired timer, with bench.mjs's request names; `summarize.mjs` prints its runs from `perf-ab.jsonl`.

One run each, the release `claudius` from this tree (W's `47371e76`: F02, F03, F04 and F05 in), the default synthetic world, load average 40–75 on 18 cores. Raw results: `results/2026-12-05-f04b-rust/`.

| step | RSS after | RSS peak | footprint after |
| --- | --- | --- | --- |
| idle | 20 | 21 | 10 |
| session list ×10 | 21 | 22 | 11 |
| every transcript once (32) | 51 | 169 | 40 |
| 107 MB transcript ×3 | 25 | 51 | 14 |
| 107 MB page of 50 ×3 | 26 | 26 | 13 |
| search ×3 | 25 | 29 | 14 |
| session list, 8 at once for 3 s | 43 | 43 | 27 |
| 107 MB transcript, 4 at once | 58 | 58 | 47 |
| cost overview ×3 | 52 | 125 | 39 |

Held after the sequence: RSS 52 / footprint 39 MiB 5 s later, 47 / 35 MiB 30 s later. Peaks over the probe: RSS 169 MiB, footprint 162 MiB (`phys_footprint_peak`). Against F07's budgets: held 47 MiB (≤ 760 MB), peak 169 MiB (≤ 1.56 GB), idle 20 MiB RSS (the 20 MB budget is 19.1 MiB; F07 still has to set the idle number with jemalloc, as F04 noted) and 10 MiB footprint.

The paired timer's A/A run (the same binary twice, one run, load 38–70) is its noise floor: the per-call ratio medians were within ±2% on 9 of the 11 requests. The page of 50 of the 107 MB file (1.5–1.7 ms) was −6.3% and the warm cost overview (5.3–5.6 ms) −8.6%. The concurrent rows, from 4 alternating 2 s windows, were +1.8%, +5.8% and +17.5%. Judge a change by more than one run, and by the sequential rows.

**For F07:** judge each budget on both figures, from `perf-phases.jsonl`. Idle: the first step's `afterMiB` and `footprintMiB`. Held: `held` at 30 s, `rssMiB` and `footprintMiB`. Peak: the largest `peakMiB`, and `footprintPeakMiB`. A figure within budget in footprint but not in RSS is memory given back that the kernel hasn't taken yet: report both, and fail on either unless F07 decides otherwise. TS's footprint figures come from F01b's run (`run-all.sh … both` now records them).

## Main against the port (18 Dec 2026)

The TS backend users run today against the Rust port, both built from clean, detached worktrees by `rust/scripts/perf/compare-main.sh` (README, "Main against the port"). Raw results, `summary.md` and `meta.json` are in `rust/scripts/perf/results/2026-12-18-main-vs-port/`.

- **TS:** main at `4ae71f6c` (Next 16.4.6 production build, `next start`, Node 22.23.3).
- **Rust:** the port at `b5f55024`, release `claudius` (30,010,144 bytes, arm64).
- **World:** `setup-world.sh` defaults (seed `perf-1`, scale 1, 245 MB in 35 files), with a clone of `b5f55024` (4,657 files) as the workspace.
- **Machine and load:** the same M5 Max (18 cores, 64 GB, macOS 27.0). The port loops were running, so the 1-minute load average was 33 at the start and 42–50 during the paired runs. The sequential p50s are inflated by that load. Read the paired table and CPU ms first.
- **Same answers:** every row's response was the same size on both backends, to the byte. The full 107 MB transcript is now 44.6 MB on both, not 1.45 MB as in baseline B: the port took main's full history across compactions (B8, `71435b03`).
- **Run from inside the desktop app:** the script ran detached in its own session with `PERF_GUARD_PID` set to the app's next-server. That server and the three CLIs live at the start kept their PIDs through main's `next build` and all 10 `next start`s.

**Paired, side by side** (`run-ab.sh ts=<main> rust=<port>`, 2 runs, load 42–50; the ratio is the median of per-call ratios, under 0% is faster):

| request | main p50 ms | port p50 ms | port / main | per run |
| --- | --- | --- | --- | --- |
| workspaces | 2 | 0.5 | −75.8% | −79.9%, −71.8% |
| session list (32) | 31.9 | 32 | +0.8% | +0.9%, +0.6% |
| transcript, median (1.7 MB) | 48.1 | 14.3 | −70.7% | −71.2%, −70.3% |
| transcript page of 50, median | 17 | 2 | −87.4% | −88.1%, −86.7% |
| transcript page of 50, largest (107 MB) | 46 | 1.8 | −95.4% | −96%, −94.8% |
| transcript, largest (107 MB, 44.6 MB answer) | 3111.9 | 830.5 | −73.8% | −73.4%, −74.2% |
| search all sessions | 1013.3 | 143.5 | −84.8% | −82.2%, −87.5% |
| git status | 154.2 | 138.1 | −2.8% | −2.7%, −2.9% |
| files, repo root | 4.3 | 1 | −76.8% | −77.8%, −75.8% |
| files, name search | 69.3 | 33.3 | −50.8% | −50%, −51.6% |
| cost overview | 36.1 | 4.4 | −87.7% | −87.7%, −87.8% |
| workspaces, 32 at once (req/s) | 995 | 6015 | +570.9% | +514.8%, +627% |
| session list, 8 at once (req/s) | 47 | 144 | +242.5% | +300.8%, +184.1% |
| files, repo root, 16 at once (req/s) | 377 | 4778 | +1181.1% | +1016.3%, +1346% |

The session list and git status are even: git status is mostly git's own time, and neither side counts git's CPU. Every other row is 50–96% faster on the port.

**Server CPU per request** (ms, `run-all.sh`'s bench, mean of 2 rounds each; the load-proof figure):

| request | main | port | port / main |
| --- | --- | --- | --- |
| workspaces | 3.92 | 0.27 | 0.07× |
| session list (32) | 26 | 14.3 | 0.55× |
| transcript, median (1.7 MB) | 60.5 | 11.75 | 0.19× |
| transcript page of 50, median | 23.17 | 1.5 | 0.06× |
| transcript page of 50, largest | 52 | 1.5 | 0.03× |
| transcript, largest | 3357 | 797 | 0.24× |
| search all sessions | 778.5 | 285.5 | 0.37× |
| git status (the server's share) | 12.17 | 5.17 | 0.42× |
| files, repo root | 6.9 | 0.75 | 0.11× |
| files, name search | 132.25 | 42.75 | 0.32× |
| cost overview | 53.5 | 4 | 0.07× |

**Start-up** (median of 7 cold starts, under load): main 2,568 ms (1,708–3,803), port 153 ms (50–579).

**First calls:** main's first cost overview took 4.87 s: no cache file existed yet, and it parsed all 245 MB. The port's first took 236 ms, but it ran after main's round had written `.claudius-cost-cache.json`, so it read that file. F05 measured the port's own cold path at 741 ms.

**Memory per step** (phase probe, MiB; after = 1.5 s after the step):

| step | main after | main peak | port after | port peak |
| --- | --- | --- | --- | --- |
| idle | 173 | 173 | 21 | 22 |
| session list ×10 | 183 | 183 | 23 | 23 |
| every transcript once (32) | 510 | 677 | 29 | 397 |
| 107 MB transcript ×3 | 627 | 724 | 29 | 446 |
| 107 MB page of 50 ×3 | 488 | 627 | 23 | 162 |
| search ×3 | 974 | 1400 | 25 | 27 |
| session list, 8 at once for 3 s | 474 | 983 | 43 | 43 |
| 107 MB transcript, 4 at once | 1305 | 1366 | 63 | **1492** |
| cost overview ×3 | 1306 | 1317 | 75 | 129 |

Held 30 s after the sequence: main 668 MiB RSS / 613 MiB footprint, port 54 / 44. A tiny request while two clients load the 107 MB transcript: main p99 100.2 ms (10 over 100 ms, 4 heavy loads done in 12 s), port p99 7.6 ms (3 over 100 ms, 31 loads done).

**F07 (`check-budget.mjs --require-ts`): FAIL on peak only.** Idle (21 / 10 MiB) and held (54 / 44 against limits of 334 / 306) pass. The peak is 1,492 MiB RSS and 1,578 MiB footprint, against main's 1,400 and 1,359. It comes from one step, four 107 MB full loads at once: about 360 MiB per load in flight for a 44.6 MB answer. F04b's run had 58 MiB for that step, with 1.45 MB answers before B8. Every other step peaks at 446 MiB or less. Shrinking the full load's in-flight copies (e.g. streaming the body instead of building it whole) is what would close it.
