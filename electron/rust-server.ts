/**
 * The Rust backend for the desktop app (N08): the `claudius` binary
 * (rust/crates/claudius-server) as the app's HTTP backend, instead of the
 * Next standalone server alone.
 *
 * OPT-IN until T02, except in builds that ship a marker naming it (T10):
 * `<Resources>/default-backend` holding `rust`, which release.yml writes only
 * for branch dispatches with `bundle_rust_backend` (refused on a tag). Tag
 * releases have no marker, so their default is unchanged: with no opt-in,
 * electron/main.ts starts nothing from this module and runs the Next
 * standalone server exactly as before. Turn it on with either
 *   - `CLAUDIUS_BACKEND=rust` in the app's environment (the same variable
 *     `bin/claudiusd` reads; any other value, or unset, keeps the TS server), or
 *   - `--backend=rust` on the command line (`--backend=ts` forces it off), e.g.
 *     `open -a Claudius --args --backend=rust`.
 * Both also override the marker: `--backend=ts` runs a marked build on TS.
 *
 * Topologies (`planBackend`):
 *   - dev (`ELECTRON_START_URL`, i.e. `bun run electron:dev`): the binary in
 *     front of that `next dev`, on a stable loopback port (3100, or
 *     `CLAUDIUS_RS_PORT`); the renderer loads `http://localhost:<port>`
 *     (localhost, not 127.0.0.1: Next 16 dev only serves its HMR socket to the
 *     dev origin's host). The scheduler stays with `next dev` unless it was
 *     started with `CLAUDIUS_RUST_SCHEDULER=1`.
 *   - standalone (packaged, `electron:smoke`): the Next standalone server
 *     behind the binary, as `claudiusd up` runs them: Next on an internal
 *     loopback port with its scheduler off (`CLAUDIUS_RUST_SCHEDULER=1`), the
 *     binary on another with `--next` pointing at it, and the h2 proxy
 *     (electron/proxy.ts) in front of the binary.
 *   - ui (once N04's static export exists): no Next at all. `CLAUDIUS_UI_DIR`,
 *     or a packaged `<Resources>/ui/` holding an export, is served with
 *     `--ui-dir`; with no standalone tree to run either, the binary serves
 *     the UI it was built with (`--features embed-ui`). The binary then runs
 *     the boot tasks itself (`--boot-tasks`).
 *
 * The binary: `CLAUDIUS_RS_BIN`, else `<Resources>/bin/claudius` when
 * packaged (N09 ships it there via electron-builder's extraResources), else
 * `<repo>/rust/target/release/claudius`. A missing binary, an early exit or a
 * failed health check (`GET /api/rust/health` answering `ok`, `backend:
 * "rust"` and our child's pid) logs why and FALLS BACK to the TS server, so
 * the opt-in can't brick the app.
 *
 * The `claude` CLI: the binary never looks for it in its cwd or in a
 * session's folder, only up from its own (GF90). Packaged, that is
 * `<Resources>/bin`, while the CLI ships in
 * `<Resources>/standalone/node_modules`, so every plan passes the install as
 * `--sdk-dir`. Not `--claude-bin`: with an explicit path the SDK host launches
 * resumed sessions differently. `CLAUDIUS_CLAUDE_BIN` still wins.
 *
 * Lifetime: the binary gets `--exit-on-stdin-eof` and a pipe on its stdin
 * that this process holds and never writes to. When the app exits by any
 * route, a crash included, the pipe closes and the binary shuts down as on
 * SIGTERM, ending its sessions and their CLIs. `close()` ends that pipe and
 * sends SIGTERM (Windows has no SIGTERM: the pipe is the graceful path there),
 * then SIGKILL after `RUST_SHUTDOWN_GRACE_MS`. Its logs go where the Next
 * server's go (this process's stdout/stderr), each line prefixed
 * `[claudius-rs]`.
 *
 * Environment (`rustChildEnv`): the desktop-shell leaks never reach the
 * binary, and through it every CLI and tool shell it spawns.
 *
 * Node-only, no `electron` import, so tests/unit can drive it with a fake
 * binary.
 */
