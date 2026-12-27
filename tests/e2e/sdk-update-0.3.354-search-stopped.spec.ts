/**
 * SDK 0.3.354 — `GrepOutput` / `GlobOutput.stoppedByMessage`: "Added
 * `stoppedByMessage` to Grep and Glob output when a new message stops the
 * search; `timedOut` is now also true for an interrupted search".
 *
 * The Grep/Glob row already counted a timed-out search as a floor ("5+
 * files"). An interrupted search sets `timedOut` too, so the row now says it
 * was a new message — not a slow search — that cut it short.
 *
 * Screenshot target: docs/sdk-updates/0.3.354/search-stopped-by-message.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/sdk-updates/0.3.354");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000003354s01";

function call(id: string, name: string, input: Record<string, unknown>): SdkEvent {
  return {
    type: "sdk",
    message: {
      type: "assistant",
      uuid: `a-${id}`,
      parent_tool_use_id: null,
      message: { id: `msg_${id}`, role: "assistant", model: "claude-sonnet-4-6", content: [{ type: "tool_use", id, name, input }] },
    },
  };
}

function result(id: string, text: string, toolUseResult: Record<string, unknown>): SdkEvent {
  return {
    type: "sdk",
    message: {
      type: "user",
      uuid: `r-${id}`,
      parent_tool_use_id: null,
      message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, content: text, is_error: false }] },
      tool_use_result: toolUseResult,
    },
  };
}

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: SESSION },
  initEvent("sys-3354s"),
  userText("u-3354s", "Find every caller of nextFireAfter."),
  call("toolu_3354_grep", "Grep", { pattern: "nextFireAfter" }),
  result("toolu_3354_grep", "Found 2 files\nlib/shared/cron.ts\nlib/server/scheduler.ts", {
    mode: "files_with_matches",
    numFiles: 2,
    filenames: ["lib/shared/cron.ts", "lib/server/scheduler.ts"],
    timedOut: true,
    stoppedByMessage: true,
  }),
  call("toolu_3354_glob", "Glob", { pattern: "**/*cron*" }),
  result("toolu_3354_glob", "lib/shared/cron.ts", {
    durationMs: 9,
    numFiles: 1,
    filenames: ["lib/shared/cron.ts"],
    truncated: false,
    timedOut: true,
  }),
  { type: "replay_done", hasMoreAbove: false },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, EVENTS);
});

test("a search stopped by a new message says so, a plain timeout does not", async ({ page }) => {
  await page.goto("/");
  const grep = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Grep"]'));
  const glob = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Glob"]'));
  await expect(grep).toHaveCount(1, { timeout: 15_000 });

  await expect(grep.getByTestId("tool-call-found-count")).toHaveText("2+ files");
  await expect(grep.getByTestId("tool-call-found-stopped")).toHaveText("stopped by new message");

  // Timed out on the clock: still a floor, but no "stopped by" note.
  await expect(glob.getByTestId("tool-call-found-count")).toHaveText("1+ files");
  await expect(glob.getByTestId("tool-call-found-stopped")).toHaveCount(0);

  await grep.evaluate((el) => el.scrollIntoView({ block: "center" }));
  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "search-stopped-by-message.png") });
});
