/**
 * CC 2.1.347 parity — "Added a prompt to allow an action that auto mode
 * blocked, shown when Claude stops without it".
 *
 * The SDK raises it as an ordinary permission request carrying
 * `nonBlocking: true`: Claude isn't waiting on the answer, so the host can
 * leave its message box in place. Claudius used to show every permission
 * request as a full-screen modal over the composer. A non-blocking one now
 * docks above the composer (no backdrop, composer still usable) with Allow
 * once / Allow for this session / Dismiss; the server sends the user's next
 * message instead of queueing it behind the card, and that turn reads
 * "running" (unit-tested in
 * tests/unit/cc-parity-2.1.347-nonblocking-permission.test.ts). Here a
 * message sent while the card is up reaches POST /input and the card stays.
 *
 * The stream and the permission POST are mocked — nothing runs.
 *
 * Screenshot target: docs/cc-parity/2.1.347/nonblocking-permission.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SCREENSHOT_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.347");
mkdirSync(SCREENSHOT_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000002347a01";

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  initEvent("sys-347-nb"),
  userText("u-347-nb", "Ship the release branch."),
  assistantText(
    "a-347-nb",
    "I bumped the version and committed it. Auto mode blocked the push to origin, so I stopped there — the release commit is ready locally.",
  ),
  { type: "replay_done", hasMoreAbove: false },
  {
    type: "permission_request",
    requestId: "req-347-nb",
    toolName: "Bash",
    toolUseId: "tu-347-nb",
    input: { command: "git push origin release/2.4.0", description: "Push the release branch" },
    title: "Claude wants to run git push origin release/2.4.0",
    suggestedRules: [{ toolName: "Bash", ruleContent: "git push:*" }],
    nonBlocking: true,
  },
  // What a real idle session with only this ask pending broadcasts, so the
  // header reads "Needs input", not "Idle", next to the Activity panel.
  { type: "turn_status", status: "needs_input" },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, FAKE_SESSION_ID, EVENTS);
});

test("an action auto mode blocked docks above the composer instead of covering it", async ({ page }) => {
  const posts: Array<Record<string, unknown>> = [];
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/permission`, async (route: Route) => {
    posts.push(route.request().postDataJSON() as Record<string, unknown>);
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });
  const inputs: Array<Record<string, unknown>> = [];
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/input`, async (route: Route) => {
    inputs.push(route.request().postDataJSON() as Record<string, unknown>);
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });

  await page.goto("/");
  const card = page.getByTestId("permission-nonblocking");
  await expect(card).toBeVisible({ timeout: 15_000 });
  await expect(card).toContainText("Auto mode blocked this, so Claude finished without it. Allow it now?");
  await expect(card.getByTestId("permission-nonblocking-command")).toHaveText("git push origin release/2.4.0");

  // Not a modal: no backdrop, no centered permission card.
  await expect(page.locator("[data-permission-modal]")).toHaveCount(0);
  await expect(page.getByTestId("permission-card")).toHaveCount(0);

  // Three choices, all enabled; "Allow for this session" names the narrow rule.
  const allowOnce = page.getByTestId("permission-nonblocking-allow-once");
  const always = page.getByTestId("permission-nonblocking-always");
  const dismiss = page.getByTestId("permission-nonblocking-dismiss");
  await expect(allowOnce).toBeEnabled();
  await expect(always).toBeEnabled();
  await expect(always).toContainText("Allow for this session");
  await expect(always).toContainText("Bash(git push:*)");
  await expect(dismiss).toBeEnabled();

  // The composer stays usable under it: an Escape there doesn't dismiss it.
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled();
  await composer.click();
  await composer.pressSequentially("also tag the release");
  await expect(composer).toHaveValue("also tag the release");
  await page.keyboard.press("Escape");
  await expect(card).toBeVisible();
  expect(posts).toHaveLength(0);

  // The card sits directly above the composer.
  const [cardBox, composerBox] = await Promise.all([card.boundingBox(), composer.boundingBox()]);
  expect(cardBox!.y + cardBox!.height).toBeLessThanOrEqual(composerBox!.y);

  // The Activity panel doesn't claim Claude is waiting on it.
  await expect(page.getByTestId("permission-pending-nonblocking")).toContainText("Auto mode blocked an action");
  await expect(page.getByText("Waiting on your approval")).toHaveCount(0);

  await page.screenshot({ path: resolve(SCREENSHOT_DIR, "nonblocking-permission.png"), fullPage: false });

  // Sending while the card is up goes out (the server sends rather than
  // queues it) and leaves the card in place.
  await composer.press("Enter");
  await expect.poll(() => inputs.length).toBe(1);
  expect(inputs[0]).toMatchObject({ text: "also tag the release" });
  await expect(composer).toHaveValue("");
  await expect(card).toBeVisible();
  expect(posts).toHaveLength(0);

  await allowOnce.click();
  await expect(card).toHaveCount(0);
  await expect.poll(() => posts.length).toBe(1);
  expect(posts[0]).toMatchObject({ requestId: "req-347-nb", decision: { kind: "allow_once" } });
});
