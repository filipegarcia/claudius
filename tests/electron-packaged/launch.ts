/**
 * Playwright launcher for the PACKAGED desktop artifact (the AppImage /
 * deb / rpm electron binary produced by the release pipeline) — as opposed
 * to `tests/electron/launch.ts`, which drives the freshly-compiled
 * `dist-electron/main.js` against a shared `next dev`.
 *
 * The difference is the whole point: the packaged binary has
 * `app.isPackaged === true`, so it boots its OWN embedded Next server from
 * the bundled `resources/standalone` tree and loads `/` from loopback —
 * exactly what ships to users. That exercises the parts the dev-server
 * specs can't: native-module ABI, the standalone bundle, the SDK binary,
 * and the Linux Chromium sandbox path that crashed the AppImage.
 *
 * The binary under test is supplied via `CLAUDIUS_PACKAGED_BINARY` (an
 * absolute path). Specs `test.skip` themselves when it's unset so a bare
 * `playwright test` with no artifact is a no-op, not a failure.
 */
import type { ChildProcess } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import {
  _electron as electron,
  type ElectronApplication,
  type Page,
} from "@playwright/test";

import { descendantsOf, describeProcs, listProcesses, type Proc } from "../../electron/process-tree";
import { backendChoice, shippedBackend, type BackendKind, type Env } from "../../electron/rust-server";
import { LISTENING_LINE } from "../../electron/start-sequence";

/**
 * Time-budget multiplier for the packaged smokes: 2 when the x64 app runs on
 * an Apple-silicon host, so every launch goes through Rosetta (the release
 * pipeline's `macos-x64-smoke` job), and 1 everywhere else.
 *
 * Under Rosetta a cold boot on a slow runner outran the native budget
 * (v0.3.337.2). Attempt 1 spent its whole 120 s inside `electron.launch`
 * and never finished attaching to Chromium's DevTools socket. The retry
 * launched in 37 s, waited 69 s for the main window, and was cut off by the
 * 150 s test timeout while the titlebar was still rendering: slow, not hung.
 * Passing x64 tests already take 2.1–2.5 min each against that 150 s cap.
 * A crash still fails fast; this only stops a slow boot reading as a hang.
 */
export const PACKAGED_SLOWDOWN =
  process.platform === "darwin" &&
  process.arch === "arm64" &&
  process.env.CLAUDIUS_PACKAGED_ARCH === "x64"
    ? 2
    : 1;

export type LaunchedPackaged = {
  app: ElectronApplication;
  /**
   * Snapshot of everything the packaged Electron main process has emitted
   * to stdout/stderr since launch. Updated live as the process writes.
   * Used by `mac-smoke.spec.ts` / `appimage-smoke.spec.ts` to assert no
   * fatal markers appear (uncaught exceptions, native-module load
   * failures, the SDK's "exists but failed to launch" pattern, etc.).
   *
   * stdout is complete from the first line (see `stdoutToFile`); stderr
   * starts when `electron.launch` returns. Read it when the test needs it.
   */
  readLogs: () => string;
  /**
   * Resolves when the Electron child emits `close`: it has exited AND every
   * stdio pipe Playwright gave it is at EOF. Playwright's `app.close()` and
   * its worker teardown both wait for this event, so `teardownPackaged` waits
   * on it too, not on the exit code or on `app.close()` settling.
   */
  processClosed: Promise<void>;
};

/**
 * An sh script that runs `binary` with its stdout going to `log`, and its path.
 *
 * The packaged app doesn't wait for Playwright while it starts, and Playwright
 * reads and drops its stdout until `electron.launch` returns. What the app
 * prints before that, such as the line per embedded server, would be lost.
 * `exec` keeps the pid, the process group and the other pipes; Playwright only
 * needs stderr.
 */
export function stdoutToFile(binary: string, log: string, dir: string): string {
  const quote = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`;
  const script = join(dir, "launch.sh");
  writeFileSync(script, `#!/bin/sh\nexec ${quote(binary)} "$@" >>${quote(log)}\n`, { mode: 0o755 });
  writeFileSync(log, "");
  return script;
}

/**
 * Launch the packaged binary with an isolated HOME + userData so the smoke
 * can neither read nor stomp anything on the runner, and the single-instance
 * lock can't collide with a stray prior launch.
 *
 * We deliberately do NOT set `ELECTRON_START_URL` — that env var is honored
 * only in unpackaged/dev builds (see electron/main.ts:resolveStartUrl). For
 * the real artifact we want the embedded-server path.
 */
