/**
 * CC 2.1.345 — "Fixed Claude still saving memories in an open conversation
 * after you turn auto-memory off".
 *
 * Claudius's /settings toggle had the same shape of bug: auto-memory is ON
 * when `autoMemoryEnabled` is absent, but the box read the key as
 * `Boolean(value)` (unchecked by default while memory was on) and unchecking
 * deleted the key (memory stayed on). The box now shows checked by default
 * and unchecking saves `autoMemoryEnabled: false`.
 *
 * Round-trips the real settings API against the e2e server's isolated HOME
 * and removes the key again afterwards.
 *
 * Screenshot: docs/cc-parity/2.1.346/auto-memory-off.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.346");
mkdirSync(SHOTS_DIR, { recursive: true });

type UserSettings = Record<string, unknown>;

async function readUserSettings(page: Page): Promise<UserSettings> {
  const res = await page.request.get("/api/settings?scope=user");
  return ((await res.json()) as { settings: UserSettings }).settings;
}

async function clearAutoMemoryKey(page: Page): Promise<void> {
  await page.request.put("/api/settings/full", {
    data: { scope: "user", patch: { set: {}, unset: ["autoMemoryEnabled"] } },
  });
}

test.describe("auto-memory toggle on /settings (CC 2.1.345)", () => {
  test.beforeEach(async ({ page }) => {
    await activateClaudiusWorkspace(page);
    await clearAutoMemoryKey(page);
  });
  test.afterEach(async ({ page }) => {
    await clearAutoMemoryKey(page);
  });

  test("is checked by default and unchecking saves autoMemoryEnabled: false", async ({ page }) => {
    expect((await readUserSettings(page)).autoMemoryEnabled).toBeUndefined();

    await page.goto("/settings");
    const toggle = page.getByTestId("settings-auto-memory-enabled");
    await expect(toggle).toBeVisible({ timeout: 15_000 });
    // Absent key = auto-memory on, so the box reads checked.
    await expect(toggle).toBeChecked();

    await toggle.uncheck();
    await expect(toggle).not.toBeChecked();

    const save = page.getByRole("button", { name: /^Save$/ });
    await save.click();
    await expect
      .poll(async () => (await readUserSettings(page)).autoMemoryEnabled, { timeout: 10_000 })
      .toBe(false);

    // After the post-save refetch the box still reads off (the file now says false).
    await expect(toggle).not.toBeChecked();
    await expect(save).toBeDisabled();

    // Frame the Memory section with the page chrome around it.
    await page.getByRole("heading", { name: "Memory", exact: true }).evaluate((el) => {
      const box = el.closest(".overflow-y-auto");
      if (box) box.scrollTop += el.getBoundingClientRect().top - box.getBoundingClientRect().top - 24;
    });
    await page.waitForTimeout(150);
    await page.screenshot({ path: resolve(SHOTS_DIR, "auto-memory-off.png"), fullPage: false });

    // Re-checking at User scope removes the key (an explicit true would be a
    // no-op there); `true` is only written to override an inherited false.
    await toggle.check();
    await save.click();
    await expect
      .poll(async () => "autoMemoryEnabled" in (await readUserSettings(page)), { timeout: 10_000 })
      .toBe(false);
    await expect(toggle).toBeChecked();
  });

  test("the Project tab shows the user file's false when it doesn't set the key", async ({ page }) => {
    await page.request.put("/api/settings/full", {
      data: { scope: "user", patch: { set: { autoMemoryEnabled: false }, unset: [] } },
    });

    await page.goto("/settings");
    const toggle = page.getByTestId("settings-auto-memory-enabled");
    await expect(toggle).toBeVisible({ timeout: 15_000 });
    await expect(toggle).not.toBeChecked();

    await page.getByRole("button", { name: "Project", exact: true }).click();
    await expect(toggle).not.toBeChecked();
  });
});
