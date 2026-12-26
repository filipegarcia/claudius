/**
 * /settings: what a save does once it lands, and what a workspace switch
 * drops (U21p13e, U21p13j, U21p13m, U21p13g).
 *
 * The page keeps one draft, one baseline and one `dirty` flag for the scope
 * tab showing, and its save `await`s a PUT. While a save is in flight:
 *
 * - U21p13e: an edit made meanwhile stays an unsaved edit. The landed save
 *   used to clear `dirty` whatever the draft held, so its read-back
 *   re-seeded over the edit and it was lost.
 * - U21p13j: a switch to another scope tab leaves that tab alone. The landed
 *   save used to set the page's baseline and clear `dirty` there, so an edit
 *   on the new tab read as saved.
 *
 * And:
 *
 * - U21p13m: "Other" keeps its unsaved text (an unparseable JSON row, the
 *   add row's name) through a read that an edit keeps from re-seeding the
 *   draft. It used to be keyed by the read, so any changed read remounted it.
 * - U21p13g: a workspace switch drops a Project draft. The page isn't
 *   remounted, so a dirty Project draft used to survive into the new
 *   workspace, and Save wrote the old workspace's edit into the new
 *   workspace's file.
 *
 * `/api/settings/full` is mocked (reads per workspace, saves recorded and
 * merged into the mock's files), so no real settings.json is touched. The
 * workspace switch is another window's: the shared cookie names the new
 * workspace and the page's next focus re-reads the list.
 */
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

type Scope = "user" | "project" | "local";
type Settings = Record<string, unknown>;
type Files = Record<Scope, Settings>;
type Put = { scope: Scope; cwd: string; patch: { set: Settings; unset: string[] } };

/** A gate the mock waits on while it is closed. */
class Gate {
  private waiting: Promise<void> | null = null;
  private open: () => void = () => {};
  close(): void {
    this.waiting = new Promise((resolve) => {
      this.open = resolve;
    });
  }
  release(): void {
    this.waiting = null;
    this.open();
  }
  async pass(): Promise<void> {
    if (this.waiting) await this.waiting;
  }
}

/**
 * Mocks the page's one read and its saves. `filesFor(cwd)` is the
 * workspace's three files; a save merges its patch into them, as the route
 * does. `getGate` / `putGate` hold the answers while closed.
 */
async function mockSettings(page: Page, filesFor: (cwd: string) => Files) {
  const state = {
    gets: [] as string[],
    puts: [] as Put[],
    getGate: new Gate(),
    putGate: new Gate(),
  };
  await page.route("**/api/settings/full**", async (route: Route) => {
    const req = route.request();
    if (req.method() === "GET") {
      const cwd = new URL(req.url()).searchParams.get("cwd") ?? "";
      await state.getGate.pass();
      const files = filesFor(cwd);
      state.gets.push(cwd);
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          cwd,
          scopes: (["user", "project", "local"] as const).map((scope) => ({
            scope,
            path: scope === "user" ? "/Users/me/.claude/settings.json" : `${cwd}/.claude/settings${scope === "local" ? ".local" : ""}.json`,
            settings: files[scope],
          })),
        }),
      });
    }
    if (req.method() === "PUT") {
      const body = req.postDataJSON() as Put;
      await state.putGate.pass();
      state.puts.push(body);
      const files = filesFor(body.cwd);
      const next: Settings = { ...files[body.scope], ...body.patch.set };
      for (const key of body.patch.unset) delete next[key];
      files[body.scope] = next;
      return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
    }
    return route.fallback();
  });
  return state;
}

function controls(page: Page) {
  return {
    model: page.getByLabel("Model", { exact: true }),
    save: page.getByRole("button", { name: /^Save$/ }),
    saving: page.getByRole("button", { name: /^Saving/ }),
    tab: (name: "User" | "Project" | "Local") => page.getByRole("button", { name, exact: true }),
  };
}

test.describe("/settings: a save in flight (U21p13e, U21p13j)", () => {
  test.beforeEach(async ({ page }) => {
    await activateClaudiusWorkspace(page);
  });

  test("U21p13e: an edit made while a save is in flight survives its read-back", async ({ page }) => {
    const files: Files = { user: { model: "sonnet" }, project: {}, local: {} };
    const mock = await mockSettings(page, () => files);
    const { model, save, saving } = controls(page);

    await page.goto("/settings");
    await expect(model).toHaveValue("sonnet", { timeout: 15_000 });

    await model.fill("opus");
    mock.putGate.close();
    await save.click();
    await expect(saving).toBeVisible();
    // Edited while the save is out.
    await model.fill("haiku");

    const reads = mock.gets.length;
    mock.putGate.release();
    await expect(save).toBeVisible();
    // The read-back lands (the file now says "opus") and re-seeds nothing.
    await expect.poll(() => mock.gets.length).toBe(reads + 1);
    await page.waitForTimeout(300);
    expect(files.user).toEqual({ model: "opus" });
    await expect(model).toHaveValue("haiku");
    await expect(save).toBeEnabled();

    // The next save sends only the newer edit, against what the first wrote.
    await save.click();
    await expect.poll(() => mock.puts.length).toBe(2);
    expect(mock.puts[1]).toMatchObject({ scope: "user", patch: { set: { model: "haiku" }, unset: [] } });
  });

  test("U21p13j: a save landing after a scope-tab switch leaves the tab shown alone", async ({ page }) => {
    const files: Files = { user: { model: "sonnet" }, project: { model: "haiku" }, local: {} };
    const mock = await mockSettings(page, () => files);
    const { model, save, saving, tab } = controls(page);

    await page.goto("/settings");
    await expect(model).toHaveValue("sonnet", { timeout: 15_000 });

    await model.fill("opus");
    mock.putGate.close();
    await save.click();
    await expect(saving).toBeVisible();
    // Another tab, and an edit there, while the User save is out.
    await tab("Project").click();
    await expect(model).toHaveValue("haiku");
    await model.fill("project-model");

    const reads = mock.gets.length;
    mock.putGate.release();
    await expect.poll(() => mock.gets.length).toBe(reads + 1);
    await page.waitForTimeout(300);
    expect(mock.puts).toHaveLength(1);
    expect(mock.puts[0]).toMatchObject({ scope: "user", patch: { set: { model: "opus" }, unset: [] } });
    // The Project edit is still unsaved, and its save diffs against the
    // Project file, not the User document the first save wrote.
    await expect(model).toHaveValue("project-model");
    await expect(save).toBeEnabled();
    await save.click();
    await expect.poll(() => mock.puts.length).toBe(2);
    expect(mock.puts[1]).toMatchObject({ scope: "project", patch: { set: { model: "project-model" }, unset: [] } });
    expect(files.project).toEqual({ model: "project-model" });
  });
});

