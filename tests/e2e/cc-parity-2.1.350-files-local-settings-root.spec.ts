/**
 * CC 2.1.349 — "Fixed skills and agents not loading from trusted folders
 * listed in `permissions.additionalDirectories` in
 * `.claude/settings.local.json`".
 *
 * The engine now honours that file. Claudius's own list of folders the agent
 * can read, which feeds the Files browser's roots (`listWorkspaceRoots`), only
 * read the project `settings.json`, so a folder listed only in
 * `settings.local.json` never showed up. It now does, badged
 * "settings.local.json".
 *
 * Real end to end: a scratch workspace whose `.claude/settings.local.json`
 * lists a second scratch folder. Nothing is mocked.
 *
 * Screenshot target: docs/cc-parity/2.1.350/files-local-settings-root.png
 */
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { test, expect } from "../helpers/test";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.350");
mkdirSync(SHOTS_DIR, { recursive: true });

test.describe("CC 2.1.349 — Files lists settings.local.json additionalDirectories", () => {
  test("a folder listed only in settings.local.json is a browsable root", async ({ page, baseURL }) => {
    const root = mkdtempSync(join(tmpdir(), "claudius-local-roots-"));
    // Fixed-name folder inside a temp parent so the root's label (and the
    // screenshot) is the same on every run.
    const extraParent = mkdtempSync(join(tmpdir(), "claudius-local-extra-"));
    const extra = join(extraParent, "team-shared-notes");
    mkdirSync(extra);
    writeFileSync(join(root, "README.md"), "# scratch project\n");
    writeFileSync(join(extra, "shared-notes.md"), "# notes kept outside the repo\n");
    mkdirSync(join(root, ".claude"), { recursive: true });
    writeFileSync(
      join(root, ".claude", "settings.local.json"),
      JSON.stringify({ permissions: { additionalDirectories: [extra] } }, null, 2),
    );

    const r = await page.request.post(`${baseURL}/api/workspaces`, {
      data: { name: `local-roots-${Date.now()}`, rootPath: root },
    });
    expect(r.ok(), "creating scratch workspace").toBeTruthy();
    const ws = (await r.json()) as { id: string };
    try {
      await page.request.post(`${baseURL}/api/workspaces/${ws.id}/select`);

      const roots = (await page.request
        .get(`${baseURL}/api/workspaces/${ws.id}/roots`)
        .then((res) => res.json())) as { roots: Array<{ id: string; source: string; absPath: string }> };
      expect(roots.roots.map((x) => x.source)).toEqual(["primary", "local-settings"]);

      await page.goto(`/${ws.id}/files`);
      const badge = page.getByTestId("files-root-source-extra:0");
      await expect(badge).toHaveText(/settings\.local\.json/i, { timeout: 15_000 });
      const group = page.getByRole("button", { name: new RegExp(basename(extra)) });
      await group.click();
      await expect(page.getByText("shared-notes.md")).toBeVisible();

      await page.waitForTimeout(150);
      await page.screenshot({ path: resolve(SHOTS_DIR, "files-local-settings-root.png"), fullPage: false });
    } finally {
      const list = (await page.request
        .get(`${baseURL}/api/workspaces`)
        .then((res) => res.json())
        .catch(() => ({ workspaces: [] }))) as { workspaces: Array<{ id: string; name: string }> };
      const claudius = list.workspaces.find((w) => w.name === "claudius");
      if (claudius) await page.request.post(`${baseURL}/api/workspaces/${claudius.id}/select`).catch(() => {});
      await page.request.delete(`${baseURL}/api/workspaces/${ws.id}`).catch(() => {});
      rmSync(root, { recursive: true, force: true });
      rmSync(extraParent, { recursive: true, force: true });
    }
  });
});
