/**
 * CC 2.1.334 parity — "Fixed /memory naming ~/.claude/CLAUDE.md when
 * CLAUDE_CONFIG_DIR points elsewhere."
 *
 * With no account profile active, Claudius hands the engine the host env —
 * including CLAUDE_CONFIG_DIR — so the engine loads
 * `<CLAUDE_CONFIG_DIR>/CLAUDE.md`. The Memory page used to hard-code
 * `~/.claude/CLAUDE.md` both server-side (which file it edits) and in the
 * User tab's hint. `GET /api/claudemd` now resolves the user scope from
 * CLAUDE_CONFIG_DIR and returns a `~`-abbreviated `displayPath`, which the
 * page shows in the User tab's tooltip and the path bar.
 *
 * This spec mocks the claudemd API with a user scope under a non-default
 * config dir, switches the page to the Account scope, and asserts the User
 * tab and the path bar name that file instead of `~/.claude/CLAUDE.md`.
 *
 * Screenshot target: docs/cc-parity/2.1.334/memory-config-dir.png
 */

import { mkdirSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.334");
mkdirSync(SHOTS_DIR, { recursive: true });

const CWD = process.cwd();
const USER_PATH = `${homedir()}/.config/claude-work/CLAUDE.md`;
const USER_DISPLAY = "~/.config/claude-work/CLAUDE.md";
const USER_CONTENT = "# Work profile\n\nPrefer small, reviewable commits.\nAlways run the linter before pushing.\n";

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

test.describe("Memory page user CLAUDE.md under CLAUDE_CONFIG_DIR (CC 2.1.334)", () => {
  test("names the resolved config-dir CLAUDE.md, not ~/.claude/CLAUDE.md", async ({ page }) => {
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

    // The user CLAUDE.md lives under the Account scope.
    await page.getByRole("radio", { name: "Account" }).click();

    const userTab = page.getByTestId("claudemd-scope-user");
    await expect(userTab).toBeVisible();
    await expect(userTab).toHaveAttribute("title", USER_DISPLAY, { timeout: 15_000 });
    await expect(userTab).not.toHaveAttribute("title", "~/.claude/CLAUDE.md");

    const editor = page.getByTestId("claudemd-editor");
    await expect(editor).toHaveValue(USER_CONTENT);

    const pathBar = page.getByTestId("claudemd-active-path");
    await expect(pathBar).toHaveText(USER_DISPLAY);
    await expect(pathBar).toHaveAttribute("title", USER_PATH);

    await dismissUpdaterBanner(page);
    await page.waitForTimeout(300);
    await page.screenshot({ path: resolve(SHOTS_DIR, "memory-config-dir.png"), fullPage: false });
  });
});
