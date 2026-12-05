// RSS per phase: which request kind grows memory, on one fresh server.
// usage: node phase-probe.mjs <base> <pid> <label>
// Steps run in order; each records the peak RSS (sampled every 50 ms) and the
// RSS 1.5 s after it. PERF_QUERY sets the search word (default useEffect).
import { execFileSync } from "node:child_process";
const [base, pidArg, label] = process.argv.slice(2);
const query = encodeURIComponent(process.env.PERF_QUERY || "useEffect");
const tree = (p) => { let k = ""; try { k = execFileSync("pgrep", ["-P", String(p)], { encoding: "utf8" }); } catch {} return [p, ...k.split("\n").filter(Boolean).flatMap((x) => tree(Number(x)))]; };
const rss = () => { try { return execFileSync("ps", ["-o", "rss=", "-p", tree(Number(pidArg)).join(",")], { encoding: "utf8" }).split("\n").filter(Boolean).reduce((a, s) => a + Number(s) / 1024, 0); } catch { return 0; } };
let peak = 0; const t = setInterval(() => { peak = Math.max(peak, rss()); }, 50);
const get = async (p) => { const r = await fetch(base + p); await r.arrayBuffer(); };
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
for (const [name, fn] of phases) { peak = rss(); await fn(); await new Promise((r) => setTimeout(r, 1500)); out.push({ name, peakMiB: Math.round(peak), afterMiB: Math.round(rss()) }); }
clearInterval(t); console.log(JSON.stringify({ label, phases: out }));
