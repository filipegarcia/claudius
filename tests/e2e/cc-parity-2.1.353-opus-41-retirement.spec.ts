/**
 * CC 2.1.353 parity — "Added retirement warnings for Claude Opus 4.1, which
 * retires on Bedrock on January 8, 2027 and was retired on Vertex on
 * September 14, 2026; use `/model` to switch".
 *
 * A session on a Bedrock Opus 4.1 id turns the StatusLine model label into
 * the amber "deprecated" chip, naming the provider and the date. A
 * first-party id for the same model stays a plain label.
 *
 * Screenshot target: docs/cc-parity/2.1.353/opus-41-retirement.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.353");
mkdirSync(SHOTS_DIR, { recursive: true });

const BEDROCK_SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002353r01";
const FIRST_PARTY_SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002353r02";
const BEDROCK_OPUS_41 = "us.anthropic.claude-opus-4-1-20250805-v1:0";

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("Bedrock Opus 4.1 shows a retirement chip on the StatusLine", async ({ page }) => {
  await mockChatBackend(page, BEDROCK_SESSION, [
    { type: "ready", sessionId: BEDROCK_SESSION },
    initEvent("sys-init-2353r"),
    { type: "model_changed", model: BEDROCK_OPUS_41 },
    { type: "replay_done", hasMoreAbove: false },
  ]);

  await page.goto("/");
  await expect(page.getByTestId("prompt-input")).toBeVisible({ timeout: 15_000 });

  const chip = page.getByTestId("status-line-model-deprecated");
  await expect(chip).toBeVisible({ timeout: 5_000 });
  await expect(chip).toHaveAttribute("data-model", BEDROCK_OPUS_41);
  await expect(chip).toHaveAttribute("data-provider", "Bedrock");
  await expect(chip).toHaveAttribute("data-retired", "false");
  await expect(chip).toHaveAttribute(
    "title",
    "Claude Opus 4.1 retires on Bedrock on January 8th, 2027. Use /model to switch to a current model.",
  );

  // Hover so the native tooltip target is obvious in the shot's context.
  await chip.hover();
  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "opus-41-retirement.png"), fullPage: false });
});

test("first-party Opus 4.1 stays a plain model label", async ({ page }) => {
  await mockChatBackend(page, FIRST_PARTY_SESSION, [
    { type: "ready", sessionId: FIRST_PARTY_SESSION },
    initEvent("sys-init-2353r2"),
    { type: "model_changed", model: "claude-opus-4-1-20250805" },
    { type: "replay_done", hasMoreAbove: false },
  ]);

  await page.goto("/");
  await expect(page.getByTestId("prompt-input")).toBeVisible({ timeout: 15_000 });
  // The plain label (raw id in its title) is rendered instead of the chip.
  const label = page.locator('span[title="claude-opus-4-1-20250805"]').first();
  await expect(label).toBeAttached({ timeout: 5_000 });
  await expect(label).toHaveText("Opus 4.1");
  await expect(page.getByTestId("status-line-model-deprecated")).toHaveCount(0);
});
