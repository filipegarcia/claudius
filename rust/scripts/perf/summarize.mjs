// Markdown tables from a results dir (what rust/parity/perf.md records).
// Medians and p95s are the mean of the bench rounds; "first" is round 1's
// first call on a fresh server; start-up is the median of every cold start.
// "CPU ms" (the server's CPU per request, mean of the rounds) is shown only
// when the rows carry bench.mjs's cpuMs; the phase probe's footprint columns
// and "held" table only when it recorded them; the paired A/B tables only
// when the dir has perf-ab.jsonl (run-ab.sh). Older results print as before.
// usage: node summarize.mjs <results-dir>
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";

const dir = process.argv[2];
if (!dir) {
  console.error("usage: node summarize.mjs <results-dir>");
  process.exit(2);
}
const load = (f) => {
  const p = path.join(dir, f);
  if (!existsSync(p)) return [];
  return readFileSync(p, "utf8").split("\n").filter((l) => l.startsWith("{")).map((l) => JSON.parse(l));
};
const results = load("perf-results.jsonl");
const phases = load("perf-phases.jsonl").filter((x) => x.phases);
const hol = load("perf-hol.jsonl").filter((x) => x.hol);
const combo = load("perf-combo.jsonl");
const ab = load("perf-ab.jsonl").filter((x) => x.labels);

const kinds = ["ts", "rust"].filter((k) => results.some((r) => r.kind === k || r.label === k));
const mean = (xs) => xs.reduce((a, b) => a + b, 0) / xs.length;
// The mean of a field over the rounds that recorded it (NaN when none did).
const meanOf = (xs, f) => mean(xs.map((x) => x[f]).filter((v) => typeof v === "number"));
const hasCpu = (xs) => xs.some((x) => typeof x?.cpuMs === "number");
const median = (xs) => { const s = [...xs].sort((a, b) => a - b); return s[Math.floor(s.length / 2)]; };
const f1 = (x) => (x === undefined || Number.isNaN(x) ? "-" : (Math.round(x * 10) / 10).toString());
const f2 = (x) => (typeof x !== "number" || Number.isNaN(x) ? "-" : (Math.round(x * 100) / 100).toString());
const kb = (b) => (b >= 1e6 ? `${(b / 1e6).toFixed(2)} MB` : `${(b / 1e3).toFixed(1)} KB`);
const row = (cells) => `| ${cells.join(" | ")} |`;
const head = (cells) => row(cells) + "\n" + row(cells.map(() => "---"));
const out = [];

