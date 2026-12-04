/**
 * CC 2.1.337 parity — "[VSCode] Fixed Escape doing nothing in a question's
 * 'Other' field".
 *
 * The live question renders inline under the transcript, where there is no
 * window key listener (a global Escape would decline the question
 * mid-sentence). So Escape in the Other field did nothing. It now leaves the
 * field for the Other row and keeps the typed answer, and the question stays
 * open.
 *
 * Screenshot target: docs/cc-parity/2.1.337/ask-other-escape.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.337");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002337e01";
const TYPED = "Ship it as a canary to 5% of users first";

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: SESSION },
  initEvent("sys-2337e"),
  { type: "replay_done", hasMoreAbove: false },
  userText("u-2337e", "Roll out the new checkout flow."),
  assistantText("a-2337e", "Before I flip the flag, one question about the rollout."),
  {
    type: "ask_user_question",
    requestId: "req-2337-ask",
    toolUseId: "toolu_2337_ask",
    questions: [
      {
        question: "How should the new checkout roll out?",
        header: "Rollout",
        multiSelect: false,
        options: [
          { label: "Everyone at once", description: "Flip the flag for all users." },
          { label: "Staff only", description: "Enable for employees, then widen." },
        ],
      },
    ],
  },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, EVENTS);
});

test("Escape in the Other field leaves it, keeps the text and the question", async ({ page }) => {
  const answered: unknown[] = [];
  await page.route(`**/api/sessions/${SESSION}/ask*`, async (route: Route) => {
    answered.push(route.request().postDataJSON());
    return route.fulfill({ json: { ok: true } });
  });

  await page.goto("/");
  const card = page.getByTestId("ask-user-question");
  await expect(card).toBeVisible({ timeout: 15_000 });

  await card.getByTestId("ask-option-other").click();
  // The answer box sits in the right pane on wide screens, under the row on
  // narrow ones.
  const other = card.locator('[data-testid="ask-other-input"]:visible, [data-testid="ask-other-input-inline"]:visible');
  await expect(other).toBeFocused();
  await other.pressSequentially(TYPED);

  await page.keyboard.press("Escape");
  await expect(card.getByTestId("ask-option-other")).toBeFocused();
  await expect(other).toHaveValue(TYPED);
  await expect(card).toBeVisible();
  expect(answered).toHaveLength(0);

  await page.screenshot({ path: resolve(SHOTS_DIR, "ask-other-escape.png") });

  // Enter on the focused Other row goes back into the field — it doesn't
  // toggle Other off and throw the draft away.
  await page.keyboard.press("Enter");
  await expect(other).toBeFocused();
  await expect(other).toHaveValue(TYPED);
});

test("on a narrow window the under-the-row answer box behaves the same", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 800 });
  await page.goto("/");
  const card = page.getByTestId("ask-user-question");
  await expect(card).toBeVisible({ timeout: 15_000 });

  await card.getByTestId("ask-option-other").click();
  const inlineField = card.getByTestId("ask-other-input-inline");
  await inlineField.click();
  await inlineField.pressSequentially(TYPED);
  await page.keyboard.press("Escape");
  await expect(card.getByTestId("ask-option-other")).toBeFocused();
  await expect(inlineField).toHaveValue(TYPED);
});
