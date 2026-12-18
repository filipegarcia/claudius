/**
 * CC 2.1.353 parity — "Improved the prompt after auto mode blocks a command:
 * it shows Claude's description of the command, and comes up only when auto
 * mode gives a reason for the block".
 *
 * Claudius renders that prompt itself (the docked "Auto mode blocked this…"
 * card from CC 2.1.347, `components/chat/PermissionPrompt.tsx`). It showed the
 * bridge's title and the raw command, but not the Bash tool input's own
 * `description` — Claude's one-line account of what the command does. It now
 * shows it above the command. When the prompt comes up is the engine's call.
 *
 * The stream is mocked — nothing runs.
 *
 * Screenshot target: docs/cc-parity/2.1.353/auto-mode-blocked-description.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.353");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002353d01";

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: SESSION },
  initEvent("sys-2353-d"),
  userText("u-2353-d", "Clean up the old build output and rebuild."),
  assistantText(
    "a-2353-d",
    "Auto mode blocked removing the build folder, so I stopped before rebuilding. Allow it below if that's what you want.",
  ),
  { type: "replay_done", hasMoreAbove: false },
  {
    type: "permission_request",
    requestId: "req-2353-d",
    toolName: "Bash",
    toolUseId: "tu-2353-d",
    input: { command: "rm -rf build", description: "Delete the stale build output folder" },
    title: "Claude wants to run rm -rf build",
    suggestedRules: [{ toolName: "Bash", ruleContent: "rm -rf build" }],
    nonBlocking: true,
  },
  { type: "turn_status", status: "needs_input" },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, EVENTS);
});

test("the blocked-action card shows Claude's description of the command", async ({ page }) => {
  await page.goto("/");
  const card = page.getByTestId("permission-nonblocking");
  await expect(card).toBeVisible({ timeout: 15_000 });
  await expect(card).toContainText("Auto mode blocked this, so Claude finished without it. Allow it now?");

  const description = card.getByTestId("permission-nonblocking-claude-description");
  await expect(description).toHaveText("Claude: Delete the stale build output folder");
  await expect(card.getByTestId("permission-nonblocking-command")).toHaveText("rm -rf build");

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "auto-mode-blocked-description.png"), fullPage: false });
});
