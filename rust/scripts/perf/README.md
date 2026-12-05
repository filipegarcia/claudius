# Perf harness

Benchmarks the TS backend (`next start`) against the Rust one (`claudius --no-next`) on the same data, one server at a time. The figures, what each one means and the F02–F07 targets are in [`rust/parity/perf.md`](../../parity/perf.md).

| File | What it does |
|---|---|
| `setup-world.sh` | Builds a world: a temp HOME with the sessions, `workspaces.json` and a seeded LiteLLM price cache, and a clone of this repo as the workspace. Synthetic sessions by default; `--transcripts DIR` copies real ones. |
| `seed-prices.mjs` | The world's price cache, `home/.claude/.claudius-litellm-prices.json`, written from `lib/server/litellm-prices.json` (see "Prices" below). |
| `gen-transcripts.mjs` | The synthetic sessions: 35 Claude Code transcripts, about 245 MB (one of 107 MB, a 1.7 MB median), seeded and byte-identical run to run. Its header lists what's in them. |
| `run-backend.sh` | Starts one backend on a world, times it to its first answer, runs a probe, stops it and everything it spawned. |
| `bench.mjs` | 11 requests one at a time, 3 under concurrency, the server's CPU ms per request, RSS and CPU of the server's process tree, 15 s idle. |
| `phase-probe.mjs` | Memory after each kind of request, in order, on a fresh server: RSS and macOS's `phys_footprint` per step, and both 5 s and 30 s after the last step. |
| `hol-probe.mjs` | A tiny request's latency while two clients load the largest transcript. |
| `prices-probe.mjs` | The cost overview twice, 6 s apart, and the price table's status; fails if the two answers differ. |
| `ab.mjs`, `run-ab.sh` | Paired timing: two or more Rust binaries side by side on one world, every timed call sent to each in turn. |
| `run-all.sh` | 5 cold starts per backend, the bench twice each, the phase and head-of-line probes. |
| `run-combo.sh` | The Rust front door with `next start` serving pages behind it. |
| `summarize.mjs` | Markdown tables from a results dir (what `perf.md` records). The CPU ms, footprint, held and A/B tables appear only for results that have them. |
| `build-report.mjs`, `report-*` | The 23 Nov HTML report, rebuilt from a results dir. |
| `clean-world.sh` | Deletes a world (only a dir holding setup-world's `.perf-world` marker). |
| `results/<date>…/` | Raw results, `perf-*.jsonl`. |

Nothing touches the real `~/.claude`. The servers run through `rust/scripts/clean-env.sh` with `HOME` and `CLAUDE_CONFIG_DIR` inside the world and the updater off. Rust's `claude` binary is `/usr/bin/false`; no request in the harness starts a session. The default world is `rust/target/perf/world`, which is gitignored and survives a reboot. The ports are 3192 (TS), 3193 (Rust), 3194/3195 (combo) and 3196 up (`run-ab.sh`).

## Rust only

This needs no Next. It is safe to run from inside the desktop app.

```sh
cd rust
cargo build --release -p claudius-server                 # target/release/claudius
scripts/perf/setup-world.sh                               # about 10 s
out=scripts/perf/results/$(date +%F)-synthetic-rust
scripts/perf/run-all.sh target/perf/world "$out" rust     # about 4 min
node scripts/perf/summarize.mjs "$out"
scripts/perf/clean-world.sh && rm -rf target/release
```

## TS and Rust

`next build` and `next start` restart the desktop app's server, which kills its chats. Run this from a terminal outside the app:

```sh
bun run build                                             # in the repo root: the .next production build
cd rust && cargo build --release -p claudius-server
scripts/perf/setup-world.sh
out=scripts/perf/results/$(date +%F)
scripts/perf/run-all.sh target/perf/world "$out" both     # about 10 min
scripts/perf/run-combo.sh target/perf/world > "$out/perf-combo.jsonl"
node scripts/perf/summarize.mjs "$out"
node scripts/perf/build-report.mjs target/perf/report.html "$out"
scripts/perf/clean-world.sh
```

## Prices

Both backends price the cost answers with the bundled `lib/server/litellm-prices.json`, overlaid with the cache file `~/.claude/.claudius-litellm-prices.json`. When that file is missing or its mtime is over 24 hours old, the first cost call starts a background fetch of LiteLLM's table from GitHub, and once it lands the next answers use its prices. A world without the file therefore changed its cost answers mid-run, and needed the network.

`setup-world.sh` writes the file with `seed-prices.mjs`, in the form the TS writes after a fetch (`JSON.stringify(filterToClaude(normalizeTable(raw)))`, byte for byte), so the prices are the bundle's. `run-backend.sh`, `run-combo.sh` and `run-ab.sh` touch it before each server starts, so it stays fresh for 24 hours from every start, also in a world made days earlier. They warn when a world has no such file.

`prices-probe.mjs` checks it: `PROBE=prices-probe.mjs scripts/perf/run-backend.sh rust target/perf/world 3193 bench`. The status must say `"source":"cache"` and `same` must be true. To see that no fetch is even tried, give the server a proxy it can't get through: `NODE_USE_ENV_PROXY=1 HTTPS_PROXY=http://127.0.0.1:<port> NO_PROXY=127.0.0.1,localhost` before the command (both backends honour it, as Node 22 does), with something on `<port>` that logs what arrives, e.g. `nc -lk 127.0.0.1 <port>`. A world without the file shows `CONNECT raw.githubusercontent.com:443` there.

## Memory: RSS and footprint

On macOS, RSS keeps counting the pages an allocator has handed back with `MADV_FREE_REUSABLE` until the kernel takes them, so it can stay high after memory was given back. `phys_footprint` is what Activity Monitor's "Memory" column and the kernel's memory limits count. `phase-probe.mjs` records both: per step, the RSS peak (sampled every 50 ms) and, 1.5 s after the step, the RSS (`afterMiB`) and the footprint (`footprintMiB`, from `footprint <pid>`); `footprintPeakMiB` is the process's `phys_footprint_peak` so far. After the last step it waits and records `held`: RSS and footprint 5 s and 30 s after the step ended. `PERF_HOLD_S` sets the second wait (default 30; 0 skips it). The footprint figures are `null` on Linux. `rust/parity/perf.md` ("F04") has the cases where the two figures disagree.

## Paired A/B

`run-ab.sh <world> <label>=<binary> <label>=<binary> ...` starts every binary on the world at once, then `ab.mjs` times bench.mjs's requests, with each timed call sent to every server in turn (the order rotating). A swing in the machine's load then hits all of them alike, which a sequential bench can't promise. The figure is the median of the per-call ratios against the first label; the concurrent rows alternate 2 s windows. Use it to compare two builds of the same code, e.g. an allocator change:

```sh
AB_RUNS=3 scripts/perf/run-ab.sh target/perf/world base=/path/to/old/claudius new=target/release/claudius \
  > scripts/perf/results/$(date +%F)-ab/perf-ab.jsonl
node scripts/perf/summarize.mjs scripts/perf/results/$(date +%F)-ab
```

(Make the results dir first.) `AB_ONLY=search,cost` times only the requests whose names start so, without the concurrent rows unless `AB_CONC=1`; `AB_N_SCALE` multiplies every *n*; `AB_REPS` sets the concurrent windows per server (default 4). `ab.mjs` takes any servers on one world (`<label>=<url>`), so a TS `next start` started by hand can be paired too. Running the same binary twice (an A/A run) shows the noise floor.

## CPU ms per request

Each timed series in `bench.mjs` (the *n* calls after the warm-up, or a concurrent series' 5 s) samples the user + system CPU time of the server's process tree before and after it, and divides the difference by the series' request count. That is `cpuMs` in each `seq` and `conc` row of `perf-results.jsonl`. `summarize.mjs` prints it as "CPU ms", the mean of the rounds.

It is the figure to compare when the machine is busy. A request's wall-clock time includes the time the server and the client were ready to run but waiting for a core, so it grows with the machine's load. CPU time counts only the time the server actually ran: the work the request costs. In two rounds at a load average of 98–135 on 18 cores, the wall-clock p50s moved by up to 2.4×, while the CPU ms of every row over 20 ms moved by under 4%. `rust/parity/perf.md` (Method) has the run and the limits. In short:

- `ps` counts CPU time in 10 ms steps, so a row is only exact to 10 / *n* ms. For the sub-millisecond requests, the concurrent rows are better.
- A child process that starts and exits inside a series isn't counted. So git status counts only the server's own share, not git's.
- System time (`readdir`, `stat`) still grows when other processes are busy on the disk.

macOS's `ps` prints CPU time to the centisecond. Linux's prints whole seconds, so on Linux `bench.mjs` reads `/proc/<pid>/stat` instead.

## Options

- To use real transcripts, run `setup-world.sh --transcripts ~/.claude/projects/<dir> target/perf/world-real`. It copies the dir's top-level `*.jsonl` into the world, and `clean-world.sh target/perf/world-real` deletes them.
- `--seed S` and `--scale F` vary the synthetic world. `--scale 0.1` makes a 25 MB world for a quick check.
- `--rev REV` pins the cloned workspace to a commit.
- `RUST_BIN`, `REPO` (the checkout `next start` serves, and whose price snapshot `setup-world.sh` seeds), `PERF_QUERY` (the search word, default `useEffect`), `PERF_HOLD_S` (the phase probe's last wait) and `PERF_PRICES_WAIT_S` (the prices probe's wait, default 6) are read from the environment.

To check that the generator is deterministic, generate twice and compare:

```sh
node scripts/perf/gen-transcripts.mjs --out target/perf/a --cwd /x/proj
node scripts/perf/gen-transcripts.mjs --out target/perf/b --cwd /x/proj
diff -r target/perf/a target/perf/b && echo identical
(cd target/perf/a && shasum -a 256 *.jsonl | shasum -a 256)   # 3e36cb16...1be78d on 5 Dec 2026
rm -rf target/perf/a target/perf/b
```
