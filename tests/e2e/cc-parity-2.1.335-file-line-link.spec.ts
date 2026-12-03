/**
 * CC 2.1.335 parity — "Added click to view: in fullscreen outside VS Code, in
 * a git repository and a window 110 columns or wider, click a file path in a
 * reply or tool row to see the file beside the chat, at the line named".
 *
 * Claudius already linked file paths in replies and tool rows to the Files
 * view, but dropped the line (`README.md:84` opened the top of the file). The
 * line now rides along as `?line=84`; the Files view opens the file scrolled
 * to that line and paints a highlight band behind it.
 *
 * Screenshot target: docs/cc-parity/2.1.335/file-line-link.png
 */

import { mkdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.335");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002335fl1";

/**
 * A real, non-blank README line far enough down to be off-screen until the
 * editor scrolls. Read at test time — the README changes, so the expected
 * text is never hardcoded.
 */
function targetLine(): { line: number; text: string } {
  const lines = readFileSync(resolve(process.cwd(), "README.md"), "utf8").split("\n");
  for (let i = 79; i < lines.length; i++) {
    const text = lines[i].trim();
    if (text.length >= 8) return { line: i + 1, text: text.slice(0, 24).trim() };
  }
  throw new Error("README.md has no non-blank line past line 80");
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("clicking README.md:N in a reply opens the file at that line, highlighted", async ({ page }) => {
  const { line, text } = targetLine();
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-init-335fl"),
    userText("u-335fl-1", "Where does the README explain the dev setup?"),
    assistantText("assistant-335fl-1", `It's covered in \`README.md:${line}\` — the rest of that section walks through it.`),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.goto("/");

  const reply = page.locator('[data-message-role="assistant"]').last();
  await expect(reply).toContainText("It's covered in", { timeout: 15_000 });
  const link = reply.getByRole("link", { name: `README.md:${line}` });
  await expect(link).toHaveAttribute("href", new RegExp(`/files\\?path=README\\.md&line=${line}$`));
  await expect(link).not.toHaveAttribute("target", "_blank");

  await link.click();
  await expect(page).toHaveURL(new RegExp(`/files\\?path=README\\.md&line=${line}$`));
  await expect(page.getByTestId("files-highlighted-editor")).toBeVisible({ timeout: 15_000 });

  const highlighted = page.getByTestId("files-highlighted-line");
  await expect(highlighted).toHaveCount(1);
  await expect(highlighted).toContainText(text);
  await expect(highlighted).toHaveAttribute("data-highlighted-line", String(line));
  await expect(highlighted).toBeInViewport();
  await expect(page.getByTestId("files-highlighted-line-band")).toBeVisible();
  // The URL keeps the line after the file loads (the page rewrites it).
  await expect(page).toHaveURL(/line=/);
  await expect(page.getByTestId("files-error")).toHaveCount(0);

  await page.screenshot({ path: resolve(SHOTS_DIR, "file-line-link.png"), fullPage: false });

  // Picking another file drops the highlight.
  await page.locator('[data-tree-path="package.json"]').click();
  await expect(page).toHaveURL(/\/files\?path=package\.json$/);
  await expect(page.getByTestId("files-highlighted-line")).toHaveCount(0);
  await expect(page.getByTestId("files-highlighted-line-band")).toHaveCount(0);
});
