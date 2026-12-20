import { describe, expect, test } from "vitest";

import { Session } from "@/lib/server/session";
import type { ServerEvent } from "@/lib/shared/events";
import type { SessionLoop } from "@/lib/shared/session-loops";
import {
  cancelLiveWakeups,
  markWakeupsStopped,
  readCancelledLoopWakeups,
} from "@/lib/shared/stop-self-paced-loop";

/**
 * CC 2.1.346 — "Fixed Stop not ending a /loop that sets its own pace".
 *
 * The Stop button's route calls `Session.interrupt({ userStop: true })`,
 * which sends the SDK's `@internal` `cancelLoopWakeups` interrupt option.
 * When the receipt reports `cancelled_loop_wakeups > 0`, the server marks
 * its live self-paced wake-ups cancelled (crons untouched) and broadcasts
 * `loop_wakeups_cancelled` so every tab's loop chip flips. Internal
 * interrupts (no `userStop`) must not ask the engine to end the user's loop.
 */

type Receipt = { still_queued: string[]; cancelled_loop_wakeups?: number } | undefined;

type SessionInternals = {
  query: { interrupt: (o?: { cancelLoopWakeups?: boolean }) => Promise<Receipt> } | null;
  scheduledLoops: Map<string, SessionLoop>;
  broadcast: (ev: ServerEvent) => void;
  interrupt: (opts?: { userStop?: boolean }) => Promise<{ stillQueued: string[]; cancelledLoopWakeups: number }>;
};

function loop(over: Partial<SessionLoop> & Pick<SessionLoop, "id" | "kind">): SessionLoop {
  return {
    toolUseId: over.id,
    cron: over.kind === "cron" ? "*/5 * * * *" : null,
    humanSchedule: null,
    delaySeconds: over.kind === "wakeup" ? 600 : null,
    prompt: "tick",
    recurring: over.kind === "cron",
    durable: false,
    startedAt: 1000,
    cancelled: false,
    ...over,
  };
}

function makeSession(receipt: Receipt) {
  const session = new Session({
    id: "stop-self-paced-loop-2-1-346",
    cwd: "/tmp/fake-stop-self-paced-loop-2-1-346",
  }) as unknown as SessionInternals;
  const calls: Array<{ cancelLoopWakeups?: boolean } | undefined> = [];
  const events: ServerEvent[] = [];
  session.query = {
    interrupt(o) {
      // The real SDK method uses `this.request(...)` — fail if the session
      // ever calls it detached from the query object.
      if (this !== session.query) throw new Error("interrupt called without its `this`");
      calls.push(o);
      return Promise.resolve(receipt);
    },
  };
  session.broadcast = (ev) => {
    events.push(ev);
  };
  session.scheduledLoops.set("toolu-wake", loop({ id: "toolu-wake", kind: "wakeup" }));
  session.scheduledLoops.set("cron-1", loop({ id: "cron-1", kind: "cron" }));
  return { session, calls, events };
}

describe("readCancelledLoopWakeups", () => {
  test("reads a positive count", () => {
    expect(readCancelledLoopWakeups({ still_queued: [], cancelled_loop_wakeups: 2 })).toBe(2);
  });

  test("absent, zero, negative, non-number or no receipt → 0", () => {
    expect(readCancelledLoopWakeups({ still_queued: [] })).toBe(0);
    expect(readCancelledLoopWakeups({ still_queued: [], cancelled_loop_wakeups: 0 })).toBe(0);
    expect(readCancelledLoopWakeups({ cancelled_loop_wakeups: -1 })).toBe(0);
    expect(readCancelledLoopWakeups({ cancelled_loop_wakeups: "3" })).toBe(0);
    expect(readCancelledLoopWakeups({ cancelled_loop_wakeups: Number.NaN })).toBe(0);
    expect(readCancelledLoopWakeups(undefined)).toBe(0);
    expect(readCancelledLoopWakeups(null)).toBe(0);
  });
});

