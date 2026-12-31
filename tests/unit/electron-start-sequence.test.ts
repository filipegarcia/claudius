/**
 * How the desktop app starts its embedded backend (electron/start-sequence.ts):
 * which server runs, how many of them, on which port, and what a quit stops.
 *
 * Two levels. With fake effects: the order, the failures and a stop at every
 * point. With the real effects: the fake `claudius` and Next processes of
 * helpers/electron-fakes.ts behind the real HTTP/2 proxy, so the ports and the
 * processes are real. No Electron.
 */
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import http from "node:http";
import http2 from "node:http2";
import { tmpdir } from "node:os";
import path from "node:path";
import selfsigned from "selfsigned";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test } from "vitest";

import { descendantsOf, listProcesses, parsePs } from "@/electron/process-tree";
import type { BackendLog, EmbeddedBackend, Env } from "@/electron/rust-server";
import { startEmbeddedNextServer } from "@/electron/server";
import {
  createStartSequence,
  LISTENING_LINE,
  loadProxyCert,
  readPersistedPort,
  startEffects,
  writePersistedPort,
  type StartEffects,
  type StartSequence,
} from "@/electron/start-sequence";
import {
  backendProblem,
  embeddedServerProblem,
  expectedBackend,
  stdoutToFile,
} from "../electron-packaged/launch";
import { writeFakeBackends } from "./helpers/electron-fakes";

// ── fake effects ──────────────────────────────────────────────────────────

type Choice = "rust" | "ts" | "missing";
const STORED = 41000;
const CERT = { key: Buffer.from("k"), cert: Buffer.from("c"), fingerprint: "sha256/abc" };

/** `calls` is every effect in order; `up` is what runs now. */
function fakes(o: { choice: Choice; cert: boolean; stored?: number; dev?: boolean }, over: Partial<StartEffects> = {}) {
  const calls: string[] = [];
  const up: string[] = [];
  const lines: string[] = [];
  let store = o.stored;
  let random = 50000;
  const server = (name: string, scheme: string, preferred?: number) => {
    const port = preferred ?? ++random;
    up.push(name);
    return {
      url: `${scheme}://127.0.0.1:${port}`,
      port,
      close: async () => {
        calls.push(`close ${name}`);
        await Promise.resolve();
        up.splice(up.indexOf(name), 1);
      },
    };
  };
  const fx: StartEffects = {
    readPort: async () => store,
    writePort: async (p) => {
      calls.push(`write ${p}`);
      store = p;
    },
    loadCert: async () => {
      calls.push("cert");
      return o.cert ? CERT : null;
    },
    startRust: async (p): Promise<EmbeddedBackend> => {
      calls.push(`rust ${p}`);
      const kind = o.choice === "missing" ? "ts" : "rust";
      return { ...server(kind, "http", p), kind, describe: kind };
    },
    startNext: async (p) => {
      calls.push(`next ${p}`);
      return server("ts", "http", p);
    },
    startProxy: async (p) => {
      calls.push(`proxy ${p.publicPort}`);
      return server("proxy", "https", p.publicPort);
    },
    log: { info: (l) => lines.push(l), error: (l) => lines.push(l) },
    ...over,
  };
  const sequence = createStartSequence({ backend: o.choice === "ts" ? "ts" : "rust", dev: o.dev }, fx);
  return { sequence, calls, up, lines, stored: () => store };
}

const listening = (lines: string[]) => lines.filter((l) => l.startsWith(LISTENING_LINE)).length;

const CASES = (["rust", "ts", "missing"] as const).flatMap((choice) =>
  [true, false].map((cert) => ({ choice, cert })),
);

