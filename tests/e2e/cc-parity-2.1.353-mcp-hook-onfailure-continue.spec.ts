/**
 * CC 2.1.353 — "Changed `mcp_tool` hooks to block the action they guard in
 * some cases when their server's connection or session is lost; set
 * `"onFailure": "continue"` on the hook to let the action go ahead".
 *
 * The /hooks editor's mcp_tool form trades its "onFailure: block" checkbox
 * for an On failure select (unset / continue / block), explains the default
 * while it's unset, and the list shows an `onFailure=continue` chip. CC
 * 2.1.354 reverted the "unset blocks" change (unset retries, then goes
 * ahead); the note's text follows that, see
 * cc-parity-2.1.355-mcp-hook-retry-note.spec.ts.
 *
 * `/api/hooks` is mocked (POSTs are asserted and folded into the GET), so
 * nothing touches disk.
 *
 * Screenshot target: docs/cc-parity/2.1.353/mcp-hook-onfailure-continue.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.353");
mkdirSync(SHOTS_DIR, { recursive: true });

type Group = { matcher?: string; hooks: Array<Record<string, unknown>> };

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("mcp_tool hooks can be saved with onFailure: continue", async ({ page }) => {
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

  // Unset by default, with the note on what unset means (CC 2.1.354 copy:
  // retry, then go ahead). The old checkbox isn't offered for mcp_tool.
  await expect(onFailure).toHaveValue("");
  await expect(form.getByTestId("hook-mcp-onfailure-default-note")).toContainText(
    "retries the call when this server restarts or its connection drops",
  );
  await expect(form.getByTestId("hook-onfailure-block-toggle")).toHaveCount(0);

  await onFailure.selectOption("continue");
  await expect(onFailure).toHaveValue("continue");
  await expect(form.getByTestId("hook-mcp-onfailure-default-note")).toHaveCount(0);
  await page.screenshot({ path: resolve(SHOTS_DIR, "mcp-hook-onfailure-continue.png"), fullPage: false });

  await form.getByRole("button", { name: "Save" }).click();
  await expect(form).toHaveCount(0);
  expect(posted).toHaveLength(1);
  expect(posted[0].group).toEqual({
    matcher: "Edit|Write",
    hooks: [{ type: "mcp_tool", server: "audit", tool: "log_edit", onFailure: "continue" }],
  });

  await expect(page.getByText("(2 configured)")).toBeVisible();
  const preToolUse = page.getByRole("button", { name: /^PreToolUse\b/ });
  if ((await page.getByTestId("hook-onfailure-continue-badge").count()) === 0) await preToolUse.click();
  // Only the new hook carries the chip; the pre-existing unset one doesn't.
  await expect(page.getByTestId("hook-onfailure-continue-badge")).toHaveCount(1);
  await expect(page.getByTestId("hook-onfailure-continue-badge")).toHaveText("onFailure=continue");
  await expect(page.getByTestId("hook-onfailure-badge")).toHaveCount(0);
});
