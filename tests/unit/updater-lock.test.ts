import { spawn, execFileSync, type ChildProcess } from "node:child_process";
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
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, test } from "vitest";
import { psStartMs } from "@/lib/server/scheduler-lock";
import { keepLockForRestart, lockDir, RESTART_MS, withUpdaterLock } from "@/lib/server/updater/lock";

/**
 * GF401 — one updater per checkout, across processes. The Rust half and the
 * mixed pair are in rust/crates/claudius-server/tests/updater_lock.rs.
 *
 * SAFETY: every update here runs on a throwaway clone under the temp dir, in
 * a child with its own HOME, a fake `bun` and a fake `bin/claudiusd`.
 */

const cleanups: Array<() => void> = [];
afterEach(() => {
  for (const f of cleanups.splice(0).reverse()) f();
  globalThis.__claudiusUpdaterLeases = undefined;
  globalThis.__claudiusUpdaterStartedAt = undefined;
});

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
async function until(what: string, ok: () => boolean, ms = 20_000): Promise<void> {
  const end = Date.now() + ms;
  while (!ok()) {
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await sleep(25);
  }
}

function tempDir(): string {
  const d = realpathSync(mkdtempSync(join(tmpdir(), "claudius-updater-lock-")));
  cleanups.push(() => rmSync(d, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 }));
  return d;
}

// ------------------------------------------------------------- two processes

/** The stubs log here and stop at a `gate-<name>` file until it is removed. */
const HOLD = `
hold() {
  [ -e "$W/gate-$1" ] || return 0
  : > "$W/at-$1"
  i=0
  while [ -e "$W/gate-$1" ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i + 1)); done
}
`;

class World {
  readonly dir = tempDir();
  readonly install = join(this.dir, "install");
  readonly env: Record<string, string> = {
    PATH: process.env.PATH ?? "/usr/bin:/bin",
    HOME: join(this.dir, "home"),
    CLAUDE_CONFIG_DIR: join(this.dir, "config"),
    CLAUDIUS_INSTALL_ROOT: this.install,
    CLAUDIUS_UPDATER_DISABLED: "1",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_CEILING_DIRECTORIES: this.dir,
    GIT_AUTHOR_NAME: "t",
    GIT_AUTHOR_EMAIL: "t@example.com",
    GIT_COMMITTER_NAME: "t",
    GIT_COMMITTER_EMAIL: "t@example.com",
  };
  private n = 0;

  constructor(daemon: boolean) {
    writeFileSync(join(this.dir, "test-world"), "");
    mkdirSync(join(this.dir, "home", ".bun", "bin"), { recursive: true });
    this.git(this.dir, "init", "-q", "--bare", "-b", "main", "remote.git");
    this.git(this.dir, "init", "-q", "-b", "main", "seed");
    writeFileSync(join(this.dir, "seed", ".gitignore"), ".claudius/\nbin/\n");
    writeFileSync(join(this.dir, "seed", "mine.txt"), "base\n");
    this.git(join(this.dir, "seed"), "remote", "add", "origin", join(this.dir, "remote.git"));
    this.push();
    this.git(this.dir, "clone", "-q", "remote.git", "install");
    const realGit = execFileSync("/bin/sh", ["-c", "command -v git"], { encoding: "utf8" }).trim();
    this.script("home/.bun/bin/git", `echo "git $*" >> "$W/calls"\nhold "git-$1"\nexec "${realGit}" "$@"`);
    this.script("home/.bun/bin/bun", `echo "bun $*" >> "$W/calls"\nhold "bun-$1"\n[ "$1" = run ] && : > "$W/built"\nexit 0`);
    this.script("install/bin/claudiusd", `echo "claudiusd $*" >> "$W/calls"\nhold claudiusd`);
    if (daemon) {
      mkdirSync(join(this.install, ".claudius"));
      writeFileSync(join(this.install, ".claudius", "claudius.pid"), "4242\n");
    }
  }

