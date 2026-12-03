/**
 * CC 2.1.335 parity — "Added Tab completion for `/model`, `/effort`, `/mcp`,
 * `/advisor`, `/tui` and `/color` arguments; in these … menus, Enter runs what
 * you typed unless you arrow to a row."
 *
 * Claudius's slash picker closed as soon as a space followed the command name,
 * so arguments had no completion. Now `/model`, `/effort`, `/advisor` and
 * `/color` open an argument menu in the same popover (`/mcp` only navigates in
 * Claudius and `/tui` is terminal-only). Tab inserts the selected row (or the
 * first match); Enter runs exactly what was typed unless a row was arrowed to.
 *
 * Screenshot target: docs/cc-parity/2.1.335/slash-arg-completion.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.335");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000002335sa1";

const MODELS = [
  {
    value: "opus",
    displayName: "Opus 5.5",
    description: "Most capable for complex work.",
    supportsEffort: true,
    supportedEffortLevels: ["low", "medium", "high", "xhigh", "max"],
  },
  // Listed before `sonnet`, so a fully typed `sonnet` must rank its exact
  // row first for Tab to keep it.
  {
    value: "sonnet[1m]",
    displayName: "Sonnet 5.5 (1M context)",
    description: "Sonnet with a 1M-token context window.",
    supportsEffort: true,
    supportedEffortLevels: ["low", "medium", "high"],
  },
  {
    value: "sonnet",
    displayName: "Sonnet 5.5",
    description: "Balanced speed and quality.",
    supportsEffort: true,
    supportedEffortLevels: ["low", "medium", "high"],
  },
];

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-init-335sa", model: "opus", cwd: "/workspace/claudius" } },
  userText("u-1", "Let's tidy up the release notes."),
  { type: "replay_done", hasMoreAbove: false },
];

async function mockBackend(
  page: Page,
  opts: { maxEffortLevel?: string } = {},
): Promise<{ effortPosts: string[]; inputs: string[] }> {
  const effortPosts: string[] = [];
  const inputs: string[] = [];
  await mockChatBackend(page, FAKE_SESSION_ID, PRELUDE);
  // The init carries a cwd (the effort cap is read per cwd), which turns on
  // the cwd-keyed limits fetch: answer it with the full shape it reads.
  await page.route("**/api/limits*", async (route: Route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ limits: { sessionUsd: 0, projectDailyUsd: 0 }, overrides: {} }),
    }),
  );
  // The `/effort` menu caps tiers at the user's `maxEffortLevel` — pin it so
  // the real user settings can't change what the menu offers.
  await page.route(/\/api\/settings(\?|$)/, async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    const settings = opts.maxEffortLevel ? { maxEffortLevel: opts.maxEffortLevel } : {};
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ settings }) });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/model`, async (route: Route) => {
    if (route.request().method() === "GET") {
      return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ models: MODELS }) });
    }
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/effort`, async (route: Route) => {
    const body = route.request().postDataJSON() as { level?: string };
    effortPosts.push(body.level ?? "");
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });
  for (const leaf of ["fast", "ultracode", "color"]) {
    await page.route(`**/api/sessions/${FAKE_SESSION_ID}/${leaf}`, async (route: Route) =>
      route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) }),
    );
  }
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/advisor`, async (route: Route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ model: null }) }),
  );
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/prompt-draft`, (route: Route) =>
    route.request().method() === "GET"
      ? route.fulfill({ json: { text: "", images: [] } })
      : route.fulfill({ json: { ok: true } }),
  );
  // Nothing typed here should reach the model; record it if it does.
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/input`, (route: Route) => {
    const body = route.request().postDataJSON() as { text?: string };
    inputs.push(body.text ?? "");
    return route.fulfill({ json: { ok: true, queued: false, uuid: `u-${inputs.length + 1}` } });
  });
  return { effortPosts, inputs };
}

async function openComposer(page: Page) {
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 30_000 });
  await composer.click();
  return composer;
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("/color arguments complete with Tab", async ({ page }) => {
  await mockBackend(page);
  const composer = await openComposer(page);

  await composer.fill("/color r");
  const picker = page.getByTestId("slash-arg-picker");
  await expect(picker).toBeVisible();
  const rows = picker.getByTestId("slash-arg-option");
  await expect(rows.filter({ hasText: /^red/ })).toBeVisible();
  await expect(rows).toHaveText([/^red/, /^reset/]);
  // Nothing is selected until the user arrows — row 0 only carries a muted
  // "Tab" hint (what Tab would insert), not the selected pointer.
  await expect(picker.getByTestId("picker-selected-pointer")).toHaveCount(0);
  await expect(rows.first().getByTestId("slash-arg-tab-hint")).toBeVisible();
  await expect(picker.getByTestId("slash-arg-tab-hint")).toHaveCount(1);
  await expect(picker).toContainText("/color · Tab to insert · Enter runs as typed");
  // The command-name picker is closed once the argument starts.
  await expect(page.getByTestId("slash-command-row")).toHaveCount(0);

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "slash-arg-completion.png"), fullPage: false });

  await composer.press("Tab");
  await expect(composer).toHaveValue("/color red");
  await expect(picker).toHaveCount(0);
  await expect(composer).toBeFocused();
});

test("completing the command name opens its argument menu", async ({ page }) => {
  await mockBackend(page);
  const composer = await openComposer(page);

  await composer.fill("/colo");
  await expect(page.getByTestId("slash-command-row").first()).toBeVisible();
  await composer.press("Tab");
  await expect(composer).toHaveValue("/color ");
  const picker = page.getByTestId("slash-arg-picker");
  await expect(picker).toBeVisible();
  await expect(picker.getByTestId("slash-arg-option").first()).toHaveText(/^red/);
  // One reset row (not five), checked since no colour is set.
  const reset = picker.locator('[data-testid="slash-arg-option"][data-value="default"]');
  await expect(reset).toHaveAttribute("aria-selected", "true");
  await expect(picker.getByText("Reset to the theme default")).toHaveCount(1);

  // Escape closes it without touching the text.
  await composer.press("Escape");
  await expect(picker).toHaveCount(0);
  await expect(composer).toHaveValue("/color ");
});

test("/effort offers the current model's levels and ultracode", async ({ page }) => {
  await mockBackend(page);
  const composer = await openComposer(page);
  await expect(page.getByTestId("model-picker-trigger")).toContainText("opus", { timeout: 30_000 });

  await composer.fill("/effort ");
  const picker = page.getByTestId("slash-arg-picker");
  await expect(picker).toBeVisible();
  const rows = picker.getByTestId("slash-arg-option");
  for (const level of ["low", "medium", "high", "xhigh", "max", "auto", "ultracode on", "ultracode off"]) {
    await expect(rows.filter({ hasText: new RegExp(`^${level}`) }).first()).toBeVisible();
  }

  // The current pick (auto, the default) is checked.
  await expect(picker.locator('[data-value="auto"]')).toHaveAttribute("aria-selected", "true");
  await expect(picker.locator('[data-value="high"]')).toHaveAttribute("aria-selected", "false");

  // Multi-word arguments complete too.
  await composer.fill("/effort ultracode of");
  await expect(rows).toHaveText([/^ultracode off/]);
  await composer.press("Tab");
  await expect(composer).toHaveValue("/effort ultracode off");
});

test("Enter runs what was typed unless a row was arrowed to", async ({ page }) => {
  const { effortPosts, inputs } = await mockBackend(page);
  const composer = await openComposer(page);
  const picker = page.getByTestId("slash-arg-picker");
  const toast = page.getByTestId("chat-toast");

  // No arrow: Enter runs `/effort hi` as typed — not the highlighted-looking
  // `high` row — so it's reported as an invalid level and nothing is set.
  await composer.fill("/effort hi");
  await expect(picker.getByTestId("slash-arg-option")).toHaveText([/^high/]);
  await composer.press("Enter");
  await expect(toast).toContainText("Usage: /effort");
  await expect(composer).toHaveValue("");
  expect(effortPosts).toEqual([]);

  // Arrow to the row, then Enter: the command runs with that row.
  await composer.fill("/effort hi");
  await expect(picker).toBeVisible();
  await composer.press("ArrowDown");
  await expect(picker.getByTestId("picker-selected-pointer")).toHaveCount(1);
  await composer.press("Enter");
  await expect.poll(() => effortPosts).toEqual(["high"]);
  await expect(toast).toContainText("Effort set to high");
  await expect(composer).toHaveValue("");

  // Typing after arrowing drops the selection again: Enter runs the text.
  await composer.fill("/effort m");
  await expect(picker.getByTestId("slash-arg-option")).toHaveText([/^medium/, /^max/]);
  await composer.press("ArrowDown");
  await expect(picker.getByTestId("picker-selected-pointer")).toHaveCount(1);
  await composer.pressSequentially("e");
  await expect(picker.getByTestId("picker-selected-pointer")).toHaveCount(0);
  await expect(composer).toHaveValue("/effort me");

  expect(inputs).toEqual([]);
});

test("/effort follows the ModelPicker's gates: maxEffortLevel cap, ultracode on xhigh models", async ({ page }) => {
  await mockBackend(page, { maxEffortLevel: "high" });
  const composer = await openComposer(page);
  await expect(page.getByTestId("model-picker-trigger")).toContainText("opus", { timeout: 30_000 });

  await composer.fill("/effort ");
  const rows = page.getByTestId("slash-arg-picker").getByTestId("slash-arg-option");
  // Tiers above the cap are hidden; ultracode stays (opus supports xhigh).
  await expect(rows).toHaveText([/^low/, /^medium/, /^high/, /^auto/, /^ultracode on/, /^ultracode off/]);
});

test("/model checks the current model and Tab keeps an exact match", async ({ page }) => {
  await mockBackend(page);
  const composer = await openComposer(page);
  await expect(page.getByTestId("model-picker-trigger")).toContainText("opus", { timeout: 30_000 });

  await composer.fill("/model ");
  const picker = page.getByTestId("slash-arg-picker");
  await expect(picker.locator('[data-value="opus"]')).toHaveAttribute("aria-selected", "true");
  await expect(picker.locator('[data-value="opus"]').getByTestId("slash-arg-current")).toBeVisible();
  await expect(picker.locator('[data-value="sonnet"]')).toHaveAttribute("aria-selected", "false");

  await composer.fill("/model sonnet");
  await expect(picker.getByTestId("slash-arg-option").first()).toHaveAttribute("data-value", "sonnet");
  await composer.press("Tab");
  await expect(composer).toHaveValue("/model sonnet");
});
