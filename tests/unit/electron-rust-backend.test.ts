/**
 * The desktop app's opt-in Rust backend (N08, electron/rust-server.ts): the
 * opt-in itself, where the binary comes from, the env it gets, the topology
 * and argv per launch, the health check, the fallback to the TS server, log
 * capture and shutdown.
 *
 * The process tests run a fake `claudius` (a node script behind an exec'ing
 * sh wrapper, so its pid is the spawned pid) that serves /api/rust/health and
 * reports its argv, cwd, env, stdin and signals to a JSON file, and a fake
 * Next standalone `server.js` that does the same for the Next child. No
 * Electron, no real binary, no network beyond loopback.
 */
import { spawn } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import http from "node:http";
import { createServer, type Server } from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from "vitest";

import {
  backendChoice,
  healthProblem,
  lineForwarder,
  planBackend,
  rustArgs,
  rustBinaryPath,
  rustBinaryProblem,
  rustChildEnv,
  rustSchedulerOn,
  shippedBackend,
  startEmbeddedBackend,
  type BackendLog,
  type BackendOptions,
  type EmbeddedBackend,
  type Env,
} from "@/electron/rust-server";

// ── fakes ─────────────────────────────────────────────────────────────────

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
server.listen(Number(process.env.PORT), process.env.HOSTNAME);
process.on("SIGTERM", () => { event("SIGTERM"); server.close(); setTimeout(() => process.exit(0), 10); });
`;

let root: string;
let fakeBin: string;
let appDir: string;
let repoRoot: string;
let rsReport: string;
let nextReport: string;
const prevNextReport = process.env.FAKE_NEXT_REPORT;
const prevRustScheduler = process.env.CLAUDIUS_RUST_SCHEDULER;
// A shell inside the packaged desktop app exports CLAUDIUS_PACKAGED=1, which
// makes electron/server.ts spawn Next through the app's Helper binary; the
// fake Next runs on plain node here, so these tests never inherit it.
const prevPackaged = process.env.CLAUDIUS_PACKAGED;

beforeAll(() => {
  root = realpathSync(mkdtempSync(path.join(tmpdir(), "claudius-rs-backend-")));
  const js = path.join(root, "fake-claudius.js");
  writeFileSync(js, FAKE_RS);
  fakeBin = path.join(root, "claudius");
  writeFileSync(fakeBin, `#!/bin/sh\nexec ${JSON.stringify(process.execPath)} ${JSON.stringify(js)} "$@"\n`);
  chmodSync(fakeBin, 0o755);
  appDir = path.join(root, "standalone");
  mkdirSync(appDir);
  writeFileSync(path.join(appDir, "server.js"), FAKE_NEXT);
  repoRoot = path.join(root, "repo");
  mkdirSync(repoRoot);
});

afterAll(() => {
  rmSync(root, { recursive: true, force: true });
});

let started: EmbeddedBackend[] = [];
let n = 0;

beforeEach(() => {
  n += 1;
  rsReport = path.join(root, `rs-${n}.json`);
  nextReport = path.join(root, `next-${n}.json`);
  // The Next child inherits process.env (as in the app).
  process.env.FAKE_NEXT_REPORT = nextReport;
  delete process.env.CLAUDIUS_RUST_SCHEDULER;
  delete process.env.CLAUDIUS_PACKAGED;
  started = [];
});

afterEach(async () => {
  await Promise.all(started.map((b) => b.close()));
  if (prevNextReport === undefined) delete process.env.FAKE_NEXT_REPORT;
  else process.env.FAKE_NEXT_REPORT = prevNextReport;
  if (prevRustScheduler === undefined) delete process.env.CLAUDIUS_RUST_SCHEDULER;
  else process.env.CLAUDIUS_RUST_SCHEDULER = prevRustScheduler;
  if (prevPackaged === undefined) delete process.env.CLAUDIUS_PACKAGED;
  else process.env.CLAUDIUS_PACKAGED = prevPackaged;
});

type Logged = { info: string[]; warn: string[]; error: string[]; out: string[]; err: string[] };

function logger(): { log: BackendLog; seen: Logged } {
  const seen: Logged = { info: [], warn: [], error: [], out: [], err: [] };
  return {
    seen,
    log: {
      info: (m) => seen.info.push(m),
      warn: (m) => seen.warn.push(m),
      error: (m) => seen.error.push(m),
      out: (l) => seen.out.push(l),
      err: (l) => seen.err.push(l),
    },
  };
}

type RsReport = {
  pid: number;
  args: string[];
  cwd: string;
  env: Record<string, string>;
  stdinIsPipe: boolean;
  events: { e: string; t: number }[];
};
type NextReport = { pid: number; rustScheduler: string | null; events: { e: string; t: number }[] }[];

