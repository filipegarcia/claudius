/**
 * CC 2.1.334 parity —
 *   "[VSCode] Fixed 'Edit prompt and retry' on a paused response replacing
 *    the text in the message box."
 *
 * Claudius's refusal pill "Edit & retry" (`components/chat/SystemPill.tsx`)
 * dropped the refused prompt into the composer in replace mode, so a draft
 * the user was already typing vanished from view. Now the draft stays and the
 * refused prompt is appended below it; an empty composer is filled as before
 * (covered by cc-parity-2.1.300-recall-no-picker.spec.ts).
 *
 * Screenshot target: docs/cc-parity/2.1.334/edit-retry-keeps-draft.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.334");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-00000334er01";
// Ends in an @-token so the test also proves no file menu opens over the
// appended prompt (CC 2.1.300's recalled-prompt rule still holds).
const REFUSED_PROMPT = "explain what this file exports: @lib/foo.ts";
const DRAFT = "my draft";

type SdkEvent = Record<string, unknown>;

function sseBody(events: SdkEvent[]): string {
  return events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("");
}

async function mockChatBackend(page: Page, events: SdkEvent[]): Promise<{ inputs: string[] }> {
  const inputs: string[] = [];
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "POST") return route.fallback();
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ id: FAKE_SESSION_ID }),
    });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/stream*`, async (route: Route) => {
    return route.fulfill({
      status: 200,
      headers: { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" },
      body: sseBody(events),
    });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/input`, async (route: Route) => {
    const body = route.request().postDataJSON() as { text?: string };
    inputs.push(body?.text ?? "");
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });
  await page.route("**/api/fs/list**", async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        entries: [
          { relPath: "lib/foo-bar.ts", absPath: "/repo/lib/foo-bar.ts", type: "file" },
          { relPath: "lib/foo.ts", absPath: "/repo/lib/foo.ts", type: "file" },
        ],
      }),
    });
  });
  await page.route("**/api/sessions/open-tabs*", async (route: Route) => {
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ activeId: null, tabs: [] }) });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/pending-prompts`, async (route: Route) => {
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ asks: [], permissions: [] }) });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/prompt-draft`, async (route: Route) => {
    if (route.request().method() === "GET") {
      return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ text: "", images: [] }) });
    }
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });
  await page.route("**/api/limits*", async (route: Route) => {
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ limits: { sessionUsd: 0, projectDailyUsd: 0 } }) });
  });
  return { inputs };
}

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-init-334er", model: "claude-sonnet-4-6" } },
  {
    type: "sdk",
    message: {
      type: "user",
      uuid: "u-refused",
      message: { role: "user", content: [{ type: "text", text: REFUSED_PROMPT }] },
    },
  },
  {
    type: "sdk",
    message: {
      type: "system",
      subtype: "model_refusal_no_fallback",
      uuid: "sys-refusal-334er",
      content: "The model declined this request.",
      api_refusal_explanation: null,
      refused_user_message_uuid: "u-refused",
    },
  },
  { type: "replay_done", hasMoreAbove: false },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("Edit & retry keeps the draft in the composer and appends the refused prompt", async ({ page }) => {
  const { inputs } = await mockChatBackend(page, EVENTS);
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  const retry = page.getByTestId("model-refusal-edit-retry");
  await expect(retry).toBeVisible();

  await composer.fill(DRAFT);
  await expect(composer).toHaveValue(DRAFT);

  await retry.click();
  // The draft is still there, with the refused prompt on the line below.
  await expect(composer).toHaveValue(`${DRAFT}\n${REFUSED_PROMPT}`);
  // No file menu over the appended prompt.
  await page.waitForTimeout(400);
  await expect(page.getByTestId("picker-selected-pointer")).toHaveCount(0);

  await page.waitForTimeout(100);
  await page.screenshot({ path: resolve(SHOTS_DIR, "edit-retry-keeps-draft.png"), fullPage: false });

  await composer.focus();
  await composer.press("End");
  await composer.press("Enter");
  await expect.poll(() => inputs.length).toBeGreaterThan(0);
  expect(inputs[0]).toBe(`${DRAFT}\n${REFUSED_PROMPT}`);
});