// The bench tables, when the dir has bench results (an A/B-only dir has none).
if (results.length) {
  // ---------- start-up ----------
  out.push("**Start-up** (ms to the first `/api/workspaces` answer; median of every cold start)\n");
  out.push(head(["backend", "median ms", "runs", "all runs"]));
  for (const k of kinds) {
    const ms = results.filter((r) => r.kind === k).map((r) => r.readyMs);
    out.push(row([k, String(median(ms)), String(ms.length), ms.join(", ")]));
  }

  // ---------- sequential requests ----------
  const benches = (k) => results.filter((r) => r.label === k && r.seq);
  const seqCpu = hasCpu(results.flatMap((r) => r.seq ?? []));
  const concCpu = hasCpu(results.flatMap((r) => r.conc ?? []));
  out.push(`\n**Requests, one at a time** (ms; p50 and p95 are the mean of the rounds, first is round 1's first call${seqCpu ? "; CPU ms is the server's CPU per timed call, mean of the rounds" : ""})\n`);
  const cols = ["request", "response"];
  for (const k of kinds) cols.push(`${k} p50`, `${k} p95`, `${k} first`, ...(seqCpu ? [`${k} CPU ms`] : []));
  out.push(head(cols));
  const names = benches(kinds[0])[0]?.seq.map((s) => s.name) ?? [];
  for (const name of names) {
    const cells = [name];
    let bytes;
    const vals = [];
    for (const k of kinds) {
      const runs = benches(k).map((b) => b.seq.find((s) => s.name === name)).filter(Boolean);
      bytes = bytes ?? runs[0]?.bytes;
      vals.push(f1(mean(runs.map((s) => s.p50))), f1(mean(runs.map((s) => s.p95))), f1(runs[0]?.first));
      if (seqCpu) vals.push(f2(meanOf(runs, "cpuMs")));
    }
    cells.push(bytes === undefined ? "-" : kb(bytes), ...vals);
    out.push(row(cells));
  }

  // ---------- concurrent ----------
  out.push(`\n**Requests, many at once** (5 s of back-to-back requests from c clients; mean of the rounds${concCpu ? "; CPU ms is the server's CPU per request answered" : ""})\n`);
  const ccols = ["request", "clients"];
  for (const k of kinds) ccols.push(`${k} req/s`, `${k} p50 ms`, `${k} p95 ms`, ...(concCpu ? [`${k} CPU ms`] : []));
  out.push(head(ccols));
  for (const c of benches(kinds[0])[0]?.conc ?? []) {
    const cells = [c.name, String(c.c)];
    for (const k of kinds) {
      const runs = benches(k).map((b) => b.conc.find((x) => x.name === c.name)).filter(Boolean);
      cells.push(String(Math.round(mean(runs.map((x) => x.rps)))), f1(mean(runs.map((x) => x.p50))), f1(mean(runs.map((x) => x.p95))));
      if (concCpu) cells.push(f2(meanOf(runs, "cpuMs")));
    }
    out.push(row(cells));
  }

  // ---------- memory and CPU over the bench ----------
  out.push("\n**Memory and CPU over the bench** (MiB of the server's process tree; mean of the rounds)\n");
  out.push(head(["backend", "RSS at start", "RSS after", "peak RSS", "CPU s (bench)", "CPU s (15 s idle)", "processes"]));
  for (const k of kinds) {
    const b = benches(k);
    out.push(row([k, f1(mean(b.map((x) => x.rssStartMiB))), f1(mean(b.map((x) => x.rssAfterMiB))), f1(mean(b.map((x) => x.peakRssMiB))),
      f1(mean(b.map((x) => x.cpuBenchSec))), String(Math.round(mean(b.map((x) => x.cpuIdle15sSec)) * 100) / 100), String(b[0]?.procs ?? "-")]));
  }
}

// ---------- phases ----------
if (phases.length) {
  const pk = phases.map((p) => p.label);
  // phase-probe.mjs since F04b: macOS phys_footprint per step, and what is
  // held 5 s / 30 s after the last step.
  const fp = phases.some((p) => p.phases.some((s) => typeof s.footprintMiB === "number"));
  out.push(`\n**Memory per step** (phase probe, one fresh server each; MiB held 1.5 s after the step, and the step's peak${fp ? "; footprint is macOS's phys_footprint 1.5 s after the step" : ""})\n`);
  const hc = ["step"];
  for (const k of pk) hc.push(`${k} after`, `${k} peak`, ...(fp ? [`${k} footprint`] : []));
  out.push(head(hc));
  for (let i = 0; i < phases[0].phases.length; i++) {
    const cells = [phases[0].phases[i].name];
    for (const p of phases) {
      cells.push(String(p.phases[i]?.afterMiB ?? "-"), String(p.phases[i]?.peakMiB ?? "-"));
      if (fp) cells.push(String(p.phases[i]?.footprintMiB ?? "-"));
    }
    out.push(row(cells));
  }
  const held = phases.filter((p) => Array.isArray(p.held));
  if (held.length) {
    const secs = [...new Set(held.flatMap((p) => p.held.map((h) => h.s)))].sort((a, b) => a - b);
    out.push("\n**Held after the sequence** (MiB, *s* seconds after the last step ended; the peaks are over the whole probe, footprint's from phys_footprint_peak)\n");
    out.push(head(["backend", ...secs.flatMap((s) => [`RSS +${s} s`, `footprint +${s} s`]), "peak RSS", "peak footprint"]));
    for (const p of held) {
      const at = (s) => p.held.find((h) => h.s === s);
      out.push(row([p.label, ...secs.flatMap((s) => [String(at(s)?.rssMiB ?? "-"), String(at(s)?.footprintMiB ?? "-")]),
        String(Math.max(...p.phases.map((s) => s.peakMiB))), String(p.footprintPeakMiB ?? "-")]));
    }
  }
}

