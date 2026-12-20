/**
 * CC 2.1.337 parity — "Fixed transcript search … sometimes reporting a match
 * without scrolling to it".
 *
 * Claudius's find bar only scrolled the transcript root. A match inside a
 * nested scroller — here the pinned latest prompt, which is sticky and capped
 * at 20vh with its own scrollbar — was counted "1 of 1" but stayed clipped
 * below the pin's fold. Stepping to it now scrolls the inner box too.
 *
 * Screenshot target: docs/cc-parity/2.1.337/find-nested-scroll.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.337");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002337f01";
const NEEDLE = "quokkaledger";

// A long prompt: 40 numbered requirement lines, the needle on the last one.
const LONG_PROMPT = [
  "Here's the spec for the invoicing rewrite — please go through every point:",
  ...Array.from({ length: 39 }, (_, i) => `${i + 1}. Requirement ${i + 1}: keep the existing totals and rounding behaviour.`),
  `40. Finally, rename the old module to ${NEEDLE} so nothing imports it by accident.`,
].join("\n");

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: SESSION },
  initEvent("sys-2337f"),
  userText("u-2337f-0", "Let's work on invoicing today."),
  assistantText("a-2337f-0", "Sure — send me the spec when you're ready."),
  userText("u-2337f", LONG_PROMPT),
  assistantText("a-2337f", "Got it. I'll start with requirement 1 and work down the list."),
  { type: "replay_done", hasMoreAbove: false },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, EVENTS);
});

test("a match inside the pinned prompt's own scroller is scrolled into view", async ({ page }) => {
  await page.goto("/");
  const pinned = page.locator('[data-message-uuid="u-2337f"]');
  await expect(pinned).toContainText("Requirement 1:", { timeout: 15_000 });

  // The pin scrolls on its own, and the needle starts below its fold.
  const clipped = await pinned.evaluate((el) => el.scrollHeight > el.clientHeight + 50 && el.scrollTop === 0);
  expect(clipped).toBe(true);

  await page.locator("textarea").first().click();
  await page.keyboard.press("ControlOrMeta+f");
  await page.getByTestId("transcript-find-input").fill(NEEDLE);
  await expect(page.getByTestId("transcript-find-count")).toContainText("1 of 1");

  // The current match sits inside the pin's visible box.
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const cur = CSS.highlights.get("transcript-find-current");
          const range = cur ? ([...cur][0] as Range | undefined) : undefined;
          const pin = document.querySelector('[data-message-uuid="u-2337f"]');
          if (!range || !pin) return false;
          const r = range.getBoundingClientRect();
          const box = pin.getBoundingClientRect();
          return r.height > 0 && r.top >= box.top && r.bottom <= box.bottom;
        }),
      { timeout: 5_000 },
    )
    .toBe(true);

  await page.screenshot({ path: resolve(SHOTS_DIR, "find-nested-scroll.png") });
});

test("a match far along a long code line is scrolled into view sideways", async ({ page }) => {
  const SESSION_H = "aaaaaaaa-bbbb-cccc-dddd-000002337f02";
  const LONG_LINE = `const config = { ${Array.from({ length: 30 }, (_, i) => `option${i}: ${i}`).join(", ")}, wombatflag: true };`;
  await mockChatBackend(page, SESSION_H, [
    { type: "ready", sessionId: SESSION_H },
    initEvent("sys-2337f2"),
    userText("u-2337f2", "Show me the config literal."),
    assistantText("a-2337f2", `Here it is:\n\n\`\`\`ts\n${LONG_LINE}\n\`\`\`\n\nThe last flag is the new one.`),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.goto("/");
  await expect(page.getByText("The last flag is the new one.")).toBeVisible({ timeout: 15_000 });

  await page.locator("textarea").first().click();
  await page.keyboard.press("ControlOrMeta+f");
  await page.getByTestId("transcript-find-input").fill("wombatflag");
  await expect(page.getByTestId("transcript-find-count")).toContainText("1 of 1");

  // The match is inside the horizontally-scrolling box that holds it.
  await expect
    .poll(
      () =>
        page.evaluate(() => {
          const cur = CSS.highlights.get("transcript-find-current");
          const range = cur ? ([...cur][0] as Range | undefined) : undefined;
          if (!range) return false;
          let el: HTMLElement | null = range.startContainer.parentElement;
          while (el && !(el.scrollWidth > el.clientWidth && /(auto|scroll)/.test(getComputedStyle(el).overflowX))) {
            el = el.parentElement;
          }
          if (!el) return "no horizontal scroller";
          const r = range.getBoundingClientRect();
          const box = el.getBoundingClientRect();
          return r.width > 0 && r.left >= box.left && r.right <= box.right;
        }),
      { timeout: 5_000 },
    )
    .toBe(true);
});
