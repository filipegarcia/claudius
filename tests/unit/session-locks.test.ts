import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { hostname } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { SessionOwner } from "@/lib/shared/events";
import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * U23a — the per-session owner lock (`lib/server/session-locks.ts`) as the
 * session manager takes it. Two managers on one HOME stand for two Claudius
 * processes (the desktop app's server and the native app's engine): each has
 * its own lock identity, so the second one's resume is refused with the
 * first one's owner, a take-over rewrites the lock, and the first one loses
 * the session on its next check. `Session` is stubbed (no CLI): the manager
 * only needs its id, `start`/`end` and the claim hooks.
 */

type StubSession = {
  id: string;
  started: number;
  ended: number;
  lost: SessionOwner | null;
};

const stubs: StubSession[] = [];

vi.mock("@/lib/server/session", () => {
  class Session {
    readonly id: string;
    stub: StubSession;
    private check: (() => SessionOwner | null) | null = null;
    constructor(opts: { id?: string; resume?: string }) {
      this.id = opts.id ?? opts.resume ?? crypto.randomUUID();
      this.stub = { id: this.id, started: 0, ended: 0, lost: null };
      stubs.push(this.stub);
    }
    async start(): Promise<void> {
      this.stub.started += 1;
    }
    async end(): Promise<void> {
      this.stub.ended += 1;
    }
    onSubscriberCountChange(): () => void {
      return () => {};
    }
    subscriberCount(): number {
      return 0;
    }
    setClaimCheck(check: () => SessionOwner | null): void {
      this.check = check;
    }
    lostClaim(): SessionOwner | null {
      return this.stub.lost;
    }
    claimLostTo(): SessionOwner | null {
      return this.stub.lost ?? this.check?.() ?? null;
    }
    announceClaimLost(owner: SessionOwner): void {
      this.stub.lost ??= owner;
    }
  }
  return { Session };
});

const ID = "0b9c3a52-6f1e-4c8e-9d6a-2f7c1e5b8a90";

let home: TmpHome;
beforeEach(() => {
  home = makeTempHome();
  stubs.length = 0;
});
afterEach(() => {
  home.restore();
});

function lockFile(id = ID): string {
  return join(home.home, ".claude", ".claudius", "session-locks", `${id}.json`);
}

function readLock(id = ID): Record<string, unknown> | null {
  return existsSync(lockFile(id)) ? (JSON.parse(readFileSync(lockFile(id), "utf8")) as Record<string, unknown>) : null;
}

function writeLock(lock: Record<string, unknown>, id = ID): void {
  mkdirSync(join(home.home, ".claude", ".claudius", "session-locks"), { recursive: true });
  writeFileSync(lockFile(id), `${JSON.stringify(lock, null, 2)}\n`);
}

/** A process that is certainly alive and isn't this one: the test runner's parent. */
async function otherIdentity() {
  const { pidStartTime } = await import("@/lib/server/session-locks");
  return { pid: process.ppid, pidStartedAt: pidStartTime(process.ppid), host: hostname() };
}

describe("parseLstart", () => {
  test("reads ps's UTC lstart, single-digit days included", async () => {
    const { parseLstart } = await import("@/lib/server/session-locks");
    expect(parseLstart("Sat Dec 26 22:55:01 2026\n")).toBe(Date.UTC(2026, 11, 26, 22, 55, 1));
    expect(parseLstart("Fri Dec  5 09:01:02 2025")).toBe(Date.UTC(2025, 11, 5, 9, 1, 2));
    expect(parseLstart("")).toBeNull();
    expect(parseLstart("Sat Foo 26 22:55:01 2026")).toBeNull();
    expect(parseLstart("Sat Dec 26 22:55 2026")).toBeNull();
  });

  test("this process's own start time is in the past and stable", async () => {
    const { pidStartTime } = await import("@/lib/server/session-locks");
    const started = pidStartTime(process.pid);
    expect(started).not.toBeNull();
    expect(started!).toBeLessThanOrEqual(Date.now());
    expect(pidStartTime(process.pid)).toBe(started);
    expect(pidStartTime(2147483646)).toBeNull();
  });
});

