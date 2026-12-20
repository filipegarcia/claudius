/**
 * CC 2.1.335 parity — "Fixed `/diff` leaving out blank lines and showing
 * wrong line numbers when git's `diff.suppressBlankEmpty` is on" and "Fixed
 * added and removed line counts … leaving out changed lines that begin with
 * `++` or `--`".
 *
 * `DiffViewer` (rendered by the `/diff` overlay and the git page) now uses
 * the hunk-aware parser in `lib/shared/unified-diff.ts`: a blank context line
 * printed as `""` keeps its row and line numbers, and content lines such as
 * a removed `-- old sql comment` (printed `--- old sql comment`) or an added
 * `++ new plus` (printed `+++ new plus`) are no longer swallowed as file
 * headers.
 *
 * The mocked diff is verbatim `git -c diff.suppressBlankEmpty=true diff`
 * output from a scratch repo.
 *
 * Screenshot target: docs/cc-parity/2.1.335/diff-blank-lines.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.335");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000002335df1";

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-init-335df", model: "claude-sonnet-4-6" } },
  userText("u-1", "Tidy up the SQL comments in q.sql"),
  { type: "replay_done", hasMoreAbove: false },
];

// Note the bare "" after `--- old sql comment`: that is the blank context
// line (old 3 / new 2) as git prints it with diff.suppressBlankEmpty=true.
const FAKE_DIFF = [
  "diff --git a/q.sql b/q.sql",
  "index 2585a9b..c041cec 100644",
  "--- a/q.sql",
  "+++ b/q.sql",
  "@@ -1,6 +1,6 @@",
  " select 1;",
  "--- old sql comment",
  "",
  " select 2;",
  "-++ plus line",
  "+++ new plus",
  "+-- new sql comment",
  " keep",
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
        files: [{ path: "q.sql", index: " ", worktree: "M", untracked: false }],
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

test.describe("/diff keeps blank lines and `--`/`++` content (CC 2.1.335 parity)", () => {
  test("renders every body row with correct kinds and line numbers", async ({ page }) => {
    await mockChatBackend(page, FAKE_SESSION_ID, PRELUDE);
    await page.goto("/");

    const composer = page.getByTestId("prompt-input");
    await expect(composer).toBeVisible({ timeout: 15_000 });
    await composer.fill("/diff");
    // Enter would be intercepted by the slash-autocomplete menu.
    await page.getByTestId("prompt-send").click();

    await expect(page.getByTestId("diff-overlay-file-list")).toContainText("q.sql", { timeout: 5_000 });

    const rows = page.getByTestId("diff-row");
    // 4 file-header meta rows + 1 hunk + 8 body rows. The old parser
    // dropped the "" row and turned `--- old sql comment` / `+++ new plus`
    // into meta rows.
    await expect(rows).toHaveCount(13, { timeout: 5_000 });

    const body = page.locator('[data-testid="diff-row"]:not([data-kind="meta"]):not([data-kind="hunk"])');
    await expect(body).toHaveCount(8);

    const expected: Array<[kind: string, oldLine: string | null, newLine: string | null, text: string]> = [
      ["context", "1", "1", "select 1;"],
      ["del", "2", null, "-- old sql comment"],
      ["context", "3", "2", ""],
      ["context", "4", "3", "select 2;"],
      ["del", "5", null, "++ plus line"],
      ["add", null, "4", "++ new plus"],
      ["add", null, "5", "-- new sql comment"],
      ["context", "6", "6", "keep"],
    ];
    for (const [i, [kind, oldLine, newLine, text]] of expected.entries()) {
      const row = body.nth(i);
      await expect(row).toHaveAttribute("data-kind", kind);
      if (oldLine) await expect(row).toHaveAttribute("data-old-line", oldLine);
      else await expect(row).not.toHaveAttribute("data-old-line");
      if (newLine) await expect(row).toHaveAttribute("data-new-line", newLine);
      else await expect(row).not.toHaveAttribute("data-new-line");
      if (text) await expect(row).toContainText(text);
    }

    // Only the two real file headers start with `---`/`+++`.
    const meta = page.locator('[data-testid="diff-row"][data-kind="meta"]');
    await expect(meta).toHaveCount(4);
    await expect(meta.nth(2)).toContainText("--- a/q.sql");
    await expect(meta.nth(3)).toContainText("+++ b/q.sql");

    await page.waitForTimeout(300);
    await page.screenshot({ path: resolve(SHOTS_DIR, "diff-blank-lines.png"), fullPage: false });
  });
});
