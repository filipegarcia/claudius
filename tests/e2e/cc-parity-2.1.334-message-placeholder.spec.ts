/**
 * CC 2.1.334 parity — "Fixed most cases of Claude Code exiting when a session
 * holds a message it can't display: that message now shows a placeholder."
 *
 * The browser analogue of CC exiting is one throwing transcript row taking
 * the whole app down to `app/global-error.tsx`. The fixture is a real crash:
 * an `Agent` tool_use whose `subagent_type` is an object rather than a string.
 * `TaskBlock` renders it as the agent pill's child, and React throws "Objects
 * are not valid as a React child". With `MessageRowErrorBoundary` around each
 * row, that one message shows a muted placeholder and its neighbours (and
 * the rest of the app) keep rendering.
 *
 * Screenshot target: docs/cc-parity/2.1.334/message-placeholder.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.334");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002334p01";

/** An Agent call with an input the subagent card can't render. */
function malformedAgentCall(uuid: string): SdkEvent {
  return {
    type: "sdk",
    message: {
      type: "assistant",
      uuid,
      parent_tool_use_id: null,
      message: {
        id: `msg_${uuid}`,
        role: "assistant",
        model: "claude-sonnet-4-6",
        content: [
          {
            type: "tool_use",
            id: "toolu_334p_agent",
            name: "Agent",
            input: { subagent_type: { name: "Explore" }, description: "Map the session store", prompt: "Map it." },
          },
        ],
      },
    },
  };
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a message that can't be displayed shows a placeholder instead of taking down the app", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-init-334p"),
    userText("u-334p-1", "Where does the session store live?"),
    assistantText("a-334p-before", "Let me send an agent to map it out."),
    malformedAgentCall("a-334p-broken"),
    assistantText("a-334p-after", "The session store lives in `lib/server/session.ts`."),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.goto("/");

  const placeholder = page.getByTestId("message-render-failed");
  await expect(placeholder).toBeVisible({ timeout: 15_000 });
  await expect(placeholder).toHaveText("This message couldn't be displayed.");
  await expect(placeholder).toHaveCount(1);

  // The placeholder replaces only the broken row; the neighbours still render.
  const brokenRow = page.locator("[data-message-uuid]").filter({ has: placeholder });
  await expect(brokenRow).toHaveCount(1);
  await expect(brokenRow).toHaveAttribute("data-message-role", "assistant");
  await expect(brokenRow).not.toContainText("map it out");
  await expect(brokenRow).not.toContainText("session.ts");
  await expect(page.getByText("Where does the session store live?")).toBeVisible();
  await expect(page.getByText("Let me send an agent to map it out.")).toBeVisible();
  await expect(page.getByText("lib/server/session.ts")).toBeVisible();

  // The app itself is still up — no global-error screen, the prompt still works.
  await expect(page.getByText("Something went wrong")).toHaveCount(0);
  await expect(page.getByRole("textbox").first()).toBeVisible();

  await page.screenshot({ path: resolve(SHOTS_DIR, "message-placeholder.png"), fullPage: false });
});
