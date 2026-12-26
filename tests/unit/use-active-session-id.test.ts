import { describe, expect, test } from "vitest";

import { pickActiveSessionId } from "@/lib/client/useActiveSessionId";

/**
 * `useActiveSessionId`'s answer (rust/TODO.md U21p6i17): the
 * `claudius:session-bound` / `popstate` override holds only for the page it
 * was recorded on. After a `<Link>` or `router.push` off the chat the hook
 * reads that page's own `?session=` (none), so `NotificationsProvider` stops
 * treating the last chat as on screen (its rows auto-read with no popup).
 */

const CHAT = "/wks_aaaaaaaaaaaa";

describe("pickActiveSessionId", () => {
  test("no override: the URL's ?session=", () => {
    expect(pickActiveSessionId(null, CHAT, "s1")).toBe("s1");
    expect(pickActiveSessionId(null, CHAT, null)).toBeNull();
  });

  test("on the page it was recorded on, the override wins (replaceState writes Next misses)", () => {
    expect(pickActiveSessionId({ id: "s2", path: CHAT }, CHAT, "s1")).toBe("s2");
    expect(pickActiveSessionId({ id: "s2", path: CHAT }, CHAT, null)).toBe("s2");
    expect(pickActiveSessionId({ id: null, path: CHAT }, CHAT, null)).toBeNull();
  });

  test("a soft move off the chat drops it: the page's own ?session= (none)", () => {
    expect(pickActiveSessionId({ id: "s2", path: CHAT }, "/settings", null)).toBeNull();
    expect(pickActiveSessionId({ id: "s2", path: CHAT }, `${CHAT}/git`, null)).toBeNull();
  });

  test("another page's own ?session= still reads", () => {
    expect(pickActiveSessionId({ id: "s2", path: CHAT }, "/wks_bbbbbbbbbbbb", "s3")).toBe("s3");
  });
});
