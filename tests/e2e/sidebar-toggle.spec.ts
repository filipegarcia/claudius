import { test, expect, type Page } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

/**
 * Toggle Sidebar (U18a2): `nav.toggleSidebar` (⌘B by default; View → Toggle
 * Sidebar in the Electron menu) hides and shows the left navigation rail,
 * SideNav's `left-nav` aside, on every page. The choice is remembered
 * (`localStorage["claudius.sidebar.hidden"]`) and survives a reload, where
 * the root layout's bootstrap marks `<html data-sidebar-hidden>` before
 * hydration. The workspace rail stays, and the command palette and ⌘B
 * itself still work with the rail hidden.
 *
 * Settings is a page with no field focused on load: like ⌘K, the browser's
 * chord is ignored while typing in a text field.
 */

const leftNav = (page: Page) => page.locator('[data-pane-name="left-nav"]');
const workspaceRail = (page: Page) => page.locator('[data-pane-name="workspace-switcher"]');
const stored = (page: Page) => page.evaluate(() => localStorage.getItem("claudius.sidebar.hidden"));
const marked = (page: Page) =>
  page.evaluate(() => document.documentElement.getAttribute("data-sidebar-hidden"));

/**
 * Press ⌘B until the rail is `hidden` (or shown). Under `next dev` the page is
 * visible before React hydrates and the chord's listener exists, so a press
 * right after a load or reload can land on nothing: press again only while the
 * stored flag hasn't flipped, so a press that did land is never undone.
 */
async function pressToggle(page: Page, hidden: boolean): Promise<void> {
  await expect(async () => {
    if ((await stored(page)) !== (hidden ? "1" : null)) {
      await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
      await page.keyboard.press("ControlOrMeta+KeyB");
    }
    expect(await stored(page)).toBe(hidden ? "1" : null);
  }).toPass({ timeout: 15_000 });
}

test.describe("toggle sidebar", () => {
  test.beforeEach(async ({ page }) => {
    await activateClaudiusWorkspace(page);
  });

  test("⌘B hides and shows the nav rail, and a reload keeps it", async ({ page, isElectron }) => {
    // In Electron the menu item owns ⌘B, and keys Playwright injects reach
    // neither the menu's accelerator nor the renderer's keydown.
    test.skip(isElectron, "the Electron menu owns the chord");
    await page.goto("/settings");
    await expect(leftNav(page)).toBeVisible();
    await expect(workspaceRail(page)).toBeVisible();
    expect(await stored(page)).toBeNull();

    // Hide: the rail goes, the workspace rail stays, and it's remembered.
    await pressToggle(page, true);
    await expect(leftNav(page)).toHaveCount(0);
    await expect(workspaceRail(page)).toBeVisible();
    expect(await stored(page)).toBe("1");
    expect(await marked(page)).toBe("1");

    // The command palette still opens with the rail hidden.
    await page.keyboard.press("ControlOrMeta+k");
    const palette = page.getByRole("textbox", { name: "Command palette search" });
    await expect(palette).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(palette).toHaveCount(0);

    // A reload keeps it hidden.
    await page.reload();
    await expect(workspaceRail(page)).toBeVisible();
    await expect(leftNav(page)).toHaveCount(0);
    expect(await marked(page)).toBe("1");

    // ⌘B again shows it, and forgets the flag.
    await pressToggle(page, false);
    await expect(leftNav(page)).toBeVisible();
    expect(await stored(page)).toBeNull();
    expect(await marked(page)).toBeNull();

    // And a reload keeps it shown.
    await page.reload();
    await expect(leftNav(page)).toBeVisible();
    expect(await marked(page)).toBeNull();
  });
});
