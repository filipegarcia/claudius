// Head-of-line blocking: latency of a tiny request (/api/workspaces) on its
// own for 4 s, then for 12 s while 2 clients keep loading the largest
// transcript (107 MB in the perf world). usage: node hol-probe.mjs <base> <pid> <label>
const [base, , label] = process.argv.slice(2);
const get = async (p) => { const t = performance.now(); const r = await fetch(base + p); await r.arrayBuffer(); return performance.now() - t; };
const ws = await (await fetch(base + "/api/workspaces")).json(); const root = encodeURIComponent(ws.workspaces[0].rootPath);
const list = (await (await fetch(`${base}/api/sessions/all?dir=${root}&limit=200`)).json()).sessions.sort((a, b) => a.fileSize - b.fileSize);
const heavy = `/api/sessions/transcript/${list[list.length - 1].sessionId}?dir=${root}`;
const pct = (xs, p) => { const s = [...xs].sort((a, b) => a - b); return s[Math.min(s.length - 1, Math.floor((p / 100) * s.length))]; };
const r1 = (x) => Math.round(x * 10) / 10;
async function probe(seconds) { const ms = []; const end = performance.now() + seconds * 1000; while (performance.now() < end) ms.push(await get("/api/workspaces")); return ms; }
await get(heavy); for (let i = 0; i < 20; i++) await get("/api/workspaces"); // warm
const quiet = await probe(4);
let stop = false; let heavyDone = 0;
const loaders = Array.from({ length: 2 }, async () => { while (!stop) { await get(heavy); heavyDone++; } });
const loaded = await probe(12); stop = true; await Promise.all(loaders);
const sum = (ms) => ({ n: ms.length, p50: r1(pct(ms, 50)), p95: r1(pct(ms, 95)), p99: r1(pct(ms, 99)), max: r1(Math.max(...ms)), over100: ms.filter((x) => x > 100).length });
console.log(JSON.stringify({ label, hol: { quiet: sum(quiet), loaded: sum(loaded), heavyLoads: heavyDone } }));