const readRs = (): RsReport => JSON.parse(readFileSync(rsReport, "utf8")) as RsReport;
const readNext = (): NextReport =>
  existsSync(nextReport) ? (JSON.parse(readFileSync(nextReport, "utf8")) as NextReport) : [];

function alive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

function get(url: string): Promise<{ status: number; body: string }> {
  return new Promise((resolve, reject) => {
    http
      .get(url, { agent: false }, (res) => {
        let body = "";
        res.setEncoding("utf8");
        res.on("data", (c: string) => (body += c));
        res.on("end", () => resolve({ status: res.statusCode ?? 0, body }));
      })
      .on("error", reject);
  });
}

function listen(): Promise<{ server: Server; port: number }> {
  return new Promise((resolve) => {
    const server = createServer();
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      resolve({ server, port: typeof addr === "object" && addr ? addr.port : 0 });
    });
  });
}

async function boot(
  over: Partial<BackendOptions> & { env?: Env } = {},
): Promise<{ backend: EmbeddedBackend; seen: Logged }> {
  const { log, seen } = logger();
  const backend = await startEmbeddedBackend({
    packaged: false,
    appDir,
    repoRoot,
    log,
    ...over,
    env: { PATH: process.env.PATH, HOME: process.env.HOME, ...over.env },
  });
  started.push(backend);
  return { backend, seen };
}

const withBin = (extra: Env = {}): Env => ({
  CLAUDIUS_RS_BIN: fakeBin,
  FAKE_RS_REPORT: rsReport,
  ...extra,
});

// ── the opt-in ────────────────────────────────────────────────────────────

describe("backendChoice", () => {
  test("only `rust` opts in; ts / empty / unset keep the TS server", () => {
    expect(backendChoice({}, [])).toEqual({ kind: "ts" });
    expect(backendChoice({ CLAUDIUS_BACKEND: "" }, [])).toEqual({ kind: "ts" });
    expect(backendChoice({ CLAUDIUS_BACKEND: "ts" }, [])).toEqual({ kind: "ts" });
    expect(backendChoice({ CLAUDIUS_BACKEND: "rust" }, [])).toEqual({ kind: "rust" });
    expect(backendChoice({ CLAUDIUS_BACKEND: " RUST " }, [])).toEqual({ kind: "rust" });
  });

  test("an unknown value keeps the TS server, with a warning", () => {
    const c = backendChoice({ CLAUDIUS_BACKEND: "rusty" }, []);
    expect(c.kind).toBe("ts");
    expect(c.warning).toContain('"CLAUDIUS_BACKEND=rusty"');
  });

  test("--backend= beats the env, and the last flag wins", () => {
    expect(backendChoice({}, ["electron", "--backend=rust"])).toEqual({ kind: "rust" });
    expect(backendChoice({ CLAUDIUS_BACKEND: "rust" }, ["--backend=ts"])).toEqual({ kind: "ts" });
    expect(backendChoice({}, ["--backend=rust", "--backend=ts"])).toEqual({ kind: "ts" });
    const c = backendChoice({ CLAUDIUS_BACKEND: "rust" }, ["--backend=go"]);
    expect(c.kind).toBe("ts");
    expect(c.warning).toContain('"--backend=go"');
  });

  test("a build's own default holds unless the env or the flag says otherwise", () => {
    expect(backendChoice({}, [], "rust")).toEqual({ kind: "rust" });
    expect(backendChoice({ CLAUDIUS_BACKEND: "" }, [], "rust")).toEqual({ kind: "rust" });
    expect(backendChoice({ CLAUDIUS_BACKEND: "ts" }, [], "rust")).toEqual({ kind: "ts" });
    expect(backendChoice({}, ["--backend=ts"], "rust")).toEqual({ kind: "ts" });
    const c = backendChoice({ CLAUDIUS_BACKEND: "go" }, [], "rust");
    expect(c.kind).toBe("rust");
    expect(c.warning).toContain("using rust");
  });
});

test("shippedBackend: `rust` only from a packaged app's marker", () => {
  const res = path.join(root, "shipped-backend");
  mkdirSync(res);
  expect(shippedBackend(true, res)).toBe("ts");
  writeFileSync(path.join(res, "default-backend"), "rust\n");
  expect(shippedBackend(true, res)).toBe("rust");
  expect(shippedBackend(false, res)).toBe("ts");
  expect(shippedBackend(true, undefined)).toBe("ts");
  writeFileSync(path.join(res, "default-backend"), "ts\n");
  expect(shippedBackend(true, res)).toBe("ts");
});

