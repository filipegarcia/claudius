/**
 * CC 2.1.334 parity — "Changed auto-compact's per-model auto setting to near
 * 400K on most current 1M models, `-p` and SDK runs too".
 *
 * The context-warning banner's nudge measured usage against the full window
 * (`percentage`). On a 1M model compacting near 400K, auto-compact fires at
 * ~40% of the window, so the default 90% nudge never showed before it. The
 * banner now measures toward `autoCompactThreshold` when auto-compact is on
 * and counts down the way the CLI does ("Context left until auto-compact:
 * N%"). With auto-compact off it keeps the window copy and drops the "before
 * auto-compaction kicks in" line, which would be false.
 *
 * Screenshot target: docs/cc-parity/2.1.334/autocompact-countdown.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { mockChatBackend, userText, assistantText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.334");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000002334a40";

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-1", model: "claude-opus-5-5[1m]" } },
  userText("u-1", "Walk the migration plan for the billing tables and list anything that locks."),
  assistantText(
    "a-1",
    "Two steps take a lock: the `ALTER TABLE invoices` backfill and the new unique index. The rest run online.",
  ),
  { type: "replay_done", hasMoreAbove: false },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

async function open(page: Page, context: Record<string, unknown>): Promise<void> {
  await mockChatBackend(page, FAKE_SESSION_ID, PRELUDE);
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/context*`, async (route: Route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(context) }),
  );
  await page.goto("/");
  await expect(page.getByTestId("prompt-input")).toBeVisible({ timeout: 15_000 });
}

test.describe("CC 2.1.334 — context warning counts toward auto-compact", () => {
  test("a 1M model compacting near 400K gets the nudge before auto-compact", async ({ page }) => {
    // 340K used of a 1M window is 34%, which the old window-based gate never
    // flagged. The auto-compact threshold is 367K (400K − 20K output − 13K
    // buffer), so 340K is ~93% of the way there.
    await open(page, {
      totalTokens: 340_000,
      maxTokens: 1_000_000,
      rawMaxTokens: 1_000_000,
      percentage: 34,
      autoCompactThreshold: 367_000,
      isAutoCompactEnabled: true,
    });

    const countdown = page.getByTestId("context-warning-until-autocompact");
    await expect(countdown).toBeVisible({ timeout: 15_000 });
    await expect(countdown).toContainText("Context left until auto-compact: 7%");
    await expect(countdown).toContainText("compact now to choose when it happens");
    // Not the window copy: "34% full" would undersell how close auto-compact is.
    await expect(page.getByText("Context window is 34% full")).toHaveCount(0);
    // The banner's own Compact button (the StatusLine has another).
    await expect(page.getByTitle("Summarize earlier turns to free up context")).toBeEnabled();

    await page.waitForTimeout(200);
    await page.screenshot({ path: resolve(SHOTS_DIR, "autocompact-countdown.png"), fullPage: false });
  });

  test("below the default threshold toward auto-compact, no banner", async ({ page }) => {
    // 300K of 367K is ~82%: under the 90% default.
    await open(page, {
      totalTokens: 300_000,
      maxTokens: 1_000_000,
      rawMaxTokens: 1_000_000,
      percentage: 30,
      autoCompactThreshold: 367_000,
      isAutoCompactEnabled: true,
    });
    // Give the watcher's first poll (1.5s after bind) time to land.
    await page.waitForResponse((r) => r.url().includes(`/api/sessions/${FAKE_SESSION_ID}/context`), {
      timeout: 15_000,
    });
    await page.waitForTimeout(300);
    await expect(page.getByTestId("context-warning-until-autocompact")).toHaveCount(0);
    await expect(page.getByText(/Context window is \d+% full/)).toHaveCount(0);
  });

  test("with auto-compact off, the window copy no longer promises an auto-compaction", async ({ page }) => {
    await open(page, {
      totalTokens: 184_000,
      maxTokens: 200_000,
      rawMaxTokens: 200_000,
      percentage: 92,
      isAutoCompactEnabled: false,
    });

    await expect(page.getByText("Context window is 92% full")).toBeVisible({ timeout: 15_000 });
    await expect(page.getByText("auto-compact is off; compact to free up space before the window fills")).toBeVisible();
    await expect(page.getByText("before auto-compaction kicks in")).toHaveCount(0);
    await expect(page.getByTestId("context-warning-until-autocompact")).toHaveCount(0);
  });
});
