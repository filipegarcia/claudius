/**
 * U22l3 — the composer takes the focus back when the last prompt card in
 * front of it closes.
 *
 * "Allow once" is a plain `<button>`: a mouse press focuses it, and it
 * unmounts with the card, so Chromium dropped the focus to `body` and the
 * next prompt needed a click in the box first. Now, once no prompt card
 * (permission, ask, plan, elicitation) is pending and the focus was left
 * nowhere, PromptInput focuses its textarea a frame later. A queued second
 * card keeps the box from taking it until that one is answered too.
 *
 * The stream and the permission POST are mocked — nothing runs.
 */

import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, sseBody, userText, type SdkEvent } from "./helpers/mock-chat";

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-0000022l3a01";

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  initEvent("sys-u22l3"),
  userText("u-u22l3", "Clean the build and run the tests."),
  assistantText("a-u22l3", "I'll clear the build folder first, then run the suite."),
  { type: "replay_done", hasMoreAbove: false },
];

function permission(requestId: string, command: string): SdkEvent {
  return {
    type: "permission_request",
    requestId,
    toolName: "Bash",
    toolUseId: `tu-${requestId}`,
    input: { command },
    title: `Claude wants to run ${command}`,
  };
}

/**
 * The chat backend with `prompts` on the stream's first connection only: the
 * mocked stream ends, EventSource reconnects, and a real server doesn't
 * replay an answered prompt.
 */
async function mockBackend(page: Page, prompts: SdkEvent[]) {
  await mockChatBackend(page, FAKE_SESSION_ID, PRELUDE);
  let connections = 0;
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/stream*`, async (route: Route) => {
    connections += 1;
    const events = connections === 1 ? [...PRELUDE, ...prompts] : PRELUDE;
    return route.fulfill({
      status: 200,
      headers: { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" },
      body: sseBody([...events, { type: "ready", sessionId: FAKE_SESSION_ID }]),
    });
  });
  const answered: string[] = [];
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/permission`, async (route: Route) => {
    if (route.request().method() !== "POST") return route.fallback();
    answered.push((route.request().postDataJSON() as { requestId: string }).requestId);
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });
  return answered;
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("answering a permission card with the mouse leaves the focus in the composer", async ({ page }) => {
  const answered = await mockBackend(page, [permission("req-u22l3-a", "rm -rf build")]);
  await page.goto("/");

  const modal = page.locator("[data-permission-modal]");
  await expect(modal).toBeVisible({ timeout: 15_000 });
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled();
  // Start from nowhere, whatever the page's own focus effects did on load.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());

  await page.getByRole("button", { name: "Allow once" }).click();
  await expect(modal).toHaveCount(0);
  await expect.poll(() => answered).toEqual(["req-u22l3-a"]);

  // The next prompt goes straight into the box: no click first.
  await expect(composer).toBeFocused();
  await page.keyboard.type("now run the tests");
  await expect(composer).toHaveValue("now run the tests");
});

test("the composer waits for the last queued card", async ({ page }) => {
  const answered = await mockBackend(page, [
    permission("req-u22l3-b", "rm -rf build"),
    permission("req-u22l3-c", "npm test"),
  ]);
  await page.goto("/");

  const modal = page.locator("[data-permission-modal]");
  await expect(modal).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("permission-queue-count")).toHaveText("1 of 2");
  const composer = page.getByTestId("prompt-input");
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());

  // The first answer brings up the second card: the box stays out of it.
  await page.getByRole("button", { name: "Allow once" }).click();
  await expect(modal).toContainText("npm test");
  await page.waitForTimeout(200);
  await expect(composer).not.toBeFocused();

  // The last one closes: the box takes the focus.
  await page.getByRole("button", { name: "Allow once" }).click();
  await expect(modal).toHaveCount(0);
  await expect(composer).toBeFocused();
  expect(answered).toEqual(["req-u22l3-b", "req-u22l3-c"]);
});
