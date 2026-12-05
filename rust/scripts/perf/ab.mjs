// Paired request timings: two or more servers running side by side on the
// same perf world. Each timed call goes to every server in turn (the order
// rotating), so a load swing on a shared machine hits all of them alike. The
// figure of merit is the median of the per-call ratios against the first
// server (ratio[0] is 1; under 1 is faster). The requests and their n are
// bench.mjs's. Prints one JSON line.
// usage: node ab.mjs <label>=<baseURL> <label>=<baseURL> [...]
//   run-ab.sh starts Rust binaries on a world and runs this; any servers on
//   one world will do (TS's `next start` too).
// PERF_QUERY  the search word (default useEffect)
// AB_ONLY     comma-separated request-name prefixes to time (default all);
//             the concurrent part then runs only with AB_CONC=1
// AB_N_SCALE  multiplies every n (default 1)
// AB_REPS     concurrent windows per server, 2 s each, alternating (default 4)
// Output: labels; load, the 1-minute load average at the start and the end;
// seq, per request: n, p50 per server (ms), ratio per server; conc, per
// request: c clients, req/s per server (median of the windows), ratio.
import { loadavg } from "node:os";

const vs = process.argv.slice(2).map((a) => { const i = a.indexOf("="); return { label: a.slice(0, i), base: a.slice(i + 1) }; });
if (vs.length < 2 || vs.some((v) => !v.label || !v.base) || new Set(vs.map((v) => v.label)).size !== vs.length) {
  console.error("usage: node ab.mjs <label>=<baseURL> <label>=<baseURL> [...]   (two or more, distinct labels)");
  process.exit(2);
}
const query = encodeURIComponent(process.env.PERF_QUERY || "useEffect");
const only = process.env.AB_ONLY ? process.env.AB_ONLY.split(",") : null;
const nScale = Number(process.env.AB_N_SCALE || 1);
const reps = Number(process.env.AB_REPS || 4);
if (!(nScale > 0) || !Number.isInteger(reps) || reps < 1) {
  console.error("AB_N_SCALE must be > 0 and AB_REPS a whole number >= 1");
  process.exit(2);
}
const load0 = loadavg()[0];
const hit = async (base, path) => {
  const t = performance.now();
  const r = await fetch(base + path); await r.arrayBuffer();
  if (r.status !== 200) throw new Error(`${r.status} ${base}${path}`);
  return performance.now() - t;
};
const med = (xs) => { const s = [...xs].sort((a, b) => a - b); const m = Math.floor(s.length / 2); return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2; };
const r1 = (x) => Math.round(x * 10) / 10;
const r4 = (x) => Math.round(x * 1e4) / 1e4;

const ws = await (await fetch(vs[0].base + "/api/workspaces")).json();
const w = ws.workspaces[0]; const root = encodeURIComponent(w.rootPath);
// Every perf world has the same workspace id, so compare the root path too.
for (const v of vs) {
  const x = (await (await fetch(v.base + "/api/workspaces")).json()).workspaces[0];
  if (x.id !== w.id || x.rootPath !== w.rootPath) throw new Error(`${v.label} serves another world (${x.rootPath})`);
}
const list = await (await fetch(`${vs[0].base}/api/sessions/all?dir=${root}&limit=200`)).json();
const by = [...list.sessions].sort((a, b) => a.fileSize - b.fileSize);
const median = by[Math.floor(by.length / 2)], largest = by[by.length - 1];
// [name, path, n, warm-up calls], as bench.mjs's sequential series.
const kinds = [
  ["workspaces", "/api/workspaces", 300, 2],
  [`session list (${list.sessions.length})`, `/api/sessions/all?dir=${root}&limit=200`, 50, 2],
  [`transcript, median (${(median.fileSize / 1e6).toFixed(1)} MB)`, `/api/sessions/transcript/${median.sessionId}?dir=${root}`, 20, 2],
  ["transcript page of 50, median", `/api/sessions/${median.sessionId}/transcript?limit=50&dir=${root}`, 30, 2],
  [`transcript page of 50, largest (${(largest.fileSize / 1e6).toFixed(0)} MB)`, `/api/sessions/${largest.sessionId}/transcript?limit=50&dir=${root}`, 10, 2],
  [`transcript, largest (${(largest.fileSize / 1e6).toFixed(0)} MB)`, `/api/sessions/transcript/${largest.sessionId}?dir=${root}`, 5, 1],
  ["search all sessions", `/api/sessions/search?q=${query}&dir=${root}`, 10, 1],
  ["git status", `/api/workspaces/${w.id}/git/status`, 30, 2],
  ["files, repo root", `/api/workspaces/${w.id}/files?path=`, 100, 2],
  ["files, name search", `/api/workspaces/${w.id}/files?search=route`, 20, 2],
  ["cost overview", "/api/cost/overview", 10, 1],
];
const out = { labels: vs.map((v) => v.label), load: [], seq: [], conc: [] };
for (const [name, path, n0, warm] of kinds) {
  if (only && !only.some((o) => name.startsWith(o))) continue;
  const n = Math.max(1, Math.round(n0 * nScale));
  for (let i = 0; i < warm; i++) for (const v of vs) await hit(v.base, path);
  const ms = vs.map(() => []);
  for (let i = 0; i < n; i++) for (let j = 0; j < vs.length; j++) { const k = (i + j) % vs.length; ms[k].push(await hit(vs[k].base, path)); }
  out.seq.push({ name, n, p50: ms.map((m) => r1(med(m))), ratio: vs.map((_, k) => r4(med(ms[k].map((x, i) => x / ms[0][i])))) });
}
// req/s of c clients sending back-to-back requests for sec seconds.
const conc = async (base, path, c, sec) => {
  const end = performance.now() + sec * 1000; let done = 0;
  await Promise.all(Array.from({ length: c }, async () => { while (performance.now() < end) { const r = await fetch(base + path); await r.arrayBuffer(); if (r.status === 200) done++; } }));
  return done / sec;
};
const concKinds = [["workspaces", "/api/workspaces", 32], ["session list", `/api/sessions/all?dir=${root}&limit=200`, 8], ["files, repo root", `/api/workspaces/${w.id}/files?path=`, 16]];
for (const [name, path, c] of only && process.env.AB_CONC !== "1" ? [] : concKinds) {
  const rps = vs.map(() => []);
  for (let i = 0; i < reps; i++) for (let j = 0; j < vs.length; j++) { const k = (i + j) % vs.length; rps[k].push(await conc(vs[k].base, path, c, 2)); }
  out.conc.push({ name, c, rps: rps.map((x) => r1(med(x))), ratio: vs.map((_, k) => r4(med(rps[k].map((x, i) => x / rps[0][i])))) });
}
out.load = [r1(load0), r1(loadavg()[0])];
console.log(JSON.stringify(out));
