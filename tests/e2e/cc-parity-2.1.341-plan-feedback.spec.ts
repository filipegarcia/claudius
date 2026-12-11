/**
 * CC 2.1.341 parity — "Improved plan approval: if you start typing while
 * \"Yes\" is selected, your words now go to Claude as feedback".
 *
 * Claudius's plan approval card had Accept / Edit / Reject and no way to
 * tell Claude what to change, although the reject decision already carries
 * a `message` that `Session.resolvePlan` hands Claude as the deny reason.
 * The card now has a "Tell Claude what to change" field. With text in it,
 * Reject becomes "Send feedback & keep planning" and posts the text. Typing
 * while an Accept button has focus starts the feedback instead of being
 * lost; it never accepts or rejects by itself.
 *
 * Screenshot target: docs/cc-parity/2.1.341/plan-feedback.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend, type SdkEvent } from "./helpers/mock-chat";

const SCREENSHOT_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.341");
mkdirSync(SCREENSHOT_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000002341b01";

const INIT = initEvent("sys-341-plan") as { type: string; message: Record<string, unknown> };
const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  { ...INIT, message: { ...INIT.message, cwd: "/tmp/claudius-e2e-341-plan" } },
  { type: "replay_done", hasMoreAbove: false },
  {
    type: "plan_approval_request",
    requestId: "req-341-plan",
    toolUseId: "toolu_341_plan",
    plan: [
      "## Plan: rename `fetchUser` to `loadUser`",
      "",
      "1. Rename the function in `lib/users.ts`.",
      "2. Update the 14 call sites.",
      "3. Remove the old name.",
    ].join("\n"),
  },
];

async function capturePlanDecisions(page: Page): Promise<unknown[]> {
  const posted: unknown[] = [];
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/plan`, async (route: Route) => {
    posted.push(route.request().postDataJSON());
    return route.fulfill({ status: 200, json: { ok: true } });
  });
  return posted;
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, FAKE_SESSION_ID, EVENTS);
  await page.route("**/api/limits*", (route: Route) =>
    route.fulfill({ status: 200, json: { limits: { sessionUsd: 0, projectDailyUsd: 0 }, overrides: {} } }),
  );
  await page.route(
    (url) => url.pathname === "/api/settings" && url.searchParams.get("scope") === "user",
    async (route: Route) => {
      if (route.request().method() !== "GET") return route.fallback();
      return route.fulfill({ status: 200, json: { settings: {} } });
    },
  );
});

test("typing on the focused Accept button starts feedback, and Send posts it as the reject message", async ({ page }) => {
  const posted = await capturePlanDecisions(page);
  await page.goto("/");

  const accept = page.getByTestId("plan-accept");
  await expect(accept).toBeVisible({ timeout: 15_000 });
  const reject = page.getByTestId("plan-reject");
  await expect(reject).toHaveText(/Reject & iterate/);

  // "Yes" is selected (focused) and the user starts typing.
  await accept.focus();
  await page.keyboard.type("Keep");
  const feedback = page.getByTestId("plan-feedback");
  await expect(feedback).toBeFocused();
  await page.keyboard.type(" fetchUser as a deprecated alias");
  await expect(feedback).toHaveValue("Keep fetchUser as a deprecated alias");
  // Typing never resolved the plan.
  expect(posted).toHaveLength(0);
  await expect(reject).toHaveText(/Send feedback & keep planning/);
  // Accepting would drop the feedback, and the card says so.
  await expect(page.getByTestId("plan-feedback-accept-hint")).toContainText("doesn't send this");

  await page.screenshot({ path: resolve(SCREENSHOT_DIR, "plan-feedback.png") });

  await reject.click();
  await expect.poll(() => posted.length).toBe(1);
  expect(posted[0]).toEqual({
    requestId: "req-341-plan",
    decision: { kind: "reject", message: "Keep fetchUser as a deprecated alias" },
  });
});

test("with an empty feedback field, Reject posts no message", async ({ page }) => {
  const posted = await capturePlanDecisions(page);
  await page.goto("/");

  const reject = page.getByTestId("plan-reject");
  await expect(reject).toBeVisible({ timeout: 15_000 });
  await reject.click();
  await expect.poll(() => posted.length).toBe(1);
  expect(posted[0]).toEqual({ requestId: "req-341-plan", decision: { kind: "reject" } });
});

test("closing the card with feedback typed sends the feedback, not a generic dismissal", async ({ page }) => {
  const posted = await capturePlanDecisions(page);
  await page.goto("/");

  const feedback = page.getByTestId("plan-feedback");
  await expect(feedback).toBeVisible({ timeout: 15_000 });
  await feedback.fill("Split step 2 into one commit per package");
  // The plan card ignores Escape (a stray key must not drop the plan); the X closes it.
  // The plan overlay's own X sits next to its Minimize button.
  await page
    .getByRole("button", { name: "Minimize" })
    .locator("xpath=following-sibling::button[@aria-label='Close']")
    .click();
  await expect.poll(() => posted.length).toBe(1);
  expect(posted[0]).toEqual({
    requestId: "req-341-plan",
    decision: { kind: "reject", message: "Split step 2 into one commit per package" },
  });
});
