/**
 * CC 2.1.345 — "Fixed an opusplan row from the modelPicker setting not
 * showing in /model".
 *
 * Claudius read `modelPicker` in its own `{mode, entries}` shape, while the
 * SDK's `Settings.modelPicker` is `{options: [{model, label?, ...}],
 * replaceBuiltInOptions?}`. A real `{options: [{model: "opusplan"}],
 * replaceBuiltInOptions: true}` therefore passed through
 * `applyModelPickerCuration` untouched: no opusplan row, and the built-in
 * lineup stayed. This spec seeds that setting into user settings, opens the
 * "+ New workspace" form's sessionless model picker (fed by the real,
 * unmocked `/api/models` — there's no live session in the e2e server), and
 * asserts the picker shows only the Default row and the "Opus Plan" row.
 * A second test checks a legacy `{mode, entries}` value still works and
 * that the Settings editor reads it. The last two check that a legacy
 * `{mode: "replace"}` with no entries stays a no-op, and that the editor
 * warns about a replace with no models and drops blank rows on save.
 *
 * Screenshot target: docs/cc-parity/2.1.346/model-picker-opusplan.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page } from "../helpers/test";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.346");
mkdirSync(SHOTS_DIR, { recursive: true });

type UserSettings = Record<string, unknown>;
type ModelsBody = { source?: string; models: Array<{ value: string; displayName: string }> };

async function readUserSettings(page: Page): Promise<UserSettings> {
  const res = await page.request.get("/api/settings?scope=user");
  const body = (await res.json()) as { settings: UserSettings };
  return body.settings;
}

async function writeModelPicker(page: Page, modelPicker: unknown): Promise<void> {
  const rest = { ...(await readUserSettings(page)) };
  delete rest.modelPicker;
  const settings = modelPicker === undefined ? rest : { ...rest, modelPicker };
  const res = await page.request.put("/api/settings/full", { data: { scope: "user", settings } });
  expect(res.ok()).toBe(true);
}

test.afterEach(async ({ page }) => {
  await writeModelPicker(page, undefined);
});

test.describe("modelPicker opusplan row (CC 2.1.345)", () => {
  // The form's picker opens downward from the Model field; give it room so
  // the screenshot shows the form chrome and the whole panel.
  test.use({ viewport: { width: 1280, height: 1000 } });

  test("an SDK-shape replace picker shows the Default row and the Opus Plan row", async ({ page }) => {
    await page.goto("/");
    await writeModelPicker(page, {
      options: [{ model: "opusplan", label: "Opus Plan" }],
      replaceBuiltInOptions: true,
    });

    const newWorkspaceBtn = page.locator('button[title="New workspace"]').first();
    await expect(newWorkspaceBtn).toBeVisible({ timeout: 30_000 });
    // The server-rendered button is visible before React hydrates, so a
    // click right after `toBeVisible` can land on a handler-less node under
    // load (seen in full-suite runs). Retry the click until the form mounts —
    // the same guard as app-functionality.spec.ts.
    const formNameLabel = page.getByText("Name", { exact: true });
    await expect(async () => {
      await newWorkspaceBtn.click();
      await expect(formNameLabel).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 30_000 });
    await page.getByRole("textbox", { name: "Name" }).fill("Opus Plan workspace");

    const modelsResponse = page.waitForResponse(
      (r) => new URL(r.url()).pathname === "/api/models" && r.request().method() === "GET",
    );
    const trigger = page.getByRole("button", { name: "Model", exact: true });
    await expect(trigger).toBeVisible();
    await trigger.click();

    const body = (await (await modelsResponse).json()) as ModelsBody;
    // Replace mode: only the Default row, then the curated option.
    expect(body.models.map((m) => m.value)).toEqual(["default", "opusplan"]);

    const panel = page.getByTestId("model-picker-panel");
    await expect(panel).toBeVisible();
    const opusplanRow = panel.locator('[data-testid="model-picker-option"][data-model="opusplan"]');
    await expect(opusplanRow).toBeVisible();
    await expect(opusplanRow).toContainText("Opus Plan");
    await expect(panel.locator('[data-testid="model-picker-option"][data-model="default"]')).toBeVisible();
    // The built-in lineup is hidden — replace actually replaced.
    await expect(panel.locator('[data-testid="model-picker-option"][data-model="sonnet"]')).toHaveCount(0);
    await expect(panel.locator('[data-testid="model-picker-option"][data-model="opus"]')).toHaveCount(0);

    await opusplanRow.hover();
    await page.waitForTimeout(200);
    await page.screenshot({ path: resolve(SHOTS_DIR, "model-picker-opusplan.png"), fullPage: false });

    // Picking it stores the alias verbatim as the workspace default.
    await opusplanRow.click();
    await expect(panel).toBeHidden();
    await expect(trigger).toContainText("opusplan");
  });

  test("a legacy {mode, entries} value still curates the list and loads into the editor", async ({ page }) => {
    await page.goto("/settings");
    await writeModelPicker(page, { mode: "replace", entries: [{ id: "opusplan", label: "Opus Plan" }] });

    const body = (await page.request.get("/api/models").then((r) => r.json())) as ModelsBody;
    expect(body.models.map((m) => [m.value, m.displayName])).toEqual([
      ["default", expect.any(String)],
      ["opusplan", "Opus Plan"],
    ]);

    await page.reload();
    await page.getByLabel("Search settings").fill("modelPicker");
    const field = page.getByTestId("catalog-field-modelPicker");
    await expect(field).toBeVisible({ timeout: 15_000 });
    await expect(field.getByTestId("model-picker-mode")).toHaveValue("replace");
    await expect(field.getByTestId("model-picker-entry-id")).toHaveValue("opusplan");
    await expect(field.getByTestId("model-picker-entry-label")).toHaveValue("Opus Plan");

    // The first edit migrates the value to the SDK shape.
    await field.getByTestId("model-picker-entry-label").fill("Opus Plan Mode");
    await page.getByRole("button", { name: /^Save$/ }).click();
    await expect
      .poll(async () => (await readUserSettings(page)).modelPicker, { timeout: 10_000 })
      .toEqual({ options: [{ model: "opusplan", label: "Opus Plan Mode" }], replaceBuiltInOptions: true });
  });

  test("a legacy {mode: \"replace\"} with no entries is a no-op, not Default-only", async ({ page }) => {
    await page.goto("/settings");
    await writeModelPicker(page, { mode: "replace" });

    const body = (await page.request.get("/api/models").then((r) => r.json())) as ModelsBody;
    // The built-in lineup is still there — more than just the Default row.
    expect(body.models.length).toBeGreaterThan(1);
    expect(body.models[0].value).toBe("default");

    await page.reload();
    await page.getByLabel("Search settings").fill("modelPicker");
    const field = page.getByTestId("catalog-field-modelPicker");
    await expect(field).toBeVisible({ timeout: 15_000 });
    await expect(field.getByTestId("model-picker-mode")).toHaveValue("append");
    await expect(field.getByTestId("model-picker-replace-empty-warning")).toHaveCount(0);
  });

  test("the editor warns when replace has no models, and drops blank rows on save", async ({ page }) => {
    await page.goto("/settings");
    await page.getByLabel("Search settings").fill("modelPicker");
    const field = page.getByTestId("catalog-field-modelPicker");
    await expect(field).toBeVisible({ timeout: 15_000 });
    const warning = field.getByTestId("model-picker-replace-empty-warning");

    await field.getByTestId("model-picker-mode").selectOption("replace");
    await expect(warning).toBeVisible();
    await expect(warning).toContainText("leaves only Default in /model");

    // A blank row doesn't count as a model.
    await field.getByTestId("model-picker-add-entry").click();
    await expect(warning).toBeVisible();
    await field.getByTestId("model-picker-add-entry").click();
    await field.getByTestId("model-picker-entry-id").first().fill("opusplan");
    await expect(warning).toHaveCount(0);

    // Back to append clears it too.
    await field.getByTestId("model-picker-mode").selectOption("append");
    await expect(warning).toHaveCount(0);
    await field.getByTestId("model-picker-mode").selectOption("replace");

    // The second (blank) row is dropped from what gets saved.
    await page.getByRole("button", { name: /^Save$/ }).click();
    await expect
      .poll(async () => (await readUserSettings(page)).modelPicker, { timeout: 10_000 })
      .toEqual({ options: [{ model: "opusplan" }], replaceBuiltInOptions: true });
  });
});
