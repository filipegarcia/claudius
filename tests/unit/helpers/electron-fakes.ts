/**
 * Fake backends for the desktop app's tests: a `claudius` (a node script
 * behind an exec'ing sh wrapper, so its pid is the spawned pid) and a Next
 * standalone `server.js`. Each reports what it got to a JSON file named by
 * `FAKE_RS_REPORT` / `FAKE_NEXT_REPORT`.
 */
import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";

const FAKE_RS = String.raw`
const http = require("http");
const fs = require("fs");
const args = process.argv.slice(2);
const report = process.env.FAKE_RS_REPORT;
const mode = process.env.FAKE_RS_MODE || "ok";
const arg = (n) => { const i = args.indexOf(n); return i === -1 ? undefined : args[i + 1]; };
const events = [];
let stdinIsPipe = false;
// Node's "pipe" is a socketpair; "ignore" is /dev/null.
try { const st = fs.fstatSync(0); stdinIsPipe = st.isFIFO() || st.isSocket(); } catch {}
const write = () => fs.writeFileSync(report, JSON.stringify({
  pid: process.pid, args, cwd: process.cwd(), env: process.env, stdinIsPipe, events,
}));
const event = (e) => { events.push({ e, t: Date.now() }); write(); };
event("start");
process.on("exit", () => event("exit"));
if (mode === "exit-early") { process.stderr.write("fake: bind failed\n"); process.exit(3); }
process.stdout.write("fake line one\nfake line ");
process.stdout.write("two\nfake partial");
const server = http.createServer((req, res) => {
  if (req.url === "/api/rust/health") {
    if (mode === "unhealthy") { res.writeHead(503); res.end("starting"); return; }
    const pid = mode === "wrong-pid" ? process.pid + 100000 : process.pid;
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ ok: true, backend: "rust", version: "0.0.0-fake", pid }));
    return;
  }
  res.writeHead(200);
  res.end("fake page " + req.url);
});
server.listen(Number(arg("--port")), arg("--host") || "127.0.0.1");
const stop = (why) => {
  event(why);
  if (mode === "hang") return;
  server.close();
  setTimeout(() => process.exit(0), 10);
};
process.on("SIGTERM", () => stop("SIGTERM"));
process.on("SIGINT", () => stop("SIGINT"));
if (args.includes("--exit-on-stdin-eof")) {
  process.stdin.on("end", () => stop("stdin-eof"));
  process.stdin.resume();
}
`;

const FAKE_NEXT = String.raw`
const http = require("http");
const fs = require("fs");
const report = process.env.FAKE_NEXT_REPORT;
const prev = fs.existsSync(report) ? JSON.parse(fs.readFileSync(report, "utf8")) : [];
const me = { pid: process.pid, rustScheduler: process.env.CLAUDIUS_RUST_SCHEDULER ?? null, events: [] };
prev.push(me);
const write = () => fs.writeFileSync(report, JSON.stringify(prev));
const event = (e) => { me.events.push({ e, t: Date.now() }); write(); };
event("start");
const server = http.createServer((req, res) => { res.writeHead(200); res.end("next " + req.url); });
// "stuck": never binds, and ignores SIGTERM.
const stuck = process.env.FAKE_NEXT_MODE === "stuck";
if (stuck) setInterval(() => {}, 1000);
else server.listen(Number(process.env.PORT), process.env.HOSTNAME);
process.on("SIGTERM", () => { event("SIGTERM"); if (stuck) return; server.close(); setTimeout(() => process.exit(0), 10); });
`;

/** Write both under `root`: the binary, and a standalone tree in `appDir`. */
export function writeFakeBackends(root: string): { fakeBin: string; appDir: string } {
  const js = path.join(root, "fake-claudius.js");
  writeFileSync(js, FAKE_RS);
  const fakeBin = path.join(root, "claudius");
  writeFileSync(
    fakeBin,
    `#!/bin/sh\nexec ${JSON.stringify(process.execPath)} ${JSON.stringify(js)} "$@"\n`,
  );
  chmodSync(fakeBin, 0o755);
  const appDir = path.join(root, "standalone");
  mkdirSync(appDir);
  writeFileSync(path.join(appDir, "server.js"), FAKE_NEXT);
  return { fakeBin, appDir };
}
