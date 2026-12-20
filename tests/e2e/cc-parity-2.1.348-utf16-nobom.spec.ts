/**
 * Claude Code 2.1.348 parity — "Fixed the Read tool showing garbled text for
 * many UTF-16 files that have no byte-order mark".
 *
 * The Read tool's own output comes from the engine, but Claudius's Files
 * browser has its own decoder (`lib/shared/text-encoding.ts`). It sent
 * BOM-less UTF-16 to the "binary" verdict, so a Windows-exported CSV or log
 * showed "Binary file — not shown as text". It now opens as a read-only
 * UTF-16LE (no BOM) preview: readable text, an encoding chip, the amber
 * read-only banner (a save would add a BOM) and Save disabled.
 *
 * Screenshot target: docs/cc-parity/2.1.348/utf16-nobom.png
 */

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test, expect } from "../helpers/test";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.348");
mkdirSync(SHOTS_DIR, { recursive: true });

const CSV_TEXT = "Name,Region,Total\r\nCafé Lumière,EU,1204\r\nNorthwind,US,877\r\n";

test("a BOM-less UTF-16LE file previews as read-only text instead of 'binary'", async ({ page, baseURL }) => {
  const root = mkdtempSync(join(tmpdir(), "claudius-utf16-nobom-"));
  writeFileSync(join(root, "export-utf16.csv"), Buffer.from(CSV_TEXT, "utf16le"));
  writeFileSync(join(root, "README.md"), "# Exports\n");
  const r = await page.request.post(`${baseURL}/api/workspaces`, {
    data: { name: `utf16-nobom-${Date.now()}`, rootPath: root },
  });
  expect(r.ok(), "creating scratch workspace").toBeTruthy();
  const ws = (await r.json()) as { id: string };
  try {
    await page.request.post(`${baseURL}/api/workspaces/${ws.id}/select`);
    await page.goto(`/${ws.id}/files`);
    const tree = page.locator("aside");
    await tree.getByRole("button", { name: "export-utf16.csv" }).click({ timeout: 15_000 });

    const editor = page.locator("#files-editor-textarea");
    // A textarea normalizes CRLF to LF, so match the content, not the bytes.
    await expect(editor).toHaveValue(/^Name,Region,Total\nCafé Lumière,EU,1204\nNorthwind,US,877\n$/, {
      timeout: 15_000,
    });
    await expect(page.getByTestId("files-encoding-badge")).toHaveText("UTF-16LE (no BOM)");
    const banner = page.getByTestId("files-encoding-readonly");
    await expect(banner).toBeVisible();
    await expect(banner).toContainText("UTF-16LE (no BOM)");
    await expect(page.getByTestId("files-save")).toBeDisabled();
    await expect(editor).toHaveAttribute("readonly", "");
    await expect(page.getByText(/Binary file/i)).toHaveCount(0);

    await page.waitForTimeout(200);
    await page.screenshot({ path: resolve(SHOTS_DIR, "utf16-nobom.png"), fullPage: true });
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
