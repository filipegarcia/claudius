/**
 * Claude Code 2.1.348 parity — "Improved Remote Control and cloud sessions on
 * desktop and web: they now show how far the branch is behind its base, and
 * when its pull request has new commits to pull".
 *
 * Claudius's Git page showed ↑/↓ only against the branch's own upstream, so
 * a feature branch in sync with `origin/<branch>` looked current while `main`
 * moved on. Beside the PR badge it now shows "↓N behind <base>" and, when the
 * open PR's head has commits the branch lacks, "New commits to pull".
 *
 * `git/status` and `git/pr-status` are mocked (the real divergence logic is
 * covered against real repos in tests/unit/cc-parity-2.1.348-base-divergence).
 *
 * Screenshot target: docs/cc-parity/2.1.348/git-behind-base.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.348");
mkdirSync(SHOTS_DIR, { recursive: true });

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

async function claudiusWorkspace(page: Page) {
  const cwd = process.cwd();
  const list = (await (await page.request.get("/api/workspaces")).json()) as {
    workspaces: { id: string; name: string; rootPath: string }[];
  };
  const ws = list.workspaces.find((w) => w.name === "claudius") ?? list.workspaces.find((w) => w.rootPath === cwd);
  expect(ws, "the claudius workspace").toBeTruthy();
  return ws!;
}

async function mockGit(
  page: Page,
  wsId: string,
  base: null | { behind: number; ahead: number; prHasNewCommits: boolean },
) {
  await page.route(`**/api/workspaces/${wsId}/git/status*`, (route) =>
    route.fulfill({
      json: {
        isRepo: true,
        repoRoot: process.cwd(),
        // A named branch: the real server only reports `head` when detached.
        branch: "fix/flaky-login",
        ahead: 0,
        behind: 0,
        files: [
          { path: "tests/e2e/login.spec.ts", index: " ", worktree: "M", untracked: false },
          { path: "src/auth/LoginForm.tsx", index: " ", worktree: "M", untracked: false },
        ],
      },
    }),
  );
  await page.route(`**/api/workspaces/${wsId}/git/pr-status*`, (route) =>
    route.fulfill({
      json: {
        badge: {
          host: "github",
          number: 482,
          url: "https://github.com/acme/web/pull/482",
          title: "Fix the flaky login test",
          state: "open",
          checks: "passing",
          baseRefName: "main",
          headRefOid: "9b1d3a7c5e2f4a6b8c0d1e2f3a4b5c6d7e8f9a0b",
        },
        base: base && { base: "main", baseRef: "origin/main", ...base },
      },
    }),
  );
}

test("the git page shows how far the branch is behind its base and that the PR has commits to pull", async ({
  page,
}) => {
  const ws = await claudiusWorkspace(page);
  await mockGit(page, ws.id, { behind: 7, ahead: 2, prHasNewCommits: true });
  await page.goto(`/${ws.id}/git`);

  await expect(page.getByTestId("pr-badge")).toBeVisible({ timeout: 20_000 });
  const behind = page.getByTestId("git-behind-base");
  await expect(behind).toHaveText("↓7 behind main");
  await expect(behind).toHaveAttribute("title", /7 commits behind origin\/main, as of the last fetch/);
  const fresh = page.getByTestId("git-pr-new-commits");
  await expect(fresh).toHaveText("New commits");
  // The toolbar stays on-screen at 1280px.
  await expect(page.getByRole("button", { name: "Rollback" })).toBeInViewport();
  await expect(fresh).toHaveAttribute("title", /Fetch, then Pull/);
  // The upstream ↑/↓ chip stays hidden — the branch is in sync with its own remote.
  await expect(page.getByText("↑0 ↓0")).toHaveCount(0);
  // The adjacent "Open in new window" button also names this file.
  await expect(
    page
      .getByRole("button", { name: /LoginForm\.tsx/ })
      .and(page.locator('[data-change-row="worktree:src/auth/LoginForm.tsx"]')),
  ).toBeVisible();

  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "git-behind-base.png"), fullPage: false });
});

test("no chips when the branch is level with its base and the PR has nothing new", async ({ page }) => {
  const ws = await claudiusWorkspace(page);
  await mockGit(page, ws.id, { behind: 0, ahead: 2, prHasNewCommits: false });
  await page.goto(`/${ws.id}/git`);

  await expect(page.getByTestId("pr-badge")).toBeVisible({ timeout: 20_000 });
  await expect(page.getByTestId("git-behind-base")).toHaveCount(0);
  await expect(page.getByTestId("git-pr-new-commits")).toHaveCount(0);
});
