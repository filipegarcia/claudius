/**
 * CC 2.1.336 parity — "[VSCode] Changed the "allow all edits" answer on
 * permission prompts to say that it also allows deletes".
 *
 * Claudius's mode menu described Accept edits as "Auto-approve file edits,
 * prompt for the rest", but the engine's acceptEdits also auto-approves file
 * commands such as `rm`, `rmdir` and `mv` inside the working folders. The
 * description (menu row, trigger tooltip and screen-reader announcement) now
 * says so.
 *
 * Screenshot target: docs/cc-parity/2.1.336/accept-edits-deletes.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.336");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002336a01";

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-2336a"),
    { type: "replay_done", hasMoreAbove: false },
  ]);
});

test("the Accept edits row says it also allows deletes", async ({ page }) => {
  await page.goto("/");
  const trigger = page.getByTestId("mode-selector-trigger");
  await expect(trigger).toBeVisible({ timeout: 15_000 });
  // Collapse the Activity rail so the menu, which opens toward it, isn't
  // covered by it in the screenshot.
  await page.getByTestId("activity-panel-collapse").click();
  await expect(page.getByTestId("activity-panel-collapsed")).toBeVisible();
  await trigger.click();

  const row = page.getByTestId("mode-selector-option-acceptEdits");
  await expect(row).toBeVisible();
  await expect(row).toContainText("Accept edits");
  await expect(row).toContainText("Auto-approve file edits, deletes and moves");
  await page.screenshot({ path: resolve(SHOTS_DIR, "accept-edits-deletes.png") });

  await row.click();
  await expect(page.getByTestId("mode-selector-announcement")).toHaveText(/Accept edits — Auto-approve file edits, deletes and moves/);
});
