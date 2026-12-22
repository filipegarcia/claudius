/**
 * CC 2.1.354 — "Changed `mcp_tool` hooks to retry, so they may run twice,
 * instead of blocking when their server restarts or its connection keeps
 * dropping; set "onFailure": "block" to block if the retry fails".
 *
 * This reverses 2.1.353's "an unset mcp_tool hook blocks in some cases". The
 * /hooks editor's note under the mcp_tool On failure select now says what
 * unset means: retry, may run twice, then go ahead; `block` is the fail-closed
 * choice. Picking `block` replaces the note and saves `onFailure: "block"`.
 *
 * `/api/hooks` is mocked (POSTs are asserted), so nothing touches disk.
 *
 * Screenshot target: docs/cc-parity/2.1.355/mcp-hook-retry-note.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.355");
mkdirSync(SHOTS_DIR, { recursive: true });

type Group = { matcher?: string; hooks: Array<Record<string, unknown>> };

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("the mcp_tool On failure note says unset retries and then goes ahead", async ({ page }) => {
  const { workspaces } = (await (await page.request.get("/api/workspaces")).json()) as {
    workspaces: { id: string; name: string }[];
  };
  const ws = workspaces.find((w) => w.name === "claudius");
  expect(ws, "seeded claudius workspace").toBeTruthy();

  const project: Record<string, Group[]> = {
    PreToolUse: [{ matcher: "Bash", hooks: [{ type: "mcp_tool", server: "audit", tool: "log_command" }] }],
  };
  const posted: Array<{ scope: string; event: string; group: Group }> = [];
  await page.route(
    (url) => url.pathname === "/api/hooks",
    async (route) => {
      const req = route.request();
      if (req.method() === "POST") {
        const body = req.postDataJSON() as { scope: string; event: string; group: Group };
        posted.push(body);
        (project[body.event] ??= []).push(body.group);
        return route.fulfill({ json: { ok: true } });
      }
      if (req.method() === "GET") {
        return route.fulfill({
          json: {
            cwd: "/tmp/claudius",
            scopes: [
              { scope: "user", path: "~/.claude/settings.json", disableAllHooks: false, hooks: {} },
              { scope: "project", path: "/tmp/claudius/.claude/settings.json", disableAllHooks: false, hooks: project },
              { scope: "local", path: "/tmp/claudius/.claude/settings.local.json", disableAllHooks: false, hooks: {} },
            ],
          },
        });
      }
      return route.continue();
    },
  );

  await page.goto(`/${ws!.id}/hooks`);
  await expect(page.getByText("(1 configured)")).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText("loading…")).toHaveCount(0);

  const form = page.locator("form").filter({ hasText: "Add hook to Project scope" });
  const onFailure = form.getByTestId("hook-mcp-onfailure-select");
  // A first-visit dev-server remount can wipe the form mid-fill, so
  // (re)open and fill until it sticks.
  await expect(async () => {
    if (!(await form.isVisible())) await page.getByRole("button", { name: "Add", exact: true }).click();
    await expect(form).toBeVisible({ timeout: 2_000 });
    await form.locator("select").first().selectOption("PreToolUse");
    await form.locator("select").nth(1).selectOption("mcp_tool");
    await form.getByPlaceholder("tool name (e.g. Bash, Read) or regex").fill("Edit|Write");
    await form.getByTestId("hook-mcp-server-input").fill("audit");
    await form.getByTestId("hook-mcp-tool-input").fill("log_edit");
    await expect(form.getByTestId("hook-mcp-server-input")).toHaveValue("audit", { timeout: 1_000 });
    await expect(form.getByTestId("hook-mcp-tool-input")).toHaveValue("log_edit", { timeout: 1_000 });
  }).toPass({ timeout: 20_000 });

  await expect(onFailure).toHaveValue("");
  const note = form.getByTestId("hook-mcp-onfailure-default-note");
  await expect(note).toContainText("retries the call when this server restarts or its connection drops");
  await expect(note).toContainText("may run twice");
  await expect(note).toContainText("then lets the action go ahead");
  await expect(note).toContainText("block");
  // The 2.1.353 claim is gone.
  await expect(note).not.toContainText("blocks the action in some cases");
  await page.screenshot({ path: resolve(SHOTS_DIR, "mcp-hook-retry-note.png"), fullPage: false });

  // Picking block is the fail-closed choice the note points to.
  await onFailure.selectOption("block");
  await expect(note).toHaveCount(0);
  await form.getByRole("button", { name: "Save" }).click();
  await expect(form).toHaveCount(0);
  expect(posted).toHaveLength(1);
  expect(posted[0].group).toEqual({
    matcher: "Edit|Write",
    hooks: [{ type: "mcp_tool", server: "audit", tool: "log_edit", onFailure: "block" }],
  });
});
