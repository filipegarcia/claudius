import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { Session } from "@/lib/server/session";
import { openDb } from "@/lib/server/db";
import { enqueueTail, listQueue } from "@/lib/server/queued-messages-db";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.352 parity — "Fixed cloud sessions starting a turn by themselves
 * right after you press Stop because a notification was waiting; it is now
 * read after your next turn".
 *
 * Claudius's copy of this lives in its own message queue. Stop marks what's
 * queued behind the turn as held (CC 2.1.316), but the prompt-resolve drains
 * didn't honour the hold: dismissing the docked "auto mode blocked this" card
 * after a Stop sent the message the user had stopped behind, starting a turn
 * nobody asked for. Now every drain leaves a held head alone; the next
 * successful turn releases it (`drainQueueAfterSuccess`).
 */

const CWD = "/tmp/fake-no-turn-after-stop-cwd";

type Internals = {
  query: { interrupt: () => Promise<undefined> } | null;
  turnInFlight: boolean;
  pendingPermissions: Map<string, unknown>;
  interrupt: () => Promise<unknown>;
  enqueueMessage: (input: { text: string; uuid?: string }) => Promise<string>;
  flushQueueIfIdle: (opts?: { unlessHeld?: boolean }) => Promise<void>;
  unheldQueueLength: () => Promise<number>;
  queueLength: () => Promise<number>;
  getQueueSnapshot: () => Promise<Array<{ uuid: string; heldByStop?: true }>>;
  drainQueueAfterSuccess: () => Promise<void>;
  resolvePermission: (requestId: string, decision: { kind: "deny"; message?: string }) => boolean;
  sendInput: (text: string, images?: unknown, opts?: { uuid?: string }) => void;
};

let tmp: TmpHome;
let n = 0;
let sessionId = "";

beforeEach(async () => {
  tmp = makeTempHome();
  await openDb(CWD);
  n += 1;
  sessionId = `no-turn-after-stop-${n}`;
});

afterEach(() => {
  vi.restoreAllMocks();
  tmp.restore();
});

async function stoppedSessionWithQueued(text: string) {
  const s = new Session({ id: sessionId, cwd: CWD }) as unknown as Internals;
  const sent = vi.fn();
  vi.spyOn(s, "sendInput").mockImplementation((t: string) => sent(t));
  s.query = { interrupt: async () => undefined };
  s.turnInFlight = true;
  await s.enqueueMessage({ text, uuid: `q-${n}` });
  await s.interrupt();
  s.turnInFlight = false;
  return { s, sent };
}

const settle = () => new Promise((r) => setTimeout(r, 20));

describe("no self-started turn after Stop (CC 2.1.352)", () => {
  test("dismissing a docked auto-mode card after Stop doesn't send the held message", async () => {
    const { s, sent } = await stoppedSessionWithQueued("wait for me");
    s.pendingPermissions.set("req-1", {
      requestId: "req-1",
      resolve: () => {},
      meta: { type: "permission_request", requestId: "req-1", toolName: "Bash", input: {}, nonBlocking: true },
    });
    expect(s.resolvePermission("req-1", { kind: "deny" })).toBe(true);
    await settle();
    expect(sent).not.toHaveBeenCalled();
    const rows = await listQueue(CWD, sessionId);
    expect(rows.map((r) => r.text)).toEqual(["wait for me"]);
    expect(rows[0].heldByStop).toBe(true);
  });

  test("a plain idle drain leaves a held head alone", async () => {
    const { s, sent } = await stoppedSessionWithQueued("still held");
    await s.flushQueueIfIdle();
    expect(sent).not.toHaveBeenCalled();
  });

  test("held rows don't count toward the input route's send-vs-queue decision, and are marked held", async () => {
    const { s } = await stoppedSessionWithQueued("held one");
    expect(await s.queueLength()).toBe(1);
    expect(await s.unheldQueueLength()).toBe(0);
    expect((await s.getQueueSnapshot()).map((q) => q.heldByStop)).toEqual([true]);
  });

  test("the next successful turn still drains it", async () => {
    const { s, sent } = await stoppedSessionWithQueued("after your next turn");
    await s.drainQueueAfterSuccess();
    expect(sent).toHaveBeenCalledWith("after your next turn");
    expect(await listQueue(CWD, sessionId)).toEqual([]);
  });

  test("control: a queued message nobody stopped behind still drains on a prompt answer", async () => {
    const s = new Session({ id: sessionId, cwd: CWD }) as unknown as Internals;
    const sent = vi.fn();
    vi.spyOn(s, "sendInput").mockImplementation((t: string) => sent(t));
    await enqueueTail(CWD, { sessionId, uuid: `free-${n}`, text: "free" });
    s.pendingPermissions.set("req-2", {
      requestId: "req-2",
      resolve: () => {},
      meta: { type: "permission_request", requestId: "req-2", toolName: "Bash", input: {}, nonBlocking: true },
    });
    s.resolvePermission("req-2", { kind: "deny" });
    await settle();
    expect(sent).toHaveBeenCalledWith("free");
  });
});
