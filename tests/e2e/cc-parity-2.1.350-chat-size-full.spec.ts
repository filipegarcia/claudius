/**
 * CC 2.1.349 — "[VSCode] Added a `full` option to the
 * `claudeCode.transcriptWidth` setting, which lets the chat fill the panel".
 *
 * Claudius's analogue is Settings → Chat size. Fit only stores a rem
 * snapshot of the pane at click time, and Auto is capped at 96rem, so no
 * mode let the transcript fill the pane and keep tracking it. The new Full
 * button stores "full" and sets `--chat-col: 100%`. Every chat column is
 * `max-w-[var(--chat-col)]`, so it fills its container. The first-paint
 * bootstrap in app/layout.tsx re-applies it after a reload.
 *
 * Screenshot target: docs/cc-parity/2.1.350/chat-size-full.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.350");
mkdirSync(SHOTS_DIR, { recursive: true });

const chatCol = (page: Page) =>
  page.evaluate(() => document.documentElement.style.getPropertyValue("--chat-col"));

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.afterEach(async ({ page }) => {
  await page.evaluate(() => window.localStorage.removeItem("claudius.chatColRem")).catch(() => {});
});

test.describe("CC 2.1.349 — Chat size: Full", () => {
  test("Full makes the chat column fill the pane and survives a reload", async ({ page }) => {
    await page.goto("/settings");
    // Let the settings load settle so the header doesn't read "loading…".
    await expect(page.getByText("loading…", { exact: true })).toHaveCount(0, { timeout: 15_000 });
    const section = page.getByTestId("settings-chat-size");
    await section.scrollIntoViewIfNeeded({ timeout: 15_000 });

    const full = page.getByTestId("chat-size-full");
    await expect(full).toHaveAttribute("aria-pressed", "false");
    await full.click();

    await expect(full).toHaveAttribute("aria-pressed", "true");
    await expect(section.getByTestId("chat-size-tag-full")).toHaveText(/full/i);
    expect(await chatCol(page)).toBe("100%");
    expect(await page.evaluate(() => window.localStorage.getItem("claudius.chatColRem"))).toBe("full");

    await section.scrollIntoViewIfNeeded();
    await page.waitForTimeout(150);
    await page.screenshot({ path: resolve(SHOTS_DIR, "chat-size-full.png"), fullPage: false });

    // The first-paint bootstrap restores it.
    await page.reload();
    await expect.poll(() => chatCol(page)).toBe("100%");

    // A slider move switches back to a fixed rem width.
    const slider = page.getByTestId("settings-chat-size").locator('input[type="range"]').first();
    await slider.scrollIntoViewIfNeeded();
    // Keyboard, not fill(): React's controlled range input swallows a
    // programmatic value set. Home jumps to the slider minimum (36rem).
    await slider.focus();
    await page.keyboard.press("Home");
    await expect(page.getByTestId("chat-size-full")).toHaveAttribute("aria-pressed", "false");
    await expect.poll(() => chatCol(page)).toBe("36rem");

    // Full is a toggle: on, then off again back to the automatic width.
    const fullBtn = page.getByTestId("chat-size-full");
    await fullBtn.click();
    await expect(fullBtn).toHaveAttribute("aria-pressed", "true");
    await fullBtn.click();
    await expect(fullBtn).toHaveAttribute("aria-pressed", "false");
    await expect.poll(() => chatCol(page)).toBe("");
  });
});
