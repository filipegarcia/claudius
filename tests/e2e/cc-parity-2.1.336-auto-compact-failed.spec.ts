/**
 * CC 2.1.336 parity — "Added a line that says when automatic compaction gives
 * up".
 *
 * The CLI prints "Could not compact · try /compact" only in an interactive
 * terminal. An SDK host learns the outcome from the `status` system message
 * (`compact_result: "failed"`, `compact_error`), which Claudius ignored: a
 * compaction that failed left no trace. It now leaves an amber line worded
 * like the CLI's, kept at compact verbosity. Repeats fold onto one ×N pill,
 * a later success clears it, and a compaction the user stopped adds none.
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
const ERROR = "prompt is too long: 210000 tokens > 200000 maximum";

function status(uuid: string, extra: Record<string, unknown>): SdkEvent {
  return { type: "sdk", message: { type: "system", subtype: "status", uuid, session_id: SESSION, status: null, ...extra } };
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a compaction that fails leaves a warning line that points at /compact", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-2336c"),
    userText("u-2336c", "Keep refactoring the scheduler module."),
    assistantText("a-2336c", "Continuing with the scheduler refactor — moving the cron parsing into its own helper."),
    status("st-2336c-1", { status: "compacting" }),
    status("st-2336c-2", { compact_result: "failed", compact_error: "exhausted" }),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.goto("/");

  const pill = page.getByTestId("system-pill").filter({ hasText: "Could not compact" });
  await expect(pill).toHaveCount(1, { timeout: 15_000 });
  await expect(pill).toContainText("Could not compact · try /compact");
  await expect(pill).toHaveAttribute("data-info-level", "warning");
  // The cleared status that ends a compaction leaves no empty "Status:" pill.
  await expect(page.getByTestId("system-pill").filter({ hasText: /^Status:\s*$/ })).toHaveCount(0);

  await page.screenshot({ path: resolve(SHOTS_DIR, "auto-compact-failed.png") });
});

test("repeated failures fold onto one line; an error's text is quoted", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-2336c-r"),
    userText("u-2336c-r", "Go on."),
    status("st-2336c-r1", { compact_result: "failed", compact_error: ERROR }),
    status("st-2336c-r2", { compact_result: "failed", compact_error: ERROR }),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.goto("/");
  const pill = page.getByTestId("system-pill").filter({ hasText: "Could not compact" });
  await expect(pill).toHaveCount(1, { timeout: 15_000 });
  await expect(pill).toContainText(`Could not compact: ${ERROR}`);
  await expect(pill).toContainText("×2");
});

test("a later successful compaction clears the line, and a stopped one adds none", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-2336c-s"),
    userText("u-2336c-s", "Go on."),
    status("st-2336c-s1", { compact_result: "failed", compact_error: "too_few_groups" }),
    status("st-2336c-s2", { compact_result: "success" }),
    status("st-2336c-s3", { compact_result: "failed", compact_error: "aborted" }),
    assistantText("a-2336c-s", "Picking up where we left off."),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.goto("/");
  await expect(page.getByText("Picking up where we left off.")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("system-pill").filter({ hasText: "Could not compact" })).toHaveCount(0);
});