import { spawn, type ChildProcess } from "node:child_process";
import { constants as fsConstants, existsSync, promises as fsp, readFileSync } from "node:fs";
import http from "node:http";
import path from "node:path";

import {
  pickEphemeralPort,
  probePort,
  startEmbeddedNextServer,
  type EmbeddedNextServer,
} from "./server";

export type BackendKind = "rust" | "ts";

/**
 * An environment as these functions read it: `process.env`, or a plain
 * object in tests. (The repo's `NodeJS.ProcessEnv` carries Next's required,
 * read-only `NODE_ENV`.)
 */
export type Env = Record<string, string | undefined>;

/** The opt-in env var, shared with `bin/claudiusd`. */
export const BACKEND_ENV = "CLAUDIUS_BACKEND";
/** The opt-in flag: `--backend=rust` / `--backend=ts`. */
export const BACKEND_FLAG = "--backend=";
/** Path to a `claudius` binary, shared with `bin/claudiusd`. */
export const RS_BIN_ENV = "CLAUDIUS_RS_BIN";
/** The health route the binary answers itself (claudius-server's `lib.rs`). */
export const HEALTH_PATH = "/api/rust/health";
/** The dev front door's port when `CLAUDIUS_RS_PORT` doesn't name one. */
export const DEV_RUST_PORT = 3100;
/** Prefix of every line the binary prints. */
export const LOG_PREFIX = "[claudius-rs] ";

const HEALTH_INTERVAL_MS = 50;
/** The binary boots in well under a second; the scheduler's boot is first. */
const HEALTH_TIMEOUT_MS = 30_000;
const HEALTH_REQUEST_TIMEOUT_MS = 2_000;
/**
 * SIGTERM → SIGKILL. The binary's own shutdown ends every session (its CLIs
 * get SIGTERM, then SIGKILL 2 s later) and then gives open HTTP streams 3 s,
 * so 8 s lets it finish; killing it sooner would orphan the CLIs.
 */
export const RUST_SHUTDOWN_GRACE_MS = 8_000;

/** What `backendChoice` found. `warning` names a value it didn't understand. */
export type BackendChoice = { kind: BackendKind; warning?: string };

/**
 * Which backend this launch runs: `--backend=<v>` beats `CLAUDIUS_BACKEND`,
 * which beats `shipped` (`shippedBackend`: the build's own default). Only
 * `rust` (trimmed, any case) opts in and only `ts` opts out; empty and unset
 * take the default; anything else takes it too, with a warning.
 */
export function backendChoice(
  env: Env,
  argv: readonly string[],
  shipped: BackendKind = "ts",
): BackendChoice {
  const flag = [...argv].reverse().find((a) => a.startsWith(BACKEND_FLAG));
  const raw = flag != null ? flag.slice(BACKEND_FLAG.length) : (env[BACKEND_ENV] ?? "");
  const v = raw.trim().toLowerCase();
  if (v === "rust") return { kind: "rust" };
  if (v === "ts") return { kind: "ts" };
  if (v === "") return { kind: shipped };
  const from = flag != null ? flag : `${BACKEND_ENV}=${raw}`;
  return {
    kind: shipped,
    warning: `unknown backend ${JSON.stringify(from)} (rust | ts); using ${shipped}`,
  };
}

/** The marker's name in a packaged app's Resources (see the module doc). */
export const DEFAULT_BACKEND_FILE = "default-backend";

/** The packaged build's own default: `rust` when its marker says so, else `ts`. */
export function shippedBackend(packaged: boolean, resourcesPath: string | undefined): BackendKind {
  if (!packaged || !resourcesPath) return "ts";
  try {
    const marker = readFileSync(path.join(resourcesPath, DEFAULT_BACKEND_FILE), "utf8");
    return marker.trim() === "rust" ? "rust" : "ts";
  } catch {
    return "ts";
  }
}

