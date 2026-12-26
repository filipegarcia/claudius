import { describe, expect, test } from "vitest";

import {
  chatRouteWorkspace,
  notificationJump,
  notificationPath,
} from "@/lib/shared/notification-jump";

/**
 * `NotificationsProvider.jumpTo`'s branches (rust/TODO.md U21p6i15,
 * U21p6i18, U15a4): a session row is taken in place only by the chat of its
 * own workspace, never by another workspace's chat, and off the chat it
 * navigates to its chat; a finished run opens the Schedule page on its run.
 */

const X = "wks_aaaaaaaaaaaa";
const Y = "wks_bbbbbbbbbbbb";

const session = (workspaceId: string, sessionId = "s1") => ({
  workspaceId,
  sessionId,
  kind: "session_idle" as const,
  jobId: null,
  runId: null,
});

const run = (workspaceId: string, jobId: string | null = "job-1", runId: string | null = "run-9") => ({
  workspaceId,
  sessionId: null,
  kind: "scheduled_run_finished" as const,
  jobId,
  runId,
});

describe("notificationPath", () => {
  test("a finished run opens the Schedule page on its job's run", () => {
    expect(notificationPath(run(X))).toBe("/schedule?job=job-1&run=run-9");
  });
  test("a run row missing an id falls back to the session / root", () => {
    expect(notificationPath(run(X, "job-1", null))).toBe("/");
    expect(notificationPath(run(X, null, "run-9"))).toBe("/");
    expect(notificationPath({ ...run(X, "", "run-9"), sessionId: "s2" })).toBe("/?session=s2");
  });
  test("a session row its chat", () => {
    expect(notificationPath(session(X))).toBe("/?session=s1");
  });
});

describe("chatRouteWorkspace", () => {
  test("the main chat and the detached window mount a workspace's chat", () => {
    expect(chatRouteWorkspace(`/${X}`)).toBe(X);
    expect(chatRouteWorkspace(`/${X}/`)).toBe(X);
    expect(chatRouteWorkspace(`/${X}/chat`)).toBe(X);
  });
  test("no other page does", () => {
    for (const p of [
      "/",
      "/settings",
      `/${X}/git`,
      `/${X}/schedule`,
      `/${X}/sessions/s1`,
      "/customize/cust_1/chat",
      "/wks_nothex00000",
      null,
      undefined,
    ]) {
      expect(chatRouteWorkspace(p), String(p)).toBeNull();
    }
  });
});

describe("notificationJump: session rows", () => {
  test("the store's workspace, on its chat: in place", () => {
    expect(notificationJump(session(X), { activeId: X, pathname: `/${X}` })).toEqual({
      kind: "in-place",
      sessionId: "s1",
    });
  });

  test("U21p6i15: the store's workspace Y while X's chat is open navigates to Y's chat", () => {
    // Another client deleted X (or selected Y): the store reads Y, the route X.
    expect(notificationJump(session(Y), { activeId: Y, pathname: `/${X}` })).toEqual({
      kind: "push",
      url: `/${Y}?session=s1`,
    });
  });

  test("U21p6i15: a row of the route's own deleted workspace is taken in place", () => {
    // X deleted by another client: `select` answers 404, the route keeps X's chat.
    expect(notificationJump(session(X), { activeId: Y, pathname: `/${X}` })).toEqual({
      kind: "in-place",
      sessionId: "s1",
    });
  });

  test("another workspace than the store's and the route's: a new document on its chat", () => {
    expect(notificationJump(session(Y), { activeId: X, pathname: `/${X}` })).toEqual({
      kind: "assign",
      url: `/${Y}?session=s1`,
    });
    expect(notificationJump(session(Y), { activeId: X, pathname: "/settings" })).toEqual({
      kind: "assign",
      url: `/${Y}?session=s1`,
    });
  });

  test("U21p6i18: off the chat, the store's workspace's row goes to its chat", () => {
    for (const pathname of ["/settings", `/${X}/git`, `/${X}/schedule`, "/customize/cust_1/chat"]) {
      expect(notificationJump(session(X), { activeId: X, pathname }), pathname).toEqual({
        kind: "push",
        url: `/${X}?session=s1`,
      });
    }
  });

  test("the detached window keeps the in-place event", () => {
    expect(notificationJump(session(X), { activeId: X, pathname: `/${X}/chat` })).toEqual({
      kind: "in-place",
      sessionId: "s1",
    });
  });
});

describe("notificationJump: other rows", () => {
  test("U15a4: a finished run is a document load of its Schedule page, either workspace", () => {
    const want = { kind: "assign", url: "/schedule?job=job-1&run=run-9" };
    expect(notificationJump(run(X), { activeId: X, pathname: `/${X}` })).toEqual(want);
    expect(notificationJump(run(Y), { activeId: X, pathname: `/${Y}` })).toEqual(want);
  });

  test("a row with no target: nothing in the store's workspace, its root in another", () => {
    const bare = run(X, null, null);
    expect(notificationJump(bare, { activeId: X, pathname: `/${X}` })).toEqual({ kind: "none" });
    expect(notificationJump(bare, { activeId: Y, pathname: `/${Y}` })).toEqual({
      kind: "assign",
      url: "/",
    });
  });
});