  private script(path: string, body: string): void {
    const p = join(this.dir, path);
    mkdirSync(join(p, ".."), { recursive: true });
    writeFileSync(p, `#!/bin/sh\nW='${this.dir}'\n${HOLD}\n${body}\n`);
    chmodSync(p, 0o755);
  }

  git(cwd: string, ...args: string[]): string {
    return execFileSync("git", args, { cwd, env: this.env as NodeJS.ProcessEnv, encoding: "utf8" });
  }

  /** One more commit upstream. */
  push(): void {
    const seed = join(this.dir, "seed");
    writeFileSync(join(seed, "upstream.txt"), `${++this.n}\n`);
    this.git(seed, "add", "-A");
    this.git(seed, "commit", "-q", "-m", `up ${this.n}`);
    this.git(seed, "push", "-q", "origin", "main");
  }

  gate(name: string): { reached: () => Promise<void>; open: () => void } {
    writeFileSync(join(this.dir, `gate-${name}`), "");
    const open = () => rmSync(join(this.dir, `gate-${name}`), { force: true });
    cleanups.push(open);
    return { reached: () => until(`at-${name}`, () => existsSync(join(this.dir, `at-${name}`))), open };
  }

  calls(prefix: string): number {
    const p = join(this.dir, "calls");
    return existsSync(p) ? readFileSync(p, "utf8").split("\n").filter((l) => l.startsWith(prefix)).length : 0;
  }

  /** What an update does, once each. */
  counts() {
    return {
      stash: this.calls("git stash push"),
      pull: this.calls("git pull"),
      install: this.calls("bun install"),
      build: this.calls("bun run build"),
      restart: this.calls("claudiusd up"),
    };
  }

  expectEditBack(): void {
    expect(readFileSync(join(this.install, "mine.txt"), "utf8")).toBe("my edit\n");
    expect(readFileSync(join(this.install, "upstream.txt"), "utf8")).toBe(`${this.n}\n`);
    expect(this.git(this.install, "stash", "list")).toBe("");
    expect(this.git(this.install, "status", "--porcelain")).toBe(" M mine.txt\n");
  }

  async updater(): Promise<Updater> {
    const child = spawn(
      process.execPath,
      [
        "--experimental-transform-types",
        "--no-warnings",
        fileURLToPath(new URL("./helpers/updater-process.mjs", import.meta.url)),
      ],
      { cwd: this.install, env: this.env as NodeJS.ProcessEnv, stdio: ["pipe", "pipe", "inherit"] },
    );
    cleanups.push(() => child.kill("SIGKILL"));
    const u = new Updater(child);
    await until("the updater process", () => u.lines.includes("ready"));
    return u;
  }
}

class Updater {
  readonly lines: string[] = [];
  exited = false;
  constructor(readonly child: ChildProcess) {
    createInterface({ input: child.stdout! }).on("line", (l) => this.lines.push(l));
    child.on("exit", () => (this.exited = true));
  }
  ask(op: "apply" | "check"): void {
    this.child.stdin!.write(`${op}\n`);
  }
  answers(): Array<{ op: string; result?: Record<string, unknown>; threw?: string }> {
    return this.lines.filter((l) => l !== "ready").map((l) => JSON.parse(l));
  }
  async answer(n = 1) {
    await until(`answer ${n}`, () => this.answers().length >= n);
    return this.answers()[n - 1];
  }
}

const ONCE = { stash: 1, pull: 1, install: 1, build: 1, restart: 1 };