test("rustSchedulerOn: on unless CLAUDIUS_SCHEDULER says off", () => {
  for (const v of [undefined, "", "1", "on", "yes", "anything"]) {
    expect(rustSchedulerOn({ CLAUDIUS_SCHEDULER: v })).toBe(true);
  }
  for (const v of ["0", "false", "no", "off", " OFF "]) {
    expect(rustSchedulerOn({ CLAUDIUS_SCHEDULER: v })).toBe(false);
  }
});

describe("rustBinaryPath", () => {
  const base = { packaged: false, resourcesPath: "/App/Resources", repoRoot: "/repo" };

  test("CLAUDIUS_RS_BIN wins, resolved against the cwd", () => {
    expect(rustBinaryPath({ ...base, env: { CLAUDIUS_RS_BIN: "/opt/claudius" } })).toEqual({
      path: "/opt/claudius",
      source: "env",
    });
    expect(rustBinaryPath({ ...base, packaged: true, env: { CLAUDIUS_RS_BIN: "bin/c" } })).toEqual({
      path: path.resolve("bin/c"),
      source: "env",
    });
  });

  test("packaged: <Resources>/bin/claudius; dev: rust/target/release/claudius", () => {
    expect(rustBinaryPath({ ...base, packaged: true, env: { CLAUDIUS_RS_BIN: "  " } })).toEqual({
      path: "/App/Resources/bin/claudius",
      source: "packaged",
    });
    expect(rustBinaryPath({ ...base, env: {} })).toEqual({
      path: "/repo/rust/target/release/claudius",
      source: "dev",
    });
    expect(rustBinaryPath({ ...base, env: {}, platform: "win32" }).path).toBe(
      path.join("/repo", "rust", "target", "release", "claudius.exe"),
    );
  });
});

describe("rustBinaryProblem", () => {
  test("missing, a directory, not executable, fine", async () => {
    expect(await rustBinaryProblem(path.join(root, "nope"))).toBe("is missing");
    expect(await rustBinaryProblem(root)).toBe("is not a file");
    const plain = path.join(root, "plain");
    writeFileSync(plain, "x");
    chmodSync(plain, 0o644);
    expect(await rustBinaryProblem(plain)).toBe("is not executable");
    expect(await rustBinaryProblem(plain, "win32")).toBeNull();
    expect(await rustBinaryProblem(fakeBin)).toBeNull();
  });
});

describe("rustChildEnv", () => {
  const terminal = {
    PATH: "/usr/bin",
    HOME: "/Users/me",
    RUST_LOG: "claudius=debug",
    CLAUDIUS_DEV: "1",
    CLAUDIUS_LIVE_SOURCE: "/src",
    CLAUDE_CODE_USE_VERTEX: "1",
    CLAUDE_CONFIG_DIR: "/Users/me/.claude-work",
    TURBOPACK: "1",
    NEXT_DEPLOYMENT_ID: "",
    CLAUDIUS_PACKAGED: "1",
    CLAUDIUS_ELECTRON: "1",
    ELECTRON_RUN_AS_NODE: "1",
    ELECTRON_START_URL: "http://localhost:3000",
    NODE_ENV: "development",
    CLAUDIUS_UPDATER_DISABLED: "0",
    CLAUDIUS_BACKEND: "rust",
    CLAUDIUS_RS_BIN: "/x/claudius",
    CLAUDIUS_RS_HOST: "0.0.0.0",
    CLAUDIUS_RS_PORT: "9",
    CLAUDIUS_NEXT_URL: "http://elsewhere",
    CLAUDIUS_UI_DIR: "/out",
    CLAUDIUS_ACCESS_TOKEN: "a-token-of-sixteen-plus",
    CLAUDIUS_SCHEDULER: "0",
    CLAUDIUS_BOOT_TASKS: "1",
    CLAUDIUS_RUST_SCHEDULER: "1",
  };

  test("from a plain terminal: the user's settings pass, the leaks and knobs don't", () => {
    const input = { ...terminal };
    const env = rustChildEnv(input);
    expect(env).toEqual({
      PATH: "/usr/bin",
      HOME: "/Users/me",
      RUST_LOG: "claudius=debug",
      CLAUDIUS_DEV: "1",
      CLAUDIUS_LIVE_SOURCE: "/src",
      CLAUDE_CODE_USE_VERTEX: "1",
      CLAUDE_CONFIG_DIR: "/Users/me/.claude-work",
      NODE_ENV: "production",
      CLAUDIUS_ELECTRON: "1",
      CLAUDIUS_UPDATER_DISABLED: "1",
    });
    expect(input).toEqual(terminal);
  });

  test("inside an agent session or the desktop app's shell: its CLAUDE_* go too", () => {
    const session = {
      CLAUDE_CODE_USE_VERTEX: "1",
      CLAUDE_CONFIG_DIR: "/profiles/acc",
      CLAUDE_CODE_SSE_PORT: "1234",
      PATH: "/usr/bin",
    };
    for (const marker of [
      { CLAUDECODE: "1" },
      { AI_AGENT: "claude-code" },
      { __NEXT_PRIVATE_STANDALONE_CONFIG: "{}", __NEXT_PRIVATE_ORIGIN: "http://x" },
    ]) {
      const env = rustChildEnv({ ...session, ...marker });
      expect(Object.keys(env).sort(), JSON.stringify(marker)).toEqual(
        ["CLAUDIUS_ELECTRON", "CLAUDIUS_UPDATER_DISABLED", "NODE_ENV", "PATH"].sort(),
      );
    }
  });

  test("CLAUDIUSD_KEEP_ENV=1 keeps them; the Next leaks still go", () => {
    const env = rustChildEnv({
      CLAUDECODE: "1",
      AI_AGENT: "x",
      CLAUDE_CONFIG_DIR: "/c",
      CLAUDIUSD_KEEP_ENV: "1",
      __NEXT_PRIVATE_STANDALONE_CONFIG: "{}",
    });
    expect(env.CLAUDE_CONFIG_DIR).toBe("/c");
    expect(env.CLAUDECODE).toBe("1");
    expect(env.AI_AGENT).toBe("x");
    expect(env.__NEXT_PRIVATE_STANDALONE_CONFIG).toBeUndefined();
  });
});