/** `1` / `true` / `yes` / `on`, as `lib/server/scheduler.ts` reads its flag. */
function truthy(v: string | undefined): boolean {
  return ["1", "true", "yes", "on"].includes((v ?? "").trim().toLowerCase());
}

/** `CLAUDIUS_SCHEDULER=0|false|no|off` turns the Rust scheduler off (as the binary and claudiusd read it). */
export function rustSchedulerOn(env: Env): boolean {
  return !["0", "false", "no", "off"].includes((env.CLAUDIUS_SCHEDULER ?? "").trim().toLowerCase());
}

export type RustBinary = { path: string; source: "env" | "packaged" | "dev" };

/** Where the binary is: `CLAUDIUS_RS_BIN` (relative to the cwd), else the packaged or the dev path. */
export function rustBinaryPath(o: {
  env: Env;
  packaged: boolean;
  resourcesPath?: string;
  repoRoot: string;
  platform?: NodeJS.Platform;
}): RustBinary {
  const exe = (o.platform ?? process.platform) === "win32" ? "claudius.exe" : "claudius";
  const given = (o.env[RS_BIN_ENV] ?? "").trim();
  if (given !== "") return { path: path.resolve(given), source: "env" };
  if (o.packaged) {
    return { path: path.join(o.resourcesPath ?? "", "bin", exe), source: "packaged" };
  }
  return { path: path.join(o.repoRoot, "rust", "target", "release", exe), source: "dev" };
}

/** Why `p` can't be run (`null`: it can). */
export async function rustBinaryProblem(
  p: string,
  platform: NodeJS.Platform = process.platform,
): Promise<string | null> {
  try {
    const st = await fsp.stat(p);
    if (!st.isFile()) return "is not a file";
  } catch {
    return "is missing";
  }
  if (platform === "win32") return null;
  try {
    await fsp.access(p, fsConstants.X_OK);
  } catch {
    return "is not executable";
  }
  return null;
}

/** Vars the binary takes as flags here, and this launcher's own knobs. */
const CONSUMED = [
  BACKEND_ENV,
  RS_BIN_ENV,
  "CLAUDIUS_RS_HOST",
  "CLAUDIUS_RS_PORT",
  "CLAUDIUS_NEXT_URL",
  "CLAUDIUS_UI_DIR",
  "CLAUDIUS_ACCESS_TOKEN",
  "CLAUDIUS_SCHEDULER",
  "CLAUDIUS_BOOT_TASKS",
  "CLAUDIUS_RUST_SCHEDULER",
];

/**
 * The binary's environment: the app's, minus what must not reach it or the
 * CLIs and tool shells it spawns.
 *   - Always: a Next standalone parent's frozen config (`__NEXT_PRIVATE_*`,
 *     `TURBOPACK`, `NEXT_DEPLOYMENT_ID`: a tool shell's `next dev` then dies
 *     with "Invalid distDirRoot") and `CLAUDIUS_PACKAGED` (it turns a
 *     checkout's `next build` into the desktop app's standalone build), the
 *     `ELECTRON_*` knobs (they configure Electron binaries, which the binary
 *     never is; `ELECTRON_RUN_AS_NODE` would turn any Electron app an agent
 *     starts into plain Node), and every variable in `CONSUMED`: the flags
 *     carry those, and an inherited `CLAUDIUS_ACCESS_TOKEN` would put the
 *     loopback backend in token mode, locking the renderer out.
 *   - When the app itself was started from inside an agent session or the
 *     desktop app's own tool shell (`CLAUDECODE`, `AI_AGENT` or a
 *     `__NEXT_PRIVATE_*` var set): `CLAUDE_*`, `CLAUDECODE` and `AI_AGENT`,
 *     that session's socket, ids and per-profile `CLAUDE_CONFIG_DIR`, as
 *     claudiusd drops them. `CLAUDIUSD_KEEP_ENV=1` keeps them. From Finder or
 *     a plain terminal they are the user's settings and pass.
 *   - Set: `NODE_ENV=production` (the dev-only routes stay off, as under
 *     claudiusd), `CLAUDIUS_ELECTRON=1` (what main.ts sets: the server-side
 *     `isElectron()`), `CLAUDIUS_UPDATER_DISABLED=1` (the desktop app owns its
 *     updates; the boot updater stays with the Next it fronts, and alone it
 *     must not git-pull a checkout).
 * The input is not modified.
 */
