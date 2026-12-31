/**
 * Embedded-server + HTTP/2-proxy smoke test.
 *
 * Runs the app's own start sequence (electron/start-sequence.ts): the embedded
 * backend with the HTTP/2 proxy in front of it, as the packaged app does. Then
 * asserts, over a real Node http2 client on the address the window would load:
 *   1. ALPN negotiated `h2` (the whole point: multiplexing, no 6-conn limit),
 *   2. `/api/heartbeat` returns 200 `{status:"ok"}` through the proxy,
 *   3. an SSE endpoint streams its first event through the proxy WITHOUT
 *      buffering (proves the pipe path that real-time session/notification
 *      streams depend on),
 *   4. the backend that answers is the chosen one (`/api/rust/health`),
 *   5. one embedded server was started, and stopping leaves no process.
 *
 * Runs in Node, no display server — CI can call it to catch the class of
 * runtime bugs `tsc --noEmit` misses (wrong appDir, missing standalone
 * server.js, proxy/cert regressions, buffered SSE). It CANNOT exercise
 * Electron's `certificate-error` trust path (no browser) — the packaged e2e
 * suite covers that.
 *
 * Prerequisites (see the `electron:smoke` script):
 *   - `next build` (output:'standalone') → `.next/standalone/server.js`
 *   - `node scripts/electron-gen-cert.mjs` → `build/cert/{cert,key}.pem`
 *   - `electron:compile` → `dist-electron/smoke.js`
 *
 * With `CLAUDIUS_BACKEND=rust` (N08) it boots the backend the way the app does
 * with that opt-in (electron/rust-server.ts: the `claudius` binary in front of
 * the standalone Next, from `CLAUDIUS_RS_BIN` or rust/target/release/claudius),
 * and fails if that fell back to the TS server.
 */
import fs from "node:fs";
import http2 from "node:http2";
import path from "node:path";

import { descendantsOf, describeProcs, listProcesses } from "./process-tree";
import { backendChoice, consoleLog } from "./rust-server";
import { defaultAppDir } from "./server";
import { createStartSequence, LISTENING_LINE, startEffects } from "./start-sequence";

const TIMEOUT_MS = 30_000;
const SSE_FIRST_EVENT_TIMEOUT_MS = 10_000;
/** How long processes get to go once the sequence says it stopped. */
const LEFTOVER_GRACE_MS = 5_000;

/** One-shot HTTP/2 GET over the proxy. Resolves status + body + negotiated ALPN. */
function h2Get(
  client: http2.ClientHttp2Session,
  reqPath: string,
): Promise<{ status: number; body: string }> {
  return new Promise((resolve, reject) => {
    const req = client.request({ ":path": reqPath, ":method": "GET" });
    let status = 0;
    let body = "";
    req.setEncoding("utf8");
    req.on("response", (headers) => {
      status = Number(headers[":status"]) || 0;
    });
    req.on("data", (chunk: string) => (body += chunk));
    req.on("end", () => resolve({ status, body }));
    req.on("error", reject);
    req.end();
  });
}

/**
 * Open an SSE stream over the proxy and resolve once the FIRST byte of body
 * arrives — proving the response isn't buffered end-to-end. Rejects on timeout.
 */
function h2SseFirstEvent(
  client: http2.ClientHttp2Session,
  reqPath: string,
): Promise<{ status: number; contentType: string }> {
  return new Promise((resolve, reject) => {
    const req = client.request({ ":path": reqPath, ":method": "GET" });
    let status = 0;
    let contentType = "";
    const timer = setTimeout(() => {
      req.close(http2.constants.NGHTTP2_CANCEL);
      reject(new Error(`no SSE event within ${SSE_FIRST_EVENT_TIMEOUT_MS}ms`));
    }, SSE_FIRST_EVENT_TIMEOUT_MS);
    req.on("response", (headers) => {
      status = Number(headers[":status"]) || 0;
      contentType = String(headers["content-type"] ?? "");
    });
    req.once("data", () => {
      clearTimeout(timer);
      req.close(http2.constants.NGHTTP2_CANCEL);
      resolve({ status, contentType });
    });
    req.on("error", (err) => {
      clearTimeout(timer);
      reject(err);
    });
    req.end();
  });
}