describe("planBackend", () => {
  const files = (...present: string[]) => (p: string) => present.includes(p);
  const o = {
    packaged: false,
    appDir: "/repo/.next/standalone",
    repoRoot: "/repo",
    resourcesPath: "/R",
  };

  test("dev: in front of next dev, scheduler per CLAUDIUS_RUST_SCHEDULER, port 3100 or CLAUDIUS_RS_PORT", () => {
    expect(planBackend({ ...o, env: {}, devStartUrl: "http://localhost:3000" }, files())).toEqual({
      mode: "dev",
      nextUrl: "http://localhost:3000",
      scheduler: false,
      preferredPort: 3100,
      cwd: "/repo",
    });
    const p = planBackend(
      {
        ...o,
        env: { CLAUDIUS_RUST_SCHEDULER: "yes", CLAUDIUS_RS_PORT: "4100", CLAUDIUS_SCHEDULER: "0" },
        devStartUrl: "http://localhost:3000",
      },
      files(),
    );
    expect(p).toMatchObject({ mode: "dev", scheduler: true, preferredPort: 4100 });
    for (const bad of ["", "x", "0", "70000", "3.5"]) {
      const q = planBackend({ ...o, env: { CLAUDIUS_RS_PORT: bad }, devStartUrl: "http://l:1" }, files());
      expect(q).toMatchObject({ preferredPort: 3100 });
    }
  });

  test("standalone when the tree has server.js; cwd is Next's", () => {
    const has = files("/repo/.next/standalone", "/repo/.next/standalone/server.js");
    expect(planBackend({ ...o, env: {} }, has)).toEqual({
      mode: "standalone",
      appDir: "/repo/.next/standalone",
      scheduler: true,
      cwd: "/repo/.next/standalone",
    });
    expect(planBackend({ ...o, env: { CLAUDIUS_SCHEDULER: "off" } }, has)).toMatchObject({
      scheduler: false,
    });
    // A packaged app ignores ELECTRON_START_URL.
    expect(
      planBackend({ ...o, packaged: true, env: {}, devStartUrl: "http://localhost:3000" }, has),
    ).toMatchObject({ mode: "standalone" });
  });

  test("ui: CLAUDIUS_UI_DIR, a packaged export, or no standalone at all", () => {
    const has = files("/repo/.next/standalone", "/repo/.next/standalone/server.js");
    expect(planBackend({ ...o, env: { CLAUDIUS_UI_DIR: " ui-out " } }, has)).toEqual({
      mode: "ui",
      uiDir: path.resolve("ui-out"),
      appDir: "/repo/.next/standalone",
      scheduler: true,
      cwd: "/repo/.next/standalone",
    });
    const packaged = { ...o, packaged: true, appDir: "/R/standalone" };
    expect(
      planBackend({ ...packaged, env: {} }, files("/R/standalone/server.js", "/R/ui/index.html")),
    ).toMatchObject({ mode: "ui", uiDir: "/R/ui", cwd: "/R" });
    // An export dir without its index.html isn't one.
    expect(
      planBackend({ ...packaged, env: {} }, files("/R/standalone/server.js", "/R/ui")),
    ).toMatchObject({ mode: "standalone" });
    // Not packaged: <Resources>/ui is never looked at.
    expect(planBackend({ ...o, env: {} }, files("/R/ui/index.html", "/repo/.next/standalone/server.js")))
      .toMatchObject({ mode: "standalone" });
    expect(planBackend({ ...o, env: {} }, files())).toEqual({
      mode: "ui",
      uiDir: null,
      appDir: "/repo/.next/standalone",
      scheduler: true,
      cwd: "/repo",
    });
  });
});