export function rustChildEnv(parent: Env): NodeJS.ProcessEnv {
  const env: Env = { ...parent };
  const keys = Object.keys(parent);
  const insideSession =
    Boolean(parent.CLAUDECODE) ||
    Boolean(parent.AI_AGENT) ||
    keys.some((k) => k.startsWith("__NEXT_PRIVATE_"));
  const dropSession = insideSession && parent.CLAUDIUSD_KEEP_ENV !== "1";
  for (const k of keys) {
    if (k.startsWith("__NEXT_PRIVATE_") || k.startsWith("ELECTRON_")) delete env[k];
    else if (dropSession && (k.startsWith("CLAUDE_") || k === "CLAUDECODE" || k === "AI_AGENT")) {
      delete env[k];
    }
  }
  for (const k of ["TURBOPACK", "NEXT_DEPLOYMENT_ID", "CLAUDIUS_PACKAGED", ...CONSUMED]) {
    delete env[k];
  }
  env.NODE_ENV = "production";
  env.CLAUDIUS_ELECTRON = "1";
  env.CLAUDIUS_UPDATER_DISABLED = "1";
  return env as NodeJS.ProcessEnv;
}

/** How this launch runs the backend (see the module doc). */
export type BackendPlan =
  | { mode: "dev"; nextUrl: string; scheduler: boolean; preferredPort: number; cwd: string }
  | { mode: "standalone"; appDir: string; scheduler: boolean; cwd: string }
  | { mode: "ui"; uiDir: string | null; appDir: string; scheduler: boolean; cwd: string };

export type BackendOptions = {
  /** The app's environment (`process.env`); read, never modified. */
  env: Env;
  packaged: boolean;
  /** `ELECTRON_START_URL` in dev: the `next dev` to put the binary in front of. */
  devStartUrl?: string;
  /** The Next standalone tree (`defaultAppDir()`). */
  appDir: string;
  /** `process.resourcesPath` when packaged. */
  resourcesPath?: string;
  /** The checkout (dev, smoke). */
  repoRoot: string;
  /**
   * The port for whatever answers at the returned `url`: the binary, or the TS
   * server on a fallback. Set when the window loads that url with no proxy in
   * front (electron/start-sequence.ts). Taken if free. A Next behind the binary
   * never gets it, and dev uses `CLAUDIUS_RS_PORT`.
   */
  preferredPort?: number;
  platform?: NodeJS.Platform;
  healthTimeoutMs?: number;
  shutdownGraceMs?: number;
  log?: BackendLog;
};

/** Where log lines go; the default is this process's console. */
export type BackendLog = {
  info: (msg: string) => void;
  warn: (msg: string) => void;
  error: (msg: string) => void;
  /** The binary's stdout, one prefixed line at a time. */
  out: (line: string) => void;
  /** The binary's stderr, one prefixed line at a time. */
  err: (line: string) => void;
};

export const consoleLog: BackendLog = {
  info: (m) => console.log(m),
  warn: (m) => console.warn(m),
  error: (m) => console.error(m),
  out: (l) => process.stdout.write(l),
  err: (l) => process.stderr.write(l),
};

