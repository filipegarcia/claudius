/**
 * CC 2.1.347 parity — "Fixed Claude overwriting saved memories that it hadn't
 * read, or lines that another session had added to MEMORY.md".
 *
 * Claudius's Memory screen edits auto-memory files through its own PATCH
 * /api/memory/auto, which used to write the form's body with no staleness
 * check — so a memory Claude (or another session) rewrote after the form
 * opened was silently clobbered on Save. The editor now sends back the mtime
 * it loaded the file with; a mismatch is refused (409) and the form shows a
 * conflict notice with a Reload action (which asks before discarding the draft).
 *
 * Real fs, nothing mocked: the memory file is seeded on disk, opened in the
 * form, edited, then rewritten out-of-band before Save. Runs against a
 * throwaway tmp workspace so it never touches this repo's own memory dir.
 *
 * Screenshot target: docs/cc-parity/2.1.347/memory-stale-save.png
 */

import { mkdirSync, mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test, expect } from "../helpers/test";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.347");
mkdirSync(SHOTS_DIR, { recursive: true });

const FILE = "project_deploy_window.md";

function memoryFile(body: string): string {
  return (
    "---\n" +
    "name: Deploy window\n" +
    "description: When production deploys are allowed\n" +
    "type: project\n" +
    `modified: ${new Date().toISOString()}\n` +
    "---\n\n" +
    body
  );
}

test.describe("Memory editor refuses a stale save (CC 2.1.347 parity)", () => {
  test("saving over a memory that changed on disk shows a conflict notice with Reload", async ({
    page,
    baseURL,
  }) => {
    test.setTimeout(60_000);

    const root = mkdtempSync(join(tmpdir(), "claudius-memory-stale-"));
    const created = await page.request.post(`${baseURL}/api/workspaces`, {
      data: { name: `memory-stale-${Date.now()}`, rootPath: root },
    });
    expect(created.ok(), "creating the throwaway workspace").toBeTruthy();
    const ws = (await created.json()) as { id: string };
    let memDir: string | null = null;

    try {
      await page.request.post(`${baseURL}/api/workspaces/${ws.id}/select`);

      // Ask the server where this workspace's auto-memory lives (its HOME and
      // cwd encoding, not ours), then seed a memory file there.
      const listRes = await page.request.get(
        `${baseURL}/api/memory/auto?cwd=${encodeURIComponent(root)}`,
      );
      expect(listRes.ok()).toBeTruthy();
      memDir = ((await listRes.json()) as { dir: string }).dir;
      mkdirSync(memDir, { recursive: true });
      const target = join(memDir, FILE);
      writeFileSync(target, memoryFile("Deploys happen Tuesdays after 10:00.\n"));
      writeFileSync(
        join(memDir, "MEMORY.md"),
        `- [Deploy window](${FILE}) — When production deploys are allowed\n`,
      );

      const listLoaded = page.waitForResponse(
        (r) => r.url().includes("/api/memory/auto") && r.request().method() === "GET",
      );
      await page.goto(`/${ws.id}/memory`);
      await listLoaded;

      // Open the memory: the form loads its content + mtime.
      const fileLoaded = page.waitForResponse(
        (r) => r.url().includes(`file=${FILE}`) && r.request().method() === "GET",
      );
      await page.locator("li", { hasText: FILE }).getByRole("button").click();
      await fileLoaded;
      const body = page.getByRole("textbox", { name: "Body" });
      await expect(body).toHaveValue("Deploys happen Tuesdays after 10:00.\n");

      // The user starts editing…
      await body.fill("Deploys happen Tuesdays and Thursdays.\n");

      // …while Claude (another session) rewrites the memory on disk.
      const outOfBand = memoryFile("Deploys are frozen until the 2.0 launch.\n");
      writeFileSync(target, outOfBand);
      const later = new Date(Date.now() + 5_000);
      utimesSync(target, later, later);

      const patched = page.waitForResponse(
        (r) => r.url().includes("/api/memory/auto") && r.request().method() === "PATCH",
      );
      // Scoped to the memory form: the CLAUDE.md pane has its own Save.
      const saveButton = page.locator("form").getByRole("button", { name: "Save", exact: true });
      await saveButton.click();
      expect((await patched).status()).toBe(409);

      const conflict = page.getByTestId("memory-save-conflict");
      await expect(conflict).toBeVisible();
      await expect(conflict).toContainText(
        "This memory changed on disk since you opened it. Reload to get the latest (your unsaved edits will be discarded).",
      );
      const reload = page.getByTestId("memory-save-conflict-reload");
      await expect(reload).toBeVisible();
      await expect(reload).toBeEnabled();

      // The other session's write survived the save attempt.
      expect(readFileSync(target, "utf8")).toBe(outOfBand);

      // Keep the Delete/Save row in frame so the shot shows the full form.
      await saveButton.scrollIntoViewIfNeeded();
      await page.waitForTimeout(200);
      await page.screenshot({ path: resolve(SHOTS_DIR, "memory-stale-save.png"), fullPage: false });

      // Reload discards the draft, so it asks first. Dismissing keeps the draft
      // and the notice.
      let dialogMessage = "";
      page.once("dialog", (d) => {
        dialogMessage = d.message();
        void d.dismiss();
      });
      await reload.click();
      expect(dialogMessage).toBe("Discard your edits and load the version on disk?");
      await expect(body).toHaveValue("Deploys happen Tuesdays and Thursdays.\n");
      await expect(conflict).toBeVisible();

      // Accepting pulls the on-disk version into the form and clears the notice.
      page.once("dialog", (d) => void d.accept());
      await reload.click();
      await expect(page.getByRole("textbox", { name: "Body" })).toHaveValue(
        "Deploys are frozen until the 2.0 launch.\n",
      );
      await expect(page.getByTestId("memory-save-conflict")).toHaveCount(0);
    } finally {
      await page.request.delete(`${baseURL}/api/workspaces/${ws.id}`).catch(() => {});
      rmSync(root, { recursive: true, force: true });
      // memDir is …/projects/<encoded-cwd>/memory — drop the whole project dir.
      if (memDir) rmSync(dirname(memDir), { recursive: true, force: true });
    }
  });
});