async function main(): Promise<void> {
  const appDir = process.env.CLAUDIUS_SMOKE_APP_DIR ?? defaultAppDir();
  const serverJs = path.join(appDir, "server.js");
  const nextDir = path.join(appDir, ".next");
  console.log(`[smoke] appDir=${appDir}`);
  if (!fs.existsSync(serverJs)) {
    throw new Error(`server.js not found at ${serverJs} — run \`bun run build\` first`);
  }
  if (!fs.existsSync(nextDir)) {
    throw new Error(`.next not found at ${nextDir} — standalone tree is incomplete`);
  }

  const repoRoot = path.resolve(__dirname, "..");
  const { kind: chosen } = backendChoice(process.env, process.argv);
  let serversStarted = 0;
  const sequence = createStartSequence(
    { backend: chosen },
    startEffects({
      backend: { env: process.env, packaged: false, appDir, repoRoot },
      // The build-time cert, where main.ts looks for it in dev.
      certDir: path.join(repoRoot, "build", "cert"),
      portFile: null,
      log: {
        ...consoleLog,
        info: (line) => {
          if (line.startsWith(LISTENING_LINE)) serversStarted++;
          consoleLog.info(line);
        },
      },
    }),
  );

  const startedAt = Date.now();
  let client: http2.ClientHttp2Session | null = null;

  try {
    const app = await sequence.start();
    console.log(`[smoke] ${app.kind} backend up at ${app.url} (${Date.now() - startedAt}ms)`);
    if (app.kind !== chosen) {
      throw new Error(`chose the ${chosen} backend, but ${app.kind} runs (see the log above)`);
    }
    if (app.fingerprint == null) {
      throw new Error("the h2 proxy didn't start (see the log above; is build/cert there?)");
    }

    // rejectUnauthorized:false — smoke trusts the self-signed cert by config;
    // Electron's real cert-trust path is validated by the packaged e2e suite.
    client = http2.connect(app.url, { rejectUnauthorized: false });
    const connectDeadline = setTimeout(() => client?.destroy(new Error("h2 connect timeout")), TIMEOUT_MS);
    await new Promise<void>((resolve, reject) => {
      client!.once("connect", () => resolve());
      client!.once("error", reject);
    });
    clearTimeout(connectDeadline);

    if (client.alpnProtocol !== "h2") {
      throw new Error(`expected ALPN "h2", got "${client.alpnProtocol}"`);
    }
    console.log(`[smoke] ALPN negotiated: ${client.alpnProtocol}`);

    const hb = await h2Get(client, "/api/heartbeat");
    if (hb.status !== 200) throw new Error(`heartbeat returned ${hb.status}`);
    const body = JSON.parse(hb.body) as { status?: string };
    if (body.status !== "ok") throw new Error(`heartbeat body unexpected: ${hb.body}`);
    console.log("[smoke] heartbeat 200 {status:ok} over h2");

    const rs = await h2Get(client, "/api/rust/health");
    const answeredBy = rustAnswered(rs) ? "rust" : "ts";
    if (answeredBy !== chosen) {
      throw new Error(`${chosen} was chosen, but /api/rust/health says ${answeredBy}: ${rs.status} ${rs.body.slice(0, 200)}`);
    }
    console.log(`[smoke] the ${chosen} backend answers through the proxy`);
    if (chosen === "rust") {
      const page = await h2Get(client, "/");
      if (page.status >= 500) throw new Error(`GET / through the front door returned ${page.status}`);
      console.log(`[smoke] GET / through the front door: ${page.status}`);
    }

    const sse = await h2SseFirstEvent(client, "/api/notifications/stream");
    if (sse.status !== 200) throw new Error(`SSE stream returned ${sse.status}`);
    if (!sse.contentType.includes("text/event-stream")) {
      throw new Error(`SSE content-type unexpected: "${sse.contentType}"`);
    }
    console.log("[smoke] SSE first event streamed through proxy (not buffered)");

    if (serversStarted !== 1) {
      throw new Error(`expected one "embedded server listening" line, got ${serversStarted}`);
    }
  } finally {
    try {
      client?.close();
    } catch {
      // ignore
    }
    // Before the stop: an orphan is no longer our descendant after it.
    const before = descendantsOf(listProcesses(), process.pid);
    await sequence.stop();
    await assertGone(before.map((p) => p.pid));
    console.log("[smoke] servers closed, no process left");
  }
  console.log(`[smoke] OK — h2 proxy verified in ${Date.now() - startedAt}ms total`);
}

function rustAnswered(res: { status: number; body: string }): boolean {
  try {
    const health = JSON.parse(res.body) as { ok?: boolean; backend?: string } | null;
    return res.status === 200 && health?.ok === true && health.backend === "rust";
  } catch {
    return false;
  }
}

/** Fail unless `pids` and every child of this process are gone. */
async function assertGone(pids: number[]): Promise<void> {
  const deadline = Date.now() + LEFTOVER_GRACE_MS;
  for (;;) {
    const now = listProcesses();
    const children = descendantsOf(now, process.pid);
    const left = now.filter((p) => pids.includes(p.pid) || children.includes(p));
    if (left.length === 0) return;
    if (Date.now() > deadline) {
      for (const p of left) {
        try {
          process.kill(p.pid, "SIGKILL");
        } catch {
          // Gone by now.
        }
      }
      throw new Error(`processes left after stopping:\n${describeProcs(left)}`);
    }
    await new Promise((r) => setTimeout(r, 200));
  }
}

main()
  .then(() => process.exit(0))
  .catch((err) => {
    console.error("[smoke] FAILED:", err);
    process.exit(1);
  });
