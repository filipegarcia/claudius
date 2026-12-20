/**
 * CC 2.1.335 parity — "Fixed `/context` listing MCP tools as deferred after
 * the API endpoint had refused tool search".
 *
 * When the endpoint refuses tool search every MCP schema sits in the window:
 * the engine reports no `mcp_tools_deferred` category, though `mcpTools[]`
 * can still carry `isLoaded: false` (or omit it). The overlay printed
 * "deferred" for each of those. `mcpToolLabel` (lib/shared/context-bar.ts)
 * now says "deferred" only while an `mcp_tools_deferred` row is present and
 * the tool is explicitly not loaded.
 *
 * Screenshot target: docs/cc-parity/2.1.335/context-mcp-loaded.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { mockChatBackend, initEvent, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.335");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000002335c01";

const BASE_CATEGORIES = [
  { id: "system_prompt", name: "System prompt", tokens: 4000, color: "claude", kind: "used" },
  { id: "system_tools", name: "System tools", tokens: 14_000, color: "warning", kind: "used" },
  { id: "mcp_tools", name: "MCP tools", tokens: 9_600, color: "cyan_FOR_SUBAGENTS_ONLY", kind: "used" },
  { id: "messages", name: "Messages", tokens: 12_400, color: "purple_FOR_SUBAGENTS_ONLY", kind: "used" },
  { id: "free_space", name: "Free space", tokens: 160_000, color: "inactive", kind: "free" },
];

const MCP_TOOLS = [
  { name: "search_issues", serverName: "linear", tokens: 2_400, isLoaded: false },
  { name: "create_issue", serverName: "linear", tokens: 2_100, isLoaded: false },
  { name: "query", serverName: "postgres", tokens: 3_000, isLoaded: false },
  // `isLoaded` is optional in the SDK type; absent is not proof of deferral.
  { name: "list_tables", serverName: "postgres", tokens: 2_100 },
];

function contextResponse(categories: unknown[]) {
  return {
    categories,
    totalTokens: 40_000,
    maxTokens: 200_000,
    rawMaxTokens: 200_000,
    percentage: 20,
    gridRows: [],
    model: "claude-sonnet-4-6",
    memoryFiles: [],
    mcpTools: MCP_TOOLS,
  };
}

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  initEvent("sys-1"),
  { type: "replay_done", hasMoreAbove: false },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

async function openContext(page: Page, body: unknown): Promise<void> {
  await mockChatBackend(page, FAKE_SESSION_ID, PRELUDE);
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/context*`, async (route: Route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) }),
  );
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });
  await composer.fill("/context");
  await page.getByTestId("prompt-send").click();
  await expect(page.getByText("Context window")).toBeVisible({ timeout: 15_000 });
}

test.describe("CC 2.1.335 — /context MCP tools after tool search was refused", () => {
  test("without an mcp_tools_deferred row every MCP tool reads loaded", async ({ page }) => {
    await openContext(page, contextResponse(BASE_CATEGORIES));

    const rows = page.getByTestId("context-mcp-tool-row");
    await expect(rows).toHaveCount(MCP_TOOLS.length);
    const labels = page.getByTestId("context-mcp-tool-label");
    await expect(labels).toHaveText(MCP_TOOLS.map(() => "loaded"));

    const list = page.getByTestId("context-mcp-tools");
    await list.evaluate((el) => el.scrollIntoView({ block: "center" }));
    await page.waitForTimeout(200);
    await page.screenshot({ path: resolve(SHOTS_DIR, "context-mcp-loaded.png"), fullPage: false });
  });

  test("with deferral active, only tools with isLoaded false read deferred", async ({ page }) => {
    await openContext(
      page,
      contextResponse([
        ...BASE_CATEGORIES,
        {
          id: "mcp_tools_deferred",
          name: "MCP tools (deferred)",
          tokens: 7_500,
          color: "inactive",
          kind: "deferred",
          isDeferred: true,
        },
      ]),
    );
    await expect(page.getByTestId("context-mcp-tool-label")).toHaveText([
      "deferred",
      "deferred",
      "deferred",
      "loaded",
    ]);
  });
});
