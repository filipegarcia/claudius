/**
 * Claude Code 2.1.335 parity — `disableWindowsBashCommandSplit` is "Only
 * honored from managed settings; ignored in user, project, local and
 * --settings sources" (sdk.d.ts). The /settings row (added for SDK 0.3.319)
 * dropped that caveat, so a user could set it in their own settings file and
 * expect it to work. The row now carries the SDK's wording, and the key joins
 * `MANAGED_ONLY_SETTING_KEYS` so no "overridden by Project/Local" note is
 * shown for it (mirroring `forceLoginGatewayUrl`).
 *
 * Read-only: nothing is saved.
 *
 * Screenshot target: docs/cc-parity/2.1.335/windows-bash-split-managed.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.335");
mkdirSync(SHOTS_DIR, { recursive: true });

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("the disableWindowsBashCommandSplit row says it is honored only from managed settings", async ({ page }) => {
  await page.goto("/settings");
  await page.getByLabel("Search settings").fill("disableWindowsBashCommandSplit");
  const row = page.getByTestId("catalog-field-disableWindowsBashCommandSplit");
  await expect(row).toBeVisible({ timeout: 15_000 });
  await expect(row).toContainText(
    "Only honored from managed settings; ignored in user, project, local and --settings sources.",
  );
  // The existing description is kept ahead of the caveat.
  await expect(row).toContainText("Windows only.");

  await row.scrollIntoViewIfNeeded();
  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "windows-bash-split-managed.png"), fullPage: false });
});
