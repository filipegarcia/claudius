/**
 * SDK 0.3.347 — `rewindFiles()` results carry `skippedForFailedBackup`: files
 * the rewind leaves alone because a backup failed. Reported on dry runs too
 * (where those files are left out of `filesChanged`); a real rewind also counts
 * them in `skippedLinks`. This spec drives the real "Restore files" preview ->
 * confirm flow with a mocked rewind route and asserts both the preview note and
 * the post-restore warning (without double-counting in the skippedLinks one).
 *
 * Screenshot target: docs/sdk-updates/0.3.347/rewind-failed-backup.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SCREENSHOT_DIR = resolve(process.cwd(), "docs/sdk-updates/0.3.347");
mkdirSync(SCREENSHOT_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000000347a1";

type SdkEvent = Record<string, unknown>;

function sseBody(events: SdkEvent[]): string {
  return events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("");
}

async function mockChatBackend(page: Page, events: SdkEvent[]): Promise<void> {
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "POST") return route.fallback();
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ id: FAKE_SESSION_ID }),
    });
  });

  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/stream*`, async (route: Route) => {
    return route.fulfill({
      status: 200,
      headers: {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
      },
      body: sseBody(events),
    });
  });

  await page.route("**/api/sessions/open-tabs*", async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ activeId: null, tabs: [] }),
    });
  });

  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/pending-prompts`, async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ asks: [], permissions: [] }),
    });
  });

  await page.route("**/api/limits*", async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ limits: { sessionUsd: 0, projectDailyUsd: 0 } }),
    });
  });

  // Dry run reports 1 failed-backup file; the real rewind reports it again and
  // counts it in skippedLinks (3 total = 1 failed backup + 2 link skips).
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/rewind`, async (route: Route) => {
    const body = route.request().postDataJSON() as { dryRun?: boolean };
    const result = body.dryRun
      ? {
          canRewind: true,
          filesChanged: ["src/a.ts", "src/b.ts"],
          insertions: 12,
          deletions: 4,
          skippedForFailedBackup: 1,
        }
      : {
          canRewind: true,
          filesChanged: ["src/a.ts", "src/b.ts"],
          insertions: 12,
          deletions: 4,
          skippedLinks: 3,
          skippedForFailedBackup: 1,
        };
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ result }),
    });
  });
}

/** Minimal SSE prelude emitted before any real assistant content. */
const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  {
    type: "sdk",
    message: {
      type: "system",
      subtype: "init",
      uuid: "sys-init-0",
      model: "claude-sonnet-4-6",
    },
  },
  { type: "replay_done", hasMoreAbove: false },
];

const USER_MESSAGE: SdkEvent = {
  type: "sdk",
  at: 1_774_000_000_000,
  message: {
    type: "user",
    uuid: "user-msg-1",
    parent_tool_use_id: null,
    isSynthetic: false,
    message: {
      role: "user",
      content: [{ type: "text", text: "Refactor the pricing module and add tests." }],
    },
  },
};

const ASSISTANT_REPLY: SdkEvent = {
  type: "sdk",
  at: 1_774_000_001_000,
  message: {
    type: "assistant",
    uuid: "a1",
    parent_tool_use_id: null,
    message: {
      id: "msg_1",
      model: "claude-sonnet-4-6",
      content: [{ type: "text", text: "Done — refactored the pricing module and added coverage." }],
      usage: { input_tokens: 50, output_tokens: 15 },
    },
  },
};

// A second, later user turn. MessageList pins the *last* user message to the
// top of the viewport with a `sticky` + `backdrop-blur` wrapper
// (`isPinnedUser` in MessageList.tsx) — and `backdrop-filter` establishes a
// containing block for `position: fixed` descendants, which would reposition
// RewindFilesButton's full-viewport confirm dialog inside that small pinned
// bar instead of centering it over the page. That's a pre-existing quirk of
// the dialog (not introduced by this change) that only bites the *pinned*
// message; the spec targets the earlier, unpinned "user-msg-1" bubble so the
// screenshot shows the dialog the way it renders for every other message.
const USER_MESSAGE_2: SdkEvent = {
  type: "sdk",
  at: 1_774_000_002_000,
  message: {
    type: "user",
    uuid: "user-msg-2",
    parent_tool_use_id: null,
    isSynthetic: false,
    message: {
      role: "user",
      content: [{ type: "text", text: "Also add a changelog entry." }],
    },
  },
};

const RESULT: SdkEvent = {
  type: "sdk",
  message: {
    type: "result",
    uuid: "result-1",
    subtype: "success",
    total_cost_usd: 0.02,
    num_turns: 2,
    duration_ms: 800,
    duration_api_ms: 650,
  },
};

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.describe("rewindFiles skippedForFailedBackup (SDK 0.3.347)", () => {
  test("preview and result both flag files left alone because a backup failed", async ({ page }) => {
    await mockChatBackend(page, [...PRELUDE, USER_MESSAGE, ASSISTANT_REPLY, USER_MESSAGE_2, RESULT]);
    await page.goto("/");

    await expect(page.getByText("Refactor the pricing module", { exact: false })).toBeVisible({
      timeout: 15_000,
    });
    await expect(page.getByText("Also add a changelog entry.", { exact: false })).toBeVisible({
      timeout: 15_000,
    });

    const bubble = page.locator('[data-message-uuid="user-msg-1"]');
    await bubble.hover();
    await bubble.getByTestId("restore-files-button").click();

    const dialog = page.getByRole("dialog");
    await expect(dialog.getByText("Restore files to this message?")).toBeVisible();
    const preview = page.getByTestId("rewind-failed-backup-preview");
    await expect(preview).toBeVisible();
    await expect(preview).toContainText("1 file will be left as it is because a backup failed");

    await page.waitForTimeout(300);
    await page.screenshot({
      path: resolve(SCREENSHOT_DIR, "rewind-failed-backup-preview.png"),
      fullPage: false,
    });

    await dialog.getByRole("button", { name: "Restore files" }).click();
    await expect(dialog.getByText("Files restored")).toBeVisible({ timeout: 10_000 });
    const failed = page.getByTestId("rewind-failed-backup-warning");
    await expect(failed).toBeVisible();
    await expect(failed).toContainText("1 file left as it is because a backup failed");
    // skippedLinks (3) includes the failed-backup file; only the other 2 are
    // attributed to the link guard.
    await expect(page.getByTestId("rewind-skipped-links-warning")).toContainText("Skipped 2 files");

    await page.waitForTimeout(300);
    await page.screenshot({
      path: resolve(SCREENSHOT_DIR, "rewind-failed-backup.png"),
      fullPage: false,
    });
  });
});
