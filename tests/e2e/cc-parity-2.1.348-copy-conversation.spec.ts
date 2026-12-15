/**
 * Claude Code 2.1.348 parity — "[Claude Code on the web] Added a Copy
 * conversation button".
 *
 * Claudius's session page (`/[workspaceId]/sessions/[id]`) could only
 * download the transcript (Export). A Copy button beside Export now puts the
 * same plain text on the clipboard and says "Copied" (or "Couldn't copy").
 *
 * The session APIs are mocked with `page.route` — the button only needs the
 * page to load and the export text to come back.
 *
 * Screenshot target: docs/cc-parity/2.1.348/copy-conversation.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page } from "../helpers/test";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.348");
mkdirSync(SHOTS_DIR, { recursive: true });

const SID = "5c6d7e8f-1a2b-4c3d-9e8f-0a1b2c3d4e5f";
const EXPORT_TEXT = [
  "# Fix the flaky login test",
  "",
  "## user",
  "The login e2e fails about one run in five. Can you find out why?",
  "",
  "## assistant",
  "The test clicks Sign in before the form hydrates. I added a wait for the submit button to be enabled.",
  "",
].join("\n");

const msg = (type: "user" | "assistant", uuid: string, text: string) => ({
  type,
  uuid,
  session_id: SID,
  parent_tool_use_id: null,
  parent_agent_id: null,
  message:
    type === "user"
      ? { role: "user", content: text }
      : { role: "assistant", content: [{ type: "text", text }] },
});

async function mockSession(page: Page, exportStatus = 200) {
  await page.route(`**/api/sessions/info/${SID}*`, (route) =>
    route.fulfill({
      json: {
        sessionId: SID,
        summary: "Fix the flaky login test",
        customTitle: "Fix the flaky login test",
        lastModified: Date.parse("2026-12-14T16:20:00Z"),
        createdAt: Date.parse("2026-12-14T16:02:00Z"),
        cwd: "/Users/dev/acme-web",
        gitBranch: "fix/flaky-login",
      },
    }),
  );
  await page.route(`**/api/sessions/transcript/${SID}*`, (route) =>
    route.fulfill({
      json: {
        messages: [
          msg("user", "u-1", "The login e2e fails about one run in five. Can you find out why?"),
          msg(
            "assistant",
            "a-1",
            "The test clicks **Sign in** before the form hydrates. I added a wait for the submit button to be enabled.",
          ),
        ],
      },
    }),
  );
  await page.route(`**/api/sessions/export/${SID}*`, (route) =>
    exportStatus === 200
      ? route.fulfill({ status: 200, contentType: "text/plain; charset=utf-8", body: EXPORT_TEXT })
      : route.fulfill({ status: exportStatus, body: "failed to export session" }),
  );
}

async function workspaceId(page: Page, baseURL: string | undefined): Promise<string> {
  const list = (await page.request.get(`${baseURL}/api/workspaces`).then((r) => r.json())) as {
    workspaces: Array<{ id: string; name: string }>;
  };
  const ws = list.workspaces.find((w) => w.name === "claudius") ?? list.workspaces[0];
  return ws.id;
}

test.describe("CC 2.1.348 — Copy conversation on the session page", () => {
  test("Copy puts the plain-text transcript on the clipboard", async ({ page, context, baseURL }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: baseURL });
    await mockSession(page);
    const wsId = await workspaceId(page, baseURL);
    await page.goto(`/${wsId}/sessions/${SID}`);

    const copy = page.getByTestId("session-copy-conversation");
    await expect(copy).toBeVisible({ timeout: 30_000 });
    await expect(copy).toHaveText("Copy");
    // It sits beside Export, in the same header row.
    await expect(page.getByRole("link", { name: "Export" })).toBeVisible();
    await expect(page.getByText("The login e2e fails about one run in five.")).toBeVisible();

    await copy.click();
    await expect(copy).toHaveText("Copied");
    const clip = await page.evaluate(() => navigator.clipboard.readText());
    expect(clip).toBe(EXPORT_TEXT);

    await page.screenshot({ path: resolve(SHOTS_DIR, "copy-conversation.png"), fullPage: false });

    // The label resets.
    await expect(copy).toHaveText("Copy", { timeout: 5_000 });
  });

  test("a failed export says it couldn't copy", async ({ page, context, baseURL }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: baseURL });
    await mockSession(page, 500);
    const wsId = await workspaceId(page, baseURL);
    await page.goto(`/${wsId}/sessions/${SID}`);

    const copy = page.getByTestId("session-copy-conversation");
    await expect(copy).toBeVisible({ timeout: 30_000 });
    await copy.click();
    await expect(copy).toHaveText("Couldn't copy");
  });
});
