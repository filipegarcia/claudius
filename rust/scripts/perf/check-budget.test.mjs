// Self-test for check-budget.mjs: each case writes a synthetic
// perf-phases.jsonl into a temp dir, runs the real script on it, and checks
// its exit status, every row's verdict and what the output must (not) say.
// usage: node check-budget.test.mjs   (exits 1 if any case fails)
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const CHECK = path.join(path.dirname(fileURLToPath(import.meta.url)), "check-budget.mjs");
const tmp = mkdtempSync(path.join(os.tmpdir(), "check-budget-"));

// phase-probe.mjs's steps; the RSS peak is at "4 at once" (index 7), as in
// the 23 Nov runs, so neither the first nor the last step holds it.
const NAMES = ["idle", "session list \u00d710", "every transcript once (32)", "107 MB transcript \u00d73",
  "107 MB page of 50 \u00d73", "search \u00d73", "session list, 8 at once for 3 s", "107 MB transcript, 4 at once", "cost overview \u00d73"];
const PEAK_STEP = 7;
// One probe line. The figures default to F04b's Rust run (all within every
// budget); TS's are TS_FIG. `edit` changes the built line for odd shapes.
const RUST_FIG = { idleRss: 20, idleFp: 10, heldRss: 47, heldFp: 35, peakRss: 169, peakFp: 162 };
const TS_FIG = { idleRss: 180, idleFp: 150, heldRss: 1500, heldFp: 1200, peakRss: 1560, peakFp: 1500 };
function probe(label, fig = {}, edit = (x) => x) {
  const f = { ...(label === "ts" ? TS_FIG : RUST_FIG), ...fig };
  const phases = NAMES.map((name, i) => ({
    name, ms: 10,
    peakMiB: i === PEAK_STEP ? f.peakRss : f.idleRss + (i ? 1 : 0),
    afterMiB: f.idleRss + (i ? 1 : 0),
    footprintMiB: f.idleFp + (i ? 1 : 0),
    footprintPeakMiB: i >= PEAK_STEP ? f.peakFp : f.idleFp + (i ? 1 : 0),
  }));
  const held = [{ s: 5, rssMiB: f.heldRss + 5, footprintMiB: f.heldFp + 4 }, { s: 30, rssMiB: f.heldRss, footprintMiB: f.heldFp }];
  return edit({ label, phases, held, footprintPeakMiB: f.peakFp });
}
const kind = (k) => ({ kind: k, readyMs: 60 });
const jsonl = (...xs) => xs.map((x) => (typeof x === "string" ? x : JSON.stringify(x))).join("\n") + "\n";
const ok = jsonl(kind("ts"), probe("ts"), kind("rust"), probe("rust"));

