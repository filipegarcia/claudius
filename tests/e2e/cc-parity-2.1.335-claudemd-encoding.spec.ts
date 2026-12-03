/**
 * CC 2.1.335 parity — "Fixed `/import` destroying an existing `CLAUDE.md`
 * that isn't saved as UTF-8."
 *
 * The Memory page saves CLAUDE.md through `writeScope`, which used to write
 * UTF-8 unconditionally — a Windows-1252 `é` became U+FFFD on the next save.
 * `GET /api/claudemd` now sniffs each file's encoding: UTF-8, UTF-8 with BOM
 * and UTF-16LE round-trip in their own encoding, and anything else comes back
 * `editable: false` with a `readOnlyReason`. The page then shows that reason
 * above the editor, makes the editor read-only and keeps Save disabled.
 *
 * This spec mocks the claudemd API with a project CLAUDE.md in Windows-1252
 * and asserts the encoding notice, the read-only editor and the disabled Save.
 *
 * Screenshot target: docs/cc-parity/2.1.335/claudemd-encoding.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.335");
mkdirSync(SHOTS_DIR, { recursive: true });

const CWD = process.cwd();
const PROJECT_PATH = `${CWD}/CLAUDE.md`;
const PROJECT_CONTENT =
  "# Café conventions\n\n- Keep résumé exports in docs/\n- Use the naïve parser only for tests\n";
const REASON =
  "This CLAUDE.md isn't saved as UTF-8 (likely Windows-1252, Shift-JIS or GBK). Claudius opens it read-only so saving can't corrupt it.";

async function mockClaudeMdBackend(page: Page): Promise<void> {
  await page.route(
    (url) => url.pathname === "/api/claudemd",
    async (route: Route) => {
      const req = route.request();
      if (req.method() !== "GET") return route.fallback();
      const url = new URL(req.url());
      if (url.searchParams.get("resolved") === "1") {
        return route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify({
            cwd: CWD,
            scopes: [
              { scope: "user", path: "~/.claude/CLAUDE.md", exists: false, segments: [] },
              {
                scope: "project",
                path: PROJECT_PATH,
                exists: true,
                segments: [{ scope: "import", source: "(inline)", content: PROJECT_CONTENT, depth: 0 }],
              },
              { scope: "project-claude", path: `${CWD}/.claude/CLAUDE.md`, exists: false, segments: [] },
              { scope: "local", path: `${CWD}/CLAUDE.local.md`, exists: false, segments: [] },
            ],
            totalChars: PROJECT_CONTENT.length,
          }),
        });
      }
      const fresh = { exists: false, content: "", writable: true, encoding: "utf-8", encodingLabel: "UTF-8", editable: true };
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          cwd: CWD,
          scopes: [
            { scope: "user", path: "~/.claude/CLAUDE.md", displayPath: "~/.claude/CLAUDE.md", ...fresh },
            {
              scope: "project",
              path: PROJECT_PATH,
              exists: true,
              content: PROJECT_CONTENT,
              writable: true,
              encoding: "unsupported",
              encodingLabel: "non-UTF-8",
              editable: false,
              readOnlyReason: REASON,
            },
            { scope: "project-claude", path: `${CWD}/.claude/CLAUDE.md`, ...fresh },
            { scope: "local", path: `${CWD}/CLAUDE.local.md`, ...fresh },
          ],
        }),
      });
    },
  );

  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "GET") return route.fallback();
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify([]) });
  });
}

/**
 * The app-wide updater banner reflects the dev machine's real updater state
 * (not mocked here) and has nothing to do with this feature — dismiss it so
 * the screenshot shows the page chrome without unrelated noise.
 */
async function dismissUpdaterBanner(page: Page): Promise<void> {
  const dismiss = page.getByRole("button", { name: /^Dismiss (updater error|update-feed notice|for this session|for 24 hours|until a newer version is available)$/ });
  for (let i = 0; i < 3 && (await dismiss.count()) > 0; i++) {
    await dismiss.first().click().catch(() => {});
  }
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.describe("Memory page non-UTF-8 CLAUDE.md (CC 2.1.335)", () => {
  test("opens a Windows-1252 CLAUDE.md read-only with an encoding notice", async ({ page }) => {
    test.setTimeout(60_000);
    await mockClaudeMdBackend(page);

    const { activeId } = (await page.request.get("/api/workspaces").then((r) => r.json())) as {
      activeId: string | null;
    };
    expect(activeId, "an active workspace").toBeTruthy();

    const claudemdLoaded = page.waitForResponse(
      (r) => new URL(r.url()).pathname === "/api/claudemd" && !r.url().includes("resolved=1"),
    );
    await page.goto(`/${activeId}/memory`);
    await claudemdLoaded;

    // Project CLAUDE.md is the default tab in the Workspace scope.
    await expect(page.getByTestId("claudemd-scope-project")).toBeVisible();

    const notice = page.getByTestId("claudemd-encoding-notice");
    await expect(notice).toBeVisible({ timeout: 15_000 });
    await expect(notice).toHaveText(REASON);

    const editor = page.getByTestId("claudemd-editor");
    await expect(editor).toHaveValue(PROJECT_CONTENT);
    await expect(editor).not.toBeEditable();
    // Typing doesn't change the draft, so Save never enables.
    await editor.focus();
    await page.keyboard.type("x");
    await expect(editor).toHaveValue(PROJECT_CONTENT);
    await expect(page.getByTestId("claudemd-save")).toBeDisabled();

    // Other scopes stay editable and show no notice.
    await page.getByTestId("claudemd-scope-local").click();
    await expect(notice).toHaveCount(0);
    await expect(editor).toBeEditable();
    await page.getByTestId("claudemd-scope-project").click();
    await expect(notice).toBeVisible();

    await dismissUpdaterBanner(page);
    await page.waitForTimeout(300);
    await page.screenshot({ path: resolve(SHOTS_DIR, "claudemd-encoding.png"), fullPage: false });
  });
});