describe("the start sequence, with fakes", () => {
  test.each(CASES)("$choice, certificate: $cert: one backend, and a quit stops it", async ({ choice, cert }) => {
    const { sequence, calls, up, lines } = fakes({ choice, cert, stored: STORED });
    const started = await sequence.start();
    const kind = choice === "rust" ? "rust" : "ts";
    const effect = choice === "ts" ? "next" : "rust";
    // The certificate first: it decides who gets the stored port.
    expect(calls).toEqual(
      cert ? ["cert", `${effect} undefined`, `proxy ${STORED}`] : ["cert", `${effect} ${STORED}`],
    );
    expect(up).toEqual(cert ? [kind, "proxy"] : [kind]);
    expect(listening(lines)).toBe(1);
    expect(started).toEqual({
      kind,
      url: `${cert ? "https" : "http"}://127.0.0.1:${STORED}`,
      origin: `${cert ? "https" : "http"}://127.0.0.1:${STORED}`,
      internalUrl: cert ? "http://127.0.0.1:50001" : `http://127.0.0.1:${STORED}`,
      fingerprint: cert ? CERT.fingerprint : null,
    });
    expect(sequence.running()).toBe(true);
    await sequence.stop();
    expect(up).toEqual([]);
    expect(sequence.running()).toBe(false);
  });

  test.each(CASES)("$choice, certificate: $cert: a first launch stores its port", async ({ choice, cert }) => {
    const { sequence, stored } = fakes({ choice, cert });
    const started = await sequence.start();
    expect(stored()).toBe(Number(new URL(started.url).port));
  });

  test("starting again gives the same backend", async () => {
    const { sequence, calls } = fakes({ choice: "rust", cert: true, stored: STORED });
    const [a, b] = await Promise.all([sequence.start(), sequence.start()]);
    expect(await sequence.start()).toBe(a);
    expect(b).toBe(a);
    expect(calls).toHaveLength(3);
  });

  test("a quit reaches every server without waiting for one", async () => {
    const { sequence, calls } = fakes({ choice: "ts", cert: true, stored: STORED });
    await sequence.start();
    const stopped = sequence.stop();
    // Still in the same turn: a quit that isn't held goes on from here.
    expect(calls.slice(-2)).toEqual(["close proxy", "close ts"]);
    // main.ts holds the quit while something is on its way down.
    expect(sequence.running()).toBe(true);
    await stopped;
    expect(sequence.running()).toBe(false);
  });

  test("a proxy that can't start: the backend directly, without its port stored", async () => {
    const { sequence, up, lines, stored } = fakes(
      { choice: "rust", cert: true, stored: STORED },
      { startProxy: () => Promise.reject(new Error("no TLS")) },
    );
    const started = await sequence.start();
    expect(started).toMatchObject({ url: "http://127.0.0.1:50001", fingerprint: null });
    expect(lines.join("\n")).toContain("no TLS");
    expect(stored()).toBe(STORED);
    await sequence.stop();
    expect(up).toEqual([]);
  });

  test("a backend that can't start: the error, and nothing left", async () => {
    const { sequence, up, calls } = fakes(
      { choice: "ts", cert: true },
      { startNext: () => Promise.reject(new Error("no server.js")) },
    );
    await expect(sequence.start()).rejects.toThrow("no server.js");
    expect(up).toEqual([]);
    expect(calls).toEqual(["cert"]);
  });

  test.each([true, false])("a failure once the backend is up stops it (certificate: %s)", async (cert) => {
    const { sequence, up } = fakes(
      { choice: "rust", cert },
      { writePort: () => Promise.reject(new Error("disk")) },
    );
    await expect(sequence.start()).rejects.toThrow("disk");
    expect(up).toEqual([]);
  });

  test("a stop during the start stops what comes up, and starts nothing more", async () => {
    let release = () => {};
    const closed: string[] = [];
    const next = { url: "http://127.0.0.1:1", port: 1, close: async () => void closed.push("next") };
    const { sequence } = fakes(
      { choice: "ts", cert: true, stored: STORED },
      {
        startNext: () => new Promise((r) => (release = () => r(next))),
        startProxy: () => Promise.reject(new Error("must not start")),
      },
    );
    const failed = expect(sequence.start()).rejects.toThrow("quitting");
    await new Promise((r) => setTimeout(r, 0));
    const stopped = sequence.stop();
    release();
    await Promise.all([failed, stopped]);
    expect(closed).toEqual(["next"]);
    await expect(sequence.start()).rejects.toThrow("quitting");
  });

  test("a server that fails to close is logged, and the others still close", async () => {
    const { sequence, calls, lines } = fakes(
      { choice: "ts", cert: true },
      {
        startProxy: async () => ({
          url: "https://127.0.0.1:2",
          port: 2,
          close: () => Promise.reject(new Error("stuck")),
        }),
      },
    );
    await sequence.start();
    await sequence.stop();
    expect(calls).toContain("close ts");
    expect(lines.join("\n")).toContain("failed to stop an embedded server: stuck");
  });

  test("dev: the Rust front door alone, no certificate, no stored port", async () => {
    const { sequence, calls } = fakes({ choice: "rust", cert: true, stored: STORED, dev: true });
    expect(await sequence.start()).toMatchObject({ url: "http://127.0.0.1:50001", fingerprint: null });
    expect(calls).toEqual(["rust undefined"]);
  });
});

