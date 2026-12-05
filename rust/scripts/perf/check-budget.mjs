// F07's memory budget, judged on a results dir's perf-phases.jsonl (one
// phase-probe.mjs line per server run). Prints one row per budget and figure,
// and exits 1 when Rust misses a budget or a figure it needs is missing.
// usage: node check-budget.mjs [--require-ts] <results-dir | perf-phases.jsonl>
//
// The budgets (rust/TODO.md F07; rust/parity/perf.md "Targets for F02-F07"),
// each judged on RSS and on macOS's phys_footprint, in the probe's MiB:
//   idle  the first step ("idle"): afterMiB                   <= 24 MiB
//                                   footprintMiB               <= 20 MiB
//   held  the `held` entry at s 30: rssMiB, footprintMiB      <= 50% of TS's
//   peak  the largest step peakMiB; footprintPeakMiB          <= TS's
// The peaks are summarize.mjs's "peak RSS" and "peak footprint".
//
// Lines are told apart by `label`, which run-backend.sh sets to the backend
// ("rust" or "ts"); its {"kind","readyMs"} lines are skipped. With several
// runs of a backend in the file, Rust's highest figure is judged against
// TS's lowest.
//
// A missing Rust figure is a FAIL that names it. A missing TS figure (no ts
// line, or a probe from before F04b without `held` or footprint figures)
// falls back to the 23 Nov TS run, baseline A in perf.md: 1552 MiB RSS after
// the sequence and 1560 MiB peak. TS's footprint wasn't recorded then, so its
// RSS stands in for it too. Every such row says "fallback", and
// --require-ts makes them FAIL instead.
// Exit status: 0 every row passed, 1 a row failed, 2 usage.
import { existsSync, readFileSync, statSync } from "node:fs";
import path from "node:path";

// Idle: decided for the user on 2026-12-05 (option b of F07's question).
// The TODO's "20 MB" holds for footprint (10 MiB with jemalloc); RSS gets
// 24 MiB, room for jemalloc's own few MiB: its idle RSS measured 20 and
// 21 MiB against the system allocator's 16-17 (perf.md "F04", "F04b").
const IDLE_RSS_LIMIT_MIB = 24;
const IDLE_FOOTPRINT_LIMIT_MIB = 20;
const HELD_SHARE = 0.5;
const HOLD_S = 30;
const TS_FALLBACK_MIB = { held: 1552, peak: 1560 };

const USAGE = "usage: node check-budget.mjs [--require-ts] <results-dir | perf-phases.jsonl>";
const args = process.argv.slice(2);
if (args.includes("-h") || args.includes("--help")) {
  console.log(USAGE);
  process.exit(0);
}
const requireTs = args.includes("--require-ts");
const rest = args.filter((a) => a !== "--require-ts");
if (rest.length !== 1 || rest[0].startsWith("-")) {
  console.error(USAGE);
  process.exit(2);
}
const file = existsSync(rest[0]) && statSync(rest[0]).isDirectory() ? path.join(rest[0], "perf-phases.jsonl") : rest[0];
if (!existsSync(file)) {
  console.log(`F07 memory budget: ${file}\n`);
  console.log(`FAIL: F07 memory budget not judged: there is no ${file}. run-all.sh writes it; for one backend, PROBE=phase-probe.mjs scripts/perf/run-backend.sh <rust|ts> <world> <port> bench >> it.`);
  process.exit(1);
}

// ---------- read the runs ----------
const runs = { rust: [], ts: [] };
const ignored = new Set();
const badLines = [];
readFileSync(file, "utf8").split("\n").forEach((line, i) => {
  if (!line.trim()) return;
  let x;
  try { x = JSON.parse(line); } catch { badLines.push(i + 1); return; }
  if (!x || typeof x !== "object" || !("phases" in x)) return; // run-backend.sh's {"kind","readyMs"}
  if (x.label === "rust" || x.label === "ts") runs[x.label].push(x);
  else ignored.add(JSON.stringify(x.label ?? null));
});

