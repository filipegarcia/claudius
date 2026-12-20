/**
 * CC 2.1.334 parity — "Fixed /context drawing the compact buffer as used space
 * when auto-compact is off."
 *
 * With auto-compact off the engine reports a `{ id: 'compact_buffer',
 * kind: 'buffer' }` row. The /context overlay's stacked bar used to draw it as
 * a gray used segment (sorted among the real ones) while the free label
 * (max − total) also counted it as free. Now only `kind: 'used'` rows get
 * colored segments, the reserve is one trailing hatched segment after the
 * free filler, and the free label reads the `kind: 'free'` row
 * (`buildContextBar` in lib/shared/context-bar.ts).
 *
 * Screenshot target: docs/cc-parity/2.1.334/context-buffer.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { mockChatBackend, initEvent, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.334");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000002334cb1";

const CONTEXT_RESPONSE = {
  categories: [
    { id: "system_prompt", name: "System prompt", tokens: 4000, color: "claude", kind: "used" },
    { id: "system_tools", name: "System tools", tokens: 14_000, color: "warning", kind: "used" },
    { id: "memory_files", name: "Memory files", tokens: 2500, color: "permission", kind: "used" },
    { id: "messages", name: "Messages", tokens: 21_500, color: "purple_FOR_SUBAGENTS_ONLY", kind: "used" },
    {
      id: "mcp_tools_deferred",
      name: "MCP tools (deferred)",
      tokens: 1800,
      color: "inactive",
      kind: "deferred",
      isDeferred: true,
    },
    { id: "compact_buffer", name: "Compact buffer", tokens: 3000, color: "inactive", kind: "buffer" },
    { id: "free_space", name: "Free space", tokens: 155_000, color: "inactive", kind: "free" },
  ],
  totalTokens: 42_000,
  maxTokens: 200_000,
  rawMaxTokens: 200_000,
  percentage: 21,
  gridRows: [],
  model: "claude-sonnet-4-6",
  memoryFiles: [],
  mcpTools: [],
  isAutoCompactEnabled: false,
};

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  initEvent("sys-1"),
  { type: "replay_done", hasMoreAbove: false },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

async function openContext(page: Page): Promise<void> {
  await mockChatBackend(page, FAKE_SESSION_ID, PRELUDE);
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/context*`, async (route: Route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(CONTEXT_RESPONSE) }),
  );
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });
  await composer.fill("/context");
  await page.getByTestId("prompt-send").click();
  await expect(page.getByText("Context window")).toBeVisible({ timeout: 15_000 });
}

test.describe("CC 2.1.334 — /context compact buffer with auto-compact off", () => {
  test("the compact buffer is a trailing reserved segment, not used space", async ({ page }) => {
    await openContext(page);

    const bar = page.getByTestId("context-bar");
    await expect(bar).toBeVisible();

    // Only the four used rows get colored segments — no buffer / deferred /
    // free row among them.
    const segments = page.getByTestId("context-bar-segment");
    await expect(segments).toHaveCount(4);
    await expect(bar.locator('[data-testid="context-bar-segment"][data-kind="buffer"]')).toHaveCount(0);
    await expect(
      bar.locator('[data-testid="context-bar-segment"][data-category-id="compact_buffer"]'),
    ).toHaveCount(0);
    for (const kind of await segments.evaluateAll((els) => els.map((e) => e.getAttribute("data-kind")))) {
      expect(kind).toBe("used");
    }

    // The reserve is drawn once, as the bar's last child (after the free filler).
    const buffer = page.getByTestId("context-bar-buffer");
    await expect(buffer).toHaveCount(1);
    await expect(buffer).toHaveAttribute("title", "Compact buffer · 3,000 tok (reserved)");
    await expect(bar.locator(":scope > *").last()).toHaveAttribute("data-testid", "context-bar-buffer");
    await expect(bar.locator(":scope > *").nth(-2)).toHaveAttribute("data-testid", "context-bar-free");

    // The free label reads the free_space row (155K), not max − total (158K).
    await expect(page.getByTestId("context-bar-free-label")).toHaveText("155.0K free");
    await expect(page.getByTestId("context-bar-buffer-label")).toContainText("3.0K reserved");

    // The category list tags the buffer "reserved" instead of listing it as used.
    const bufferRow = page.locator('[data-testid="context-category-row"][data-category-id="compact_buffer"]');
    await expect(bufferRow).toHaveAttribute("data-kind", "buffer");
    await expect(bufferRow.getByTestId("context-category-kind")).toHaveText("reserved");
    await expect(
      page.locator('[data-testid="context-category-row"][data-category-id="messages"]').getByTestId("context-category-kind"),
    ).toHaveCount(0);

    await page.waitForTimeout(200);
    await page.screenshot({ path: resolve(SHOTS_DIR, "context-buffer.png"), fullPage: false });
  });
});
