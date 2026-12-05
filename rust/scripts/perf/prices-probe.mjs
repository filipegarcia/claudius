// Do the cost answers hold still? On a fresh server: the price table's status
// (GET /api/cost/refresh-prices), the cost overview, a wait longer than the
// 5 s LiteLLM fetch budget (so a background fetch the first call started has
// landed or failed), the overview again, the status again. The two overviews
// must be byte-identical apart from generatedAt; the probe exits 1 when they
// aren't. setup-world.sh's seeded price cache is what keeps them so (status
// source "cache"): without it the first call starts a fetch of LiteLLM's
// table, and once it lands the next answers use its prices.
// usage: node prices-probe.mjs <base> <pid> <label>   (run-backend.sh's PROBE)
// PERF_PRICES_WAIT_S sets the wait (default 6).
// To also show that no fetch is tried, give the server a proxy that logs and
// refuses: NODE_USE_ENV_PROXY=1 HTTPS_PROXY=http://127.0.0.1:<port> (both
// backends then send every outbound https request through it as CONNECT).
import { createHash } from "node:crypto";

const [base, , label] = process.argv.slice(2);
const waitS = Number(process.env.PERF_PRICES_WAIT_S ?? 6);
if (!base || !(waitS >= 0)) {
  console.error("usage: node prices-probe.mjs <base> <pid> <label>   (PERF_PRICES_WAIT_S >= 0)");
  process.exit(2);
}
const text = async (p) => { const r = await fetch(base + p); const t = await r.text(); if (r.status !== 200) throw new Error(`${r.status} ${p}: ${t.slice(0, 200)}`); return t; };
const status = async () => JSON.parse(await text("/api/cost/refresh-prices"));
// generatedAt is the overview's first key and the time of the answer.
const overview = async () => (await text("/api/cost/overview")).replace(/^\{"generatedAt":\d+,/, "{");
const sha = (s) => createHash("sha256").update(s).digest("hex");

const before = await status();
const t0 = performance.now();
const first = await overview();
const firstMs = Math.round(performance.now() - t0);
await new Promise((r) => setTimeout(r, waitS * 1000));
const second = await overview();
const after = await status();
const same = first === second;
console.log(JSON.stringify({ label, prices: [before, after], overview: { firstMs, bytes: [Buffer.byteLength(first), Buffer.byteLength(second)], sha256: [sha(first), sha(second)], same } }));
if (!same) {
  console.error("the cost overview changed between two calls (generatedAt masked)");
  process.exit(1);
}
