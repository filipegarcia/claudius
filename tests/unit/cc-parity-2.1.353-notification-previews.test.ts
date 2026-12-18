import { describe, expect, test } from "vitest";
import { mapEventToKind } from "@/lib/server/notification-bus";
import { REPLY_PREVIEW_MAX, replyPreview, sessionIdleBody } from "@/lib/shared/notifications";

/**
 * CC 2.1.353 — "Changed desktop notifications … to show the session's name and
 * the start of Claude's reply; to hide them, turn off 'Show previews in local
 * notifications'".
 */
describe("replyPreview", () => {
  test("collapses whitespace and drops code fences", () => {
    expect(replyPreview("Done.\n\n```ts\nconst x = 1;\n```\nAll   tests pass.")).toBe(
      "Done. const x = 1; All tests pass.",
    );
  });

  test("cuts long replies with an ellipsis on a code-point boundary", () => {
    const long = "😀".repeat(REPLY_PREVIEW_MAX + 20);
    const out = replyPreview(long)!;
    expect(Array.from(out)).toHaveLength(REPLY_PREVIEW_MAX);
    expect(out.endsWith("…")).toBe(true);
    expect(out).not.toMatch(/\uFFFD/);
  });

  test("null for empty or non-string text", () => {
    expect(replyPreview("   \n ")).toBeNull();
    expect(replyPreview(undefined)).toBeNull();
    expect(replyPreview(42)).toBeNull();
  });
});

describe("sessionIdleBody", () => {
  test("session name, then the start of the reply", () => {
    expect(sessionIdleBody("Fix login", "I fixed the redirect loop.", true)).toBe(
      "Fix login — I fixed the redirect loop.",
    );
  });

  test("previews off → session name only", () => {
    expect(sessionIdleBody("Fix login", "I fixed the redirect loop.", false)).toBe("Fix login");
  });

  test("no reply text → session name only", () => {
    expect(sessionIdleBody("Fix login", "", true)).toBe("Fix login");
  });
});

describe("mapEventToKind session_idle body (CC 2.1.353)", () => {
  const ctx = { cwd: "/tmp/proj", sessionId: "sess-2353", sessionTitle: "My session" } as const;
  const idle = () => new Map([[ctx.sessionId, Date.now() - 2_000]]);
  const result = { type: "sdk", message: { type: "result", subtype: "success", result: "All 12 tests pass now." } } as never;

  test("previews on by default", () => {
    expect(mapEventToKind(result, ctx, idle())?.body).toBe("My session — All 12 tests pass now.");
  });

  test("workspace showPreviews: false keeps the session name only", () => {
    expect(mapEventToKind(result, ctx, idle(), { showPreviews: false })?.body).toBe("My session");
  });

  test("the title is unchanged", () => {
    expect(mapEventToKind(result, ctx, idle())?.title).toBe("Claude finished a turn");
  });
});