export async function launchPackaged(
  executablePath: string,
): Promise<LaunchedPackaged> {
  const home = mkdtempSync(join(tmpdir(), "claudius-pkg-home-"));
  const userData = mkdtempSync(join(tmpdir(), "claudius-pkg-userdata-"));

  const scratch = mkdtempSync(join(tmpdir(), "claudius-pkg-launch-"));
  const stdoutLog = join(scratch, "stdout.log");

  const app = await electron.launch({
    executablePath: stdoutToFile(executablePath, stdoutLog, scratch),
    // `--user-data-dir` is honored by electron/main.ts (it skips its own
    // setPath override when the switch is present), giving this run a
    // throwaway profile.
    //
    // We do NOT pass --no-sandbox here: the executablePath is the AppImage
    // launch wrapper (build/after-pack.js), which adds --no-sandbox itself when
    // $APPIMAGE is set (the release job sets it). The wrapper `exec`s the real
    // binary in-place (same PID, same stdio), so Playwright's CDP attachment
    // survives. Letting the wrapper do it keeps this test exercising the real
    // launch path rather than papering over it.
    args: [`--user-data-dir=${userData}`],
    // Packaged cold start = require("next") inside the asar + app.prepare()
    // + first SSR. Generous ceiling so a slow runner doesn't read as a hang
    // (doubled under Rosetta — see PACKAGED_SLOWDOWN).
    timeout: 120_000 * PACKAGED_SLOWDOWN,
    env: {
      ...process.env,
      HOME: home,
      // No ANTHROPIC_API_KEY: the chat shell renders without one, and the
      // heartbeat route does no I/O — the boot smoke needs neither.
      NEXT_TELEMETRY_DISABLED: "1",
    },
  });

  // Capture main-process stderr into a growing buffer (stdout has its file).
  //
  // Why this is needed: the existing UI assertions (titlebar visible,
  // /api/heartbeat OK) cover the "process didn't crash" dimension well, but
  // miss a whole class of regressions that print loudly to the terminal
  // without breaking the renderer — e.g. "Cannot find module" warnings from
  // a dropped asarUnpack rule, `dlopen … incompatible architecture` from a
  // mixed-arch standalone tree, "exists but failed to launch" from the SDK
  // when a session is created. We capture stdio here so the spec can scan
  // for those markers as a separate assertion after the boot path lands.
  //
  // `app.process()` returns the real ChildProcess Playwright spawned. We never
  // re-emit: the buffer is text-only, the test reads it on demand.
  const buf: string[] = [];
  const child = app.process();
  child.stderr?.on("data", (d: Buffer | string) => buf.push(d.toString()));
  const processClosed = new Promise<void>((resolve) =>
    child.once("close", () => resolve()),
  );

  return {
    app,
    readLogs: () => readFileSync(stdoutLog, "utf8") + buf.join(""),
    processClosed,
  };
}

/**
 * Resolve the MAIN application window, skipping the cold-start splash.
 *
 * The packaged build opens a splash BrowserWindow first (electron/splash.ts)
 * that loads an inline `data:` URL, then opens the real window which loads
 * `http://127.0.0.1:<port>` from the embedded server and is destroyed once
 * the main window paints. `firstWindow()` would race the splash, so we poll
 * for the window whose origin is loopback — that's unambiguously the app.
 *
 * If the app crashed at launch (e.g. the Chromium SUID-sandbox abort) no
 * such window ever appears and this throws with an actionable message — the
 * regression signal we want CI to surface.
 */
export async function waitForMainWindow(
  app: ElectronApplication,
  timeoutMs = 90_000 * PACKAGED_SLOWDOWN,
): Promise<Page> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    for (const w of app.windows()) {
      let url = "";
      try {
        url = w.url();
      } catch {
        // Window is mid-teardown (the splash being destroyed) — ignore.
      }
      if (/^https?:\/\/(127\.0\.0\.1|localhost):\d+/.test(url)) {
        return w;
      }
    }
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(
    "packaged app never opened its main (loopback-origin) window within " +
      `${timeoutMs}ms — it most likely crashed at launch (e.g. the AppImage ` +
      "Chromium sandbox abort). Check the captured stdout/stderr.",
  );
}

/**
 * Fetch `path` from the main window, the way the renderer reaches
 * the embedded server (through the https/h2 loopback proxy, whose self-signed
 * certificate only the app trusts, so the test process can't call it itself).
 *
 * Retried when a navigation destroys the page mid-call. A fresh profile's
 * first page is still routing (`/` redirects to `/welcome`), and on a slow
 * runner that redirect lands as a full page load: "Execution context was
 * destroyed, most likely because of a navigation". That failed the Linux
 * AppImage smoke for v0.3.327.1 and v0.3.332.0 though the server was up.
 * Depending on timing, the same navigation instead aborts the request in
 * flight ("Failed to fetch"), so that is retried too; a server that is really
 * down still fails, with that error, at the deadline. Other errors (crash,
 * closed window) fail straight away, and a non-OK answer is returned as is.
 */