// A merge once brought main's own starts back into main.ts, below the start of
// the chosen backend, without a conflict. Nothing here would have run them.
test("main.ts starts and stops embedded servers only through the sequence", () => {
  const main = readFileSync(path.join(__dirname, "../../electron/main.ts"), "utf8");
  expect(main).not.toMatch(/startEmbedded(NextServer|Backend|RustServer)|startHttp2Proxy/);
  expect(main.match(/createStartSequence\(/g)).toHaveLength(1);
});

// ── real effects ──────────────────────────────────────────────────────────

const T = { timeout: 30_000 };
const ENV_KEYS = ["FAKE_NEXT_REPORT", "FAKE_NEXT_MODE", "CLAUDIUS_PACKAGED", "CLAUDIUS_RUST_SCHEDULER"];
const savedEnv = ENV_KEYS.map((k) => [k, process.env[k]] as const);

let root: string;
let fakeBin: string;
let appDir: string;
let certDir: string;
let rsReport: string;
let nextReport: string;
let portFile: string;
let n = 0;

beforeAll(() => {
  root = realpathSync(mkdtempSync(path.join(tmpdir(), "claudius-start-")));
  ({ fakeBin, appDir } = writeFakeBackends(root));
  certDir = path.join(root, "cert");
  mkdirSync(certDir);
  // As scripts/electron-gen-cert.mjs.
  const pems = selfsigned.generate([{ name: "commonName", value: "127.0.0.1" }], {
    keySize: 2048,
    algorithm: "sha256",
  });
  writeFileSync(path.join(certDir, "cert.pem"), pems.cert);
  writeFileSync(path.join(certDir, "key.pem"), pems.private);
});

afterAll(() => rmSync(root, { recursive: true, force: true }));

beforeEach(() => {
  n += 1;
  rsReport = path.join(root, `rs-${n}.json`);
  nextReport = path.join(root, `next-${n}.json`);
  portFile = path.join(root, `port-${n}`);
  // The Next child inherits process.env (as in the app).
  for (const k of ENV_KEYS) delete process.env[k];
  process.env.FAKE_NEXT_REPORT = nextReport;
});

type Report = { pid: number };
/** Every fake that was started, a stopped one included. */
const pids = (): { rust: number[]; next: number[] } => ({
  rust: existsSync(rsReport) ? [(JSON.parse(readFileSync(rsReport, "utf8")) as Report).pid] : [],
  next: existsSync(nextReport)
    ? (JSON.parse(readFileSync(nextReport, "utf8")) as Report[]).map((r) => r.pid)
    : [],
});

function alive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

afterEach(() => {
  // Only a failing test leaves any.
  for (const pid of [...pids().rust, ...pids().next]) if (alive(pid)) process.kill(pid, "SIGKILL");
  for (const [k, v] of savedEnv) {
    if (v === undefined) delete process.env[k];
    else process.env[k] = v;
  }
});

function launch(choice: Choice, cert: boolean): { sequence: StartSequence; lines: string[] } {
  const lines: string[] = [];
  const push = (l: string) => void lines.push(l);
  const log: BackendLog = { info: push, warn: push, error: push, out: push, err: push };
  const env: Env = {
    PATH: process.env.PATH,
    HOME: process.env.HOME,
    FAKE_RS_REPORT: rsReport,
    CLAUDIUS_RS_BIN: choice === "missing" ? path.join(root, "no-such-claudius") : fakeBin,
  };
  const sequence = createStartSequence(
    { backend: choice === "ts" ? "ts" : "rust" },
    startEffects({
      backend: { env, packaged: false, appDir, repoRoot: root, log },
      certDir: cert ? certDir : path.join(root, "no-cert"),
      portFile,
      log,
    }),
  );
  return { sequence, lines };
}

/** GET through the address the window loads. */
function get(origin: string, p: string): Promise<{ status: number; body: string }> {
  return new Promise((resolve, reject) => {
    let body = "";
    if (origin.startsWith("http://")) {
      http
        .get(origin + p, { agent: false }, (res) => {
          res.setEncoding("utf8");
          res.on("data", (c: string) => (body += c));
          res.on("end", () => resolve({ status: res.statusCode ?? 0, body }));
        })
        .on("error", reject);
      return;
    }
    const client = http2.connect(origin, { rejectUnauthorized: false });
    client.on("error", reject);
    const req = client.request({ ":path": p });
    let status = 0;
    req.setEncoding("utf8");
    req.on("response", (h) => (status = Number(h[":status"])));
    req.on("data", (c: string) => (body += c));
    req.on("end", () => {
      client.close();
      resolve({ status, body });
    });
    req.on("error", reject);
  });
}

describe("the start sequence, with processes", () => {
  test.each(CASES)("$choice, certificate: $cert: twice on one origin, nothing left", T, async ({ choice, cert }) => {
    const urls: string[] = [];
    for (const time of [1, 2]) {
      const { sequence, lines } = launch(choice, cert);
      const started = await sequence.start();
      urls.push(started.url);
      expect(started.url.startsWith(cert ? "https://" : "http://")).toBe(true);
      expect(listening(lines)).toBe(1);

      // The chosen backend answers at the window's address.
      const health = await get(started.url, "/api/rust/health");
      expect(backendProblem(choice === "rust" ? "rust" : "ts", health)).toBeNull();

      // One Next per launch, behind the binary or alone. (The binary's report
      // holds the last launch only.)
      expect(pids().next).toHaveLength(time);
      expect(pids().rust).toHaveLength(choice === "rust" ? 1 : 0);
      const live = [...pids().rust, ...pids().next].filter(alive);
      expect(live).toHaveLength(choice === "rust" ? 2 : 1);

      await sequence.stop();
      expect([...pids().rust, ...pids().next].filter(alive)).toEqual([]);
    }
    expect(urls[1]).toBe(urls[0]);
  });

  test("a server that never listens and ignores SIGTERM is gone when the start fails", T, async () => {
    process.env.FAKE_NEXT_MODE = "stuck";
    await expect(
      startEmbeddedNextServer(appDir, undefined, { readyTimeoutMs: 1_000 }),
    ).rejects.toThrow("did not bind");
    expect(pids().next).toHaveLength(1);
    expect(pids().next.filter(alive)).toEqual([]);
  });
});

describe("the stored port and the certificate", () => {
  test("a port written is read back; anything unusable is not", async () => {
    await writePersistedPort(portFile, 43210);
    expect(await readPersistedPort(portFile)).toBe(43210);
    for (const bad of ["", "nope", "80", "70000"]) {
      writeFileSync(portFile, bad);
      expect(await readPersistedPort(portFile)).toBeUndefined();
    }
    expect(await readPersistedPort(path.join(root, "none"))).toBeUndefined();
  });

  test("a certificate has Electron's fingerprint; a missing one is null", async () => {
    expect((await loadProxyCert(certDir))?.fingerprint).toMatch(/^sha256\/[A-Za-z0-9+/]{43}=$/);
    expect(await loadProxyCert(path.join(root, "none"))).toBeNull();
  });
});

// ── what the packaged smoke checks ────────────────────────────────────────

describe("the packaged smoke's checks", () => {
  const rust = { status: 200, body: '{"ok":true,"backend":"rust"}' };
  const next404 = { status: 404, body: "<!DOCTYPE html>" };

  test("the window must talk to the chosen backend", () => {
    expect(backendProblem("rust", rust)).toBeNull();
    expect(backendProblem("ts", next404)).toBeNull();
    expect(backendProblem("rust", next404)).toContain("should talk to the rust backend");
    expect(backendProblem("ts", rust)).toContain("should talk to the ts backend");
  });

  test("the chosen backend: the build's marker, unless the env says otherwise", () => {
    const contents = path.join(root, "Claudius.app", "Contents");
    const [resources, binary] =
      process.platform === "darwin"
        ? [path.join(contents, "Resources"), path.join(contents, "MacOS", "Claudius")]
        : [path.join(contents, "resources"), path.join(contents, "claudius")];
    mkdirSync(resources, { recursive: true });
    expect(expectedBackend(binary, {})).toBe("ts");
    writeFileSync(path.join(resources, "default-backend"), "rust\n");
    expect(expectedBackend(binary, {})).toBe("rust");
    expect(expectedBackend(binary, { CLAUDIUS_BACKEND: "ts" })).toBe("ts");
  });

  test("one embedded server per launch", () => {
    const line = `${LISTENING_LINE}http://127.0.0.1:1 (internal)\n`;
    expect(embeddedServerProblem(`boot\n${line}more\n`)).toBeNull();
    expect(embeddedServerProblem("boot\n")).toContain("got 0");
    expect(embeddedServerProblem(line + line)).toContain("got 2");
  });

  test("stdoutToFile keeps all of stdout, the pid and the arguments", async () => {
    const { spawn } = await import("node:child_process");
    const dir = path.join(root, "it's here");
    mkdirSync(dir);
    const log = path.join(dir, "out.log");
    const script = stdoutToFile(process.execPath, log, dir);
    const code = 'console.log(process.pid, process.argv[1]); console.error("to stderr")';
    const child = spawn(script, ["-e", code, "a b"], { stdio: ["ignore", "pipe", "pipe"] });
    let err = "";
    child.stderr.on("data", (c: Buffer) => (err += c));
    await new Promise((r) => child.once("close", r));
    expect(readFileSync(log, "utf8")).toBe(`${child.pid} a b\n`);
    expect(err).toBe("to stderr\n");
  });

  // Without this, a `ps` that prints other columns would find nothing left.
  test("the process list has this process and its parent", () => {
    const me = listProcesses().find((p) => p.pid === process.pid);
    expect(me).toMatchObject({ ppid: process.ppid });
    expect(me!.command).not.toBe("");
  });

  test("the process list: columns, and children of children", () => {
    const procs = parsePs(
      ["    1     0     1 Ss   /sbin/launchd", "  10     1    10 S+   Claudius --x", "11 10 10 S next-server (v16)", "12 11 12 R sh", "13 1 13 S other", ""].join("\n"),
    );
    expect(procs).toHaveLength(5);
    expect(procs[2]).toEqual({ pid: 11, ppid: 10, pgid: 10, stat: "S", command: "next-server (v16)" });
    expect(descendantsOf(procs, 10).map((p) => p.pid)).toEqual([11, 12]);
  });
});
