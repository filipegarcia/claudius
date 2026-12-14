import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

/**
 * CC 2.1.345 — "Changed /release-notes to /changelog, which shows what's new
 * since your last update and can be searched; the old name still works".
 *
 * Same fixture approach as whats-new.spec.ts: the real
 * `public/release-notes.json` depends on this checkout's git tags, so a fixed
 * one is swapped in. Versions are tiny (v0.0.1.x) so they always sit at or
 * below the running build's version.
 */
const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.346");
mkdirSync(SHOTS_DIR, { recursive: true });

const FIXTURE = {
  version: 1,
  head: null,
  releases: [
    {
      tag: "v0.0.1.3",
      previous: "v0.0.1.2",
      date: "2026-11-10T07:43:41Z",
      commits: [
        { sha: "c3000001", subject: "feat(chat): show the rename shortcut on hover" },
        { sha: "c3000002", subject: "fix(composer): keep the draft when switching sessions" },
      ],
    },
    {
      tag: "v0.0.1.2",
      previous: "v0.0.1.1",
      date: "2026-11-09T07:43:41Z",
      commits: [{ sha: "c2000001", subject: "chore: refresh analytics [skip ci]" }],
    },
    {
      tag: "v0.0.1.1",
      previous: "v0.0.1.0",
      date: "2026-11-08T07:43:41Z",
      commits: [{ sha: "c1000001", subject: "fix(files): stop the tree flickering" }],
    },
  ],
};

test.describe("/changelog (CC 2.1.345)", () => {
  test.beforeEach(async ({ page }) => {
    await page.route("**/release-notes.json", (route) => route.fulfill({ json: FIXTURE }));
    // The user updated FROM v0.0.1.1 — everything after it is new to them.
    await page.addInitScript(() => {
      window.localStorage.setItem("claudius.whatsNew.previousSeen", "0.0.1.1");
    });
  });

  test("typing /changelog opens the changelog: new-since markers and search", async ({ page }) => {
    await activateClaudiusWorkspace(page);
    await page.goto("/");
    // Bind-first wait, see whats-new.spec.ts: a navigation that starts
    // before the chat binds its session can be replaced back to the chat URL.
    await expect(page).toHaveURL(/[?&]session=/);

    const composer = page.getByTestId("prompt-input");
    await expect(composer).toBeVisible({ timeout: 15_000 });
    await composer.fill("/changelog");
    // The open slash picker completes on the first Enter; the second runs it.
    await composer.press("Enter");
    await expect(composer).toHaveValue("/changelog ");
    await composer.press("Enter");
    await expect(page).toHaveURL(/\/release-notes$/, { timeout: 30_000 });
    await expect(page.getByTestId("changelog-title")).toHaveText("Changelog");

    const history = page.getByTestId("release-notes-history").getByTestId("release-note");
    await expect(history).toHaveCount(2);
    await expect(history.nth(0)).toHaveAttribute("data-tag", "v0.0.1.3");
    await expect(history.nth(1)).toHaveAttribute("data-tag", "v0.0.1.1");
    // Only the release after the user's last update is marked.
    await expect(history.nth(0).getByTestId("release-notes-new-since")).toBeVisible();
    await expect(history.nth(1).getByTestId("release-notes-new-since")).toHaveCount(0);
    await expect(page.getByTestId("release-notes-new-summary")).toContainText(
      "1 new since your last update (v0.0.1.1)",
    );

    await page.screenshot({ path: resolve(SHOTS_DIR, "changelog.png"), fullPage: false });

    const search = page.getByTestId("release-notes-search");
    // Entry text, case-insensitive.
    await search.fill("FLICKER");
    await expect(history).toHaveCount(1);
    await expect(history.nth(0)).toHaveAttribute("data-tag", "v0.0.1.1");

    // A maintenance release (hidden by default) is found by its version.
    await search.fill("0.0.1.2");
    await expect(history).toHaveCount(1);
    await expect(history.nth(0)).toHaveAttribute("data-tag", "v0.0.1.2");
    await expect(history.nth(0)).toContainText("Maintenance release");
    await expect(history.nth(0).getByTestId("release-notes-new-since")).toBeVisible();

    // Regex metacharacters are literal text.
    await search.fill("(a+)+$");
    await expect(page.getByTestId("release-notes-no-matches")).toBeVisible();
    await expect(page.getByTestId("release-notes-history")).toHaveCount(0);

    await search.fill("");
    await expect(history).toHaveCount(2);
  });

  test("the old /release-notes name still works", async ({ page }) => {
    await activateClaudiusWorkspace(page);
    await page.goto("/");
    await expect(page).toHaveURL(/[?&]session=/);

    const composer = page.getByTestId("prompt-input");
    await expect(composer).toBeVisible({ timeout: 15_000 });
    await composer.fill("/release-notes");
    // The picker completes the old name to the new one…
    await composer.press("Enter");
    await expect(composer).toHaveValue("/changelog ");
    // …and typing the old name in full, past the picker, runs it directly.
    await composer.fill("/release-notes ");
    await composer.press("Enter");
    await expect(page).toHaveURL(/\/release-notes$/, { timeout: 30_000 });
    await expect(page.getByTestId("changelog-title")).toHaveText("Changelog");
  });

  test("the /changelog URL forwards to the page", async ({ page }) => {
    await page.goto("/changelog");
    await expect(page).toHaveURL(/\/release-notes$/, { timeout: 30_000 });
    await expect(page.getByTestId("release-notes-search")).toBeVisible();
  });
});