// ---------- one run's six figures: { v } or { miss: why } ----------
const isMiB = (v) => typeof v === "number" && Number.isFinite(v) && v >= 0;
const shown = (v) => (v === undefined ? "absent" : v === null ? "null (no footprint(1): not macOS?)" : JSON.stringify(v));
const pick = (v, name) => (isMiB(v) ? { v } : { miss: `${name} is ${shown(v)}` });
function figures(run) {
  const steps = Array.isArray(run.phases) ? run.phases : [];
  const first = steps[0];
  const noIdle = !steps.length ? "no steps" : first?.name === "idle" ? null : `phases[0] is ${JSON.stringify(first?.name)}, not "idle"`;
  const held = Array.isArray(run.held) ? run.held : null;
  const at = held?.find((h) => h?.s === HOLD_S);
  const noHeld = !held ? "no held figures (a probe from before F04b)"
    : `no held entry at s ${HOLD_S} (it has s ${held.map((h) => h?.s).join(", ") || "none"}; run the probe with PERF_HOLD_S=${HOLD_S})`;
  const badPeak = steps.findIndex((s) => !isMiB(s?.peakMiB));
  const fpPeaks = [run.footprintPeakMiB, ...steps.map((s) => s?.footprintPeakMiB)].filter(isMiB);
  return {
    idleRss: noIdle ? { miss: noIdle } : pick(first.afterMiB, "phases[0].afterMiB"),
    idleFp: noIdle ? { miss: noIdle } : pick(first.footprintMiB, "phases[0].footprintMiB"),
    heldRss: at ? pick(at.rssMiB, `held[s ${HOLD_S}].rssMiB`) : { miss: noHeld },
    heldFp: at ? pick(at.footprintMiB, `held[s ${HOLD_S}].footprintMiB`) : { miss: noHeld },
    peakRss: !steps.length ? { miss: "no steps" }
      : badPeak >= 0 ? { miss: `phases[${badPeak}].peakMiB is ${shown(steps[badPeak]?.peakMiB)}` }
      : { v: Math.max(...steps.map((s) => s.peakMiB)) },
    peakFp: fpPeaks.length ? { v: Math.max(...fpPeaks) } : { miss: `footprintPeakMiB is ${shown(run.footprintPeakMiB)}` },
  };
}
const rustF = runs.rust.map(figures);
const tsF = runs.ts.map(figures);
const runName = (k, i, n) => (n > 1 ? `${k} run ${i + 1}` : k);

// ---------- judge ----------
const ROWS = [
  ["idle", "RSS", "idleRss"], ["idle", "footprint", "idleFp"],
  [`held ${HOLD_S} s`, "RSS", "heldRss"], [`held ${HOLD_S} s`, "footprint", "heldFp"],
  ["peak", "RSS", "peakRss"], ["peak", "footprint", "peakFp"],
];
const fmt = (x) => (Number.isInteger(x) ? String(x) : x.toFixed(1));
const fallbackWhy = new Set();
const table = [];
const failures = [];
for (const [budget, metric, key] of ROWS) {
  const what = `${budget} ${metric}`;
  // Rust: its highest figure over the runs; any run without it is a FAIL.
  let rust;
  if (!rustF.length) rust = { miss: "no rust run in the file" };
  else {
    const missing = rustF.map((f, i) => (f[key].miss ? `${rustF.length > 1 ? `run ${i + 1}: ` : ""}${f[key].miss}` : null)).filter(Boolean);
    rust = missing.length ? { miss: missing.join("; ") } : { v: Math.max(...rustF.map((f) => f[key].v)) };
  }
  // TS and the limit: an absolute idle limit, else a share of TS's lowest.
  let ts = null, limit, limitText;
  if (key.startsWith("idle")) {
    limit = key === "idleRss" ? IDLE_RSS_LIMIT_MIB : IDLE_FOOTPRINT_LIMIT_MIB;
    limitText = `<= ${fmt(limit)}`;
  } else {
    const have = tsF.map((f) => f[key]).filter((x) => !x.miss);
    if (have.length) ts = { v: Math.min(...have.map((x) => x.v)) };
    else {
      const why = !tsF.length ? "no ts run in the file" : tsF.map((f, i) => `${runName("ts", i, tsF.length)}: ${f[key].miss}`).join("; ");
      ts = { v: TS_FALLBACK_MIB[key.startsWith("held") ? "held" : "peak"], fallback: why };
      fallbackWhy.add(`${what}: ${why}`);
    }
    const share = key.startsWith("held") ? HELD_SHARE : 1;
    limit = ts.v * share;
    limitText = `<= ${fmt(limit)}${share === 1 ? " (TS)" : ` (${share * 100}% of TS)`}`;
  }
  let verdict = "PASS";
  if (rust.miss) { verdict = "FAIL"; failures.push(`${what}: Rust figure missing: ${rust.miss}`); }
  if (ts?.fallback && requireTs) { verdict = "FAIL"; failures.push(`${what}: no TS figure (--require-ts): ${ts.fallback}`); }
  if (!rust.miss && rust.v > limit) { verdict = "FAIL"; failures.push(`${what}: Rust ${fmt(rust.v)} MiB > ${fmt(limit)} MiB`); }
  table.push([budget, metric, rust.miss ? "missing" : fmt(rust.v), ts ? `${fmt(ts.v)}${ts.fallback ? " fallback" : ""}` : "-", limitText, verdict]);
}

