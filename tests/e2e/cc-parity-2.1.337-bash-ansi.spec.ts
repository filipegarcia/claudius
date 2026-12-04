/**
 * CC 2.1.337 parity — "[VSCode] Fixed ordinary text showing as codes … in
 * command output".
 *
 * Claudius's `!` shell block printed ANSI escapes verbatim, so coloured
 * output (`git -c color.ui=always log`, `ls --color=always`) showed as
 * `[33m3f5601ba[m`. The server now strips them where it builds the block, and
 * the chat's parser strips them again for transcripts written before that.
 * This spec drives the second half: a replayed `!` block that still carries
 * raw escapes renders as plain text.
 *
 * Screenshot target: docs/cc-parity/2.1.337/bash-ansi.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.337");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002337a01";
const ESC = "\u001b";

const STDOUT =
  `${ESC}[33m3f5601ba${ESC}[m${ESC}[33m (${ESC}[m${ESC}[1;36mHEAD -> ${ESC}[m${ESC}[1;32mmain${ESC}[m${ESC}[33m)${ESC}[m Merge origin/main\n` +
  `${ESC}[33m6d1a305e${ESC}[m chore: refresh SDK release analytics\n` +
  `${ESC}[33mf231e08a${ESC}[m fix(chat): scale the composer with the text size\n`;
const STDERR = `${ESC}[31mwarning:${ESC}[0m refname 'main' is ambiguous.\n`;

const IO_BLOCK =
  `<bash-input>git -c color.ui=always log --oneline -3</bash-input>\n` +
  `<bash-stdout>${STDOUT}</bash-stdout><bash-stderr>${STDERR}</bash-stderr>`;

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: SESSION },
  initEvent("sys-2337a"),
  userText("u-2337a-bash", IO_BLOCK),
  userText("u-2337a", "Which of these commits touched the composer?"),
  assistantText("a-2337a", "`f231e08a` — it scales the composer with the chat text-size setting."),
  // Claude's own Bash call with coloured output (FORCE_COLOR test runner).
  {
    type: "sdk",
    message: {
      type: "assistant",
      uuid: "a-2337a-bash",
      parent_tool_use_id: null,
      message: {
        id: "msg_2337a_bash",
        role: "assistant",
        model: "claude-sonnet-4-6",
        content: [{ type: "tool_use", id: "toolu_2337a_bash", name: "Bash", input: { command: "FORCE_COLOR=1 bun test" } }],
      },
    },
  },
  {
    type: "sdk",
    message: {
      type: "user",
      uuid: "r-2337a-bash",
      parent_tool_use_id: null,
      message: {
        role: "user",
        content: [
          {
            type: "tool_result",
            tool_use_id: "toolu_2337a_bash",
            content: `${ESC}[32m✓${ESC}[39m composer scales ${ESC}[2m(4ms)${ESC}[22m\n${ESC}[1m 1 pass${ESC}[22m`,
            is_error: false,
          },
        ],
      },
    },
  },
  { type: "replay_done", hasMoreAbove: false },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, EVENTS);
});

test("a ! block with coloured output shows plain text, not escape codes", async ({ page }) => {
  await page.goto("/");
  const block = page.getByTestId("user-bash-io");
  await expect(block).toHaveCount(1, { timeout: 15_000 });

  await expect(block).toContainText("$ git -c color.ui=always log --oneline -3");
  await expect(block).toContainText("3f5601ba (HEAD -> main) Merge origin/main");
  await expect(block).toContainText("6d1a305e chore: refresh SDK release analytics");
  await expect(block).toContainText("warning: refname 'main' is ambiguous.");

  const text = (await block.innerText()) ?? "";
  expect(text).not.toContain(ESC);
  expect(text).not.toMatch(/\[\d+(;\d+)*m|\[m/);

  await block.evaluate((el) => el.scrollIntoView({ block: "center" }));
  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "bash-ansi.png") });
});

test("Claude's Bash result shows plain text, not escape codes", async ({ page }) => {
  await page.goto("/");
  const row = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Bash"]'));
  await expect(row).toHaveCount(1, { timeout: 15_000 });
  await row.getByRole("button").first().click();
  await expect(row).toHaveAttribute("data-open", "1");
  await expect(row).toContainText("✓ composer scales (4ms)");
  const text = await row.innerText();
  expect(text).not.toContain(ESC);
  expect(text).not.toMatch(/\[\d+m/);
});