/** A valid TCP port from `raw`, else `fallback`. */
function portFrom(raw: string | undefined, fallback: number): number {
  const n = Number((raw ?? "").trim());
  return Number.isInteger(n) && n >= 1 && n <= 65535 && (raw ?? "").trim() !== "" ? n : fallback;
}

/** Decide the topology. `exists` is injectable for tests. */
export function planBackend(
  o: Pick<BackendOptions, "env" | "packaged" | "devStartUrl" | "appDir" | "resourcesPath" | "repoRoot">,
  exists: (p: string) => boolean = existsSync,
): BackendPlan {
  if (o.devStartUrl && !o.packaged) {
    return {
      mode: "dev",
      nextUrl: o.devStartUrl,
      // `next dev` runs its own scheduler unless it was told Rust does.
      scheduler: truthy(o.env.CLAUDIUS_RUST_SCHEDULER),
      preferredPort: portFrom(o.env.CLAUDIUS_RS_PORT, DEV_RUST_PORT),
      cwd: o.repoRoot,
    };
  }
  const scheduler = rustSchedulerOn(o.env);
  // Next's cwd when it runs, so `process.cwd()`-relative state (the live
  // source dir, the install root) matches. Also the `--sdk-dir`: always this
  // app's own install, never a workspace.
  const cwd = exists(o.appDir)
    ? o.appDir
    : o.packaged
      ? (o.resourcesPath ?? o.appDir)
      : o.repoRoot;
  const given = (o.env.CLAUDIUS_UI_DIR ?? "").trim();
  if (given !== "") {
    return { mode: "ui", uiDir: path.resolve(given), appDir: o.appDir, scheduler, cwd };
  }
  if (o.packaged && o.resourcesPath) {
    const shipped = path.join(o.resourcesPath, "ui");
    if (exists(path.join(shipped, "index.html"))) {
      return { mode: "ui", uiDir: shipped, appDir: o.appDir, scheduler, cwd };
    }
  }
  if (!exists(path.join(o.appDir, "server.js"))) {
    // No Next to put behind it: the UI built into the binary, if any.
    return { mode: "ui", uiDir: null, appDir: o.appDir, scheduler, cwd };
  }
  return { mode: "standalone", appDir: o.appDir, scheduler, cwd };
}

/** The binary's arguments for a plan (`next`: the standalone server's URL). */
export function rustArgs(plan: BackendPlan, port: number, next?: string): string[] {
  const args = ["--host", "127.0.0.1", "--port", String(port), "--exit-on-stdin-eof"];
  args.push(plan.scheduler ? "--scheduler" : "--no-scheduler");
  args.push("--sdk-dir", plan.cwd);
  switch (plan.mode) {
    case "dev":
      args.push("--next", plan.nextUrl, "--no-ui", "--no-boot-tasks");
      break;
    case "standalone":
      if (next == null) throw new Error("standalone plan needs the Next URL");
      args.push("--next", next, "--no-ui", "--no-boot-tasks");
      break;
    case "ui":
      args.push("--no-next", "--boot-tasks");
      if (plan.uiDir != null) args.push("--ui-dir", plan.uiDir);
      break;
  }
  return args;
}

/**
 * A sink that writes each complete line of a stream with `prefix`; `flush()`
 * writes a trailing partial line.
 */
export function lineForwarder(
  prefix: string,
  write: (line: string) => void,
): { push: (chunk: Buffer | string) => void; flush: () => void } {
  let pending = "";
  return {
    push(chunk) {
      pending += chunk.toString();
      let nl = pending.indexOf("\n");
      while (nl !== -1) {
        write(`${prefix}${pending.slice(0, nl + 1)}`);
        pending = pending.slice(nl + 1);
        nl = pending.indexOf("\n");
      }
    },
    flush() {
      if (pending !== "") write(`${prefix}${pending}\n`);
      pending = "";
    },
  };
}

