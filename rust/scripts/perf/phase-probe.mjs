// Memory per phase: which request kind grows memory, on one fresh server, and
// what the server still holds after the last one.
// usage: node phase-probe.mjs <base> <pid> <label>
// Steps run in order. Each records its time (ms), the peak RSS (sampled every
// 50 ms) and, 1.5 s after it ends, the RSS (afterMiB) and macOS's
// phys_footprint (footprintMiB). footprintPeakMiB is phys_footprint_peak so
// far: it only grows, so the last figure is the run's peak.
// After the last step, `held` records RSS and footprint 5 s and PERF_HOLD_S
// seconds (default 30) after it ended; PERF_HOLD_S=0 skips that wait.
// PERF_QUERY sets the search word (default useEffect).
//
// Why footprint too: on macOS, RSS keeps counting the pages an allocator has
// handed back with MADV_FREE_REUSABLE until the kernel takes them, so it can
// stay high after the memory was given back. phys_footprint (footprint(1)) is
// what Activity Monitor's "Memory" column and the kernel's memory limits
// count. rust/parity/perf.md ("F04") has the cases where the two disagree.
// Every figure is MiB summed over the server's process tree (a peak summed
// that way is an upper bound when the tree has more than one process).
// Footprint figures are null where footprint(1) doesn't exist (Linux).
import { execFileSync } from "node:child_process";

const [base, pidArg, label] = process.argv.slice(2);
const pid = Number(pidArg);
const query = encodeURIComponent(process.env.PERF_QUERY || "useEffect");
const holdS = Number(process.env.PERF_HOLD_S ?? 30);
if (!base || !Number.isInteger(pid) || !(holdS >= 0)) {
  console.error("usage: node phase-probe.mjs <base> <pid> <label>   (PERF_HOLD_S >= 0)");
  process.exit(2);
}
const MiB = 1024 * 1024;
const tree = (p) => { let k = ""; try { k = execFileSync("pgrep", ["-P", String(p)], { encoding: "utf8" }); } catch { /* none */ } return [p, ...k.split("\n").filter(Boolean).flatMap((x) => tree(Number(x)))]; };
const rss = () => { try { return execFileSync("ps", ["-o", "rss=", "-p", tree(pid).join(",")], { encoding: "utf8" }).split("\n").filter(Boolean).reduce((a, s) => a + Number(s) / 1024, 0); } catch { return 0; } };

// footprint(1) prints, with --noCategories -f bytes, among other lines:
//     phys_footprint: 1261808 B
//     phys_footprint_peak: 1294576 B
// One call per process: a call naming several can fail on one of them.
const FOOTPRINT = /^ *phys_footprint: (\d+) B$/m;
const FOOTPRINT_PEAK = /^ *phys_footprint_peak: (\d+) B$/m;
let haveFootprint = process.platform === "darwin";
function footprint() {
  let now = 0, peak = 0, seen = 0;
  for (const p of haveFootprint ? tree(pid) : []) {
    let out;
    try {
      out = execFileSync("footprint", ["--noCategories", "-f", "bytes", String(p)], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
    } catch (e) {
      if (e.code === "ENOENT") haveFootprint = false; // no footprint(1)
      continue; // or the process is gone
    }
    const a = FOOTPRINT.exec(out), b = FOOTPRINT_PEAK.exec(out);
    if (!a || !b) continue;
    now += Number(a[1]); peak += Number(b[1]); seen++;
  }
  return seen ? { footprintMiB: Math.round(now / MiB), footprintPeakMiB: Math.round(peak / MiB) } : { footprintMiB: null, footprintPeakMiB: null };
}

let peak = 0; const t = setInterval(() => { peak = Math.max(peak, rss()); }, 50);
const get = async (p) => { const r = await fetch(base + p); await r.arrayBuffer(); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const ws = await (await fetch(base + "/api/workspaces")).json(); const w = ws.workspaces[0]; const root = encodeURIComponent(w.rootPath);
const list = (await (await fetch(`${base}/api/sessions/all?dir=${root}&limit=200`)).json()).sessions.sort((a, b) => a.fileSize - b.fileSize);
const big = list[list.length - 1].sessionId;
const bigMb = Math.round(list[list.length - 1].fileSize / 1e6);
const phases = [
  ["idle", async () => {}],
  ["session list \u00d710", async () => { for (let i = 0; i < 10; i++) await get(`/api/sessions/all?dir=${root}&limit=200`); }],
  [`every transcript once (${list.length})`, async () => { for (const s of list) await get(`/api/sessions/transcript/${s.sessionId}?dir=${root}`); }],
  [`${bigMb} MB transcript \u00d73`, async () => { for (let i = 0; i < 3; i++) await get(`/api/sessions/transcript/${big}?dir=${root}`); }],
  [`${bigMb} MB page of 50 \u00d73`, async () => { for (let i = 0; i < 3; i++) await get(`/api/sessions/${big}/transcript?limit=50&dir=${root}`); }],
  ["search \u00d73", async () => { for (let i = 0; i < 3; i++) await get(`/api/sessions/search?q=${query}&dir=${root}`); }],
  ["session list, 8 at once for 3 s", async () => { const end = Date.now() + 3000; await Promise.all(Array.from({ length: 8 }, async () => { while (Date.now() < end) await get(`/api/sessions/all?dir=${root}&limit=200`); })); }],
  [`${bigMb} MB transcript, 4 at once`, async () => { await Promise.all(Array.from({ length: 4 }, () => get(`/api/sessions/transcript/${big}?dir=${root}`))); }],
  ["cost overview \u00d73", async () => { for (let i = 0; i < 3; i++) await get(`/api/cost/overview`); }],
];
const out = [];
let lastEnd = 0;
for (const [name, fn] of phases) {
  peak = rss(); const t0 = performance.now(); await fn(); lastEnd = performance.now();
  await sleep(1500);
  out.push({ name, ms: Math.round(lastEnd - t0), peakMiB: Math.round(peak), afterMiB: Math.round(rss()), ...footprint() });
}
clearInterval(t);
// What the server still holds once it has been left alone.
const held = [];
for (const s of holdS > 0 ? [...new Set([Math.min(5, holdS), holdS])] : []) {
  await sleep(Math.max(0, lastEnd + s * 1000 - performance.now()));
  const r = Math.round(rss()); const f = footprint();
  held.push({ s, rssMiB: r, footprintMiB: f.footprintMiB });
}
const fpPeak = footprint().footprintPeakMiB ?? out[out.length - 1].footprintPeakMiB;
console.log(JSON.stringify({ label, phases: out, held, footprintPeakMiB: fpPeak }));
