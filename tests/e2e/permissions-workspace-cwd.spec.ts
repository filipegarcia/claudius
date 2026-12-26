import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, expect } from "../helpers/test";

/**
 * rust/TODO.md U13g2 — the Permissions page reads and writes the active
 * workspace's project settings, as the Settings page does: `?cwd=` on
 * `GET /api/settings/permissions` and `cwd` in every POST body. It used to
 * send none, so its Workspace side showed the server's own directory's files
 * (the wrong project in the packaged app).
 */
test("the Workspace side shows and edits the workspace's own .claude/settings.json", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(60_000);
  const root = mkdtempSync(join(tmpdir(), "claudius-permissions-cwd-"));
  mkdirSync(join(root, ".claude"), { recursive: true });
  const settingsFile = join(root, ".claude", "settings.json");
  writeFileSync(settingsFile, JSON.stringify({ permissions: { allow: ["Bash(echo from-this-workspace)"] } }, null, 2));
  const r = await page.request.post(`${baseURL}/api/workspaces`, {
    data: { name: `permissions-cwd-${Date.now()}`, rootPath: root },
  });
  expect(r.ok(), "creating the scratch workspace").toBeTruthy();
  const ws = (await r.json()) as { id: string };
  try {
    await page.request.post(`${baseURL}/api/workspaces/${ws.id}/select`);
    const read = page.waitForRequest(
      (req) => req.method() === "GET" && new URL(req.url()).pathname === "/api/settings/permissions",
    );
    await page.goto(`/${ws.id}/permissions`);
    expect(new URL((await read).url()).searchParams.get("cwd")).toBe(root);

    // "Project" is the Workspace side's first scope: this workspace's file.
    await expect(page.getByText("Bash(echo from-this-workspace)")).toBeVisible({ timeout: 15_000 });

    const save = page.waitForRequest(
      (req) => req.method() === "POST" && new URL(req.url()).pathname === "/api/settings/permissions",
    );
    const draft = page.getByPlaceholder("add rule").first();
    await draft.fill("Bash(echo added-here)");
    await draft.press("Enter");
    expect((await save).postDataJSON()).toEqual({
      scope: "project",
      cwd: root,
      ruleDelta: { kind: "allow", add: ["Bash(echo added-here)"] },
    });
    await expect
      .poll(() => (JSON.parse(readFileSync(settingsFile, "utf8")) as { permissions?: { allow?: string[] } }).permissions?.allow)
      .toEqual(["Bash(echo from-this-workspace)", "Bash(echo added-here)"]);
  } finally {
    const list = (await page.request
      .get(`${baseURL}/api/workspaces`)
      .then((res) => res.json())
      .catch(() => ({ workspaces: [] }))) as { workspaces: Array<{ id: string; name: string }> };
    const claudius = list.workspaces.find((w) => w.name === "claudius");
    if (claudius) await page.request.post(`${baseURL}/api/workspaces/${claudius.id}/select`).catch(() => {});
    await page.request.delete(`${baseURL}/api/workspaces/${ws.id}`).catch(() => {});
    rmSync(root, { recursive: true, force: true });
  }
});