/** Why a health answer isn't our binary's (`null`: it is). */
export function healthProblem(status: number, body: string, pid: number | undefined): string | null {
  if (status !== 200) return `answered ${status}`;
  let v: unknown;
  try {
    v = JSON.parse(body);
  } catch {
    return "answered something other than JSON";
  }
  const h = v as { ok?: unknown; backend?: unknown; pid?: unknown } | null;
  if (h == null || typeof h !== "object" || h.ok !== true || h.backend !== "rust") {
    return `answered ${body.slice(0, 200)}, not claudius's health`;
  }
  // Binaries from before the field have no pid; accept them.
  if (h.pid !== undefined && h.pid !== pid) {
    return `answered from pid ${String(h.pid)}, not our child ${String(pid)}`;
  }
  return null;
}

/** One `GET /api/rust/health`; `null` on a connection or timeout error. */
function getHealth(port: number): Promise<{ status: number; body: string } | null> {
  return new Promise((resolve) => {
    const req = http.get(
      {
        host: "127.0.0.1",
        port,
        path: HEALTH_PATH,
        agent: false,
        timeout: HEALTH_REQUEST_TIMEOUT_MS,
      },
      (res) => {
        let body = "";
        res.setEncoding("utf8");
        res.on("data", (c: string) => (body += c));
        res.on("end", () => resolve({ status: res.statusCode ?? 0, body }));
        res.on("error", () => resolve(null));
      },
    );
    req.on("timeout", () => req.destroy());
    req.on("error", () => resolve(null));
  });
}

type ExitInfo = { code: number | null; signal: NodeJS.Signals | null };

export type EmbeddedRustServer = {
  /** `http://127.0.0.1:<port>`. */
  url: string;
  port: number;
  pid: number;
  /** Settles when the process has exited and its output is flushed. */
  exited: Promise<ExitInfo>;
  close: () => Promise<void>;
};

/**
 * Spawn the binary on `port` and wait until `/api/rust/health` names it.
 * Rejects (after making sure the child is gone) on an early exit, a spawn
 * error or no healthy answer within `healthTimeoutMs`.
 */
export async function startEmbeddedRustServer(o: {
  binary: string;
  args: string[];
  port: number;
  cwd: string;
  env: NodeJS.ProcessEnv;
  healthTimeoutMs?: number;
  shutdownGraceMs?: number;
  log?: BackendLog;
}): Promise<EmbeddedRustServer> {
  const log = o.log ?? consoleLog;
  const grace = o.shutdownGraceMs ?? RUST_SHUTDOWN_GRACE_MS;
  // stdin: the lifeline pipe (see the module doc). Never written to.
  const child: ChildProcess = spawn(o.binary, o.args, {
    cwd: o.cwd,
    env: o.env,
    stdio: ["pipe", "pipe", "pipe"],
    windowsHide: true,
  });
  // Writing to (or ending) the pipe of a process that's gone is EPIPE.
  child.stdin?.on("error", () => {});
  const out = lineForwarder(LOG_PREFIX, log.out);
  const err = lineForwarder(LOG_PREFIX, log.err);
  child.stdout?.on("data", (c: Buffer) => out.push(c));
  child.stderr?.on("data", (c: Buffer) => err.push(c));

  // Mutated by the child's events; read through `state` so the checks
  // below aren't narrowed away.
  const state: { exit: ExitInfo | null; spawnError: Error | null } = {
    exit: null,
    spawnError: null,
  };
  const exited = new Promise<ExitInfo>((resolve) => {
    child.once("close", (code, signal) => {
      out.flush();
      err.flush();
      state.exit = { code, signal };
      resolve(state.exit);
    });
  });
  // A spawn failure (ENOENT, EACCES) emits `error`, then `close`.
  child.once("error", (e) => {
    state.spawnError = e;
  });

  const killNow = () => {
    if (state.exit == null) {
      try {
        child.kill("SIGKILL");
      } catch {
        // Already gone.
      }
    }
  };

  const timeoutMs = o.healthTimeoutMs ?? HEALTH_TIMEOUT_MS;
  try {
    const deadline = Date.now() + timeoutMs;
    let last = "no answer";
    for (;;) {
      if (state.exit != null || state.spawnError != null) {
        const { code, signal } = await exited;
        const why = state.spawnError
          ? `could not start (${state.spawnError.message})`
          : `exited (code=${code}, signal=${signal ?? "<none>"})`;
        throw new Error(`claudius ${why} before it was healthy on port ${o.port}`);
      }
      const res = await getHealth(o.port);
      if (res != null) {
        const problem = healthProblem(res.status, res.body, child.pid);
        if (problem == null && state.exit == null) break;
        if (problem != null) last = problem;
      }
      if (Date.now() >= deadline) {
        throw new Error(
          `claudius on port ${o.port} not healthy within ${timeoutMs}ms (${HEALTH_PATH}: ${last})`,
        );
      }
      await Promise.race([new Promise((r) => setTimeout(r, HEALTH_INTERVAL_MS)), exited]);
    }
  } catch (e) {
    killNow();
    await exited;
    throw e;
  }

  let closing: Promise<void> | null = null;
  const close = (): Promise<void> => {
    closing ??= (async () => {
      if (state.exit != null) return;
      // Graceful on every platform: the pipe's end is `--exit-on-stdin-eof`.
      child.stdin?.end();
      if (process.platform !== "win32") {
        try {
          child.kill("SIGTERM");
        } catch {
          // Raced with its own exit.
        }
      }
      const timer = setTimeout(killNow, grace);
      timer.unref();
      await exited;
      clearTimeout(timer);
    })();
    return closing;
  };

  return {
    url: `http://127.0.0.1:${o.port}`,
    port: o.port,
    pid: child.pid as number,
    exited,
    close,
  };
}