describe("two processes on one checkout", { timeout: 60_000 }, () => {
  test("a second update joins the first: one stash, pull, build and restart, and the edit is back", async () => {
    const w = new World(true);
    w.push();
    writeFileSync(join(w.install, "mine.txt"), "my edit\n");
    const [a, b] = [await w.updater(), await w.updater()];
    const pull = w.gate("git-pull");
    a.ask("apply");
    await pull.reached();
    b.ask("apply");
    await sleep(1_500);
    expect(b.answers()).toEqual([]);
    pull.open();
    const first = await a.answer();
    // Soft: a failure shows every count.
    expect.soft(first.result).toMatchObject({ kind: "applied", strategy: "stash-ff", restart: { kind: "scheduled" } });
    expect.soft(await b.answer()).toEqual(first);
    await until("the restart", () => w.calls("claudiusd up") > 0, 10_000).catch(() => {}); // the count says
    await sleep(500);
    expect.soft(w.counts()).toEqual(ONCE);
    w.expectEditBack();
  });

  test("no update starts between the build and the restarted server, which then can", async () => {
    const w = new World(true);
    w.push();
    const [a, old] = [await w.updater(), await w.updater()];
    const restart = w.gate("claudiusd");
    a.ask("apply");
    const first = await a.answer();
    // In the process itself, during its last 1.5 s.
    a.ask("apply");
    expect(await a.answer(2)).toEqual(first);
    await restart.reached();
    expect(a.exited).toBe(true);
    w.push();
    old.ask("apply");
    expect(await old.answer()).toEqual(first);
    expect(w.counts()).toMatchObject({ pull: 1, build: 1, restart: 1 });
    // The restarted server started after the handover.
    const fresh = await w.updater();
    fresh.ask("check");
    expect((await fresh.answer()).result).toMatchObject({ kind: "update-available" });
    restart.open();
  });

  test("a crash between the build and the restart doesn't block the next update", async () => {
    const w = new World(true);
    w.push();
    writeFileSync(join(w.install, "mine.txt"), "my edit\n");
    const [a, b] = [await w.updater(), await w.updater()];
    const build = w.gate("bun-run");
    a.ask("apply");
    await build.reached();
    const head = w.gate("git-rev-parse");
    build.open();
    await head.reached(); // the `headSha` after the build
    expect(existsSync(join(w.dir, "built"))).toBe(true);
    b.ask("apply");
    await sleep(1_000);
    expect(b.answers()).toEqual([]);
    a.child.kill("SIGKILL");
    head.open();
    expect((await b.answer()).result).toEqual({ kind: "no-update" });
    expect(w.counts()).toEqual({ ...ONCE, restart: 0 });
    w.expectEditBack();
    w.push();
    b.ask("apply");
    expect((await b.answer(2)).result).toMatchObject({ kind: "applied" });
    w.expectEditBack();
  });

  test("a check joins the other process's check, and its apply's", async () => {
    const w = new World(false);
    w.push();
    const [a, b] = [await w.updater(), await w.updater()];
    const fetch = w.gate("git-fetch");
    a.ask("check");
    await fetch.reached();
    b.ask("check");
    await sleep(800);
    fetch.open();
    const checked = await a.answer();
    expect(checked.result).toMatchObject({ kind: "update-available" });
    expect(await b.answer()).toEqual(checked);
    expect(w.calls("git fetch")).toBe(1);

    const build = w.gate("bun-run");
    a.ask("apply");
    await build.reached();
    b.ask("check");
    expect(await b.answer(2)).toEqual(checked);
    expect(w.calls("git fetch")).toBe(2);
    build.open();
    expect((await a.answer(2)).result).toMatchObject({ kind: "applied", restart: { kind: "manual" } });
    // Dev mode restarts nothing: the lock is free at once.
    expect(existsSync(join(lockDir(w.install), "updater.lock"))).toBe(false);
  });

  test("two requests in one process share a run, as before", async () => {
    const w = new World(false);
    w.push();
    writeFileSync(join(w.install, "mine.txt"), "my edit\n");
    const a = await w.updater();
    a.ask("apply");
    a.ask("apply");
    const first = await a.answer();
    expect(first.result).toMatchObject({ kind: "applied", strategy: "stash-ff" });
    expect(await a.answer(2)).toEqual(first);
    expect(w.counts()).toEqual({ ...ONCE, restart: 0 });
    w.expectEditBack();
  });
});

// ------------------------------------------------------------------ the lock