export async function fetchInWindow(
  page: Page,
  path: string,
  timeoutMs = 30_000,
): Promise<{ ok: boolean; status: number; body: string }> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    try {
      await page.waitForLoadState("domcontentloaded");
      return await page.evaluate(async (p) => {
        const res = await fetch(p);
        return { ok: res.ok, status: res.status, body: await res.text() };
      }, path);
    } catch (err) {
      const navigated = /Execution context was destroyed|Cannot find context with specified id|Failed to fetch/.test(
        String(err),
      );
      if (!navigated || Date.now() > deadline) throw err;
      await new Promise((r) => setTimeout(r, 250));
    }
  }
}

/** Where the app under test keeps its resources, from its executable. */
function resourcesDir(binary: string): string {
  return process.platform === "darwin"
    ? join(dirname(dirname(binary)), "Resources")
    : join(dirname(binary), "resources");
}

/** The backend this build must run, by the app's own rule (electron/main.ts). */
export function expectedBackend(binary: string, env: Env = process.env): BackendKind {
  return backendChoice(env, [], shippedBackend(true, resourcesDir(binary))).kind;
}

/**
 * Why an answer to `/api/rust/health` isn't the `expected` backend's (`null`:
 * it is). Only the Rust binary answers it; Next has no such route. So this
 * also fails when Rust was chosen and the app fell back to the TS server.
 */
export function backendProblem(
  expected: BackendKind,
  res: { status: number; body: string },
): string | null {
  let rust = false;
  try {
    const health = JSON.parse(res.body) as { ok?: unknown; backend?: unknown } | null;
    rust = res.status === 200 && health?.ok === true && health.backend === "rust";
  } catch {
    // Next's 404 page.
  }
  if (rust === (expected === "rust")) return null;
  return `the window should talk to the ${expected} backend, but /api/rust/health answered ${res.status} ${res.body.slice(0, 200)}`;
}

/** Why a launch's logs don't show exactly one embedded server (`null`: they do). */
export function embeddedServerProblem(logs: string): string | null {
  // Anywhere in a line: another process's partial line can come before it.
  const count = logs.split(LISTENING_LINE).length - 1;
  if (count === 1) return null;
  return `expected one "embedded server listening" line for the launch, got ${count}`;
}

/**
 * How long `app.close()` gets before the packaged process is SIGKILLed. An
 * unbounded `close()` once hung until the 150 s test timeout fired inside
 * `afterEach`. The test had already passed its assertions, but Playwright
 * counted it flaky and failed the Linux AppImage smoke job (v0.3.324.2).
 */
const CLOSE_TIMEOUT_MS = 20_000 * PACKAGED_SLOWDOWN;

/**
 * How long the app's other processes get to go once it has quit. The TS server
 * isn't waited for on quit; it closes on SIGTERM, a moment after the app.
 */
const LEFTOVER_GRACE_MS = 10_000 * PACKAGED_SLOWDOWN;

/** How long a killed app gets to release its stdio before we cut it loose. */
const REAP_TIMEOUT_MS = 10_000;

/** How long `close` gets to follow once our ends of the pipes are destroyed. */
const SETTLE_TIMEOUT_MS = 1_000;

/** True if `promise` resolves within `ms`, false if the time runs out first. */
async function resolvesWithin(
  promise: Promise<unknown>,
  ms: number,
): Promise<boolean> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const resolved = await Promise.race([
    promise.then(() => true),
    new Promise<false>((resolve) => {
      timer = setTimeout(() => resolve(false), ms);
    }),
  ]);
  clearTimeout(timer);
  return resolved;
}

/**
 * SIGKILL the packaged app's whole process group, not just its main pid.
 *
 * Playwright spawns Electron `detached`, so Electron leads its own process
 * group, and gives it five fds, four of them pipes (stdin is ignored). On
 * Linux, fds 3 and 4 leak into the children the main process spawns,
 * including the embedded `next-server` (electron/server.ts spawns it without
 * `detached`, so it shares the group). Killing only the main pid orphaned
 * `next-server`, which kept Playwright's pipes open. Playwright never saw the
 * process `close` and waited for it in worker teardown until the 150 s
 * timeout. That failed the Linux AppImage smoke for v0.3.332.0 and
 * v0.3.332.2, though every test had passed. `proc.kill()` also sets
 * `proc.killed`, which makes Playwright skip its own group kill, so it
 * couldn't clean up after us either.
 *
 * The group can still be killed after the main pid has exited, as long as
 * any member is alive.
 */