/** What `startEmbeddedBackend` runs: the url to load or front, and how to stop it. */
export type EmbeddedBackend = EmbeddedNextServer & {
  kind: BackendKind;
  /** One line for the log: what runs where. */
  describe: string;
};

/** `preferred` if nothing listens there, else a kernel-chosen port. */
async function freePort(preferred: number | undefined, log: BackendLog): Promise<number> {
  if (preferred != null && !(await probePort(preferred))) return preferred;
  if (preferred != null) {
    log.warn(`[electron/rust] port ${preferred} is in use, using a random one`);
  }
  return pickEphemeralPort();
}

/**
 * Start the backend for a `CLAUDIUS_BACKEND=rust` launch (see the module
 * doc): the binary per `planBackend`, with the Next standalone server behind
 * it when the plan has one. Falls back to the TS server, logging why, when
 * the binary is missing or doesn't come up healthy. `close()` stops the
 * binary first, then the Next behind it.
 */
export async function startEmbeddedBackend(o: BackendOptions): Promise<EmbeddedBackend> {
  const log = o.log ?? consoleLog;
  const plan = planBackend(o);
  const bin = rustBinaryPath(o);

  const fallback = async (why: string): Promise<EmbeddedBackend> => {
    log.error(`[electron/rust] ${why}; falling back to the TS server`);
    if (plan.mode === "dev") {
      const url = new URL(plan.nextUrl);
      return {
        kind: "ts",
        url: plan.nextUrl,
        port: Number(url.port) || (url.protocol === "https:" ? 443 : 80),
        close: async () => {},
        describe: `next dev at ${plan.nextUrl}`,
      };
    }
    const next = await startEmbeddedNextServer(plan.appDir, o.preferredPort);
    return { ...next, kind: "ts", describe: `next (standalone) at ${next.url}` };
  };

  const problem = await rustBinaryProblem(bin.path, o.platform);
  if (problem != null) {
    const how =
      bin.source === "env"
        ? `${RS_BIN_ENV} names it`
        : bin.source === "packaged"
          ? "the packaged app should ship it"
          : `build it with \`cargo build --release -p claudius-server\` in rust/, or set ${RS_BIN_ENV}`;
    return fallback(`${BACKEND_ENV}=rust, but the claudius binary at ${bin.path} ${problem} (${how})`);
  }

  const env = rustChildEnv(o.env);
  const start = (args: string[], port: number) =>
    startEmbeddedRustServer({
      binary: bin.path,
      args,
      port,
      cwd: plan.cwd,
      env,
      healthTimeoutMs: o.healthTimeoutMs,
      shutdownGraceMs: o.shutdownGraceMs,
      log,
    });
  const watch = (rs: EmbeddedRustServer, stopping: () => boolean) => {
    void rs.exited.then(({ code, signal }) => {
      if (!stopping()) {
        log.error(
          `[electron/rust] claudius (pid ${rs.pid}) exited unexpectedly (code=${code}, signal=${signal ?? "<none>"}): the app has no backend until it restarts`,
        );
      }
    });
  };

  if (plan.mode === "dev") {
    const port = await freePort(plan.preferredPort, log);
    let rs: EmbeddedRustServer;
    try {
      rs = await start(rustArgs(plan, port), port);
    } catch (e) {
      return fallback((e as Error).message);
    }
    let stopping = false;
    watch(rs, () => stopping);
    const url = `http://localhost:${rs.port}`;
    log.info(`[electron/rust] claudius ${bin.path} (pid ${rs.pid}) at ${url} in front of ${plan.nextUrl}`);
    return {
      kind: "rust",
      url,
      port: rs.port,
      close: () => {
        stopping = true;
        return rs.close();
      },
      describe: `claudius at ${url} → next dev at ${plan.nextUrl}`,
    };
  }

  if (plan.mode === "ui") {
    const port = await freePort(o.preferredPort, log);
    let rs: EmbeddedRustServer;
    try {
      rs = await start(rustArgs(plan, port), port);
    } catch (e) {
      return fallback((e as Error).message);
    }
    let stopping = false;
    watch(rs, () => stopping);
    const ui = plan.uiDir ?? "the UI built into the binary";
    log.info(`[electron/rust] claudius ${bin.path} (pid ${rs.pid}) at ${rs.url}, alone, serving ${ui}`);
    return {
      kind: "rust",
      url: rs.url,
      port: rs.port,
      close: () => {
        stopping = true;
        return rs.close();
      },
      describe: `claudius at ${rs.url} serving ${ui}`,
    };
  }

  // standalone: Next first (the binary needs its URL), its scheduler off
  // when the binary's is on, so jobs don't fire twice.
  let next = await startEmbeddedNextServer(plan.appDir, undefined, {
    env: { CLAUDIUS_RUST_SCHEDULER: plan.scheduler ? "1" : undefined },
  });
  let rs: EmbeddedRustServer;
  try {
    const port = await freePort(o.preferredPort, log);
    rs = await start(rustArgs(plan, port, next.url), port);
  } catch (e) {
    // The Next running now was started for the binary (its scheduler may be
    // off): restart it as the TS path starts it.
    await next.close();
    log.error(`[electron/rust] ${(e as Error).message}; falling back to the TS server`);
    next = await startEmbeddedNextServer(plan.appDir, o.preferredPort);
    return { ...next, kind: "ts", describe: `next (standalone) at ${next.url}` };
  }
  let stopping = false;
  watch(rs, () => stopping);
  log.info(`[electron/rust] claudius ${bin.path} (pid ${rs.pid}) at ${rs.url} in front of next at ${next.url}`);
  let closing: Promise<void> | null = null;
  return {
    kind: "rust",
    url: rs.url,
    port: rs.port,
    close: () => {
      stopping = true;
      // The front door first (it ends its sessions), then what it fronts.
      closing ??= rs.close().then(() => next.close());
      return closing;
    },
    describe: `claudius at ${rs.url} → next at ${next.url}`,
  };
}