describe("updater.lock", () => {
  const read = (root: string) => JSON.parse(readFileSync(join(lockDir(root), "updater.lock"), "utf8"));
  const left = (root: string, record: object) => {
    mkdirSync(lockDir(root), { recursive: true });
    writeFileSync(join(lockDir(root), "updater.lock"), `${JSON.stringify(record)}\n`);
  };
  /** Whether `withUpdaterLock` got to run within 600 ms. */
  async function runs(root: string): Promise<boolean> {
    let ran = false;
    void withUpdaterLock(root, "apply", async () => {
      ran = true;
    });
    await sleep(600);
    return ran;
  }
  function other(): number {
    const child = spawn("sleep", ["60"], { stdio: "ignore" });
    cleanups.push(() => child.kill("SIGKILL"));
    return child.pid!;
  }

  test("the record, and nothing left dirty or behind", async () => {
    const root = tempDir();
    execFileSync("git", ["init", "-q"], { cwd: root });
    await withUpdaterLock(root, "apply", async () => {
      expect(Object.keys(read(root))).toEqual(["pid", "startedAt", "host", "run"]);
      expect(read(root)).toMatchObject({ pid: process.pid, startedAt: psStartMs(process.pid) });
      expect(execFileSync("git", ["status", "--porcelain", "-uall"], { cwd: root, encoding: "utf8" })).toBe("");
      // A check finishing inside an apply doesn't free it.
      await withUpdaterLock(root, "check", async () => {});
      expect(existsSync(join(lockDir(root), "updater.lock"))).toBe(true);
    });
    expect(existsSync(join(lockDir(root), "updater.lock"))).toBe(false);
  });

  test("a live process keeps it; a dead one's, a reused pid's and garbage are taken over", async () => {
    const pid = other();
    const live = { pid, startedAt: psStartMs(pid)!, host: "x", run: "r" };
    let root = tempDir();
    left(root, live);
    expect(await runs(root)).toBe(false);
    rmSync(join(lockDir(root), "updater.lock"));
    for (const record of [
      { ...live, pid: 2 ** 22 + 12345, startedAt: 1 },
      { ...live, startedAt: live.startedAt - 60_000 },
      { ...live, pid: process.pid, startedAt: 1 },
      { half: true },
    ]) {
      root = tempDir();
      left(root, record);
      expect(await runs(root), JSON.stringify(record)).toBe(true);
    }
  });

  test("a restarting lock outlives its process, for older processes and a while only", async () => {
    const dead = { pid: 2 ** 22 + 12345, startedAt: 1, host: "x", run: "r" };
    const now = Date.now();
    let root = tempDir();
    globalThis.__claudiusUpdaterStartedAt = now - 60_000;
    left(root, { ...dead, restartingAt: now - 1_000 });
    expect(await runs(root)).toBe(false);
    rmSync(join(lockDir(root), "updater.lock"));
    root = tempDir();
    globalThis.__claudiusUpdaterStartedAt = now - RESTART_MS - 60_000;
    left(root, { ...dead, restartingAt: now - RESTART_MS - 1_000 });
    expect(await runs(root)).toBe(true);
    root = tempDir();
    globalThis.__claudiusUpdaterStartedAt = now;
    left(root, { ...dead, restartingAt: now - 1_000 });
    expect(await runs(root)).toBe(true);
  });

  test("a restart that didn't start gives it back", async () => {
    const root = tempDir();
    await withUpdaterLock(root, "apply", async () => {
      keepLockForRestart(root, true);
      expect(read(root).restartingAt).toBeTypeOf("number");
      keepLockForRestart(root, false);
    });
    expect(existsSync(join(lockDir(root), "updater.lock"))).toBe(false);
  });

  test("where it can't be written, the run goes on", async () => {
    const root = tempDir();
    writeFileSync(join(root, ".claudius"), "a file");
    expect(await withUpdaterLock(root, "check", async () => 7)).toBe(7);
  });
});
