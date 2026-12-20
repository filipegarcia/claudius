import { test, expect, type Page } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

/**
 * Two chats at once.
 *
 *   Split view — right-click a tab → "Open in split view" shows that session
 *   in a right-hand pane beside the main one. Each pane is a live, independent
 *   chat (its own composer and draft); the main pane keeps owning `?session=`;
 *   a tab click goes to the focused pane; the split survives a reload; the
 *   strip's split toggle closes / reopens it.
 *
 *   Pop-out — double-clicking a tab moves its session into a window of its
 *   own (`/<wks>/chat?session=…`): one chat, no tab strip, holding the write
 *   lock. "Move to main window" hands it back and closes the window.
 *
 * No agent turns are needed — every assertion is about which chat is bound
 * where, so nothing is sent.
 */

const SESSION_RE = /[?&]session=([0-9a-f-]{36})/i;

async function waitForBoundSession(page: Page, opts: { not?: string } = {}): Promise<string> {
  await page.waitForURL(
    (url) => {
      const m = String(url).match(SESSION_RE);
      if (!m) return false;
      if (opts.not && m[1] === opts.not) return false;
      return true;
    },
    { timeout: 30_000 },
  );
  const id = page.url().match(SESSION_RE)?.[1];
  expect(id).toMatch(/^[0-9a-f-]{36}$/i);
  return id!;
}

/** Fresh strip with two sessions: A, then B (B is the main pane's). */
async function openTwoTabs(page: Page, baseURL: string | undefined) {
  await page.request.put(`${baseURL}/api/sessions/open-tabs`, {
    data: { tabs: [], activeId: null, pinned: [] },
  });
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto("/");
  const idA = await waitForBoundSession(page);
  await page.locator('button[title="New session tab"]').click();
  const idB = await waitForBoundSession(page, { not: idA });
  return { idA, idB };
}

const tab = (page: Page, id: string) =>
  page.locator(`[data-testid="session-tab"][data-tab-id="${id}"]`);

