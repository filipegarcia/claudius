/**
 * CC 2.1.354 parity — "Fixed /goal not setting a goal, or losing the file,
 * when sent with a file attached".
 *
 * The composer only slash-dispatched text with no images attached, so
 * `/goal match the mockup` with a pasted screenshot went out as a plain
 * message — no goal set. Now it sets the goal (POST /goal, attachment token
 * stripped) and THEN starts Claude with the image (POST /input, `fromGoal`).
 * And in the goal-banner composer, an image-only submit used to call
 * `setGoal("")`, clearing the goal; now it just sends the image.
 *
 * Screenshot target: docs/cc-parity/2.1.354/goal-image.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.354");
mkdirSync(SHOTS_DIR, { recursive: true });

const SID = "aaaaaaaa-bbbb-cccc-dddd-00000354gi01";

type Posted = { kind: "goal" | "input"; body: Record<string, unknown> };

async function setup(page: Page, extraEvents: SdkEvent[] = []): Promise<Posted[]> {
  const posted: Posted[] = [];
  await mockChatBackend(page, SID, [
    { type: "ready", sessionId: SID },
    initEvent("sys-init-354gi"),
    ...extraEvents,
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.route(`**/api/sessions/${SID}/prompt-draft`, (route: Route) =>
    route.request().method() === "GET"
      ? route.fulfill({ json: { text: "", images: [] } })
      : route.fulfill({ json: { ok: true } }),
  );
  await page.route(`**/api/sessions/${SID}/goal`, (route: Route) => {
    const body = route.request().postDataJSON() as { goal?: string | null };
    posted.push({ kind: "goal", body });
    return route.fulfill({
      json: {
        ok: true,
        goal: { goal: body.goal ?? null, achieved: false, summary: null, setAt: Date.now(), achievedAt: null, endedBy: null },
      },
    });
  });
  await page.route(`**/api/sessions/${SID}/input`, (route: Route) => {
    posted.push({ kind: "input", body: route.request().postDataJSON() as Record<string, unknown> });
    return route.fulfill({ json: { ok: true } });
  });
  return posted;
}

/**
 * Paste a small, visible "mockup" PNG (drawn on a canvas) at the end of the
 * composer with this testid. Returns the PNG's base64 so the spec can check
 * the exact bytes reached POST /input.
 */
async function pasteImage(page: Page, testId: string, name: string): Promise<string> {
  return page.evaluate(
    async ({ testId, name }) => {
      const canvas = document.createElement("canvas");
      canvas.width = 96;
      canvas.height = 64;
      const ctx = canvas.getContext("2d")!;
      ctx.fillStyle = "#f4f4f5";
      ctx.fillRect(0, 0, 96, 64);
      ctx.fillStyle = "#d97757";
      ctx.fillRect(0, 0, 96, 14);
      ctx.fillStyle = "#a1a1aa";
      ctx.fillRect(8, 22, 52, 6);
      ctx.fillRect(8, 34, 72, 6);
      ctx.fillStyle = "#3b82f6";
      ctx.fillRect(8, 48, 30, 10);
      const b64 = canvas.toDataURL("image/png").split(",")[1]!;
      const ta = document.querySelector<HTMLTextAreaElement>(`[data-testid="${testId}"]`)!;
      ta.focus();
      ta.setSelectionRange(ta.value.length, ta.value.length);
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const dt = new DataTransfer();
      dt.items.add(new File([bytes], name, { type: "image/png" }));
      ta.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
      return b64;
    },
    { testId, name },
  );
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("`/goal <text>` with a pasted image sets the goal and sends the image", async ({ page }) => {
  const posted = await setup(page);
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  await composer.fill("/goal match the mockup ");
  const pngBase64 = await pasteImage(page, "prompt-input", "mockup.png");
  await expect(page.getByTestId("prompt-attachments")).toBeVisible();
  await expect(composer).toHaveValue("/goal match the mockup [Image #1] ");

  await composer.press("Enter");

  // The goal is set first (attachment token stripped from the objective)…
  await expect.poll(() => posted.filter((p) => p.kind === "input").length).toBe(1);
  expect(posted.map((p) => p.kind)).toEqual(["goal", "input"]);
  expect(posted[0].body).toEqual({ goal: "match the mockup" });
  // …then Claude starts on it WITH the image.
  const input = posted[1].body as { text: string; images?: Array<{ mediaType: string; data: string }>; fromGoal?: boolean };
  expect(input.fromGoal).toBe(true);
  expect(input.text).toBe("match the mockup [Image #1]");
  expect(input.text.startsWith("/goal")).toBe(false);
  expect(input.images).toHaveLength(1);
  expect(input.images?.[0]?.mediaType).toBe("image/png");
  expect(input.images?.[0]?.data).toBe(pngBase64);

  // The banner shows the goal and the sent message is badged as the goal,
  // carrying its image.
  await expect(page.getByTestId("goal-banner-text")).toHaveText("match the mockup", { timeout: 15_000 });
  await expect(page.getByTestId("user-message-goal-badge")).toBeVisible({ timeout: 15_000 });

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "goal-image.png"), fullPage: false });
});

test("an image-only submit in the goal editor sends the image and keeps the goal", async ({ page }) => {
  const GOAL = "Polish the settings page";
  const posted = await setup(page, [
    { type: "goal_changed", goal: GOAL, achieved: false, summary: null, setAt: Date.now(), achievedAt: null },
  ]);
  await page.goto("/");

  await expect(page.getByTestId("goal-banner-text")).toHaveText(GOAL, { timeout: 15_000 });
  await page.getByTestId("goal-banner-edit").click();
  const editor = page.getByTestId("goal-prompt-input");
  await expect(editor).toBeVisible();
  await editor.fill("");
  await pasteImage(page, "goal-prompt-input", "settings.png");
  await expect(editor).toHaveValue("[Image #1] ");
  await editor.press("Enter");

  await expect.poll(() => posted.filter((p) => p.kind === "input").length).toBe(1);
  // No goal POST at all — the goal was neither cleared nor replaced.
  expect(posted.filter((p) => p.kind === "goal")).toHaveLength(0);
  const input = posted[0].body as { images?: unknown[]; fromGoal?: boolean };
  expect(input.images).toHaveLength(1);
  expect(input.fromGoal).toBeUndefined();
  await expect(page.getByTestId("goal-banner-text")).toHaveText(GOAL);
});