test.describe("/settings: Other keeps its text through a read an edit blocks (U21p13m)", () => {
  test.beforeEach(async ({ page }) => {
    await activateClaudiusWorkspace(page);
  });

  test("an unparseable JSON row and the add row's name survive a changed read", async ({ page }) => {
    const files: Files = { user: { model: "sonnet", customObj: { a: 1 } }, project: {}, local: {} };
    const mock = await mockSettings(page, () => files);
    const { model, save } = controls(page);

    await page.goto("/settings");
    await expect(model).toHaveValue("sonnet", { timeout: 15_000 });

    const json = page.locator("label").filter({ has: page.getByText("customObj", { exact: true }) }).locator("textarea");
    const newKey = page.getByPlaceholder("newSettingKey");
    await expect(json).toHaveValue('{\n  "a": 1\n}');
    await json.fill("{");
    await newKey.fill("newKey");

    // A Refresh whose read lands after an edit: the edit cancels the
    // Refresh's forced re-seed, so the changed file doesn't re-seed the draft.
    mock.getGate.close();
    await page.getByRole("button", { name: "Refresh", exact: true }).click();
    await model.fill("opus");
    files.user = { ...files.user, extra: 1 };
    const reads = mock.gets.length;
    mock.getGate.release();
    await expect.poll(() => mock.gets.length).toBe(reads + 1);
    await page.waitForTimeout(300);

    await expect(model).toHaveValue("opus");
    await expect(save).toBeEnabled();
    await expect(json).toHaveValue("{");
    await expect(newKey).toHaveValue("newKey");
  });
});

test.describe("/settings: a workspace switch drops the Project draft (U21p13g)", () => {
  test("a dirty Project edit is never saved into the new workspace's file", async ({ page, baseURL }) => {
    test.setTimeout(60_000);
    const dir = mkdtempSync(join(tmpdir(), "claudius-settings-switch-"));
    let createdId: string | null = null;
    try {
      const created = await page.request.post(`${baseURL}/api/workspaces`, {
        data: { name: `settings-switch-${Date.now()}`, rootPath: dir },
      });
      expect(created.ok(), "creating the second workspace").toBeTruthy();
      const ws = (await created.json()) as { id: string; rootPath: string };
      createdId = ws.id;
      const root = ws.rootPath;
      await activateClaudiusWorkspace(page);

      const first: Files = { user: { model: "sonnet" }, project: { model: "haiku" }, local: {} };
      const second: Files = { user: { model: "sonnet" }, project: { model: "second-model" }, local: {} };
      const mock = await mockSettings(page, (cwd) => (cwd === root ? second : first));
      const { model, save, tab } = controls(page);

      await page.goto("/settings");
      await expect(model).toHaveValue("sonnet", { timeout: 15_000 });
      await tab("Project").click();
      await expect(model).toHaveValue("haiku");
      await model.fill("opus");
      await expect(save).toBeEnabled();

      // Another window selects the second workspace (the shared cookie);
      // this page re-reads the list when it gets focus.
      await page.evaluate((id) => {
        document.cookie = `claudius.workspace=${id}; path=/`;
        window.dispatchEvent(new Event("focus"));
      }, ws.id);

      // The second workspace's Project file shows, with nothing to save.
      await expect.poll(() => mock.gets.includes(root), { timeout: 15_000 }).toBe(true);
      await expect(model).toHaveValue("second-model");
      await page.waitForTimeout(300);
      await expect(save).toBeDisabled();
      expect(mock.puts).toEqual([]);

      // A fresh edit there saves only itself, into the second workspace.
      await model.fill("fresh");
      await save.click();
      await expect.poll(() => mock.puts.length).toBe(1);
      expect(mock.puts[0]).toEqual({ scope: "project", cwd: root, patch: { set: { model: "fresh" }, unset: [] } });
      expect(second.project).toEqual({ model: "fresh" });
      expect(first.project).toEqual({ model: "haiku" });
    } finally {
      if (createdId) await page.request.delete(`${baseURL}/api/workspaces/${createdId}`).catch(() => {});
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
