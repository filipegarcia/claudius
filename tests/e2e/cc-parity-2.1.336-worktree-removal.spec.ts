/**
 * CC 2.1.336 parity — "[VSCode] Improved permission prompts to warn before a
 * worktree removal discards work".
 *
 * The engine's `ExitWorktree` remove ask carries its warning only in
 * `decisionReason` (type "other"); Claudius's card showed "Claude wants to use
 * ExitWorktree" over raw JSON. The server now forwards it as
 * `worktreeRemoval`, and the card asks "Remove this worktree?" over the
 * engine's reason, or says removing may discard work when it gave none. The server half is unit-tested in
 * tests/unit/cc-parity-2.1.336-worktree-removal.test.ts.
 *
 * Screenshot target: docs/cc-parity/2.1.336/worktree-removal.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.336");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002336w01";
// The engine's own wording (ExitWorktree.checkPermissions in the 2.1.336 CLI).
const REASON =
  "Worktree has 3 uncommitted files and 2 commits not on main. Removing will discard this work permanently.";

function ask(extra: Record<string, unknown>): SdkEvent {
  return {
    type: "permission_request",
    requestId: "req-2336-wt",
    toolName: "ExitWorktree",
    toolUseId: "tu-2336-wt",
    input: { action: "remove", discard_changes: true },
    title: "Claude wants to use ExitWorktree",
    // The engine always sets this on a removal ask: no standing grant.
    suppressAlwaysAllowRule: true,
    ...extra,
  };
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a worktree removal card warns that work may be discarded", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-2336w"),
    userText("u-2336w", "We're done with the experiment — clean up the worktree."),
    assistantText("a-2336w", "I'll leave the worktree and remove it."),
    { type: "replay_done", hasMoreAbove: false },
    ask({ worktreeRemoval: { reason: REASON } }),
  ]);
  await page.goto("/");
  const card = page.getByTestId("permission-card");
  await expect(card).toBeVisible({ timeout: 15_000 });

  const row = card.getByTestId("permission-worktree-removal");
  await expect(row).toBeVisible();
  await expect(row).toContainText("Remove this worktree?");
  await expect(row.getByTestId("permission-worktree-removal-reason")).toHaveText(REASON);
  // A destructive removal offers no "Always" grant.
  await expect(card.getByRole("button", { name: /^Always/ })).toHaveCount(0);

  await page.screenshot({ path: resolve(SHOTS_DIR, "worktree-removal.png") });
});

test("without an engine reason the card still warns", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-2336w2"),
    { type: "replay_done", hasMoreAbove: false },
    ask({ worktreeRemoval: {} }),
  ]);
  await page.goto("/");
  const row = page.getByTestId("permission-worktree-removal");
  await expect(row).toBeVisible({ timeout: 15_000 });
  await expect(row).toContainText("may discard any work");
  await expect(row.getByTestId("permission-worktree-removal-reason")).toHaveCount(0);
});

test("other permission cards carry no worktree warning", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-2336w3"),
    { type: "replay_done", hasMoreAbove: false },
    {
      type: "permission_request",
      requestId: "req-2336-bash",
      toolName: "Bash",
      toolUseId: "tu-2336-bash",
      input: { command: "git status" },
      title: "Claude wants to run git status",
    },
  ]);
  await page.goto("/");
  await expect(page.getByTestId("permission-card")).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("permission-worktree-removal")).toHaveCount(0);
});
