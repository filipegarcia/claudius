/**
 * CC 2.1.352 parity — "Added a warning at startup when CLAUDE_CONFIG_DIR
 * starts with `~`: it isn't expanded, so each project gets its own config
 * folder".
 *
 * Claudius passes CLAUDE_CONFIG_DIR to the engine unchanged, and the engine
 * runs in each workspace, so `~/claude-work` names a `~` folder inside every
 * project. `GET /api/claudemd` now reports it on the user scope
 * (`configDirTilde`, unit-tested in
 * tests/unit/cc-parity-2.1.352-config-dir-tilde.test.ts), and Memory → User
 * shows a warning with the absolute path to use instead.
 *
 * The claudemd API is mocked, because the dev server's env is fixed at boot.
 *
 * Screenshot target: docs/cc-parity/2.1.352/memory-config-dir-tilde.png
 */

import { mkdirSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.352");
mkdirSync(SHOTS_DIR, { recursive: true });

const CWD = process.cwd();
const USER_PATH = `${CWD}/~/claude-work/CLAUDE.md`;
const USER_DISPLAY = USER_PATH;
const USER_CONTENT = "# Work profile\n\nPrefer small, reviewable commits.\n";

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
              {
                scope: "user",
                path: USER_PATH,
                exists: true,
                segments: [{ scope: "import", source: "(inline)", content: USER_CONTENT, depth: 0 }],
              },
              { scope: "project", path: `${CWD}/CLAUDE.md`, exists: false, segments: [] },
              { scope: "project-claude", path: `${CWD}/.claude/CLAUDE.md`, exists: false, segments: [] },
              { scope: "local", path: `${CWD}/CLAUDE.local.md`, exists: false, segments: [] },
            ],
            totalChars: USER_CONTENT.length,
          }),
        });
      }
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          cwd: CWD,
          scopes: [
            {
              scope: "user",
              path: USER_PATH,
              displayPath: USER_DISPLAY,
              configDirTilde: { value: "~/claude-work", suggested: `${homedir()}/claude-work` },
              editable: false,
              readOnlyReason:
                "Read-only: CLAUDE_CONFIG_DIR starts with ~, so this isn't the file Claude Code loads. Set it to a full path and restart Claudius to edit it here.",
              exists: true,
              content: USER_CONTENT,
              writable: true,
            },
            { scope: "project", path: `${CWD}/CLAUDE.md`, exists: false, content: "", writable: true },
            { scope: "project-claude", path: `${CWD}/.claude/CLAUDE.md`, exists: false, content: "", writable: true },
            { scope: "local", path: `${CWD}/CLAUDE.local.md`, exists: false, content: "", writable: true },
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

test.describe("Memory warns when CLAUDE_CONFIG_DIR starts with ~ (CC 2.1.352)", () => {
  test("explains the ~ isn't expanded and suggests a full path", async ({ page }) => {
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
    await page.getByRole("radio", { name: "Account" }).click();
    await page.getByTestId("claudemd-scope-user").click();

    const notice = page.getByTestId("claudemd-config-dir-tilde-notice");
    await expect(notice).toBeVisible({ timeout: 15_000 });
    await expect(notice).toContainText("CLAUDE_CONFIG_DIR is ~/claude-work");
    await expect(notice).toContainText("isn't expanded");
    await expect(notice).toContainText(`${homedir()}/claude-work`);
    // The stranded-files notice would name the wrong folder, so it stays off.
    await expect(page.getByTestId("claudemd-config-dir-notice")).toHaveCount(0);
    // Not dismissible: it's a misconfiguration, warned about at every start upstream.
    await expect(notice.getByRole("button")).toHaveCount(0);
    // The file opens read-only: saving would create a literal `~` folder.
    await expect(page.getByTestId("claudemd-encoding-notice")).toContainText("CLAUDE_CONFIG_DIR starts with ~");
    await expect(page.getByTestId("claudemd-save")).toBeDisabled();

    // Only on the User tab.
    await page.getByRole("radio", { name: "Workspace" }).click();
    await page.getByTestId("claudemd-scope-project").click();
    await expect(notice).toHaveCount(0);
    await page.getByRole("radio", { name: "Account" }).click();
    await page.getByTestId("claudemd-scope-user").click();
    await expect(notice).toBeVisible();

    await dismissUpdaterBanner(page);
    await page.waitForTimeout(300);
    await page.screenshot({ path: resolve(SHOTS_DIR, "memory-config-dir-tilde.png"), fullPage: false });
  });
});
