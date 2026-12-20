/**
 * CC 2.1.348 parity — composer fixes, end to end:
 * - "Fixed a half-written prompt being lost when you pressed ↑ and then opened
 *   a dialog, and ↑ bringing back a stopped prompt without its image": a
 *   recalled prompt re-attaches its image (↓ restores the draft's own), and
 *   the draft saved while Cmd/Ctrl+↑ shows an untouched old prompt is the
 *   half-written one, so a reload brings it back. An *edited* recalled prompt
 *   is saved as edited.
 * - "Fixed a stray space being added to the prompt when a new line follows a
 *   pasted image".
 *
 * Behaviour only — no screenshot.
 */

import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SID = "aaaaaaaa-bbbb-cccc-dddd-00000348cmp1";
// 1×1 PNG.
const PNG_1X1 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const EARLIER = "why is this button red?";
const DRAFT = "half-written thoughts about the billing bug";

type State = {
  draft: { text: string; images: unknown[] };
  puts: Array<{ text: string; images: unknown[] }>;
  inputs: Array<Record<string, unknown>>;
};

async function mockBackend(page: Page): Promise<State> {
  const state: State = { draft: { text: "", images: [] }, puts: [], inputs: [] };
  const events = [
    { type: "ready", sessionId: SID },
    { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-init-348c", model: "claude-opus-5-5" } },
    {
      type: "sdk",
      message: {
        type: "user",
        uuid: "u-img",
        message: {
          role: "user",
          content: [
            { type: "image", source: { type: "base64", media_type: "image/png", data: PNG_1X1 } },
            { type: "text", text: ` ${EARLIER}` },
          ],
        },
      },
    },
    {
      type: "sdk",
      message: {
        type: "assistant",
        uuid: "a-img",
        message: { id: "msg_a_img", role: "assistant", content: [{ type: "text", text: "It's the error state." }] },
      },
    },
    { type: "replay_done", hasMoreAbove: false },
    { type: "turn_status", status: "idle" },
  ];
  await page.route("**/api/sessions", (route: Route) =>
    route.request().method() === "POST" ? route.fulfill({ json: { id: SID } }) : route.fallback(),
  );
  await page.route(`**/api/sessions/${SID}/stream*`, (route: Route) =>
    route.fulfill({
      status: 200,
      headers: { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" },
      body: [...events, { type: "ready", sessionId: SID }].map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""),
    }),
  );
  await page.route(`**/api/sessions/${SID}/prompt-draft`, (route: Route) => {
    const method = route.request().method();
    if (method === "GET") return route.fulfill({ json: state.draft });
    if (method === "DELETE") {
      state.draft = { text: "", images: [] };
      return route.fulfill({ json: { ok: true } });
    }
    const body = route.request().postDataJSON() as { text?: string; images?: unknown[] };
    state.draft = { text: body.text ?? "", images: body.images ?? [] };
    state.puts.push(state.draft);
    return route.fulfill({ json: { ok: true } });
  });
  await page.route(`**/api/sessions/${SID}/input`, (route: Route) => {
    state.inputs.push(route.request().postDataJSON() as Record<string, unknown>);
    return route.fulfill({ json: { ok: true } });
  });
  await page.route("**/api/sessions/open-tabs*", (route: Route) =>
    route.fulfill({ json: { activeId: null, tabs: [] } }),
  );
  await page.route(`**/api/sessions/${SID}/pending-prompts`, (route: Route) =>
    route.fulfill({ json: { asks: [], permissions: [] } }),
  );
  await page.route("**/api/limits*", (route: Route) =>
    route.fulfill({ json: { limits: { sessionUsd: 0, projectDailyUsd: 0 } } }),
  );
  return state;
}

async function pasteImageAtEnd(page: Page, name: string): Promise<void> {
  await page.evaluate(
    ({ b64, name }) => {
      const ta = document.querySelector<HTMLTextAreaElement>('[data-testid="prompt-input"]')!;
      ta.focus();
      ta.setSelectionRange(ta.value.length, ta.value.length);
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const dt = new DataTransfer();
      dt.items.add(new File([bytes], name, { type: "image/png" }));
      ta.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
    },
    { b64: PNG_1X1, name },
  );
}

async function openComposer(page: Page) {
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  await expect(page.getByText("It's the error state.")).toBeVisible();
  return composer;
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("Cmd/Ctrl+↑ brings a prompt back with its image, and ↓ restores the draft with its own", async ({ page }) => {
  const state = await mockBackend(page);
  const composer = await openComposer(page);

  await composer.fill("compare with ");
  await pasteImageAtEnd(page, "draft.png");
  const drafted = "compare with [Image #1] ";
  await expect(composer).toHaveValue(drafted);
  await expect(page.getByText("1 image attached")).toBeVisible();

  await page.keyboard.press("ControlOrMeta+ArrowUp");
  await expect(composer).toHaveValue(`[Image #1] ${EARLIER}`);
  await expect(page.getByTitle("Remove [Image #1]")).toBeVisible();
  await expect(page.getByText("1 image attached")).toBeVisible();

  await page.keyboard.press("ControlOrMeta+ArrowDown");
  await expect(composer).toHaveValue(drafted);
  await expect(page.getByTitle("Remove [Image #1]")).toBeVisible();

  // Recall again and send: the image goes out with the prompt.
  await page.keyboard.press("ControlOrMeta+ArrowUp");
  await expect(composer).toHaveValue(`[Image #1] ${EARLIER}`);
  await composer.press("Enter");
  await expect.poll(() => state.inputs.length, { timeout: 10_000 }).toBe(1);
  const body = state.inputs[0] as { text?: string; images?: Array<{ data: string; ordinal?: number }> };
  expect(body.text).toBe(`[Image #1] ${EARLIER}`);
  expect(body.images).toHaveLength(1);
  expect(body.images?.[0].data).toBe(PNG_1X1);
});

test("a half-written draft survives a reload while ↑ shows an old prompt", async ({ page }) => {
  const state = await mockBackend(page);
  const composer = await openComposer(page);

  await composer.fill(DRAFT);
  await expect.poll(() => state.draft.text, { timeout: 5_000 }).toBe(DRAFT);
  await page.keyboard.press("ControlOrMeta+ArrowUp");
  await expect(composer).toHaveValue(`[Image #1] ${EARLIER}`);
  // Give the debounced save time to run: it must keep the draft, not the recalled prompt.
  await page.waitForTimeout(900);
  expect(state.draft.text).toBe(DRAFT);
  expect(state.puts.some((p) => p.text.includes(EARLIER))).toBe(false);

  await page.reload();
  await expect(page.getByTestId("prompt-input")).toHaveValue(DRAFT, { timeout: 15_000 });
});

test("an edited recalled prompt is what gets saved", async ({ page }) => {
  const state = await mockBackend(page);
  const composer = await openComposer(page);

  await composer.fill(DRAFT);
  await page.keyboard.press("ControlOrMeta+ArrowUp");
  await expect(composer).toHaveValue(`[Image #1] ${EARLIER}`);
  await composer.press("End");
  await composer.pressSequentially(" and the hover state");
  const edited = `[Image #1] ${EARLIER} and the hover state`;
  await expect(composer).toHaveValue(edited);
  await expect.poll(() => state.draft.text, { timeout: 5_000 }).toBe(edited);
  expect(state.draft.images).toHaveLength(1);

  await page.reload();
  await expect(page.getByTestId("prompt-input")).toHaveValue(edited, { timeout: 15_000 });
  await expect(page.getByTitle("Remove [Image #1]")).toBeVisible();
});

test("no stray space is sent when a new line follows a pasted image", async ({ page }) => {
  const state = await mockBackend(page);
  const composer = await openComposer(page);

  await pasteImageAtEnd(page, "shot.png");
  await expect(composer).toHaveValue("[Image #1] ");
  await composer.press("End");
  await page.keyboard.press("Shift+Enter");
  await composer.pressSequentially("what is this?");
  await composer.press("Enter");
  await expect.poll(() => state.inputs.length, { timeout: 10_000 }).toBe(1);
  expect((state.inputs[0] as { text?: string }).text).toBe("[Image #1]\nwhat is this?");
});