describe("rustArgs", () => {
  test("per plan", () => {
    const dev = { mode: "dev", nextUrl: "http://localhost:3000", scheduler: false, preferredPort: 1, cwd: "/repo" } as const;
    expect(rustArgs(dev, 3100)).toEqual([
      "--host", "127.0.0.1", "--port", "3100", "--exit-on-stdin-eof", "--no-scheduler",
      "--sdk-dir", "/repo",
      "--next", "http://localhost:3000", "--no-ui", "--no-boot-tasks",
    ]);
    const sa = { mode: "standalone", appDir: "/a", scheduler: true, cwd: "/a" } as const;
    expect(rustArgs(sa, 5, "http://127.0.0.1:6")).toEqual([
      "--host", "127.0.0.1", "--port", "5", "--exit-on-stdin-eof", "--scheduler", "--sdk-dir", "/a",
      "--next", "http://127.0.0.1:6", "--no-ui", "--no-boot-tasks",
    ]);
    expect(() => rustArgs(sa, 5)).toThrow();
    const ui = { mode: "ui", uiDir: "/out", appDir: "/a", scheduler: true, cwd: "/a" } as const;
    expect(rustArgs(ui, 7)).toEqual([
      "--host", "127.0.0.1", "--port", "7", "--exit-on-stdin-eof", "--scheduler", "--sdk-dir", "/a",
      "--no-next", "--boot-tasks", "--ui-dir", "/out",
    ]);
    expect(rustArgs({ ...ui, uiDir: null }, 7)).not.toContain("--ui-dir");
  });
});

test("lineForwarder prefixes whole lines and flushes a partial one", () => {
  const got: string[] = [];
  const f = lineForwarder("[p] ", (l) => got.push(l));
  f.push("a\nb");
  f.push("c\n\nd");
  expect(got).toEqual(["[p] a\n", "[p] bc\n", "[p] \n"]);
  f.flush();
  f.flush();
  expect(got).toEqual(["[p] a\n", "[p] bc\n", "[p] \n", "[p] d\n"]);
});

test("healthProblem: claudius's answer, from our pid", () => {
  const ok = (o: object) => JSON.stringify({ ok: true, backend: "rust", version: "1", ...o });
  expect(healthProblem(200, ok({ pid: 42 }), 42)).toBeNull();
  expect(healthProblem(200, ok({}), 42)).toBeNull();
  expect(healthProblem(200, ok({ pid: 43 }), 42)).toContain("not our child 42");
  expect(healthProblem(503, ok({ pid: 42 }), 42)).toBe("answered 503");
  expect(healthProblem(200, "<html>", 42)).toContain("other than JSON");
  expect(healthProblem(200, "null", 42)).toContain("not claudius's health");
  expect(healthProblem(200, JSON.stringify({ ok: false, backend: "rust" }), 42)).toContain(
    "not claudius's health",
  );
  expect(healthProblem(200, JSON.stringify({ ok: true, backend: "ts" }), 42)).toContain(
    "not claudius's health",
  );
});

// ── processes ─────────────────────────────────────────────────────────────

const T = { timeout: 30_000 };