// ---------- head-of-line ----------
if (hol.length) {
  out.push("\n**A tiny request while two clients load the largest transcript** (`/api/workspaces`, ms)\n");
  out.push(head(["backend", "when", "n", "p50", "p95", "p99", "max", "over 100 ms", "heavy loads done"]));
  for (const h of hol) {
    for (const [when, s] of [["quiet, 4 s", h.hol.quiet], ["loaded, 12 s", h.hol.loaded]]) {
      out.push(row([h.label, when, String(s.n), f1(s.p50), f1(s.p95), f1(s.p99), f1(s.max), String(s.over100), when.startsWith("loaded") ? String(h.hol.heavyLoads) : ""]));
    }
  }
}

// ---------- combo ----------
const cb = combo.filter((c) => c.seq);
if (cb.length) {
  const c = cb[0];
  out.push(`\n**${c.label}** (one run): RSS ${f1(c.rssStartMiB)} MiB at start, ${f1(c.rssAfterMiB)} after, ${f1(c.peakRssMiB)} peak; CPU ${f1(c.cpuBenchSec)} s; ${c.procs} processes\n`);
  const comboCpu = hasCpu(c.seq);
  out.push(head(["request", "p50", "p95", "first", ...(comboCpu ? ["CPU ms"] : [])]));
  for (const s of c.seq) out.push(row([s.name, f1(s.p50), f1(s.p95), f1(s.first), ...(comboCpu ? [f2(s.cpuMs)] : [])]));
  for (const p of combo.filter((x) => x.page)) out.push(`\nPage ${p.page}: median ${f1(p.medianSec * 1000)} ms`);
}

// ---------- paired A/B (run-ab.sh) ----------
if (ab.length) {
  const L = ab[0].labels;
  // The true median (the mean of the middle two for an even count).
  const med = (xs) => { const v = [...xs].sort((a, b) => a - b); const m = Math.floor(v.length / 2); return v.length % 2 ? v[m] : (v[m - 1] + v[m]) / 2; };
  const runs = ab.filter((r) => r.labels.join() === L.join());
  const pc = (x) => (typeof x !== "number" || Number.isNaN(x) ? "-" : `${x >= 1 ? "+" : ""}${f1((x - 1) * 100)}%`);
  const loads = runs.flatMap((r) => r.load ?? []);
  out.push(`\n**Paired A/B** (${runs.length} run${runs.length === 1 ? "" : "s"}${loads.length ? `, load average ${Math.min(...loads)}-${Math.max(...loads)}` : ""}; medians over the runs; "${L[0]}" is the base; a ratio is the median of the per-call (or per-window) ratios: under 0% is faster for ms, over 0% for req/s)\n`);
  const others = L.slice(1);
  const perRun = (rows, k) => rows.map((x) => pc(x.ratio[k])).join(", ");
  out.push(head(["request", ...L.map((l) => `${l} p50 ms`), ...others.map((l) => `${l} / ${L[0]}`), "per run"]));
  for (const s of runs[0].seq) {
    const rs = runs.map((r) => r.seq.find((x) => x.name === s.name)).filter(Boolean);
    out.push(row([s.name, ...L.map((_, k) => f1(med(rs.map((x) => x.p50[k])))), ...others.map((_, k) => pc(med(rs.map((x) => x.ratio[k + 1])))),
      others.map((l, k) => (others.length > 1 ? `${l}: ` : "") + perRun(rs, k + 1)).join("; ")]));
  }
  for (const c of runs[0].conc) {
    const rs = runs.map((r) => r.conc.find((x) => x.name === c.name)).filter(Boolean);
    out.push(row([`${c.name}, ${c.c} at once (req/s)`, ...L.map((_, k) => String(Math.round(med(rs.map((x) => x.rps[k]))))), ...others.map((_, k) => pc(med(rs.map((x) => x.ratio[k + 1])))),
      others.map((l, k) => (others.length > 1 ? `${l}: ` : "") + perRun(rs, k + 1)).join("; ")]));
  }
}

console.log(out.join("\n"));
