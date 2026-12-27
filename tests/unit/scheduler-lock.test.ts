import { afterAll, afterEach, beforeAll, describe, expect, test, vi } from "vitest";
import { spawn, type ChildProcess } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { LockHolder } from "@/lib/server/scheduler-lock";

/**
 * U14c1 — one scheduler per jobs.json: `scheduler.lock` next to it names the
 * process that runs the jobs (`{pid, startedAt, host}`). A live holder keeps
 * it, a dead one's (or an unreadable one) is taken over, the holder gives it
 * up on exit, and `scheduler.boot()` arms nothing while another process holds
 * it, asking again every 30 s. The Rust port reads and writes the same file
 * (`claudius_core::scheduler_lock`).
 */

let home: string;
let mod: typeof import("@/lib/server/scheduler-lock");
const prevHome = process.env.HOME;
const children: ChildProcess[] = [];

beforeAll(async () => {
  home = mkdtempSync(join(tmpdir(), "claudius-sched-lock-"));
  process.env.HOME = home;
  vi.resetModules();
  mod = await import("@/lib/server/scheduler-lock");
});
afterEach(() => {
  vi.useRealTimers();
});
afterAll(() => {
  for (const c of children) c.kill("SIGKILL");
  process.env.HOME = prevHome;
  rmSync(home, { recursive: true, force: true });
});

/** Another live process to hold the lock. */
function otherProcess(): { child: ChildProcess; holder: LockHolder } {
  const child = spawn("sleep", ["60"], { stdio: "ignore" });
  children.push(child);
  const pid = child.pid!;
  return { child, holder: { pid, startedAt: mod.processStartMs(pid) ?? 0, host: "other" } };
}

async function kill(child: ChildProcess): Promise<void> {
  const exited = once(child, "exit");
  child.kill("SIGKILL");
  await exited;
}

const text = (h: LockHolder) => `${JSON.stringify(h)}\n`;

describe("scheduler.lock (U14c1)", () => {
  test("the first process takes it, holds it again, and gives it up", () => {
    const lock = new mod.SchedulerLock(join(home, "first"));
    const hooks = process.listenerCount("exit");
    expect(lock.acquire()).toBe("held");
    expect(readFileSync(lock.path, "utf8")).toBe(text(lock.me()));
    expect(Object.keys(JSON.parse(readFileSync(lock.path, "utf8")))).toEqual(["pid", "startedAt", "host"]);
    expect(lock.acquire()).toBe("held");
    // No temp file left; one exit hook, however often it's taken.
    expect(readdirSync(lock.root)).toEqual([mod.LOCK_FILE]);
    expect(process.listenerCount("exit")).toBe(hooks + 1);
    lock.release();
    expect(existsSync(lock.path)).toBe(false);
    expect(lock.state).toBe("unknown");
  });

  test("a live holder keeps it; once it dies it is taken over", async () => {
    const lock = new mod.SchedulerLock(join(home, "live"));
    mkdirSync(lock.root, { recursive: true });
    const { child, holder } = otherProcess();
    expect(mod.holderAlive(holder)).toBe(true);
    writeFileSync(lock.path, text(holder));
    expect(lock.acquire()).toBe("elsewhere");
    lock.release();
    expect(lock.readHolder()).toEqual(holder);

    await kill(child);
    expect(mod.holderAlive(holder)).toBe(false);
    expect(lock.acquire()).toBe("held");
    expect(lock.readHolder()).toEqual(lock.me());
    expect(existsSync(join(lock.root, mod.TAKEOVER_DIR))).toBe(false);
    lock.release();
  });

  test("an unreadable lock and a reused pid are stale; a takeover in progress is waited for", () => {
    const lock = new mod.SchedulerLock(join(home, "stale"));
    mkdirSync(lock.root, { recursive: true });
    writeFileSync(lock.path, "{half");
    expect(lock.acquire()).toBe("held");
    lock.release();

    // Our own pid, started an hour earlier: a dead holder's pid came back
    // as us. Ours, rewritten so no one else takes it for stale.
    writeFileSync(lock.path, text({ ...lock.me(), startedAt: lock.me().startedAt - 3_600_000 }));
    expect(lock.acquire()).toBe("held");
    expect(lock.readHolder()).toEqual(lock.me());
    lock.release();

    // A dead holder while another process takes it over: wait for it,
    // unless that one died in the middle (an old takeover directory).
    const dead = { pid: 2 ** 31 - 1, startedAt: 1, host: "gone" };
    writeFileSync(lock.path, text(dead));
    const dir = join(lock.root, mod.TAKEOVER_DIR);
    mkdirSync(dir);
    expect(lock.acquire()).toBe("elsewhere");
    expect(lock.readHolder()).toEqual(dead);
    const old = new Date(Date.now() - 60_000);
    utimesSync(dir, old, old);
    expect(lock.acquire()).toBe("held");
    expect(existsSync(dir)).toBe(false);
    lock.release();
  });

  test("a store it can't write runs unlocked", () => {
    const file = join(home, "not-a-dir");
    writeFileSync(file, "");
    const lock = new mod.SchedulerLock(join(file, "schedule"));
    expect(lock.acquire()).toBe("unlocked");
  });

  test("boot arms nothing while another process holds it, and takes over within 30 s of its death", async () => {
    const root = join(home, ".claude", "claudius", "schedule");
    mkdirSync(root, { recursive: true });
    writeFileSync(
      join(root, "jobs.json"),
      JSON.stringify({
        jobs: [{ id: "j", name: "Leap", cron: "0 0 29 2 *", prompt: "p", cwd: home, enabled: true, createdAt: 1, updatedAt: 1 }],
      }),
    );
    const { child, holder } = otherProcess();
    writeFileSync(join(root, mod.LOCK_FILE), text(holder));

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });
    const { scheduler } = await import("@/lib/server/scheduler");
    const s = new (scheduler.constructor as new () => typeof scheduler)();
    const timers = (s as unknown as { timers: Map<string, unknown> }).timers;
    const settle = async () => {
      for (let i = 0; i < 2000 && timers.size === 0; i++) await new Promise((r) => setImmediate(r));
    };

    await s.boot();
    await settle();
    expect(timers.size).toBe(0);
    expect(mod.schedulerLock().state).toBe("elsewhere");
    vi.advanceTimersByTime(30_000);
    await settle();
    expect(timers.size).toBe(0);
    expect(mod.schedulerLock().readHolder()).toEqual(holder);

    await kill(child);
    vi.advanceTimersByTime(29_999);
    expect(mod.schedulerLock().state).toBe("elsewhere");
    vi.advanceTimersByTime(1);
    await s.boot();
    // boot() doesn't await arm(), and arm() sets its timer only after
    // patchJob's write lands on disk: real I/O that a fixed number of turns
    // can outlast on a slow CI runner (the test then saw no timer, and its
    // cleanup removed HOME under the pending write). Wait on the wall clock
    // instead (Date isn't faked here).
    for (const end = Date.now() + 10_000; timers.size === 0 && Date.now() < end; ) {
      await new Promise((r) => setImmediate(r));
    }
    expect(mod.schedulerLock().state).toBe("held");
    expect(mod.schedulerLock().readHolder()?.pid).toBe(process.pid);
    expect([...timers.keys()]).toEqual(["j"]);

    s.disarm("j");
    mod.schedulerLock().release();
    expect(existsSync(join(root, mod.LOCK_FILE))).toBe(false);
  });
});
