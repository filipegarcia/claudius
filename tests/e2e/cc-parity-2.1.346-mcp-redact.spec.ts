/**
 * CC 2.1.346 parity — "Changed `claude mcp get` to hide secret header and
 * environment values, such as Authorization tokens; scripts that read them
 * now get [REDACTED]".
 *
 * GET /api/mcp (Claudius's `claude mcp get`) used to return each server's
 * `headers` / `env` verbatim, and the /mcp page's "Raw config" printed them
 * in plaintext. The route now runs every config through
 * `redactMcpConfigSecrets` (lib/shared/mcp-redact.ts).
 *
 * Seeds two project-scope servers through the real `POST /api/mcp` (as the
 * 2.1.218 whitespace spec does): an http server with an Authorization header
 * and a stdio server with an API key in `env`. Asserts the API response and
 * the rendered page carry "[REDACTED]" and neither secret, and that the
 * secrets are still on disk (redaction is display-only).
 *
 * Screenshot target: docs/cc-parity/2.1.346/mcp-redact.png
 */

import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test, expect } from "../helpers/test";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.346");
mkdirSync(SHOTS_DIR, { recursive: true });

const HEADER_SECRET = "sk-secret-123";
const ENV_SECRET = "env-secret-xyz";

test.describe("MCP config secrets are redacted (CC 2.1.346 parity)", () => {
  test("GET /api/mcp and Raw config show [REDACTED] for header and env values", async ({ page, baseURL }) => {
    test.setTimeout(90_000);

    const root = mkdtempSync(join(tmpdir(), "claudius-e2e-mcp-redact-"));
    let wsId: string | null = null;

    try {
      const wsRes = await page.request.post(`${baseURL}/api/workspaces`, {
        data: { name: `E2E mcp-redact ${Date.now()}`, rootPath: root },
      });
      expect(wsRes.ok()).toBeTruthy();
      wsId = ((await wsRes.json()) as { id: string }).id;
      await page.request.post(`${baseURL}/api/workspaces/${wsId}/select`);

      const seed = async (name: string, config: Record<string, unknown>) => {
        const res = await page.request.post(`${baseURL}/api/mcp`, {
          data: { scope: "project", cwd: root, name, config },
        });
        expect(res.ok()).toBeTruthy();
      };
      await seed("secret-http", {
        type: "http",
        url: "https://example.com/mcp",
        headers: { Authorization: `Bearer ${HEADER_SECRET}` },
      });
      await seed("secret-stdio", { type: "stdio", command: "true", env: { API_KEY: ENV_SECRET } });

      // The file on disk keeps the real values — only the response is redacted.
      const onDisk = readFileSync(join(root, ".mcp.json"), "utf8");
      expect(onDisk).toContain(HEADER_SECRET);
      expect(onDisk).toContain(ENV_SECRET);

      // The API — what a script reading it gets.
      const apiRes = await page.request.get(`${baseURL}/api/mcp?cwd=${encodeURIComponent(root)}`);
      expect(apiRes.ok()).toBeTruthy();
      const apiText = await apiRes.text();
      expect(apiText).not.toContain(HEADER_SECRET);
      expect(apiText).not.toContain(ENV_SECRET);
      const api = JSON.parse(apiText) as {
        configured: Array<{ name: string; config: { headers?: Record<string, string>; env?: Record<string, string> } }>;
      };
      const http = api.configured.find((s) => s.name === "secret-http");
      const stdio = api.configured.find((s) => s.name === "secret-stdio");
      expect(http?.config.headers).toEqual({ Authorization: "[REDACTED]" });
      expect(stdio?.config.env).toEqual({ API_KEY: "[REDACTED]" });

      await page.goto("/mcp");

      // Expand the stdio row first so its config is in the page too.
      const stdioRow = page.getByText("secret-stdio", { exact: true });
      await expect(stdioRow).toBeVisible({ timeout: 20_000 });
      await stdioRow.click();
      const httpRow = page.getByText("secret-http", { exact: true });
      await httpRow.click();

      const rawConfigs = page.getByTestId("mcp-raw-config");
      await expect(rawConfigs).toHaveCount(2);
      for (const details of await rawConfigs.all()) {
        await details.locator("summary").click();
      }
      const json = page.getByTestId("mcp-raw-config-json");
      await expect(json.filter({ hasText: '"Authorization": "[REDACTED]"' })).toBeVisible();
      await expect(json.filter({ hasText: '"API_KEY": "[REDACTED]"' })).toBeVisible();

      const html = await page.content();
      expect(html).not.toContain(HEADER_SECRET);
      expect(html).not.toContain(ENV_SECRET);

      await json.filter({ hasText: "Authorization" }).scrollIntoViewIfNeeded();
      await page.waitForTimeout(150);
      await page.screenshot({ path: resolve(SHOTS_DIR, "mcp-redact.png"), fullPage: false });
    } finally {
      const list = await page.request
        .get(`${baseURL}/api/workspaces`)
        .then((r) => r.json() as Promise<{ workspaces: Array<{ id: string; name: string }> }>)
        .catch(() => ({ workspaces: [] as Array<{ id: string; name: string }> }));
      const claudiusId = list.workspaces.find((w) => w.name === "claudius")?.id ?? null;
      if (claudiusId) {
        await page.request.post(`${baseURL}/api/workspaces/${claudiusId}/select`).catch(() => {});
      }
      if (wsId) {
        await page.request.delete(`${baseURL}/api/workspaces/${wsId}`).catch(() => {});
      }
      rmSync(root, { recursive: true, force: true });
    }
  });
});
