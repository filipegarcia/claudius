/**
 * CC 2.1.341 parity — "Fixed freezes when you expand a very large diff".
 *
 * `DiffViewer` (the `/diff` overlay and the Git page) rendered every row of
 * a diff as a table row, so a lockfile or generated-file diff of tens of
 * thousands of lines froze the tab. It now renders the first 2,000 rows and
 * a footer that pages in 2,000 more, or everything.
 *
 * Screenshot target: docs/cc-parity/2.1.341/diff-large.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.341");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000002341df1";

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-init-341df", model: "claude-sonnet-4-6" } },
  userText("u-1", "Regenerate the lockfile"),
  { type: "replay_done", hasMoreAbove: false },
];

const ADDED = 5000;
// 4 file-header meta rows + 1 hunk row + ADDED body rows.
const TOTAL_ROWS = 4 + 1 + ADDED;
const FAKE_DIFF = [
  "diff --git a/bun.lock b/bun.lock",
  "new file mode 100644",
  "--- /dev/null",
  "+++ b/bun.lock",
  `@@ -0,0 +1,${ADDED} @@`,
  ...Array.from({ length: ADDED }, (_, i) => `+    "pkg-${i}": ["pkg-${i}@1.0.${i}", "", {}, "sha512-${i}"],`),
  "",
].join("\n");

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await page.route("**/api/workspaces/*/git/status", async (route: Route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        isRepo: true,
        branch: "main",
        files: [{ path: "bun.lock", index: "?", worktree: "?", untracked: true }],
      }),
    }),
  );
  await page.route("**/api/workspaces/*/git/diff**", async (route: Route) =>
    route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ diff: FAKE_DIFF, binary: false }),
    }),
  );
});

test.describe("/diff pages in a very large diff (CC 2.1.341 parity)", () => {
  test("renders the first 2,000 rows, then more or all on request", async ({ page }) => {
    await mockChatBackend(page, FAKE_SESSION_ID, PRELUDE);
    await page.goto("/");

    const composer = page.getByTestId("prompt-input");
    await expect(composer).toBeVisible({ timeout: 15_000 });
    await composer.fill("/diff");
    await page.getByTestId("prompt-send").click();

    await expect(page.getByTestId("diff-overlay-file-list")).toContainText("bun.lock", { timeout: 5_000 });

    const rows = page.getByTestId("diff-row");
    await expect(rows).toHaveCount(2000, { timeout: 5_000 });
    const footer = page.getByTestId("diff-truncated");
    await expect(footer).toContainText("Showing 2,000 of 5,005 lines.");
    await expect(page.getByTestId("diff-show-more")).toHaveText("Show 2,000 more");
    await expect(page.getByTestId("diff-show-all")).toHaveText("Show all 5,005 lines");

    // Scroll the footer into view for the in-context shot.
    await footer.scrollIntoViewIfNeeded();
    await page.waitForTimeout(300);
    await page.screenshot({ path: resolve(SHOTS_DIR, "diff-large.png"), fullPage: false });

    await page.getByTestId("diff-show-more").click();
    await expect(rows).toHaveCount(4000);
    await expect(footer).toContainText("Showing 4,000 of 5,005 lines.");
    // Fewer than a page left: only "Show all" remains.
    await expect(page.getByTestId("diff-show-more")).toHaveCount(0);

    await page.getByTestId("diff-show-all").click();
    await expect(rows).toHaveCount(TOTAL_ROWS);
    await expect(footer).toHaveCount(0);
  });
});
