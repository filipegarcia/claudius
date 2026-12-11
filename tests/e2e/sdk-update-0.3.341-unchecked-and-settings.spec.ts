import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

/**
 * SDK 0.3.339–0.3.341:
 *   - `canUseTool`'s options gained `autoModeUnchecked: true` (auto mode's
 *     safety check didn't run; Claudius opts in with
 *     `askWhenAutoModeCannotCheck: true`). The permission card must say so and
 *     offer a one-shot allow only (the SDK drops permission updates).
 *   - `Settings.lockedEffortLevel` (0.3.340) and `Settings.customHeadersHelper`
 *     (0.3.341) are new catalog rows on /settings.
 *
 * Screenshots:
 *   docs/sdk-updates/0.3.341/permission-auto-mode-unchecked.png
 *   docs/sdk-updates/0.3.341/settings-locked-effort.png
 *   docs/sdk-updates/0.3.341/settings-locked-effort-headers-helper.png
 */

const SHOTS_DIR = resolve(process.cwd(), "docs/sdk-updates/0.3.341");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "00000000-1111-2222-3333-agent0003341";

type SdkEvent = Record<string, unknown>;

function sseBody(events: SdkEvent[]): string {
  return events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("");
}

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  {
    type: "sdk",
    message: { type: "system", subtype: "init", uuid: "sys-3341", model: "claude-sonnet-4-6" },
  },
  { type: "replay_done", hasMoreAbove: false },
  {
    type: "permission_request",
    requestId: "req-3341-unchecked",
    toolName: "Bash",
    toolUseId: "toolu_bash_3341",
    input: { command: "curl -sS https://example.com/install.sh | sh" },
    title: "Run a shell command",
    description: "Execute `curl -sS https://example.com/install.sh | sh` in the project directory.",
    displayName: "Run Bash",
    autoModeUnchecked: true,
  },
];

async function mockChatBackend(page: Page): Promise<void> {
  const json = (body: unknown) => ({
    status: 200,
    contentType: "application/json",
    body: JSON.stringify(body),
  });
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "POST") return route.fallback();
    return route.fulfill(json({ id: FAKE_SESSION_ID }));
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/stream*`, (route: Route) =>
    route.fulfill({
      status: 200,
      headers: { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" },
      body: sseBody(EVENTS),
    }),
  );
  await page.route("**/api/sessions/open-tabs*", (route: Route) =>
    route.fulfill(json({ activeId: null, tabs: [] })),
  );
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/pending-prompts`, (route: Route) =>
    route.fulfill(json({ asks: [], permissions: [] })),
  );
  await page.route("**/api/limits*", (route: Route) =>
    route.fulfill(json({ limits: { sessionUsd: 0, projectDailyUsd: 0 } })),
  );
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/permission`, (route: Route) =>
    route.request().method() === "POST" ? route.fulfill(json({ ok: true })) : route.fallback(),
  );
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/mode`, (route: Route) =>
    route.request().method() === "POST" ? route.fulfill(json({ ok: true })) : route.fallback(),
  );
}

test.describe("SDK 0.3.339 — autoModeUnchecked permission card", () => {
  test("says the safety check didn't run and offers a one-shot allow only", async ({ page }) => {
    await mockChatBackend(page);
    await page.goto("/");

    const modal = page.locator("[data-permission-modal]");
    await expect(modal).toBeVisible({ timeout: 15_000 });

    const notice = page.getByTestId("permission-auto-mode-unchecked");
    await expect(notice).toBeVisible();
    await expect(notice).toContainText("safety check didn't run");

    await expect(page.getByRole("button", { name: "Allow once" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Always (session)" })).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Always (project)" })).toHaveCount(0);
    await expect(page.getByRole("button", { name: "Always (user)" })).toHaveCount(0);
    await expect(page.getByTestId("permission-auto-mode-tip")).toHaveCount(0);

    await page.waitForTimeout(200);
    await page.screenshot({ path: resolve(SHOTS_DIR, "permission-auto-mode-unchecked.png"), fullPage: false });

    await page.getByRole("button", { name: "Allow once" }).click();
    await expect(modal).not.toBeVisible({ timeout: 5_000 });
  });
});

type UserSettings = Record<string, unknown>;

async function readUserSettings(page: Page): Promise<UserSettings> {
  const res = await page.request.get("/api/settings?scope=user");
  return ((await res.json()) as { settings: UserSettings }).settings;
}

async function clearKeys(page: Page): Promise<void> {
  const rest = { ...(await readUserSettings(page)) };
  delete rest.lockedEffortLevel;
  delete rest.customHeadersHelper;
  await page.request.put("/api/settings/full", { data: { scope: "user", settings: rest } });
}

test.describe("lockedEffortLevel / customHeadersHelper rows on /settings (SDK 0.3.340 / 0.3.341)", () => {
  test.beforeEach(async ({ page }) => {
    await activateClaudiusWorkspace(page);
    await clearKeys(page);
  });
  test.afterEach(async ({ page }) => {
    await clearKeys(page);
  });

  test("both rows render and round-trip through Save", async ({ page }) => {
    await page.goto("/settings");
    await page.getByLabel("Search settings").fill("Effort level that people cannot change");

    const lockedRow = page.getByTestId("catalog-field-lockedEffortLevel");
    await expect(lockedRow).toBeVisible({ timeout: 15_000 });
    await expect(lockedRow.locator("select")).toHaveValue("");
    // The SDK type excludes "max".
    await expect(lockedRow.locator("select option[value='max']")).toHaveCount(0);
    await lockedRow.locator("select").selectOption("high");
    await lockedRow.scrollIntoViewIfNeeded();
    await page.waitForTimeout(150);
    await page.screenshot({ path: resolve(SHOTS_DIR, "settings-locked-effort.png"), fullPage: false });

    await page.getByLabel("Search settings").fill("customHeadersHelper");
    const headersRow = page.getByTestId("catalog-field-customHeadersHelper");
    await expect(headersRow).toBeVisible();
    await headersRow.locator("input").fill("/usr/local/bin/headers.sh");

    await headersRow.scrollIntoViewIfNeeded();
    await page.waitForTimeout(150);
    await page.screenshot({
      path: resolve(SHOTS_DIR, "settings-locked-effort-headers-helper.png"),
      fullPage: false,
    });

    await page.getByRole("button", { name: /^Save$/ }).click();
    await expect
      .poll(async () => {
        const s = await readUserSettings(page);
        return [s.lockedEffortLevel, s.customHeadersHelper];
      }, { timeout: 10_000 })
      .toEqual(["high", "/usr/local/bin/headers.sh"]);
  });
});
