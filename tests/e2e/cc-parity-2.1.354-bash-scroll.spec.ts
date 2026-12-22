import { test, expect, type Page } from "../helpers/test";

/**
 * CC 2.1.354 parity — "[VSCode] Fixed … the new look scrolling away from what
 * you read when a command finished".
 *
 * A `!` shell command (or a code block's Run button) reaches the chat only
 * when it FINISHES: `Session.runBashCommand` broadcasts a user-role message
 * whose whole body is a `<bash-input>/<bash-stdout>/<bash-stderr>` block. It
 * becomes the newest user message, and MessageList's activation anchor — meant
 * for "the user just typed a prompt" — used to jump to the bottom and re-arm
 * following, yanking a reader scrolled up in history off what they were
 * reading.
 *
 * Driven over the dev-broadcast bus into a real bound session (the same
 * harness as chat-scroll-pin.spec.ts), so the bash-IO message arrives late,
 * after the reader has scrolled, exactly like a finished command.
 */

const SESSION_RE = /[?&]session=([0-9a-f-]{36})/i;
/** Mirrors `NEAR_BOTTOM_PX` in lib/client/scroll-gate.ts. */
const NEAR_BOTTOM_PX = 80;

async function waitForBoundSession(page: Page): Promise<string> {
  await page.waitForURL((url) => SESSION_RE.test(String(url)), { timeout: 30_000 });
  const id = page.url().match(SESSION_RE)?.[1];
  expect(id).toMatch(/^[0-9a-f-]{36}$/i);
  return id!;
}

async function broadcast(page: Page, sessionId: string, message: Record<string, unknown>): Promise<void> {
  const res = await page.request.post(`/api/sessions/${sessionId}/dev-broadcast`, {
    data: { event: { type: "sdk", message } },
  });
  expect(res.ok(), `dev-broadcast should succeed for ${sessionId}`).toBeTruthy();
}

async function pushUser(page: Page, sessionId: string, text: string, uuid: string): Promise<void> {
  await broadcast(page, sessionId, {
    type: "user",
    uuid,
    message: { content: [{ type: "text", text }] },
  });
}

async function pushAssistant(page: Page, sessionId: string, text: string, uuid: string): Promise<void> {
  await broadcast(page, sessionId, {
    type: "assistant",
    uuid,
    parent_tool_use_id: null,
    message: {
      model: "claude-sonnet-4-6",
      content: [{ type: "text", text }],
      usage: { input_tokens: 10, output_tokens: 10 },
    },
  });
}

/**
 * Exactly what `Session.runBashCommand` broadcasts when a `!` command
 * finishes: string content built by `formatBashIOBlock`.
 */
async function pushBashOutput(page: Page, sessionId: string, uuid: string): Promise<void> {
  const stdout = Array.from({ length: 12 }, (_, i) => `file-${i + 1}.ts`).join("\n");
  await broadcast(page, sessionId, {
    type: "user",
    uuid,
    parent_tool_use_id: null,
    session_id: sessionId,
    message: {
      role: "user",
      content: `<bash-input>ls src</bash-input>\n<bash-stdout>${stdout}</bash-stdout><bash-stderr></bash-stderr>`,
    },
  });
}

function longReplyText(): string {
  const paragraph =
    "This is a long paragraph of assistant reply text designed to fill the chat viewport. ".repeat(8);
  return Array.from({ length: 80 }, (_, i) => `Paragraph ${i + 1}. ${paragraph}`).join("\n\n");
}

async function scrollMetrics(
  page: Page,
  anchorUuid: string,
): Promise<{ scrollTop: number; distFromBottom: number; scrollHeight: number } | null> {
  return page.evaluate((uuid) => {
    const el = document.querySelector<HTMLElement>(`[data-message-uuid="${uuid}"]`);
    let scroller: HTMLElement | null = el?.parentElement ?? null;
    while (scroller && scroller !== document.body) {
      const style = window.getComputedStyle(scroller);
      if (style.overflowY === "auto" || style.overflowY === "scroll") break;
      scroller = scroller.parentElement;
    }
    if (!scroller) return null;
    return {
      scrollTop: scroller.scrollTop,
      distFromBottom: scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight,
      scrollHeight: scroller.scrollHeight,
    };
  }, anchorUuid);
}

