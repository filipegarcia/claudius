/**
 * CC 2.1.349 parity — "[VSCode] Added a one-time notice when
 * ~/.claude/CLAUDE.md no longer loads because CLAUDE_CONFIG_DIR is set".
 *
 * Since CC 2.1.347 the engine stops loading `~/.claude` instructions when
 * CLAUDE_CONFIG_DIR points elsewhere. The Memory page already edits the
 * override's CLAUDE.md (CC 2.1.334). Now `GET /api/claudemd` also lists the
 * `~/.claude` files left behind (`strandedDefaults`, unit-tested in
 * tests/unit/cc-parity-2.1.350-config-dir-stranded.test.ts), and the User tab
 * shows a dismissible notice. Dismissing it is remembered per config folder.
 *
 * The claudemd API is mocked, because the dev server's env is fixed at boot.
 *
 * Screenshot target: docs/cc-parity/2.1.350/memory-config-dir-notice.png
 */

import { mkdirSync } from "node:fs";
import { homedir } from "node:os";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.350");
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
              strandedDefaults: ["~/.claude/CLAUDE.md", "~/.claude/rules/"],
              configDirDisplay: "~/.config/claude-work",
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

test.afterEach(async ({ page }) => {
  await page.evaluate(() => window.localStorage.removeItem("claudius.memory.configDirNoticeDismissed")).catch(() => {});
});

test.describe("Memory page notice for ~/.claude files CLAUDE_CONFIG_DIR strands (CC 2.1.349)", () => {
  test("tells the user ~/.claude/CLAUDE.md isn't loaded, once", async ({ page }) => {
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

    const notice = page.getByTestId("claudemd-config-dir-notice");
    await expect(notice).toBeVisible({ timeout: 15_000 });
    await expect(notice).toContainText("~/.claude/CLAUDE.md");
    await expect(notice).toContainText("~/.claude/rules/");
    await expect(notice).toContainText("aren't loaded any more");
    await expect(notice).toContainText("~/.config/claude-work");
    await expect(page.getByTestId("claudemd-active-path")).toHaveText(USER_DISPLAY);

    await dismissUpdaterBanner(page);
    await page.waitForTimeout(300);
    await page.screenshot({ path: resolve(SHOTS_DIR, "memory-config-dir-notice.png"), fullPage: false });

    // One-time: dismissing it keeps it hidden across a reload for this folder.
    await page.getByTestId("claudemd-config-dir-notice-dismiss").click();
    await expect(notice).toHaveCount(0);
    await page.reload();
    await page.getByRole("radio", { name: "Account" }).click();
    await page.getByTestId("claudemd-scope-user").click();
    await expect(page.getByTestId("claudemd-active-path")).toHaveText(USER_DISPLAY, { timeout: 15_000 });
    await expect(page.getByTestId("claudemd-config-dir-notice")).toHaveCount(0);
  });
});
