/**
 * CC 2.1.337 parity — "[VSCode] Fixed screen readers missing a waiting prompt
 * when you return to its session".
 *
 * The permission card doesn't take focus (an Enter meant for the composer
 * must not approve it unseen), and the chat's polite live region only ever
 * said "Message queued.". Now it reads out the prompt the session is waiting
 * on — when the prompt arrives, when you come back to the browser tab, and
 * when you come back to the session.
 * The announcer is screen-reader-only (`sr-only`), so there is nothing new to
 * see and no screenshot.
 */

import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002337d01";

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: SESSION },
  initEvent("sys-2337d"),
  { type: "replay_done", hasMoreAbove: false },
  userText("u-2337d", "Run the migration against staging."),
  assistantText("a-2337d", "I'll run it now."),
  {
    type: "permission_request",
    requestId: "req-2337-perm",
    toolName: "Bash",
    toolUseId: "tu-2337-perm",
    input: { command: "bun run db:migrate --env staging" },
    title: "Claude wants to run bun run db:migrate --env staging",
  },
];

test("a waiting permission prompt is announced, and again on return", async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, EVENTS, { activeId: SESSION });
  await page.goto("/");

  const announcer = page.getByTestId("chat-live-announcer");
  await expect(page.getByTestId("permission-card")).toBeVisible({ timeout: 15_000 });
  await expect(announcer).toHaveText("Claude is waiting for your permission to use Bash.", { timeout: 5_000 });

  // The announcement clears after a few seconds; coming back to the browser
  // tab reads it again.
  await expect(announcer).toHaveText("", { timeout: 10_000 });
  await page.evaluate(() => {
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect(announcer).toHaveText("Claude is waiting for your permission to use Bash.", { timeout: 5_000 });

  // Leave for another screen and come back to the session.
  await page.goto("/settings");
  await expect(page).toHaveURL(/\/settings/);
  await page.goto("/");
  await expect(page.getByTestId("permission-card")).toBeVisible({ timeout: 15_000 });
  await expect(announcer).toHaveText("Claude is waiting for your permission to use Bash.", { timeout: 5_000 });
});