describe("startEmbeddedBackend (standalone)", () => {
  test("the binary in front of Next: argv, cwd, env, stdin, logs, health", T, async () => {
    const { backend, seen } = await boot({
      env: withBin({
        CLAUDIUS_ACCESS_TOKEN: "a-token-of-sixteen-plus",
        __NEXT_PRIVATE_STANDALONE_CONFIG: "{}",
        CLAUDE_CONFIG_DIR: "/profiles/desktop",
        CLAUDIUS_PACKAGED: "1",
      }),
    });
    expect(backend.kind).toBe("rust");
    const [next] = readNext();
    expect(readNext()).toHaveLength(1);
    expect(next.rustScheduler).toBe("1");
    const rs = readRs();
    expect(backend.url).toBe(`http://127.0.0.1:${backend.port}`);
    const nextUrl = rs.args[rs.args.indexOf("--next") + 1];
    expect(rs.args).toEqual([
      "--host", "127.0.0.1", "--port", String(backend.port), "--exit-on-stdin-eof", "--scheduler",
      "--sdk-dir", appDir,
      "--next", nextUrl, "--no-ui", "--no-boot-tasks",
    ]);
    expect(nextUrl).toMatch(/^http:\/\/127\.0\.0\.1:\d+$/);
    expect(nextUrl).not.toBe(backend.url);
    expect((await get(`${nextUrl}/x`)).body).toBe("next /x");
    expect(rs.cwd).toBe(appDir);
    expect(rs.stdinIsPipe).toBe(true);
    expect(rs.env.CLAUDIUS_ACCESS_TOKEN).toBeUndefined();
    expect(rs.env.__NEXT_PRIVATE_STANDALONE_CONFIG).toBeUndefined();
    expect(rs.env.CLAUDE_CONFIG_DIR).toBeUndefined();
    expect(rs.env.CLAUDIUS_PACKAGED).toBeUndefined();
    expect(rs.env.CLAUDIUS_RS_BIN).toBeUndefined();
    expect(rs.env.NODE_ENV).toBe("production");
    expect(rs.env.CLAUDIUS_UPDATER_DISABLED).toBe("1");
    const health = await get(`${backend.url}/api/rust/health`);
    expect(JSON.parse(health.body)).toMatchObject({ backend: "rust", pid: rs.pid });
    await new Promise((r) => setTimeout(r, 100));
    expect(seen.out).toEqual(["[claudius-rs] fake line one\n", "[claudius-rs] fake line two\n"]);
    expect(seen.error).toEqual([]);

    // close(): the front door first, then Next; nothing left.
    await backend.close();
    const after = readRs();
    const ended = after.events.find((e) => e.e === "exit")!;
    expect(ended).toBeDefined();
    expect(after.events.map((e) => e.e)).toContain("stdin-eof");
    const nextTerm = readNext()[0].events.find((e) => e.e === "SIGTERM")!;
    expect(nextTerm).toBeDefined();
    expect(ended.t).toBeLessThanOrEqual(nextTerm.t);
    expect(alive(rs.pid)).toBe(false);
    expect(alive(next.pid)).toBe(false);
    // The partial last line is flushed at exit.
    expect(seen.out.at(-1)).toBe("[claudius-rs] fake partial\n");
    // Stopping on purpose isn't reported as a crash.
    expect(seen.error).toEqual([]);
  });

  test("CLAUDIUS_SCHEDULER=off: Next keeps its scheduler, whatever it inherited", T, async () => {
    process.env.CLAUDIUS_RUST_SCHEDULER = "1";
    const { backend } = await boot({ env: withBin({ CLAUDIUS_SCHEDULER: "off" }) });
    expect(backend.kind).toBe("rust");
    expect(readRs().args).toContain("--no-scheduler");
    expect(readNext()[0].rustScheduler).toBeNull();
  });

  test("a missing binary: the TS server, as without the opt-in, and why", T, async () => {
    const missing = path.join(root, "no-such-claudius");
    const { backend, seen } = await boot({ env: { CLAUDIUS_RS_BIN: missing, FAKE_RS_REPORT: rsReport } });
    expect(backend.kind).toBe("ts");
    expect(existsSync(rsReport)).toBe(false);
    const [next] = readNext();
    expect(readNext()).toHaveLength(1);
    expect(next.rustScheduler).toBeNull();
    expect(backend.url).toMatch(/^http:\/\/127\.0\.0\.1:\d+$/);
    expect((await get(`${backend.url}/`)).body).toBe("next /");
    expect(seen.error.join("\n")).toContain(`${missing} is missing`);
    expect(seen.error.join("\n")).toContain("falling back to the TS server");
    await backend.close();
    expect(alive(next.pid)).toBe(false);
  });

  test("an early exit: logged with its stderr, Next restarted as the TS path starts it", T, async () => {
    const { backend, seen } = await boot({ env: withBin({ FAKE_RS_MODE: "exit-early" }) });
    expect(backend.kind).toBe("ts");
    const nexts = readNext();
    expect(nexts).toHaveLength(2);
    expect(nexts[0].rustScheduler).toBe("1");
    expect(alive(nexts[0].pid)).toBe(false);
    expect(nexts[1].rustScheduler).toBeNull();
    expect(alive(nexts[1].pid)).toBe(true);
    expect((await get(`${backend.url}/`)).body).toBe("next /");
    expect(seen.err).toContain("[claudius-rs] fake: bind failed\n");
    expect(seen.error.join("\n")).toMatch(/claudius exited \(code=3, .*falling back/);
    expect(alive(readRs().pid)).toBe(false);
  });

  test("no healthy answer in time: the child is killed, then the fallback", T, async () => {
    const { backend, seen } = await boot({
      env: withBin({ FAKE_RS_MODE: "unhealthy" }),
      healthTimeoutMs: 600,
    });
    expect(backend.kind).toBe("ts");
    expect(seen.error.join("\n")).toContain("not healthy within 600ms (/api/rust/health: answered 503)");
    expect(alive(readRs().pid)).toBe(false);
  });

  test("a health answer from another pid isn't ours", T, async () => {
    const { backend, seen } = await boot({
      env: withBin({ FAKE_RS_MODE: "wrong-pid" }),
      healthTimeoutMs: 600,
    });
    expect(backend.kind).toBe("ts");
    expect(seen.error.join("\n")).toContain("not our child");
    expect(alive(readRs().pid)).toBe(false);
  });

  test("a binary that ignores SIGTERM and its stdin is SIGKILLed after the grace", T, async () => {
    const { backend } = await boot({
      env: withBin({ FAKE_RS_MODE: "hang" }),
      shutdownGraceMs: 300,
    });
    const pid = readRs().pid;
    const t0 = Date.now();
    await backend.close();
    expect(Date.now() - t0).toBeGreaterThanOrEqual(280);
    expect(alive(pid)).toBe(false);
    // Both the graceful paths were tried first: the pipe's end and SIGTERM.
    expect(readRs().events.map((e) => e.e)).toEqual(
      expect.arrayContaining(["stdin-eof", "SIGTERM"]),
    );
    expect(readNext()[0].events.map((e) => e.e)).toContain("SIGTERM");
    expect(alive(readNext()[0].pid)).toBe(false);
  });

  test("a crash while running is logged; a second close is a no-op", T, async () => {
    const { backend, seen } = await boot({ env: withBin() });
    const pid = readRs().pid;
    process.kill(pid, "SIGKILL");
    await new Promise((r) => setTimeout(r, 300));
    expect(seen.error.join("\n")).toContain(`claudius (pid ${pid}) exited unexpectedly`);
    await backend.close();
    await backend.close();
    expect(alive(readNext()[0].pid)).toBe(false);
  });
});

describe("startEmbeddedBackend (dev, ui)", () => {
  test("dev: in front of next dev on localhost, its scheduler left to next dev", T, async () => {
    const { port: wanted, server } = await listen();
    await new Promise<void>((r) => server.close(() => r()));
    const { backend } = await boot({
      env: withBin({ CLAUDIUS_RS_PORT: String(wanted) }),
      devStartUrl: "http://localhost:3999",
    });
    expect(backend.kind).toBe("rust");
    expect(backend.port).toBe(wanted);
    expect(backend.url).toBe(`http://localhost:${wanted}`);
    const rs = readRs();
    expect(rs.args).toEqual([
      "--host", "127.0.0.1", "--port", String(wanted), "--exit-on-stdin-eof", "--no-scheduler",
      "--sdk-dir", repoRoot,
      "--next", "http://localhost:3999", "--no-ui", "--no-boot-tasks",
    ]);
    expect(rs.cwd).toBe(repoRoot);
    expect(readNext()).toEqual([]);
    await backend.close();
    expect(alive(rs.pid)).toBe(false);
  });

  test("dev: a busy preferred port means another one", T, async () => {
    const busy = await listen();
    try {
      const { backend, seen } = await boot({
        env: withBin({ CLAUDIUS_RS_PORT: String(busy.port), CLAUDIUS_RUST_SCHEDULER: "1" }),
        devStartUrl: "http://localhost:3999",
      });
      expect(backend.kind).toBe("rust");
      expect(backend.port).not.toBe(busy.port);
      expect(seen.warn.join("\n")).toContain(`port ${busy.port} is in use`);
      expect(readRs().args).toContain("--scheduler");
    } finally {
      busy.server.close();
    }
  });

  test("dev: a missing binary loads next dev directly", T, async () => {
    const { backend, seen } = await boot({
      env: { CLAUDIUS_RS_BIN: path.join(root, "nope") },
      devStartUrl: "http://localhost:3999",
    });
    expect(backend).toMatchObject({ kind: "ts", url: "http://localhost:3999", port: 3999 });
    expect(seen.error.join("\n")).toContain("falling back to the TS server");
    expect(readNext()).toEqual([]);
    await backend.close();
  });

  test("ui: the binary alone with the export, no Next", T, async () => {
    const out = path.join(root, `out-${n}`);
    mkdirSync(out);
    const { backend } = await boot({ env: withBin({ CLAUDIUS_UI_DIR: out }) });
    expect(backend.kind).toBe("rust");
    const rs = readRs();
    expect(rs.args.slice(5)).toEqual(["--scheduler", "--sdk-dir", appDir, "--no-next", "--boot-tasks", "--ui-dir", out]);
    expect(readNext()).toEqual([]);
    await backend.close();
    expect(alive(rs.pid)).toBe(false);
  });

  test("ui: when it fails, the TS server", T, async () => {
    const { backend } = await boot({
      env: withBin({ CLAUDIUS_UI_DIR: root, FAKE_RS_MODE: "exit-early" }),
    });
    expect(backend.kind).toBe("ts");
    expect(readNext()).toHaveLength(1);
    expect(readNext()[0].rustScheduler).toBeNull();
  });
});

// The fake must be what the tests think it is: a child that exits on stdin
// EOF only when given the flag (so `stdinIsPipe` + the flag is the lifeline).
test("the fake binary honours --exit-on-stdin-eof like the real one", T, async () => {
  const child = spawn(fakeBin, ["--port", "0", "--exit-on-stdin-eof"], {
    env: { ...process.env, FAKE_RS_REPORT: rsReport },
    stdio: ["pipe", "ignore", "ignore"],
  });
  await new Promise((r) => setTimeout(r, 300));
  child.stdin!.end();
  const code = await new Promise((r) => child.once("exit", r));
  expect(code).toBe(0);
  expect(readRs().events.map((e) => e.e)).toContain("stdin-eof");
});

// ── the real binary (opt-in) ──────────────────────────────────────────────
// `CLAUDIUS_RS_TEST_BIN=<a built claudius, with --exit-on-stdin-eof>` runs
// these against it: the argv each plan builds must parse, its health must
// name the child's pid, and close() must stop it. State, config and HOME are
// throwaway dirs; no CLI is started.

const REAL = process.env.CLAUDIUS_RS_TEST_BIN;

describe.skipIf(!REAL)("with the real claudius binary", () => {
  const isolated = (): Env => {
    const dir = path.join(root, `real-${n}`);
    for (const d of ["home", "state", "config"]) mkdirSync(path.join(dir, d), { recursive: true });
    return {
      CLAUDIUS_RS_BIN: path.resolve(REAL ?? ""),
      HOME: path.join(dir, "home"),
      CLAUDIUS_STATE_HOME: path.join(dir, "state"),
      CLAUDE_CONFIG_DIR: path.join(dir, "config"),
    };
  };
  const upstream = async () => {
    const server = http.createServer((req, res) => {
      res.writeHead(200);
      res.end(`upstream ${req.url}`);
    });
    await new Promise<void>((r) => server.listen(0, "127.0.0.1", () => r()));
    const addr = server.address();
    return { server, url: `http://127.0.0.1:${typeof addr === "object" && addr ? addr.port : 0}` };
  };
  const expectHealthy = async (b: EmbeddedBackend) => {
    const h = JSON.parse((await get(`http://127.0.0.1:${b.port}/api/rust/health`)).body) as {
      backend: string;
      pid: number;
    };
    expect(h.backend).toBe("rust");
    expect(alive(h.pid)).toBe(true);
    return h.pid;
  };

  test("dev: in front of a dev server", T, async () => {
    const up = await upstream();
    try {
      const { backend, seen } = await boot({ env: isolated(), devStartUrl: up.url });
      expect(backend.kind).toBe("rust");
      const pid = await expectHealthy(backend);
      const asset = await get(`http://127.0.0.1:${backend.port}/_next/static/a.js`);
      expect(asset.body).toBe("upstream /_next/static/a.js");
      await backend.close();
      expect(alive(pid)).toBe(false);
      expect(seen.out.join("")).toContain("shutting down");
    } finally {
      up.server.close();
    }
  });

  test("standalone: in front of the Next standalone server", T, async () => {
    const { backend } = await boot({ env: isolated() });
    expect(backend.kind).toBe("rust");
    const pid = await expectHealthy(backend);
    expect((await get(`${backend.url}/_next/static/b.js`)).body).toBe("next /_next/static/b.js");
    expect(readNext()[0].rustScheduler).toBe("1");
    await backend.close();
    expect(alive(pid)).toBe(false);
    expect(alive(readNext()[0].pid)).toBe(false);
  });

  test("ui: alone, serving an export", T, async () => {
    const out = path.join(root, `export-${n}`);
    mkdirSync(out);
    writeFileSync(path.join(out, "welcome.html"), "<p>welcome</p>");
    writeFileSync(path.join(out, "404.html"), "<p>404</p>");
    const { backend } = await boot({ env: { ...isolated(), CLAUDIUS_UI_DIR: out } });
    expect(backend.kind).toBe("rust");
    const pid = await expectHealthy(backend);
    expect((await get(`${backend.url}/welcome`)).body).toBe("<p>welcome</p>");
    expect(readNext()).toEqual([]);
    await backend.close();
    expect(alive(pid)).toBe(false);
  });
});
