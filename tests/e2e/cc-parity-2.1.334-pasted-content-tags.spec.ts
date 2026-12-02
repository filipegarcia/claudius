/**
 * CC 2.1.334 parity — "[VSCode] Fixed raw <pasted_content> tags showing in
 * prompts after forking or rewinding a session."
 *
 * A large paste rides to the engine as `inline_pastes`, and the CLI stores it
 * in the JSONL wrapped as `<pasted_content id="hhhh">\n…\n</pasted_content
 * id="hhhh">`. The live echo is clean, but a forked / rewound / resumed
 * session replays the disk record. The fixture is that replay: the user
 * bubbles must show the typed text and the paste, never the wrapper.
 *
 * Screenshot target: docs/cc-parity/2.1.334/pasted-content-tags.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.334");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002334pc1";

/** The CLI's stored shape for a marked paste: two newlines before, one after. */
const wrap = (id: string, body: string) =>
  `\n\n<pasted_content id="${id}">\n${body}\n</pasted_content id="${id}">\n`;

const STACK = [
  "FAIL  tests/unit/cron.test.ts > nextRun > every 90 minutes",
  "AssertionError: expected '01:30' to be '02:00'",
  "    at tests/unit/cron.test.ts:42:18",
].join("\n");

/** A disk-replayed user record whose content is a plain string (as the JSONL stores it). */
function userString(uuid: string, content: string): SdkEvent {
  return { type: "sdk", message: { type: "user", uuid, message: { role: "user", content } } };
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a replayed prompt shows its paste without the <pasted_content> wrapper", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-init-334pc"),
    userText("u-334pc-1", `Why does this test fail?${wrap("7c1e", STACK)}It only happens on CI.`),
    assistantText("a-334pc-1", "The schedule rounds `*/90` to the hour, so the expected time is off by 30 minutes."),
    userString("u-334pc-2", `Same thing here:${wrap("7c1e", "expected '03:00'\nreceived '03:30'\nat cron.test.ts:58")}`),
    assistantText("a-334pc-2", "Same root cause: `*/90` in the minute field."),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.goto("/");

  const bubbles = page.getByTestId("user-message");
  await expect(bubbles).toHaveCount(2, { timeout: 15_000 });

  const first = bubbles.nth(0);
  await expect(first).toContainText("Why does this test fail?");
  await expect(first).toContainText("AssertionError: expected '01:30' to be '02:00'");
  await expect(first).toContainText("It only happens on CI.");
  await expect(bubbles.nth(1)).toContainText("Same thing here:");
  await expect(bubbles.nth(1)).toContainText("received '03:30'");

  // Neither as text nor as an (unknown) element the markdown renderer let through.
  for (const bubble of [first, bubbles.nth(1)]) {
    await expect(bubble).not.toContainText("<pasted_content");
    await expect(bubble).not.toContainText("pasted_content id=");
    expect(await bubble.innerHTML()).not.toContain("pasted_content");
  }

  await first.evaluate((el) => el.scrollIntoView({ block: "center" }));
  await page.screenshot({ path: resolve(SHOTS_DIR, "pasted-content-tags.png"), fullPage: false });
});