describe("the session manager's owner lock", () => {
  test("a create takes the lock before the CLI starts and remove drops it", async () => {
    const { SessionManager } = await import("@/lib/server/session-manager");
    const { selfIdentity } = await import("@/lib/server/session-locks");
    const m = new SessionManager();
    await m.create({ resume: ID });
    const lock = readLock();
    expect(Object.keys(lock ?? {})).toEqual(["pid", "pidStartedAt", "host", "takenAt"]);
    expect(lock).toMatchObject(selfIdentity());
    expect(typeof lock!.takenAt).toBe("number");
    await m.remove(ID);
    expect(readLock()).toBeNull();
  });

  test("two managers on one HOME: the second is refused, takes over, and the first loses it", async () => {
    const { SessionManager } = await import("@/lib/server/session-manager");
    const { SessionOwnedError, SESSION_OWNED_ERROR } = await import("@/lib/server/session-locks");
    const other = await otherIdentity();
    const a = new SessionManager();
    const b = new SessionManager({ lockIdentity: other });

    const sa = await a.create({ resume: ID });
    const first = readLock()!;
    expect(first.pid).toBe(process.pid);

    const refused = await b.create({ resume: ID }).catch((e: unknown) => e);
    expect(refused).toBeInstanceOf(SessionOwnedError);
    expect((refused as Error).message).toBe(SESSION_OWNED_ERROR);
    expect((refused as InstanceType<typeof SessionOwnedError>).owner).toEqual({
      pid: process.pid,
      host: hostname(),
      takenAt: first.takenAt,
    });
    expect(b.get(ID)).toBeUndefined();
    // The refused create started nothing and left A's lock alone.
    expect(stubs.map((s) => s.started)).toEqual([1, 0]);
    expect(readLock()).toEqual(first);

    await b.create({ resume: ID, takeover: true });
    const taken = readLock()!;
    expect(taken).toMatchObject(other);
    expect(taken.takenAt).toBeGreaterThan(first.takenAt as number);

    // A's next check (before a send, or its 5 s timer) sees it lost.
    const owner = sa.claimLostTo();
    expect(owner).toEqual({ pid: other.pid, host: other.host, takenAt: taken.takenAt });
    expect(stubs[0].lost).toEqual(owner);
    await vi.waitFor(() => expect(a.get(ID)).toBeUndefined());
    expect(stubs[0].ended).toBe(1);
    // A closing its session doesn't drop B's lock.
    expect(readLock()).toEqual(taken);
    // B still owns it.
    expect(b.get(ID)!.claimLostTo()).toBeNull();
  });

  test("a dead owner's lock is stale and taken over silently", async () => {
    const { SessionManager } = await import("@/lib/server/session-manager");
    writeLock({ pid: 2147483646, pidStartedAt: null, host: hostname(), takenAt: 1767225600000 });
    const m = new SessionManager();
    await m.create({ resume: ID });
    expect(readLock()!.pid).toBe(process.pid);
  });

  test("a live pid that started at another time is a reused pid: stale", async () => {
    const { SessionManager } = await import("@/lib/server/session-manager");
    writeLock({ pid: process.ppid, pidStartedAt: 1000, host: hostname(), takenAt: 1767225600000 });
    const m = new SessionManager();
    await m.create({ resume: ID });
    expect(readLock()!.pid).toBe(process.pid);
  });

  test("another host's lock can't be probed, so it holds", async () => {
    const { SessionManager } = await import("@/lib/server/session-manager");
    const { SessionOwnedError } = await import("@/lib/server/session-locks");
    writeLock({ pid: 2147483646, pidStartedAt: null, host: "elsewhere.invalid", takenAt: 1767225600000 });
    const m = new SessionManager();
    const err = await m.create({ resume: ID }).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(SessionOwnedError);
    expect((err as InstanceType<typeof SessionOwnedError>).owner).toEqual({
      pid: 2147483646,
      host: "elsewhere.invalid",
      takenAt: 1767225600000,
    });
  });

  // macOS renames the host as networks change: the owner's own lock then names
  // the old one. It once read as another process's, and the check closed the
  // live session under a permission prompt.
  test("the host being renamed doesn't lose this process its session", async () => {
    const { SessionManager } = await import("@/lib/server/session-manager");
    const m = new SessionManager();
    const s = await m.create({ resume: ID });
    writeLock({ ...readLock(), host: "old-name.local" });
    expect(s.claimLostTo()).toBeNull();
    expect(m.get(ID)).toBe(s);
    expect(stubs[0].ended).toBe(0);
    // It's still ours to drop.
    await m.remove(ID);
    expect(readLock()).toBeNull();
  });

  test("a lock without a start time is only ours under our host name", async () => {
    const { sameIdentity } = await import("@/lib/server/session-locks");
    const a = { pid: 7, pidStartedAt: null, host: "a" };
    expect(sameIdentity(a, { ...a })).toBe(true);
    expect(sameIdentity(a, { ...a, host: "b" })).toBe(false);
    const b = { pid: 7, pidStartedAt: 1000, host: "a" };
    expect(sameIdentity(b, { ...b, host: "b" })).toBe(true);
    expect(sameIdentity(b, { ...b, pidStartedAt: 2000 })).toBe(false);
    expect(sameIdentity(b, { ...b, pid: 8 })).toBe(false);
  });

  test("a malformed lock file is no lock", async () => {
    const { SessionManager } = await import("@/lib/server/session-manager");
    writeLock({ pid: "1", host: hostname() });
    const m = new SessionManager();
    await m.create({ resume: ID });
    expect(readLock()!.pid).toBe(process.pid);
  });

  test("an owner whose lock went missing takes it back on its check", async () => {
    const { SessionManager } = await import("@/lib/server/session-manager");
    const m = new SessionManager();
    const s = await m.create({ resume: ID });
    const { rmSync } = await import("node:fs");
    rmSync(lockFile());
    expect(s.claimLostTo()).toBeNull();
    expect(readLock()!.pid).toBe(process.pid);
    expect(m.get(ID)).toBe(s);
  });
});
