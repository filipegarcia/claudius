/**
 * CC 2.1.339 parity — "Improved Claude's multiple-choice questions: type on
 * any option to answer in your own words, and Esc moves what you typed to
 * the prompt".
 *
 * Typing a printable key while an option row of the question card has focus
 * used to do nothing. It now opens "Other" with that character and the rest
 * of the typing follows in the field. Space still picks the row. The "Esc"
 * half keeps its browser form from 2.1.337: Escape leaves Other and keeps
 * the draft in the card (moving it to the composer would decline the
 * question).
 *
 * Screenshot target: docs/cc-parity/2.1.341/ask-type-on-option.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.341");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-00002339ask1";

type SdkEvent = Record<string, unknown>;

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-init-339ask", model: "claude-sonnet-4-6" } },
  { type: "replay_done", hasMoreAbove: false },
  {
    type: "sdk",
    at: 1_774_000_000_000,
    message: {
      type: "user",
      uuid: "user-ask-1",
      parent_tool_use_id: null,
      isSynthetic: false,
      message: { role: "user", content: [{ type: "text", text: "Cut the 0.4 release." }] },
    },
  },
  {
    type: "sdk",
    at: 1_774_000_001_000,
    message: {
      type: "assistant",
      uuid: "assistant-ask-1",
      parent_tool_use_id: null,
      message: {
        id: "msg_ask_1",
        model: "claude-sonnet-4-6",
        content: [{ type: "text", text: "Before I start, one question about how you ship releases." }],
        usage: { input_tokens: 40, output_tokens: 20 },
      },
    },
  },
  {
    type: "ask_user_question",
    requestId: "req-339-ask",
    toolUseId: "toolu_339_ask",
    questions: [
      {
        question: "How should I publish the release?",
        header: "Release",
        multiSelect: false,
        options: [
          { label: "GitHub release", description: "Draft a GitHub release with generated notes." },
          { label: "npm publish", description: "Bump the version and publish to npm." },
        ],
      },
    ],
  },
];

async function mockChatBackend(page: Page): Promise<void> {
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "POST") return route.fallback();
    return route.fulfill({ json: { id: FAKE_SESSION_ID } });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/stream*`, async (route: Route) =>
    route.fulfill({
      status: 200,
      headers: { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" },
      body: EVENTS.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""),
    }),
  );
  await page.route("**/api/sessions/open-tabs*", (route: Route) =>
    route.fulfill({ json: { activeId: null, tabs: [] } }),
  );
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/pending-prompts`, (route: Route) =>
    route.fulfill({ json: { asks: [], permissions: [] } }),
  );
  await page.route("**/api/limits*", (route: Route) =>
    route.fulfill({ json: { limits: { sessionUsd: 0, projectDailyUsd: 0 } } }),
  );
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page);
});

const OTHER = '[data-testid="ask-other-input"]:visible, [data-testid="ask-other-input-inline"]:visible';

test("typing on a focused option answers in your own words via Other", async ({ page }) => {
  await page.goto("/");
  const card = page.getByTestId("ask-user-question");
  await expect(card).toBeVisible({ timeout: 15_000 });

  const option = page.getByTestId("ask-option-1");
  await option.focus();
  await expect(option).toBeFocused();

  await page.keyboard.type("Tag it, then publish from CI");

  const other = card.locator(OTHER);
  await expect(other).toHaveCount(1);
  await expect(other).toBeFocused();
  // Every character landed, in order (the first one opened Other).
  await expect(other).toHaveValue("Tag it, then publish from CI");

  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "ask-type-on-option.png"), fullPage: false });
});

test("Space on a focused option still picks it instead of opening Other", async ({ page }) => {
  await page.goto("/");
  const card = page.getByTestId("ask-user-question");
  await expect(card).toBeVisible({ timeout: 15_000 });

  const option = page.getByTestId("ask-option-0");
  await option.focus();
  await page.keyboard.press("Space");
  await expect(card.locator(OTHER)).toHaveCount(0);
  await expect(option).toBeFocused();
});

test("a digit, or typing after a mouse click on a row, doesn't open Other", async ({ page }) => {
  await page.goto("/");
  const card = page.getByTestId("ask-user-question");
  await expect(card).toBeVisible({ timeout: 15_000 });

  // Digits are the rows' pick shortcuts (the number badges), never answer text.
  const option = page.getByTestId("ask-option-1");
  await option.focus();
  await page.keyboard.press("3");
  await expect(card.locator(OTHER)).toHaveCount(0);

  // A row focused by a mouse click: typing meant for the composer next to the
  // inline card must not replace the pick.
  const first = page.getByTestId("ask-option-0");
  await first.click();
  await page.keyboard.type("hello");
  await expect(card.locator(OTHER)).toHaveCount(0);
});
