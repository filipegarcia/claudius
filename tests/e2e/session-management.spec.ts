import { test, expect, type Page } from "../helpers/test";

const SESSION_RE = /[?&]session=([0-9a-f-]{36})/i;

async function currentSessionId(page: Page): Promise<string | null> {
  const m = page.url().match(SESSION_RE);
  return m ? m[1] : null;
}

/**
 * Wait until the page has finished booting its session: the crash-loop guard's
 * `sessionStorage` marker is gone (the session replayed and rendered) AND the
 * server has persisted `id` as the last-active tab.
 *
 * Reloading or navigating away before then is not a user flow this spec means
 * to cover, and it is racy on a slow runner: a reload while the boot marker is
 * still set is (by design) read as "the last boot crashed", so the app opens a
 * fresh session instead; and leaving before the debounced tab-strip save lands
 * makes "Chat" resume a stale last-active tab. A fixed sleep can't tell these
 * apart from "slow" — poll the real signals.
 */
async function waitForSessionSettled(page: Page, id: string): Promise<void> {
  await expect
    .poll(() => page.evaluate(() => window.sessionStorage.getItem("claudius:boot-pending")), {
      message: "boot marker should clear once the session has rendered",
      timeout: 30_000,
    })
    .toBeNull();
  await expect
    .poll(
      async () => {
        // `page.request` shares the page's cookie jar, so this resolves the
        // same workspace-scoped strip the chat saves into.
        const res = await page.request.get("/api/sessions/open-tabs");
        const body = (await res.json()) as { activeId?: string | null };
        return body.activeId ?? null;
      },
      { message: "server should have persisted the session as the active tab", timeout: 30_000 },
    )
    .toBe(id);
}

async function waitForBoundSession(page: Page, opts: { not?: string } = {}): Promise<string> {
  // Wait until the URL carries ?session=<some-uuid>, optionally NOT equal to
  // a previously-captured id (used after clicking Chat to ensure we got a
  // *new* session, not the same one).
  await page.waitForURL(
    (url) => {
      const m = String(url).match(SESSION_RE);
      if (!m) return false;
      if (opts.not && m[1] === opts.not) return false;
      return true;
    },
    { timeout: 30_000 },
  );
  const id = await currentSessionId(page);
  expect(id).toMatch(/^[0-9a-f-]{36}$/i);
  if (opts.not) expect(id, "expected a different session id from before").not.toBe(opts.not);
  return id!;
}

test.describe("Session management workflow", () => {
  test("Chat resumes the last-active session, refresh keeps it, naming persists", async ({ page }) => {
    // ── 1. Open the app and capture the first auto-bound session ─────────
    await page.goto("/");
    const idA = await waitForBoundSession(page);
    test.info().annotations.push({ type: "first-session", description: idA });

    // Let the bind fully settle before we open another tab.
    await waitForSessionSettled(page, idA);

    // ── 2. Open a new tab via the "+" button → fresh session id ──────────
    // This is the explicit "give me a new conversation" affordance now —
    // the SideNav Chat button no longer forces new.
    await page.locator('button[title="New session tab"]').click();
    const idB = await waitForBoundSession(page, { not: idA });
    test.info().annotations.push({ type: "second-session", description: idB });
    expect(idB).not.toBe(idA);

    // ── 3. Navigate away, then click Chat → expect to land back on idB ───
    // Chat is no longer "new session" — it resumes the last-active tab.
    await waitForSessionSettled(page, idB);
    await page.goto("/sessions");
    await page.getByTitle("Chat").first().click();
    const idAfterChat = await waitForBoundSession(page);
    expect(
      idAfterChat,
      `Chat must resume the last-active session — was ${idB}, now ${idAfterChat}`,
    ).toBe(idB);

    // ── 4. Reload — URL must keep the same session id ────────────────────
    await waitForSessionSettled(page, idB);
    await page.reload();
    const idAfterReload = await waitForBoundSession(page);
    expect(
      idAfterReload,
      `expected the same session id after reload — was ${idB}, now ${idAfterReload}`,
    ).toBe(idB);

    // ── 4. The header pill shows the session id (truncated) ─────────────
    const pill = page.getByTestId("session-picker-button");
    await expect(pill).toBeVisible();
    const pillLabel = page.getByTestId("session-picker-label");
    const beforeRename = (await pillLabel.textContent())?.trim() ?? "";
    // Pill shape: "Session <8-char prefix>" — title now lives on the
    // RecapBanner, so the pill is permanently terse.
    expect(beforeRename).toMatch(/^Session [0-9a-f]{8}$/i);
    expect(beforeRename.toLowerCase()).toContain(idB.slice(0, 8).toLowerCase());

    // ── 5. Rename the session via the RecapBanner inline editor ─────────
    const desiredTitle = `E2E Test ${Date.now().toString(36)}`;
    // The banner is always rendered (showing "Untitled session" until the
    // SDK surfaces a real title), so the rename surface is reachable
    // immediately — no need to wait for an auto-summary.
    const recapButton = page.getByTestId("recap-banner-button");
    await expect(recapButton).toBeVisible();
    const recapTitle = page.getByTestId("recap-banner-title");
    await expect(recapTitle).toHaveText("Untitled session");
    await recapButton.click();
    const input = page.getByTestId("recap-title-input");
    await expect(input).toBeVisible();
    await input.fill(desiredTitle);
    await input.press("Enter");

    // RecapBanner should re-render showing the new title; pill is unaffected.
    await expect(recapTitle).toHaveText(desiredTitle, { timeout: 10_000 });
    await expect(pillLabel).toHaveText(beforeRename);

    // The active session tab in the SessionTabs row above the pill must
    // mirror the renamed title — so the user can identify the tab by name.
    const activeTabLabel = page.locator(
      '[data-testid="session-tab"][data-tab-active="true"] [data-testid="session-tab-label"]',
    );
    await expect(activeTabLabel).toHaveText(desiredTitle, { timeout: 10_000 });

    // ── 6. Reload — the title must persist (this is the "internal db"
    //       persistence requirement: the SDK writes the customTitle into
    //       the JSONL header, so a fresh resume picks it back up) ────────
    await waitForSessionSettled(page, idB);
    await page.reload();
    const idAfterRenameReload = await waitForBoundSession(page);
    expect(idAfterRenameReload).toBe(idB);
    await expect(page.getByTestId("recap-banner-title")).toHaveText(desiredTitle, {
      timeout: 15_000,
    });
    // After reload, the tab label is also reconstructed from persisted state
    // (sessionTitle on the active tab; sessions[].title for inactive ones).
    await expect(
      page.locator('[data-testid="session-tab"][data-tab-active="true"] [data-testid="session-tab-label"]'),
    ).toHaveText(desiredTitle, { timeout: 15_000 });
  });
});
