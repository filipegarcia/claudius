/**
 * CC 2.1.354 parity — "Added a notice when you resume a conversation in a
 * terminal while it's still open in the desktop app or another terminal,
 * because the two can't see each other's work".
 *
 * Claudius's resume (`POST /api/sessions` with `resume`) now checks the Claude
 * Code session registry before it spawns and returns `openElsewhere` when a
 * live process has the conversation open (unit-tested in
 * tests/unit/cc-parity-2.1.354-open-elsewhere.test.ts). This spec feeds that
 * reply to the boot resume and checks the notice above the chat, in the full
 * chat chrome, and that it dismisses. The resume itself still goes ahead.
 *
 * Screenshot target: docs/cc-parity/2.1.355/open-elsewhere-notice.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.355");
mkdirSync(SHOTS_DIR, { recursive: true });

const SID = "aaaaaaaa-bbbb-cccc-dddd-00000354e001";

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("resuming a conversation still open in a terminal shows a dismissible notice", async ({ page }) => {
  await mockChatBackend(page, SID, [
    { type: "ready", sessionId: SID },
    initEvent("sys-init-354oe"),
    userText("u-354oe-1", "Refactor the billing webhook handler"),
    assistantText("a-354oe-1", "I split the handler into parse, verify and dispatch steps; tests pass."),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  const resumes: Array<Record<string, unknown>> = [];
  // Registered after mockChatBackend, so it wins for the session POST.
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "POST") return route.fallback();
    const body = route.request().postDataJSON() as Record<string, unknown>;
    resumes.push(body);
    // Like the server: only a resume is checked against the registry.
    const openElsewhere =
      body.resume === SID ? { pid: 48213, name: "billing webhook refactor", entrypoint: "cli" } : undefined;
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ id: SID, ...(openElsewhere ? { openElsewhere } : {}) }),
    });
  });
  await page.route(`**/api/sessions/${SID}/prompt-draft`, (route: Route) =>
    route.request().method() === "GET"
      ? route.fulfill({ json: { text: "", images: [] } })
      : route.fulfill({ json: { ok: true } }),
  );

  await page.goto(`/?session=${SID}`);

  const notice = page.getByTestId("open-elsewhere-notice");
  await expect(notice).toBeVisible({ timeout: 15_000 });
  await expect(notice).toContainText("This conversation (billing webhook refactor) is still open in a terminal.");
  await expect(notice).toContainText("Claude in each copy won't see the other's turns");
  await expect(notice).toHaveAttribute("title", "Open in process 48213");
  // The resume went ahead: the transcript is on screen.
  await expect(page.getByText("I split the handler into parse, verify and dispatch steps")).toBeVisible();
  expect(resumes.some((b) => b.resume === SID)).toBe(true);

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "open-elsewhere-notice.png"), fullPage: false });

  await page.getByTestId("open-elsewhere-dismiss").click();
  await expect(notice).toHaveCount(0);
});
