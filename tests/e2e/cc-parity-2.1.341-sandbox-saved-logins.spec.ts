/**
 * CC 2.1.341 parity — "Changed sandboxed commands to no longer read saved
 * SSH, cloud and similar logins by default; allow one with
 * `sandbox.filesystem.allowRead`, or all with `sandbox.credentials.preset`
 * set to `\"none\"`".
 *
 * Claudius turns the sandbox on per workspace (Workspace form → Advanced →
 * "Sandbox shell commands", forwarded as `Options.sandbox`). With the new
 * engine default, git over SSH and cloud CLIs fail inside a sandboxed
 * workspace, and the only escape was "Skip filesystem isolation". The form
 * now has a nested "Let sandboxed commands read saved logins" option, saved
 * as `defaults.sandboxAllowSavedLogins` and forwarded as
 * `Options.sandbox.credentials.preset: "none"`.
 *
 * Drives the real "+ New workspace" flow and asserts the POST body.
 *
 * Screenshot target: docs/cc-parity/2.1.341/sandbox-saved-logins.png
 */

import { mkdirSync, promises as fs } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.341");
mkdirSync(SHOTS_DIR, { recursive: true });

test("WorkspaceForm offers 'Let sandboxed commands read saved logins' under Sandbox", async ({ page, baseURL }) => {
  let posted: { defaults?: Record<string, unknown> } | null = null;
  await page.route("**/api/workspaces", async (route: Route) => {
    if (route.request().method() === "POST") {
      try {
        posted = (await route.request().postDataJSON()) as typeof posted;
      } catch {
        posted = null;
      }
    }
    return route.fallback();
  });

  await page.goto("/");
  const newWorkspaceBtn = page.locator('button[title="New workspace"]').first();
  await expect(newWorkspaceBtn).toBeVisible({ timeout: 30_000 });
  // The server-rendered button is visible before React hydrates, so a
  // click right after `toBeVisible` can land on a handler-less node under
  // load (seen in full-suite runs). Retry the click until the form mounts —
  // the same guard as app-functionality.spec.ts.
  const formNameLabel = page.getByText("Name", { exact: true });
  await expect(async () => {
    await newWorkspaceBtn.click();
    await expect(formNameLabel).toBeVisible({ timeout: 2_000 });
  }).toPass({ timeout: 30_000 });

  const root = await fs.mkdtemp(join(tmpdir(), "claudius-e2e-sandbox-logins-"));
  try {
    const wsName = `E2E sandbox-logins ${Date.now()}`;
    await page.getByRole("textbox", { name: "Name" }).fill(wsName);
    await page.getByRole("textbox", { name: /root folder/i }).fill(root);
    await page.getByRole("button", { name: "Advanced" }).click();

    const sandbox = page.getByRole("checkbox", { name: /Sandbox shell commands/ });
    const logins = page.getByTestId("workspace-sandbox-saved-logins");
    // Nested: only offered while the sandbox is on.
    await expect(logins).toHaveCount(0);
    await sandbox.check();
    await expect(logins).toBeVisible();
    await expect(logins).not.toBeChecked();
    await expect(page.getByText("Let sandboxed commands read saved logins")).toBeVisible();

    // Skipping filesystem isolation already exposes them: the option is moot.
    const noFs = page.getByRole("checkbox", { name: /Skip filesystem isolation/ });
    await noFs.check();
    await expect(logins).toBeDisabled();
    await noFs.uncheck();
    await expect(logins).toBeEnabled();

    await logins.check();
    await expect(page.getByText(/exposes ~\/\.ssh, ~\/\.aws/)).toBeVisible();
    await logins.scrollIntoViewIfNeeded();
    await page.waitForTimeout(150);
    await page.screenshot({ path: resolve(SHOTS_DIR, "sandbox-saved-logins.png"), fullPage: false });

    // Turning the sandbox off clears the nested option.
    await sandbox.uncheck();
    await expect(logins).toHaveCount(0);
    await sandbox.check();
    await expect(logins).not.toBeChecked();
    await logins.check();

    await page.getByRole("button", { name: /^save$/i }).click();
    await expect(formNameLabel).toBeHidden({ timeout: 10_000 });
    expect(posted, "form should POST a body to /api/workspaces").toBeTruthy();
    expect(posted!.defaults?.sandboxEnabled).toBe(true);
    expect(posted!.defaults?.sandboxAllowSavedLogins).toBe(true);

    const list = (await (await page.request.get(`${baseURL}/api/workspaces`)).json()) as {
      workspaces: { id: string; name: string; defaults?: Record<string, unknown> }[];
    };
    const created = list.workspaces.find((w) => w.name === wsName);
    expect(created?.defaults?.sandboxAllowSavedLogins).toBe(true);
    if (created) await page.request.delete(`${baseURL}/api/workspaces/${created.id}`).catch(() => {});
  } finally {
    await fs.rm(root, { recursive: true, force: true }).catch(() => {});
  }
});
