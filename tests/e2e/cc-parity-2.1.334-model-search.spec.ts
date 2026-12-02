/**
 * CC 2.1.334 parity — "Added a search box to /model when the list has more
 * than 25 models, matching names and model IDs."
 *
 * Curated `modelPicker.entries` in append mode and LLM-gateway catalogs can
 * exceed 25 rows. Above that the ModelPicker shows an autofocused search box
 * that narrows the model rows by display name or model id
 * (`filterModels` in lib/shared/model-picker-filter.ts). The Effort row stays
 * tied to the current model even when the filter hides its row.
 *
 * Screenshot target: docs/cc-parity/2.1.334/model-search.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.334");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000002334ms1";

type Model = {
  value: string;
  displayName: string;
  description: string;
  supportsEffort?: boolean;
  supportedEffortLevels?: string[];
  supportsAdaptiveThinking?: boolean;
};

const BASE: Model[] = [
  {
    value: "opus",
    displayName: "Opus 5.5",
    description: "Most capable for complex work.",
    supportsEffort: true,
    supportedEffortLevels: ["low", "medium", "high", "xhigh", "max"],
    supportsAdaptiveThinking: true,
  },
  {
    value: "sonnet",
    displayName: "Sonnet 5.5",
    description: "Balanced speed and quality.",
    supportsEffort: true,
    supportedEffortLevels: ["low", "medium", "high"],
    supportsAdaptiveThinking: true,
  },
];

/** Gateway-style rows: a mix of families so an id fragment narrows to a few. */
function gatewayModels(count: number): Model[] {
  const families = ["haiku", "llama", "mistral", "qwen", "gemma", "deepseek", "phi"];
  return Array.from({ length: count }, (_, i) => {
    const family = families[i % families.length];
    const n = Math.floor(i / families.length) + 1;
    return {
      value: `gw/${family}-v${n}`,
      displayName: `Gateway ${family[0].toUpperCase()}${family.slice(1)} ${n}`,
      description: "Routed through the team LLM gateway.",
    };
  });
}

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-init-334ms", model: "opus" } },
  userText("u-1", "Which gateway model is cheapest for log triage?"),
  { type: "replay_done", hasMoreAbove: false },
];

async function mockBackend(page: Page, models: Model[]) {
  await mockChatBackend(page, FAKE_SESSION_ID, PRELUDE);
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/model`, async (route: Route) => {
    if (route.request().method() === "GET") {
      return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ models }) });
    }
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });
  for (const leaf of ["fast", "ultracode", "effort"]) {
    await page.route(`**/api/sessions/${FAKE_SESSION_ID}/${leaf}`, async (route: Route) =>
      route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) }),
    );
  }
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/advisor`, async (route: Route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ model: null }) }),
  );
}

async function openPicker(page: Page) {
  await page.goto("/");
  const trigger = page.getByTestId("model-picker-trigger");
  await expect(trigger).toContainText("opus", { timeout: 30_000 });
  await trigger.click();
  const panel = page.getByTestId("model-picker-panel");
  await expect(panel).toBeVisible();
  return { trigger, panel };
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a list of more than 25 models gets a search box matching names and ids", async ({ page }) => {
  await mockBackend(page, [...BASE, ...gatewayModels(28)]); // 30 models
  const { trigger, panel } = await openPicker(page);

  const rows = panel.getByTestId("model-picker-option");
  await expect(rows).toHaveCount(30);

  const search = panel.getByTestId("model-picker-search");
  await expect(search).toBeVisible();
  await expect(search).toHaveAttribute("placeholder", "Search models");
  await expect(search).toBeFocused();

  // Model-id fragment (with the gateway `/`): `gw/haiku-v1` .. `gw/haiku-v4`.
  await search.pressSequentially("gw/haiku");
  await expect(rows).toHaveCount(4);
  await expect(rows.first()).toHaveAttribute("data-model", "gw/haiku-v1");
  await expect(panel.locator('[data-testid="model-picker-option"][data-model="opus"]')).toHaveCount(0);
  // The current model's row is hidden, but its Effort row stays.
  await expect(panel.getByTestId("model-picker-effort").filter({ hasText: "Max" })).toBeVisible();

  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "model-search.png"), fullPage: false });

  // Display-name match, case-insensitive.
  await search.fill("SONNET");
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toHaveAttribute("data-model", "sonnet");

  // Nothing matches.
  await search.fill("mythos");
  await expect(rows).toHaveCount(0);
  await expect(panel.getByTestId("model-picker-no-match")).toHaveText("No models match.");

  // Escape from the search box still closes the picker; reopening starts clean.
  await search.press("Escape");
  await expect(panel).toBeHidden();
  await trigger.click();
  await expect(panel).toBeVisible();
  await expect(panel.getByTestId("model-picker-search")).toHaveValue("");
  await expect(rows).toHaveCount(30);
});

test("a list of 25 models or fewer shows no search box", async ({ page }) => {
  await mockBackend(page, [...BASE, ...gatewayModels(23)]); // 25 models
  const { panel } = await openPicker(page);

  await expect(panel.getByTestId("model-picker-option")).toHaveCount(25);
  await expect(panel.getByTestId("model-picker-search")).toHaveCount(0);
});
