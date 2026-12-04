/**
 * CC 2.1.337 parity — "Fixed clicking a file path in a reply showing 'File
 * could not be read' after Claude had changed folder".
 *
 * After the engine reports Claude moved into `components/chat` (`cwd_changed`
 * with `source: "cd"`, from the `CwdChanged` hook), a reply naming
 * `ToolCall.tsx` must open `components/chat/ToolCall.tsx`, not a missing
 * `ToolCall.tsx` at the root. A reply written *before* the move keeps
 * linking against the root, and a worktree-heuristic or resync event moves
 * nothing. A path that climbs out of the workspace stays plain text. No new UI
 * element (the link looks the same; it now points at the right file), so no
 * screenshot.
 */

import { join } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002337c01";

function events(root: string): SdkEvent[] {
  return [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-2337c"),
    userText("u-2337c-0", "What's the project's readme called?"),
    assistantText("a-2337c-0", "It's `README.md` at the top of the repo."),
    userText("u-2337c", "cd into components/chat and tell me where the tool rows render"),
    { type: "cwd_changed", cwd: join(root, "components/chat"), source: "cd" },
    // Neither of these says where Claude is for links.
    { type: "cwd_changed", cwd: join(root, ".claude/worktrees/x"), source: "worktree" },
    { type: "cwd_changed", cwd: join(root, "lib"), source: "resync" },
    assistantText(
      "a-2337c",
      "Tool rows render in `ToolCall.tsx`; the shared helpers are in `../../lib/client/file-paths.ts`. " +
        "Nothing lives in `../../../outside.ts`.",
    ),
    { type: "replay_done", hasMoreAbove: false },
  ];
}

test("a relative path opens against the folder Claude moved into", async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, events(process.cwd()));
  await page.goto("/");

  // Written before the cd: still the root's README.
  const readme = page.getByRole("link", { name: "README.md", exact: true });
  await expect(readme).toHaveAttribute("href", /\/files\?path=README\.md$/, { timeout: 15_000 });

  const toolCall = page.getByRole("link", { name: "ToolCall.tsx", exact: true });
  await expect(toolCall).toBeVisible({ timeout: 15_000 });
  await expect(toolCall).toHaveAttribute("href", /\/files\?path=components%2Fchat%2FToolCall\.tsx$/);

  const helpers = page.getByRole("link", { name: "../../lib/client/file-paths.ts", exact: true });
  await expect(helpers).toHaveAttribute("href", /\/files\?path=lib%2Fclient%2Ffile-paths\.ts$/);

  // Climbing out of the workspace leaves the span as plain code.
  await expect(page.getByRole("link", { name: "../../../outside.ts" })).toHaveCount(0);
  await expect(page.getByText("../../../outside.ts", { exact: true })).toBeVisible();

  await toolCall.click();
  await expect(page).toHaveURL(/\/files\?path=components%2Fchat%2FToolCall\.tsx/, { timeout: 15_000 });
});