// Verdicts in row order: idle RSS, idle footprint, held RSS, held
// footprint, peak RSS, peak footprint. P = PASS, F = FAIL.
const cases = [
  { name: "rust and ts, all within", file: ok, exit: 0, rows: "PPPPPP", not: [/fallback/] },
  { name: "rust only: TS falls back to 23 Nov", file: jsonl(probe("rust")), exit: 0, rows: "PPPPPP",
    has: [/held 30 s \| RSS +\| 47 +\| 1552 fallback \| <= 776 \(50% of TS\)/, /peak +\| footprint \| 162 +\| 1560 fallback \| <= 1560 \(TS\)/, /no ts run in the file/, /--require-ts makes them FAIL/] },
  { name: "rust only --require-ts", file: jsonl(probe("rust")), flags: ["--require-ts"], exit: 1, rows: "PPFFFF", has: [/no TS figure \(--require-ts\)/] },
  { name: "rust and ts --require-ts", file: ok, flags: ["--require-ts"], exit: 0, rows: "PPPPPP" },
  { name: "flag after the path", file: jsonl(probe("rust")), flags: ["--require-ts"], flagsLast: true, exit: 1, rows: "PPFFFF" },
  // Each budget and figure on its own, at the limit and just over it.
  { name: "idle RSS 21 (jemalloc's F04 figure)", file: jsonl(probe("ts"), probe("rust", { idleRss: 21 })), exit: 0, rows: "PPPPPP", has: [/idle +\| RSS +\| 21 +\| - +\| <= 24 /] },
  { name: "idle RSS at 24", file: jsonl(probe("ts"), probe("rust", { idleRss: 24 })), exit: 0, rows: "PPPPPP" },
  { name: "idle RSS 25", file: jsonl(probe("ts"), probe("rust", { idleRss: 25 })), exit: 1, rows: "FPPPPP", has: [/idle RSS: Rust 25 MiB > 24 MiB/] },
  { name: "idle footprint at 20", file: jsonl(probe("ts"), probe("rust", { idleFp: 20 })), exit: 0, rows: "PPPPPP", has: [/idle +\| footprint \| 20 +\| - +\| <= 20 /] },
  { name: "idle footprint 21", file: jsonl(probe("ts"), probe("rust", { idleFp: 21 })), exit: 1, rows: "PFPPPP", has: [/idle footprint: Rust 21 MiB > 20 MiB/] },
  { name: "idle footprint 21 with RSS 22: the limits aren't swapped", file: jsonl(probe("ts"), probe("rust", { idleRss: 22, idleFp: 21 })), exit: 1, rows: "PFPPPP" },
  { name: "held RSS at 50% of TS", file: jsonl(probe("ts"), probe("rust", { heldRss: 750 })), exit: 0, rows: "PPPPPP" },
  { name: "held RSS over 50% of TS", file: jsonl(probe("ts"), probe("rust", { heldRss: 751 })), exit: 1, rows: "PPFPPP", has: [/held 30 s RSS: Rust 751 MiB > 750 MiB/] },
  { name: "held footprint at 50% of TS", file: jsonl(probe("ts"), probe("rust", { heldFp: 600 })), exit: 0, rows: "PPPPPP" },
  { name: "held footprint over 50% of TS", file: jsonl(probe("ts"), probe("rust", { heldFp: 601 })), exit: 1, rows: "PPPFPP" },
  { name: "held RSS under 50% of an odd TS figure", file: jsonl(probe("ts", { heldRss: 1501 }), probe("rust", { heldRss: 750 })), exit: 0, rows: "PPPPPP", has: [/<= 750\.5 \(50% of TS\)/] },
  { name: "held RSS over 50% of an odd TS figure", file: jsonl(probe("ts", { heldRss: 1501 }), probe("rust", { heldRss: 751 })), exit: 1, rows: "PPFPPP", has: [/Rust 751 MiB > 750\.5 MiB/] },
  { name: "held over the fallback's 50%", file: jsonl(probe("rust", { heldRss: 777 })), exit: 1, rows: "PPFPPP" },
  { name: "held is the s 30 entry, not s 5", file: jsonl(probe("ts"), probe("rust", {}, (x) => ({ ...x, held: [{ s: 5, rssMiB: 5000, footprintMiB: 5000 }, { s: 30, rssMiB: 47, footprintMiB: 35 }] }))), exit: 0, rows: "PPPPPP" },
  { name: "held at s 30 over, s 5 within", file: jsonl(probe("ts"), probe("rust", {}, (x) => ({ ...x, held: [{ s: 5, rssMiB: 40, footprintMiB: 30 }, { s: 30, rssMiB: 760, footprintMiB: 610 }] }))), exit: 1, rows: "PPFFPP" },
  { name: "peak RSS at TS's", file: jsonl(probe("ts"), probe("rust", { peakRss: 1560 })), exit: 0, rows: "PPPPPP" },
  { name: "peak RSS over TS's, mid-sequence", file: jsonl(probe("ts"), probe("rust", { peakRss: 1561 })), exit: 1, rows: "PPPPFP", has: [/peak RSS: Rust 1561 MiB > 1560 MiB/] },
  { name: "peak footprint at TS's", file: jsonl(probe("ts"), probe("rust", { peakFp: 1500 })), exit: 0, rows: "PPPPPP" },
  { name: "peak footprint over TS's", file: jsonl(probe("ts"), probe("rust", { peakFp: 1501 })), exit: 1, rows: "PPPPPF" },
  { name: "peak footprint over only in the run's last reading", file: jsonl(probe("ts"), probe("rust", {}, (x) => ({ ...x, footprintPeakMiB: 1501 }))), exit: 1, rows: "PPPPPF" },
  { name: "peak footprint from the steps when the last reading is null", file: jsonl(probe("ts"), probe("rust", { peakFp: 1500 }, (x) => ({ ...x, footprintPeakMiB: null }))), exit: 0, rows: "PPPPPP" },
  { name: "peak footprint over in the steps, last reading null", file: jsonl(probe("ts"), probe("rust", { peakFp: 1501 }, (x) => ({ ...x, footprintPeakMiB: null }))), exit: 1, rows: "PPPPPF", has: [/peak footprint: Rust 1501 MiB > 1500 MiB/] },
  { name: "peak judged on TS's peak, not its held", file: jsonl(probe("ts", { heldRss: 400, peakRss: 1560 }), probe("rust", { peakRss: 1000 })), exit: 0, rows: "PPPPPP" },
  // Several runs: Rust's worst against TS's lowest.
  { name: "two rust runs, the second over", file: jsonl(probe("ts"), probe("rust"), probe("rust", { heldRss: 800 })), exit: 1, rows: "PPFPPP" },
  { name: "two rust runs, the first over", file: jsonl(probe("ts"), probe("rust", { idleFp: 30 }), probe("rust")), exit: 1, rows: "PFPPPP" },
  { name: "two ts runs: the lower one sets the limit", file: jsonl(probe("ts", { heldRss: 1500 }), probe("ts", { heldRss: 1400 }), probe("rust", { heldRss: 720 })), exit: 1, rows: "PPFPPP", has: [/<= 700 \(50% of TS\)/] },
  { name: "two ts runs, lower peak first", file: jsonl(probe("ts", { peakRss: 1000 }), probe("ts", { peakRss: 1560 }), probe("rust", { peakRss: 1200 })), exit: 1, rows: "PPPPFP" },
  // TS lines that lack figures fall back, figure by figure.
  { name: "ts from before F04b: held and footprint fall back", exit: 0, rows: "PPPPPP",
    file: jsonl(probe("ts", {}, (x) => ({ label: "ts", phases: x.phases.map(({ name, peakMiB, afterMiB }) => ({ name, peakMiB, afterMiB })) })), probe("rust")),
    has: [/held 30 s \| RSS +\| 47 +\| 1552 fallback/, /peak +\| RSS +\| 169 +\| 1560 +\|/, /ts: no held figures/, /peak footprint: ts: footprintPeakMiB is absent/] },
  { name: "ts from before F04b, --require-ts", file: jsonl(probe("ts", {}, (x) => ({ label: "ts", phases: x.phases.map(({ name, peakMiB, afterMiB }) => ({ name, peakMiB, afterMiB })) })), probe("rust")),
    flags: ["--require-ts"], exit: 1, rows: "PPFFPF" },
  { name: "ts held without s 30 falls back", file: jsonl(probe("ts", {}, (x) => ({ ...x, held: [{ s: 5, rssMiB: 1500, footprintMiB: 1200 }] })), probe("rust")), exit: 0, rows: "PPPPPP", has: [/ts: no held entry at s 30/] },
  // Missing Rust data fails, loudly and by name.
  { name: "no file", file: null, exit: 1, rows: "", has: [/FAIL: F07 memory budget not judged: there is no .*perf-phases\.jsonl/] },
  { name: "an empty file", file: "", exit: 1, rows: "FFFFFF", has: [/no rust run in the file/] },
  { name: "ts only, no rust run", file: jsonl(kind("ts"), probe("ts"), kind("rust")), exit: 1, rows: "FFFFFF", has: [/Rust figure missing: no rust run in the file/] },
  { name: "footprint null (Linux)", exit: 1, rows: "PFPFPF", has: [/phases\[0\]\.footprintMiB is null \(no footprint\(1\): not macOS\?\)/, /held\[s 30\]\.footprintMiB is null/, /footprintPeakMiB is null/],
    file: jsonl(probe("ts"), probe("rust", {}, (x) => ({ ...x, phases: x.phases.map((s) => ({ ...s, footprintMiB: null, footprintPeakMiB: null })), held: x.held.map((h) => ({ ...h, footprintMiB: null })), footprintPeakMiB: null }))) },
  { name: "rust from before F04b: no held, no footprint", exit: 1, rows: "PFFFPF", has: [/no held figures \(a probe from before F04b\)/, /phases\[0\]\.footprintMiB is absent/],
    file: jsonl(probe("ts"), probe("rust", {}, (x) => ({ label: "rust", phases: x.phases.map(({ name, peakMiB, afterMiB }) => ({ name, peakMiB, afterMiB })) }))) },
  { name: "rust held without s 30 (PERF_HOLD_S=10)", file: jsonl(probe("ts"), probe("rust", {}, (x) => ({ ...x, held: [{ s: 5, rssMiB: 40, footprintMiB: 30 }, { s: 10, rssMiB: 40, footprintMiB: 30 }] }))),
    exit: 1, rows: "PPFFPP", has: [/no held entry at s 30 \(it has s 5, 10; run the probe with PERF_HOLD_S=30\)/] },
  { name: "rust held empty (PERF_HOLD_S=0)", file: jsonl(probe("ts"), probe("rust", {}, (x) => ({ ...x, held: [] }))), exit: 1, rows: "PPFFPP", has: [/it has s none/] },
  { name: "a step without peakMiB", file: jsonl(probe("ts"), probe("rust", {}, (x) => ({ ...x, phases: x.phases.map((s, i) => (i === 3 ? { ...s, peakMiB: undefined } : s)) }))), exit: 1, rows: "PPPPFP", has: [/phases\[3\]\.peakMiB is absent/] },
  { name: "the first step isn't idle", file: jsonl(probe("ts"), probe("rust", {}, (x) => ({ ...x, phases: x.phases.slice(1) }))), exit: 1, rows: "FFPPPP", has: [/phases\[0\] is "session list/] },
  { name: "no steps at all", file: jsonl(probe("ts"), probe("rust", {}, (x) => ({ ...x, phases: [] }))), exit: 1, rows: "FFPPFP" },
  { name: "one of two rust runs lacks held", file: jsonl(probe("ts"), probe("rust"), probe("rust", {}, (x) => ({ ...x, held: undefined }))), exit: 1, rows: "PPFFPP", has: [/Rust figure missing: run 2: no held figures/] },
  { name: "a line that isn't JSON", file: ok + '{"label":"rust","phases":[{"na\n', exit: 1, rows: "PPPPPP", has: [/line 5 of the file is not JSON/] },
  // What is skipped, and the warnings.
  { name: "other labels are skipped", file: ok + JSON.stringify(probe("rust", { idleRss: 99 }, (x) => ({ ...x, label: "rust-old" }))) + "\n", exit: 0, rows: "PPPPPP", has: [/ignored phase lines labelled "rust-old"/] },
  { name: "runs on different worlds warn", file: jsonl(probe("ts", {}, (x) => ({ ...x, phases: x.phases.map((s, i) => (i === 3 ? { ...s, name: "11 MB transcript \u00d73" } : s)) })), probe("rust")),
    exit: 0, rows: "PPPPPP", has: [/warning: ts's steps differ from the first run's \(a different world\?\): step 4 is "11 MB/] },
  // The command line.
  { name: "a file path instead of a dir", file: ok, asFile: true, exit: 0, rows: "PPPPPP" },
  { name: "no arguments", argv: [], exit: 2, rows: "" },
  { name: "an unknown flag", argv: ["--strict", "x"], exit: 2, rows: "" },
];

const ROW = /^\| (idle|held 30 s|peak) +\| (RSS|footprint) +\|.*\| (PASS|FAIL) +\|$/;
let failed = 0;
cases.forEach((c, i) => {
  const dir = path.join(tmp, String(i));
  mkdirSync(dir);
  const file = path.join(dir, "perf-phases.jsonl");
  if (c.file !== null && c.file !== undefined) writeFileSync(file, c.file);
  const target = c.asFile ? file : dir;
  const argv = c.argv ?? (c.flagsLast ? [target, ...(c.flags ?? [])] : [...(c.flags ?? []), target]);
  const r = spawnSync(process.execPath, [CHECK, ...argv], { encoding: "utf8" });
  const out = r.stdout + r.stderr;
  const rows = out.split("\n").map((l) => ROW.exec(l)).filter(Boolean).map((m) => m[3][0]).join("");
  const why = [];
  if (r.status !== c.exit) why.push(`exit ${r.status}, want ${c.exit}`);
  if (rows !== c.rows) why.push(`rows ${rows || "(none)"}, want ${c.rows || "(none)"}`);
  for (const re of c.has ?? []) if (!re.test(out)) why.push(`output lacks ${re}`);
  for (const re of c.not ?? []) if (re.test(out)) why.push(`output has ${re}`);
  if (c.exit === 1 && !/^FAIL: /m.test(out)) why.push("a failing run printed no FAIL line");
  if (c.exit === 0 && !/^PASS: /m.test(out)) why.push("a passing run printed no PASS line");
  if (why.length) {
    failed++;
    console.log(`FAIL ${c.name}: ${why.join("; ")}\n${out.replace(/^/gm, "    ")}`);
  } else console.log(`ok   ${c.name}`);
});
rmSync(tmp, { recursive: true, force: true });
console.log(`\n${cases.length - failed} of ${cases.length} cases passed`);
process.exitCode = failed ? 1 : 0;