describe("cancelLiveWakeups", () => {
  test("flips live wake-ups armed at or before the stop; leaves crons, cancelled and newer ones", () => {
    const loops = [
      loop({ id: "w-old", kind: "wakeup", startedAt: 1000 }),
      loop({ id: "w-same", kind: "wakeup", startedAt: 2000 }),
      loop({ id: "w-newer", kind: "wakeup", startedAt: 3000 }),
      loop({ id: "w-done", kind: "wakeup", startedAt: 500, cancelled: true }),
      loop({ id: "c", kind: "cron", startedAt: 1000 }),
    ];
    expect(cancelLiveWakeups(loops, 2000)).toBe(2);
    const byId = Object.fromEntries(loops.map((l) => [l.id, l.cancelled]));
    expect(byId).toEqual({ "w-old": true, "w-same": true, "w-newer": false, "w-done": true, c: false });
    // Idempotent: nothing left to flip.
    expect(cancelLiveWakeups(loops, 2000)).toBe(0);
  });
});

describe("Session.interrupt — user Stop ends a self-paced loop", () => {
  test("userStop sends cancelLoopWakeups; a positive count cancels the wake-up and broadcasts", async () => {
    const { session, calls, events } = makeSession({ still_queued: ["q-1"], cancelled_loop_wakeups: 1 });
    const before = Date.now();
    const res = await session.interrupt({ userStop: true });

    expect(calls).toEqual([{ cancelLoopWakeups: true }]);
    expect(res).toEqual({ stillQueued: ["q-1"], cancelledLoopWakeups: 1 });
    expect(session.scheduledLoops.get("toolu-wake")?.cancelled).toBe(true);
    expect(session.scheduledLoops.get("cron-1")?.cancelled).toBe(false);

    expect(events).toHaveLength(1);
    const ev = events[0] as Extract<ServerEvent, { type: "loop_wakeups_cancelled" }>;
    expect(ev.type).toBe("loop_wakeups_cancelled");
    expect(ev.count).toBe(1);
    expect(ev.at).toBeGreaterThanOrEqual(before);
    expect(ev.at).toBeLessThanOrEqual(Date.now());
  });

  test("an internal interrupt (no userStop) does not ask to cancel wake-ups", async () => {
    // Even if a CLI volunteered a count, an internal interrupt never marks.
    const { session, calls, events } = makeSession({ still_queued: [], cancelled_loop_wakeups: 1 });
    const res = await session.interrupt();

    expect(calls).toEqual([undefined]);
    expect(res).toEqual({ stillQueued: [], cancelledLoopWakeups: 0 });
    expect(session.scheduledLoops.get("toolu-wake")?.cancelled).toBe(false);
    expect(events).toEqual([]);
  });

  test("an older CLI (no count) or a zero count leaves the loop alone", async () => {
    for (const receipt of [{ still_queued: [] }, { still_queued: [], cancelled_loop_wakeups: 0 }, undefined]) {
      const { session, events } = makeSession(receipt);
      const res = await session.interrupt({ userStop: true });
      expect(res.cancelledLoopWakeups).toBe(0);
      expect(session.scheduledLoops.get("toolu-wake")?.cancelled).toBe(false);
      expect(events).toEqual([]);
    }
  });

  test("a rejected interrupt degrades to zeros", async () => {
    const { session, events } = makeSession(undefined);
    session.query = {
      interrupt: () => Promise.reject(new Error("boom")),
    };
    await expect(session.interrupt({ userStop: true })).resolves.toEqual({
      stillQueued: [],
      cancelledLoopWakeups: 0,
    });
    expect(events).toEqual([]);
  });

  test("no active query", async () => {
    const { session } = makeSession(undefined);
    session.query = null;
    await expect(session.interrupt({ userStop: true })).resolves.toEqual({
      stillQueued: [],
      cancelledLoopWakeups: 0,
    });
  });
});

describe("client reducer — loop_wakeups_cancelled", () => {
  test("markWakeupsStopped(prev, ev.at) flips the wake-up chip but not a newer one or a cron", () => {
    const prev = {
      a: loop({ id: "a", kind: "wakeup", startedAt: 1000 }),
      b: loop({ id: "b", kind: "wakeup", startedAt: 5000 }),
      c: loop({ id: "c", kind: "cron", startedAt: 1000 }),
    };
    const next = markWakeupsStopped(prev, 2000);
    expect(next.a.cancelled).toBe(true);
    expect(next.b.cancelled).toBe(false);
    expect(next.c.cancelled).toBe(false);
  });
});
