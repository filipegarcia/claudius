// API benchmark against one running backend (TS `next start` or the Rust
// release binary), same world for both. Prints one JSON object.
// usage: node bench.mjs <baseURL> <server-pid> <label>
// PERF_QUERY sets the search word (default useEffect, which the synthetic
// world plants in 17 files).
// Each timed series also records cpuMs: the server tree's user + system CPU
// over the series divided by its request count. Unlike the wall-clock
// figures it barely moves with the machine's load (see README.md).
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const [base, pidArg, label] = process.argv.slice(2);
const query = encodeURIComponent(process.env.PERF_QUERY || "useEffect");
const rootPid = Number(pidArg);

// ---------- process tree: RSS and CPU time ----------
function tree(pid) {
  const out = [pid];
  let kids = "";
  try { kids = execFileSync("pgrep", ["-P", String(pid)], { encoding: "utf8" }); } catch { /* none */ }
  for (const k of kids.split("\n").filter(Boolean)) out.push(...tree(Number(k)));
  return out;
}
function psSum(field) {
  const pids = tree(rootPid);
  let out = "";
  try { out = execFileSync("ps", ["-o", `${field}=`, "-p", pids.join(",")], { encoding: "utf8" }); } catch { return 0; }
  return out.split("\n").filter(Boolean).map((s) => s.trim()).reduce((a, s) => {
    if (field === "rss") return a + Number(s) / 1024; // MiB
    // cputime: [[dd-]hh:]mm:ss.cc
    const parts = s.split(/[-:]/).map(Number);
    let sec = 0; for (const p of parts) sec = sec * 60 + p;
    return a + sec;
  }, 0);
}
// CPU seconds of the live tree. macOS's ps prints centiseconds; Linux's
// prints whole seconds, so there it reads /proc/<pid>/stat: utime and stime
// (fields 14 and 15) in clock ticks, counted from the last ")" because the
// command name (field 2) may hold spaces. Neither counts a child that
// started and exited between two samples (git for git status).
const linux = process.platform === "linux";
const hz = linux ? Number(execFileSync("getconf", ["CLK_TCK"], { encoding: "utf8" })) || 100 : 0;
function procCpu(pid) {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    const f = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
    return (Number(f[11]) + Number(f[12])) / hz;
  } catch { return 0; }
}
const rss = () => psSum("rss");
const cpu = () => (linux ? tree(rootPid).reduce((a, p) => a + procCpu(p), 0) : psSum("time"));
let peakRss = 0;
const sampler = setInterval(() => { peakRss = Math.max(peakRss, rss()); }, 250);

// ---------- requests ----------
async function hit(path) {
  const t = performance.now();
  const res = await fetch(base + path);
  const buf = await res.arrayBuffer();
  return { ms: performance.now() - t, status: res.status, bytes: buf.byteLength };
}
const pct = (xs, p) => { const s = [...xs].sort((a, b) => a - b); return s[Math.min(s.length - 1, Math.floor((p / 100) * s.length))]; };
const r1 = (x) => Math.round(x * 10) / 10;
const r2 = (x) => Math.round(x * 100) / 100;
// CPU ms per request over a series; ps's 10 ms steps make it exact to 10 / n.
const perReq = (cpuSec, n) => (n > 0 ? r2((cpuSec * 1000) / n) : null);

async function sequential(name, path, n, warm = 2) {
  const first = await hit(path); // first call on a fresh server: cold caches
  for (let i = 0; i < warm; i++) await hit(path);
  const ms = []; let bytes = 0; const statuses = new Set([first.status]);
  const cpuBefore = cpu();
  for (let i = 0; i < n; i++) { const r = await hit(path); ms.push(r.ms); bytes = r.bytes; statuses.add(r.status); }
  const cpuMs = perReq(cpu() - cpuBefore, n);
  return { name, n, first: r1(first.ms), p50: r1(pct(ms, 50)), p95: r1(pct(ms, 95)), cpuMs, max: r1(Math.max(...ms)), bytes, status: [...statuses].join(",") };
}

async function concurrent(name, path, c, seconds) {
  const cpuBefore = cpu();
  const end = performance.now() + seconds * 1000; let done = 0, errors = 0; const ms = [];
  await Promise.all(Array.from({ length: c }, async () => {
    while (performance.now() < end) {
      try { const r = await hit(path); ms.push(r.ms); if (r.status === 200) done++; else errors++; } catch { errors++; }
    }
  }));
  const cpuMs = perReq(cpu() - cpuBefore, ms.length);
  return { name, c, rps: Math.round(done / seconds), p50: r1(pct(ms, 50)), p95: r1(pct(ms, 95)), cpuMs, errors };
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ---------- run ----------
const rssStart = rss();
const ws = await (await fetch(base + "/api/workspaces")).json();
const w = ws.workspaces[0];
const root = encodeURIComponent(w.rootPath);
const list = await (await fetch(`${base}/api/sessions/all?dir=${root}&limit=200`)).json();
const bySize = [...list.sessions].sort((a, b) => a.fileSize - b.fileSize);
const median = bySize[Math.floor(bySize.length / 2)];
const largest = bySize[bySize.length - 1];

const cpu0 = cpu();
const seq = [];
seq.push(await sequential("workspaces", "/api/workspaces", 300));
seq.push(await sequential(`session list (${list.sessions.length})`, `/api/sessions/all?dir=${root}&limit=200`, 50));
seq.push(await sequential(`transcript, median (${(median.fileSize / 1e6).toFixed(1)} MB)`, `/api/sessions/transcript/${median.sessionId}?dir=${root}`, 20));
seq.push(await sequential(`transcript page of 50, median`, `/api/sessions/${median.sessionId}/transcript?limit=50&dir=${root}`, 30));
seq.push(await sequential(`transcript page of 50, largest (${(largest.fileSize / 1e6).toFixed(0)} MB)`, `/api/sessions/${largest.sessionId}/transcript?limit=50&dir=${root}`, 10));
seq.push(await sequential(`transcript, largest (${(largest.fileSize / 1e6).toFixed(0)} MB)`, `/api/sessions/transcript/${largest.sessionId}?dir=${root}`, 5, 1));
seq.push(await sequential("search all sessions", `/api/sessions/search?q=${query}&dir=${root}`, 10, 1));
seq.push(await sequential("git status", `/api/workspaces/${w.id}/git/status`, 30));
seq.push(await sequential("files, repo root", `/api/workspaces/${w.id}/files?path=`, 100));
seq.push(await sequential("files, name search", `/api/workspaces/${w.id}/files?search=route`, 20));
seq.push(await sequential("cost overview", "/api/cost/overview", 10, 1));
const conc = [];
conc.push(await concurrent("workspaces", "/api/workspaces", 32, 5));
conc.push(await concurrent("session list", `/api/sessions/all?dir=${root}&limit=200`, 8, 5));
conc.push(await concurrent("files, repo root", `/api/workspaces/${w.id}/files?path=`, 16, 5));
const cpuBench = cpu() - cpu0;
const rssAfter = rss();

// idle: 15 s with no requests
const cpuI = cpu(); await sleep(15000); const cpuIdle = cpu() - cpuI;
clearInterval(sampler);
console.log(JSON.stringify({ label, rssStartMiB: r1(rssStart), rssAfterMiB: r1(rssAfter), peakRssMiB: r1(peakRss), cpuBenchSec: r1(cpuBench), cpuIdle15sSec: Math.round(cpuIdle * 100) / 100, procs: tree(rootPid).length, seq, conc }));