function killProcessGroup(proc: ChildProcess): void {
  if (process.platform !== "win32" && proc.pid) {
    try {
      process.kill(-proc.pid, "SIGKILL");
      return;
    } catch {
      // ESRCH: no live process has that group id. Either everything is gone
      // or the main pid doesn't lead its own group. EPERM: refused. Either
      // way, fall back to the pid. On a child that already exited,
      // proc.kill() is a no-op and leaves `proc.killed` unset.
    }
  }
  proc.kill("SIGKILL");
}

/**
 * Wait for `close` after the kill. If a descendant outside the group still
 * holds a pipe, destroy our ends so `close` fires anyway: Playwright waits
 * for that event before it lets the worker exit. Node counts one close per
 * piped fd, so all of `proc.stdio` must go, not just stdout and stderr.
 */
async function reap(
  launched: LaunchedPackaged,
  proc: ChildProcess,
): Promise<void> {
  if (await resolvesWithin(launched.processClosed, REAP_TIMEOUT_MS)) return;
  console.warn(
    `[electron-packaged] pid ${proc.pid} stdio still open ${REAP_TIMEOUT_MS}ms after SIGKILL — destroying the pipes`,
  );
  for (const stream of proc.stdio) stream?.destroy();
  // `close` also needs the exit, so it can still be missing here if the
  // SIGKILL didn't take. Say so, or the worker-teardown timeout that follows
  // has no explanation in the log.
  if (await resolvesWithin(launched.processClosed, SETTLE_TIMEOUT_MS)) return;
  console.warn(
    `[electron-packaged] pid ${proc.pid} still not closed after its pipes were destroyed ` +
      `(exitCode=${proc.exitCode}, signalCode=${proc.signalCode}) — Playwright's worker teardown will wait on it`,
  );
}

/**
 * Quit the app and fail if it, or any process it started, is still there
 * afterwards. Whatever is left is killed first, so the next test starts clean.
 */
export async function teardownPackaged(
  launched: LaunchedPackaged,
  list: () => Proc[] = listProcesses,
): Promise<void> {
  const proc = launched.app.process();
  // Before the quit: an orphan is no longer the app's descendant after it.
  // The process group also covers what starts later (see `killProcessGroup`).
  const before = proc.pid ? descendantsOf(list(), proc.pid).map((p) => p.pid) : [];
  const left = () =>
    list().filter((p) => p.pid === proc.pid || p.pgid === proc.pid || before.includes(p.pid));

  // Wait for `close` itself, not for close() to settle. close() can return
  // while the pipes are still held: Playwright's client turns a dropped
  // connection ("Target closed") into a normal return. And the exit code
  // isn't enough: the main pid can exit while an orphaned `next-server` keeps
  // Playwright's pipes open, which hangs worker teardown just the same.
  launched.app.close().catch(() => {
    // Throws if the process already exited; `processClosed` covers that.
  });
  const closed = await resolvesWithin(launched.processClosed, CLOSE_TIMEOUT_MS);
  let leftovers = left();
  if (closed) {
    // `close` doesn't prove it: on macOS an orphan doesn't hold the pipes.
    const deadline = Date.now() + LEFTOVER_GRACE_MS;
    while (leftovers.length > 0 && Date.now() < deadline) {
      await new Promise((r) => setTimeout(r, 250));
      leftovers = left();
    }
    if (leftovers.length === 0) return;
  }

  const exited = proc.exitCode !== null || proc.signalCode !== null;
  const state = closed
    ? `pid ${proc.pid} has quit, but processes it started are still running`
    : exited
      ? `pid ${proc.pid} exited (${proc.signalCode ?? `code ${proc.exitCode}`}) but its stdio is still open, most likely held by an orphaned child, ${CLOSE_TIMEOUT_MS}ms after app.close()`
      : `pid ${proc.pid} still running ${CLOSE_TIMEOUT_MS}ms after app.close()`;
  // The log tail shows what the app was doing when it wouldn't quit.
  const problem =
    `[electron-packaged] ${state} — SIGKILLing process group ${proc.pid}\n` +
    `--- processes left ---\n${describeProcs(leftovers)}\n` +
    `--- captured stdio (last 2048 chars) ---\n${launched.readLogs().slice(-2048)}`;
  killProcessGroup(proc);
  // Any that left the app's group.
  for (const p of leftovers) {
    if (p.pgid === proc.pid || p.pid === proc.pid) continue;
    try {
      process.kill(p.pid, "SIGKILL");
    } catch {
      // Gone by now.
    }
  }
  if (!closed) await reap(launched, proc);
  throw new Error(problem);
}
