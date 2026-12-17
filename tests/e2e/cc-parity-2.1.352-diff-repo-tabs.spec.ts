/**
 * CC 2.1.352 — "Added tabs to /diff for your session's repositories, such as
 * one added with /add-dir, and /diff support for sessions started in a folder
 * that holds several repositories".
 *
 * `DiffOverlay` now asks `git/repos` which repositories the session can see
 * and, when there's more than one, shows a tab strip above the file list.
 * Picking a tab re-fetches `git/status` / `git/diff` with `?repo=<id>` — an
 * opaque id the server looks up in its own list (unit-tested in
 * tests/unit/cc-parity-2.1.352-diff-repos.test.ts).
 *
 * The git routes are mocked here so the content is deterministic: the first
 * (default, no `?repo=`) request returns the primary repo's files, the
 * `?repo=root:0` request returns the add-dir repo's files. Unknown ids 404,
 * like the real routes do for a stale positional id.
 *
 * Screenshot target: docs/cc-parity/2.1.352/diff-repo-tabs.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.352");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-1111-2222-3333-000000002352";

type SdkEvent = Record<string, unknown>;

function sseBody(events: SdkEvent[]): string {
  return events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("");
}

async function mockChatBackend(page: Page): Promise<void> {
  const events: SdkEvent[] = [
    { type: "ready", sessionId: FAKE_SESSION_ID },
    { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-init-0", model: "claude-sonnet-4-6" } },
    { type: "replay_done", hasMoreAbove: false },
  ];
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "POST") return route.fallback();
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ id: FAKE_SESSION_ID }) });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/stream*`, async (route: Route) => {
    return route.fulfill({
      status: 200,
      headers: { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" },
      body: sseBody(events),
    });
  });
  await page.route("**/api/sessions/open-tabs*", async (route: Route) => {
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ activeId: null, tabs: [] }) });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/pending-prompts`, async (route: Route) => {
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ asks: [], permissions: [] }) });
  });
  await page.route("**/api/limits*", async (route: Route) => {
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ limits: { sessionUsd: 0, projectDailyUsd: 0 } }) });
  });
}

function fakeDiff(path: string, line: string): string {
  return [
    `diff --git a/${path} b/${path}`,
    "index 1111111..2222222 100644",
    `--- a/${path}`,
    `+++ b/${path}`,
    "@@ -1,3 +1,4 @@",
    " export function example() {",
    `+  ${line}`,
    "   return 1;",
    " }",
    "",
  ].join("\n");
}

const REPO_FILES: Record<string, { path: string; line: string }[]> = {
  primary: [{ path: "app/page.tsx", line: "// primary repo change" }],
  "root:0": [
    { path: "src/client.ts", line: "// change in the /add-dir repo" },
    { path: "src/retry.ts", line: "// retry tweak" },
  ],
  "nested:0": [{ path: "api/server.ts", line: "// api repo change" }],
  "nested:1": [{ path: "web/index.ts", line: "// web repo change" }],
};

async function openDiff(page: Page): Promise<void> {
  await mockChatBackend(page);
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });
  await composer.fill("/diff");
  await page.getByTestId("prompt-send").click();
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);

  await page.route("**/api/workspaces/*/git/repos", async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        repos: [
          { id: "primary", label: "claudius", source: "primary" },
          { id: "root:0", label: "shared-sdk", source: "settings" },
        ],
      }),
    });
  });
  await page.route("**/api/workspaces/*/git/status*", async (route: Route) => {
    const repo = new URL(route.request().url()).searchParams.get("repo") ?? "primary";
    const files = REPO_FILES[repo];
    if (!files) {
      return route.fulfill({ status: 404, contentType: "application/json", body: JSON.stringify({ error: "repository not found" }) });
    }
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        isRepo: true,
        branch: "main",
        files: files.map((f) => ({ path: f.path, index: " ", worktree: "M", untracked: false })),
      }),
    });
  });
  await page.route("**/api/workspaces/*/git/diff**", async (route: Route) => {
    const params = new URL(route.request().url()).searchParams;
    const repo = params.get("repo") ?? "primary";
    const file = REPO_FILES[repo]?.find((f) => f.path === params.get("path"));
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ diff: file ? fakeDiff(file.path, file.line) : "", binary: false }),
    });
  });
});

test.describe("CC 2.1.352 — /diff tabs for the session's repositories", () => {
  test("switches the diff overlay between the primary repo and an /add-dir repo", async ({ page }) => {
    await mockChatBackend(page);
    await page.goto("/");

    const composer = page.getByTestId("prompt-input");
    await expect(composer).toBeVisible({ timeout: 15_000 });
    await composer.fill("/diff");
    await page.getByTestId("prompt-send").click();

    const tabs = page.getByTestId("diff-repo-tabs");
    await expect(tabs).toBeVisible({ timeout: 5_000 });
    const primaryTab = page.getByTestId("diff-repo-tab-primary");
    const addDirTab = page.getByTestId("diff-repo-tab-root:0");
    await expect(primaryTab).toHaveText("claudius");
    await expect(addDirTab).toHaveText("shared-sdk");
    await expect(primaryTab).toHaveAttribute("aria-selected", "true");
    await expect(addDirTab).toHaveAttribute("aria-selected", "false");

    // Default (first tab) shows the primary repo's changes.
    const fileList = page.getByTestId("diff-overlay-file-list");
    await expect(fileList).toContainText("app/page.tsx");
    await expect(page.getByText("primary repo change")).toBeVisible({ timeout: 5_000 });

    // Picking the /add-dir repo re-fetches its status + diff with ?repo=root:0.
    const statusReq = page.waitForRequest((r) => r.url().includes("/git/status?repo=root%3A0"));
    await addDirTab.click();
    await statusReq;
    await expect(addDirTab).toHaveAttribute("aria-selected", "true");
    await expect(primaryTab).toHaveAttribute("aria-selected", "false");
    await expect(fileList).toContainText("src/client.ts");
    await expect(fileList).toContainText("src/retry.ts");
    await expect(fileList).not.toContainText("app/page.tsx");
    await expect(page.getByText("change in the /add-dir repo")).toBeVisible({ timeout: 5_000 });

    await page.waitForTimeout(300);
    await page.screenshot({ path: resolve(SHOTS_DIR, "diff-repo-tabs.png"), fullPage: false });
  });

  test("a folder holding several repositories opens on the first one", async ({ page }) => {
    // The workspace folder isn't a repo: no `primary` in the list. The overlay
    // asks for the first repo by id (the routes never fall back on their own,
    // so the full Git page still says the folder isn't a repository).
    await page.route("**/api/workspaces/*/git/repos", async (route: Route) => {
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          repos: [
            { id: "nested:0", label: "api", source: "nested" },
            { id: "nested:1", label: "web", source: "nested" },
          ],
        }),
      });
    });
    const statusReq = page.waitForRequest((r) => r.url().includes("/git/status?repo=nested%3A0"));
    await mockChatBackend(page);
    await page.goto("/");

    const composer = page.getByTestId("prompt-input");
    await expect(composer).toBeVisible({ timeout: 15_000 });
    await composer.fill("/diff");
    await page.getByTestId("prompt-send").click();

    await statusReq;
    await expect(page.getByTestId("diff-repo-tab-nested:0")).toHaveAttribute("aria-selected", "true", { timeout: 5_000 });
    await expect(page.getByTestId("diff-overlay-file-list")).toContainText("api/server.ts");
    await page.getByTestId("diff-repo-tab-nested:1").click();
    await expect(page.getByTestId("diff-overlay-file-list")).toContainText("web/index.ts");
    await expect(page.getByText("This workspace isn't a git repository.")).toHaveCount(0);
  });

  test("a single repository shows no tab strip", async ({ page }) => {
    await page.route("**/api/workspaces/*/git/repos", async (route: Route) => {
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ repos: [{ id: "primary", label: "claudius", source: "primary" }] }),
      });
    });
    await mockChatBackend(page);
    await page.goto("/");

    const composer = page.getByTestId("prompt-input");
    await expect(composer).toBeVisible({ timeout: 15_000 });
    await composer.fill("/diff");
    await page.getByTestId("prompt-send").click();

    await expect(page.getByTestId("diff-overlay-file-list")).toContainText("app/page.tsx", { timeout: 5_000 });
    await expect(page.getByTestId("diff-repo-tabs")).toHaveCount(0);
  });

  test("a folder holding exactly one repository still shows which repo it is", async ({ page }) => {
    // Workspace folder isn't a repo; the one repo inside it is shown. Without
    // the strip there'd be no hint the diff is from `api/`, not the folder.
    await page.route("**/api/workspaces/*/git/repos", async (route: Route) => {
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ repos: [{ id: "nested:0", label: "api", source: "nested" }] }),
      });
    });
    const statusReq = page.waitForRequest((r) => r.url().includes("/git/status?repo=nested%3A0"));
    await openDiff(page);

    await statusReq;
    await expect(page.getByTestId("diff-repo-tabs")).toBeVisible({ timeout: 5_000 });
    const tab = page.getByTestId("diff-repo-tab-nested:0");
    await expect(tab).toHaveText("api");
    await expect(tab).toHaveAttribute("aria-selected", "true");
    await expect(tab).toHaveAttribute("title", "api — inside the workspace root");
    await expect(page.getByTestId("diff-overlay-file-list")).toContainText("api/server.ts");
    await expect(page.getByText("This workspace isn't a git repository.")).toHaveCount(0);
  });

  test("a tab whose repo went away (404) re-lists the repos and falls back to the first", async ({ page }) => {
    // The list still offers `root:1` (another repo added with /add-dir), but
    // by the time it's picked the dir was removed: its status 404s. The
    // overlay re-lists, the tab is gone, and the primary repo is shown again.
    let removed = false;
    let reposCalls = 0;
    await page.route("**/api/workspaces/*/git/repos", async (route: Route) => {
      reposCalls++;
      const repos = [{ id: "primary", label: "claudius", source: "primary" }];
      if (!removed) repos.push({ id: "root:1", label: "old-lib", source: "settings" });
      return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ repos }) });
    });
    page.on("request", (r) => {
      if (r.url().includes("/git/status?repo=root%3A1")) removed = true;
    });
    await openDiff(page);

    const staleTab = page.getByTestId("diff-repo-tab-root:1");
    await expect(staleTab).toBeVisible({ timeout: 5_000 });
    await expect(page.getByTestId("diff-overlay-file-list")).toContainText("app/page.tsx");
    const callsBefore = reposCalls;

    await staleTab.click();
    await expect(staleTab).toHaveCount(0, { timeout: 5_000 });
    expect(reposCalls).toBeGreaterThan(callsBefore);
    await expect(page.getByTestId("diff-repo-tabs")).toHaveCount(0);
    await expect(page.getByTestId("diff-overlay-file-list")).toContainText("app/page.tsx", { timeout: 5_000 });
    await expect(page.getByText("primary repo change")).toBeVisible({ timeout: 5_000 });
  });
});