// ---------- print ----------
const head = ["budget", "figure", "rust MiB", "TS MiB", "limit MiB", "verdict"];
const width = head.map((h, c) => Math.max(h.length, ...table.map((r) => r[c].length)));
const line = (cells) => `| ${cells.map((s, c) => s.padEnd(width[c])).join(" | ")} |`;
const out = [`F07 memory budget: ${file}`, `runs: rust ${runs.rust.length}, ts ${runs.ts.length}${requireTs ? " (--require-ts)" : ""}`, ""];
out.push(line(head), line(width.map((w) => "-".repeat(w))), ...table.map(line), "");
const notes = [];
if (fallbackWhy.size) {
  notes.push(`TS fallback: the rows marked "fallback" use the 23 Nov TS run (rust/parity/perf.md baseline A: ${TS_FALLBACK_MIB.held} MiB RSS after the sequence, ${TS_FALLBACK_MIB.peak} MiB peak; its footprint wasn't recorded, so its RSS stands in)${requireTs ? "" : ". --require-ts makes them FAIL"}. Why:`);
  for (const w of fallbackWhy) notes.push(`  - ${w}`);
}
for (const n of badLines) failures.push(`line ${n} of the file is not JSON (a cut-off run?)`);
if (ignored.size) notes.push(`ignored phase lines labelled ${[...ignored].join(", ")} (only "rust" and "ts" are judged)`);
const names = (r) => (Array.isArray(r.phases) ? r.phases.map((s) => s?.name) : []);
const base = runs.rust[0] ?? runs.ts[0];
for (const [k, list] of Object.entries(runs)) {
  list.forEach((r, i) => {
    const a = names(base), b = names(r);
    const d = Array.from({ length: Math.max(a.length, b.length) }, (_, j) => j).find((j) => a[j] !== b[j]);
    if (r !== base && d !== undefined) notes.push(`warning: ${runName(k, i, list.length)}'s steps differ from the first run's (a different world?): step ${d + 1} is ${JSON.stringify(b[d] ?? null)}, not ${JSON.stringify(a[d] ?? null)}`);
  });
}
if (notes.length) out.push(...notes, "");
if (failures.length) {
  out.push(`FAIL: F07 memory budget: ${failures.length} problem${failures.length === 1 ? "" : "s"}:`);
  for (const f of failures) out.push(`  - ${f}`);
} else {
  out.push(`PASS: F07 memory budget met on all ${table.length} rows${fallbackWhy.size ? " (some TS figures are the 23 Nov fallback)" : ""}`);
}
console.log(out.join("\n"));
process.exitCode = failures.length ? 1 : 0;