async function scrollToTop(page: Page, anchorUuid: string): Promise<void> {
  await page.evaluate((uuid) => {
    const el = document.querySelector<HTMLElement>(`[data-message-uuid="${uuid}"]`);
    let scroller: HTMLElement | null = el?.parentElement ?? null;
    while (scroller && scroller !== document.body) {
      const style = window.getComputedStyle(scroller);
      if (style.overflowY === "auto" || style.overflowY === "scroll") break;
      scroller = scroller.parentElement;
    }
    scroller?.scrollTo({ top: 0 });
  }, anchorUuid);
}

/** A prompt + a reply long enough to overflow, settled at the bottom. */
async function longTranscript(page: Page, id: string, tag: string): Promise<string> {
  const reply = `asst-${tag}`;
  await pushUser(page, id, "Walk me through the build pipeline.", `user-${tag}`);
  await pushAssistant(page, id, longReplyText(), reply);
  await expect(page.locator(`[data-message-uuid="${reply}"]`)).toBeVisible({ timeout: 15_000 });
  await expect
    .poll(async () => (await scrollMetrics(page, reply))?.scrollHeight ?? 0, { timeout: 15_000 })
    .toBeGreaterThan(1500);
  await expect
    .poll(async () => (await scrollMetrics(page, reply))?.distFromBottom ?? 9999, { timeout: 15_000 })
    .toBeLessThanOrEqual(NEAR_BOTTOM_PX);
  return reply;
}

test.describe("CC 2.1.354 — a finished command does not scroll away from what you read", () => {
  test.beforeEach(async ({ request }) => {
    await request.put("/api/sessions/open-tabs", { data: { tabs: [], activeId: null } });
  });

  test("a reader scrolled up stays put when a `!` command's output arrives", async ({ page }) => {
    test.setTimeout(60_000);
    await page.goto("/");
    const id = await waitForBoundSession(page);
    const reply = await longTranscript(page, id, "up");

    await scrollToTop(page, reply);
    await expect(page.getByTestId("jump-to-latest")).toBeVisible({ timeout: 10_000 });
    const before = await scrollMetrics(page, reply);
    expect(before!.distFromBottom).toBeGreaterThan(300);

    await pushBashOutput(page, id, "bash-up");
    const bash = page.locator('[data-message-uuid="bash-up"]');
    await expect(bash).toBeAttached({ timeout: 15_000 });
    await expect(bash).toContainText("file-12.ts");

    // Give a (buggy) anchor its chance to fire, then assert the reader stayed.
    await page.waitForTimeout(400);
    await expect(page.getByTestId("jump-to-latest")).toBeVisible();
    const after = await scrollMetrics(page, reply);
    expect(
      after!.distFromBottom,
      `reader was yanked to the bottom: distFromBottom ${before!.distFromBottom} → ${after!.distFromBottom}`,
    ).toBeGreaterThan(300);
    expect(Math.abs(after!.scrollTop - before!.scrollTop)).toBeLessThanOrEqual(2);
  });

  test("a reader at the bottom still follows when a command's output arrives", async ({ page }) => {
    test.setTimeout(60_000);
    await page.goto("/");
    const id = await waitForBoundSession(page);
    const reply = await longTranscript(page, id, "bottom");

    await pushBashOutput(page, id, "bash-bottom");
    await expect(page.locator('[data-message-uuid="bash-bottom"]')).toBeAttached({ timeout: 15_000 });

    await expect
      .poll(async () => (await scrollMetrics(page, reply))?.distFromBottom ?? 9999, { timeout: 10_000 })
      .toBeLessThanOrEqual(NEAR_BOTTOM_PX);
    await expect(page.getByTestId("jump-to-latest")).toBeHidden();
  });

  test("a typed prompt still jumps a scrolled-up reader to the bottom", async ({ page }) => {
    // Control: the anchor itself is intact — only command output is exempt.
    test.setTimeout(60_000);
    await page.goto("/");
    const id = await waitForBoundSession(page);
    const reply = await longTranscript(page, id, "prompt");

    await scrollToTop(page, reply);
    await expect(page.getByTestId("jump-to-latest")).toBeVisible({ timeout: 10_000 });

    await pushUser(page, id, "And what about the deploy step?", "user-prompt-2");
    await expect(page.locator('[data-message-uuid="user-prompt-2"]')).toBeAttached({ timeout: 15_000 });

    await expect
      .poll(async () => (await scrollMetrics(page, reply))?.distFromBottom ?? 9999, { timeout: 10_000 })
      .toBeLessThanOrEqual(NEAR_BOTTOM_PX);
    await expect(page.getByTestId("jump-to-latest")).toBeHidden();
  });
});
