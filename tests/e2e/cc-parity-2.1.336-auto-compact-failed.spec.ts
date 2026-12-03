/**
 * CC 2.1.336 parity — "Added a line that says when automatic compaction gives
 * up".
 *
 * The CLI prints "Could not compact · try /compact" only in an interactive
 * terminal. An SDK host learns the outcome from the `status` system message
 * (`compact_result: "failed"`, `compact_error`), which Claudius ignored: an
 * automatic compaction that failed left no trace. It now leaves an amber
 * warning line, kept at compact verbosity, and repeats fold onto one ×N pill.
 *
 * Screenshot target: docs/cc-parity/2.1.336/auto-compact-failed.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.336");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002336c01";
const ERROR = "Conversation too long to summarize";

function status(uuid: string, extra: Record<string, unknown>): SdkEvent {
  return { type: "sdk", message: { type: "system", subtype: "status", uuid, session_id: SESSION, status: null, ...extra } };
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a failed automatic compaction leaves a warning line that points at /compact", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-2336c"),
    userText("u-2336c", "Keep refactoring the scheduler module."),
    assistantText("a-2336c", "Continuing with the scheduler refactor — moving the cron parsing into its own helper."),
    status("st-2336c-1", { status: "compacting" }),
    status("st-2336c-2", { compact_result: "failed", compact_error: ERROR }),
    status("st-2336c-3", { compact_result: "success" }),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.goto("/");

  const pill = page.getByTestId("system-pill").filter({ hasText: "Automatic compaction failed" });
  await expect(pill).toHaveCount(1, { timeout: 15_000 });
  await expect(pill).toContainText(ERROR);
  await expect(pill).toContainText("try /compact");
  await expect(pill).toHaveAttribute("data-info-level", "warning");
  // A successful compaction adds no such line, and its cleared status no
  // longer leaves an empty "Status:" pill.
  await expect(page.getByTestId("system-pill").filter({ hasText: "compaction failed" })).toHaveCount(1);
  await expect(page.getByTestId("system-pill").filter({ hasText: /^Status:\s*$/ })).toHaveCount(0);

  await page.screenshot({ path: resolve(SHOTS_DIR, "auto-compact-failed.png") });
});

test("repeated failures fold onto one line", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-2336c-r"),
    userText("u-2336c-r", "Go on."),
    status("st-2336c-r1", { compact_result: "failed", compact_error: ERROR }),
    status("st-2336c-r2", { compact_result: "failed", compact_error: ERROR }),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.goto("/");
  const pill = page.getByTestId("system-pill").filter({ hasText: "Automatic compaction failed" });
  await expect(pill).toHaveCount(1, { timeout: 15_000 });
  await expect(pill).toContainText("×2");
});
