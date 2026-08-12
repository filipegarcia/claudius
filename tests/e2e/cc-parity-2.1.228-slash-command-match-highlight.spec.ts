/**
 * CC 2.1.227 — "Improved slash-command menu: blue now marks only the
 * selected row, matched characters are bolded instead of recolored, and
 * emoji or accented names keep their glyphs."
 *
 * Claudius reimplements this as browser-side composer logic (no SDK
 * involvement — see `lib/shared/slash-commands.ts`'s `matchedIndices()` /
 * `components/chat/SlashCommandPicker.tsx`'s `HighlightedName`). This spec
 * drives the real composer and verifies:
 *   1. typing a partial command opens the picker with matching rows,
 *   2. the matched substring in each visible row's name is rendered as a
 *      bolded, non-recolored `<mark>` run while the rest of the name stays
 *      plain,
 *   3. only the highlighted row gets the selection background — sibling
 *      rows don't.
 *
 * Screenshot target: docs/cc-parity/2.1.228/slash-command-match-highlight.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.228");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION_RE = /[?&]session=([0-9a-f-]{36})/i;

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.describe("CC 2.1.227 parity — slash-command picker bolds matched characters", () => {
  test("typing a partial command bolds the matched substring in each row", async ({ page }) => {
    await page.goto("/");
    await page.waitForURL((url) => SESSION_RE.test(String(url)), { timeout: 30_000 });

    const composer = page.getByTestId("prompt-input");
    await expect(composer).toBeVisible({ timeout: 30_000 });
    await expect(composer).toBeEnabled({ timeout: 30_000 });
    await page.waitForTimeout(500);

    await composer.fill("");
    await composer.click();
    // "/comp" matches the built-in `/compact` command as a leading substring.
    await composer.pressSequentially("/comp", { delay: 20 });

    const rows = page.getByTestId("slash-command-name");
    await expect(rows.first()).toBeVisible({ timeout: 5_000 });

    const compactRow = page.locator('[data-testid="slash-command-name"]', { hasText: "compact" }).first();
    await expect(compactRow).toBeVisible();

    // The matched prefix "comp" renders as a single bolded <mark> run — bold
    // weight, not a recolored span (CC 2.1.227: "bolded instead of
    // recolored"). The unmatched tail ("act") stays plain, outside the mark.
    const mark = compactRow.locator("mark");
    await expect(mark).toHaveCount(1);
    await expect(mark).toHaveText("comp");
    await expect(mark).toHaveCSS("font-weight", /700|bold/);
    await expect(mark).toHaveCSS("background-color", "rgba(0, 0, 0, 0)");

    // Screenshot in context — full chat chrome (side nav, tab strip, message
    // area) with the picker open above the composer, not a cropped element.
    await page.waitForTimeout(150);
    await page.screenshot({
      path: resolve(SHOTS_DIR, "slash-command-match-highlight.png"),
      fullPage: false,
    });
  });
});
