/**
 * SDK 0.3.351 — `promptSuggestions` now sends fewer suggestions after 8 turns
 * in a row with no action by the user; `CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true`
 * lifts the limit. The Settings → Chat `promptSuggestionEnabled` row says so.
 *
 * Screenshot target: docs/sdk-updates/0.3.351/prompt-suggestion-throttle.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/sdk-updates/0.3.351");
mkdirSync(SHOTS_DIR, { recursive: true });

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.describe("0.3.351 prompt-suggestion throttle copy", () => {
  test("promptSuggestionEnabled row explains the 8-turn throttle and the env override", async ({ page }) => {
    await page.goto("/settings");
    await page.getByLabel("Search settings").fill("promptSuggestionEnabled");
    const box = page.getByTestId("settings-prompt-suggestion-enabled");
    await expect(box).toBeVisible({ timeout: 15_000 });
    const row = page.locator("label", { has: box });
    await expect(row).toContainText("After 8 turns in a row with no action by you");
    await expect(row).toContainText("CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true");

    await row.scrollIntoViewIfNeeded();
    await page.waitForTimeout(150);
    await page.screenshot({ path: resolve(SHOTS_DIR, "prompt-suggestion-throttle.png"), fullPage: false });
  });
});