test.describe("Two chats at once", () => {
  test.beforeEach(async ({ page }) => {
    await activateClaudiusWorkspace(page);
  });

  test.afterEach(async ({ page, baseURL }) => {
    await page.request.put(`${baseURL}/api/sessions/open-tabs`, {
      data: { tabs: [], activeId: null, pinned: [] },
    });
  });

  test("split view: two independent chats side by side", async ({ page, baseURL }) => {
    test.setTimeout(120_000);
    const { idA, idB } = await openTwoTabs(page, baseURL);

    // ── Open A in the split.
    await tab(page, idA).click({ button: "right" });
    await page.getByTestId("session-tabs-context-split").click();

    const splitPane = page.getByTestId("split-pane");
    const primary = page.locator('[data-chat-pane="primary"]');
    await expect(splitPane).toBeVisible();
    await expect(primary).toBeVisible();
    await expect(page.locator('[data-pane-name="chat-area"]')).toHaveCount(2);

    // Side by side, main pane on the left.
    const pBox = (await primary.boundingBox())!;
    const sBox = (await splitPane.boundingBox())!;
    expect(pBox.x + pBox.width).toBeLessThanOrEqual(sBox.x + 2);
    expect(Math.abs(pBox.y - sBox.y)).toBeLessThan(2);

    // Strip: B is the main pane's tab, A is marked as the split's.
    await expect(tab(page, idB)).toHaveAttribute("data-tab-active", "true");
    await expect(tab(page, idA)).toHaveAttribute("data-tab-split", "true");
    // The URL still names the main pane's session.
    expect(page.url()).toMatch(new RegExp(`session=${idB}`));

    // Each pane is a live chat with its own composer; the split is focused.
    const splitInput = splitPane.getByTestId("prompt-input");
    const primaryInput = primary.getByTestId("prompt-input");
    await expect(splitInput).toBeEnabled({ timeout: 30_000 });
    await expect(primaryInput).toBeEnabled({ timeout: 30_000 });
    const splitHeader = splitPane.getByTestId("chat-pane-header");
    const primaryHeader = primary.getByTestId("chat-pane-header");
    await expect(splitHeader).toHaveAttribute("data-pane-active", "true");
    await expect(primaryHeader).toHaveAttribute("data-pane-active", "false");
    // Neither pane is read-only — each holds its own session's write lock.
    await expect(page.getByTestId("tab-claim-banner")).toHaveCount(0);

    // Drafts stay with their pane.
    await splitInput.fill("draft for A");
    await expect(primaryInput).toHaveValue("");

    // Clicking into the main pane moves focus (and the accent) there.
    await primaryInput.click();
    await expect(primaryHeader).toHaveAttribute("data-pane-active", "true");
    await expect(splitHeader).toHaveAttribute("data-pane-active", "false");

    // Clicking the split's tab just focuses its pane — nothing switches.
    await tab(page, idA).click();
    await expect(splitHeader).toHaveAttribute("data-pane-active", "true");
    await expect(tab(page, idB)).toHaveAttribute("data-tab-active", "true");
    expect(page.url()).toMatch(new RegExp(`session=${idB}`));

    // ── Survives a reload.
    await page.reload();
    await expect(page.getByTestId("split-pane")).toBeVisible({ timeout: 30_000 });
    await expect(tab(page, idA)).toHaveAttribute("data-tab-split", "true");

    // ── The strip toggle closes the split; the tab stays open.
    const toggle = page.getByTestId("session-tabs-split-toggle");
    await expect(toggle).toHaveAttribute("aria-pressed", "true");
    await toggle.click();
    await expect(page.getByTestId("split-pane")).toHaveCount(0);
    await expect(page.locator('[data-pane-name="chat-area"]')).toHaveCount(1);
    await expect(tab(page, idA)).toHaveAttribute("data-tab-split", "false");

    // …and reopens it on the other tab.
    await toggle.click();
    await expect(page.getByTestId("split-pane")).toBeVisible();
    await expect(tab(page, idA)).toHaveAttribute("data-tab-split", "true");

    // Close from the pane's own header.
    await page.getByTestId("split-pane").getByTestId("chat-pane-close").click();
    await expect(page.getByTestId("split-pane")).toHaveCount(0);
  });

  test("double-click a tab: the chat moves to its own window and back", async ({
    page,
    context,
    baseURL,
  }) => {
    test.setTimeout(120_000);
    const { idA, idB } = await openTwoTabs(page, baseURL);

    // ── Pop A out.
    const popupPromise = context.waitForEvent("page");
    await tab(page, idA).locator("button").first().dblclick();
    const popup = await popupPromise;
    await popup.waitForLoadState("domcontentloaded");
    expect(popup.url()).toMatch(new RegExp(`/wks_[a-f0-9]+/chat\\?session=${idA}`));

    // One chat, no tab strip, nothing read-only.
    const header = popup.getByTestId("chat-pane-header");
    await expect(header).toHaveAttribute("data-pane", "window", { timeout: 30_000 });
    await expect(popup.getByTestId("session-tabs")).toHaveCount(0);
    await expect(popup.getByTestId("prompt-input")).toBeEnabled({ timeout: 30_000 });
    await expect(popup.getByTestId("tab-claim-banner")).toHaveCount(0);

    // Moved, not copied: A left the main window's strip; B stays put.
    await expect(tab(page, idA)).toHaveCount(0);
    await expect(tab(page, idB)).toHaveAttribute("data-tab-active", "true");

    // ── Move it back.
    const closed = popup.waitForEvent("close");
    await popup.getByTestId("chat-pane-dock").click();
    await closed;
    await expect(tab(page, idA)).toHaveAttribute("data-tab-active", "true", { timeout: 30_000 });
    await expect(page.getByTestId("prompt-input")).toBeEnabled({ timeout: 30_000 });
    await expect(page.getByTestId("tab-claim-banner")).toHaveCount(0);
  });
});
