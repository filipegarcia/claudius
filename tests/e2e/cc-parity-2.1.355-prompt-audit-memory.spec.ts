/**
 * CC 2.1.354 — "Improved /doctor prompt-audit to check saved memories and
 * find writing-style rules, such as 'sacrifice grammar', that make Claude's
 * writing worse".
 *
 * The project's auto-memory files now join the audit as `memory` sources
 * (`lib/server/prompt-audit.ts#listMemorySources`), a `writing-style` pattern
 * flags "sacrifice grammar" rules (`lib/shared/prompt-audit.ts`), and
 * `app/api/doctor/route.ts#promptAuditChecks` counts those under their own
 * name ("N writing-style rule(s) that make(s) Claude's writing worse") ahead
 * of the stale-pattern count. A memory-only finding links to the Memory page
 * ("Review in Memory", `pickPromptAuditLink`).
 *
 * `GET /api/doctor` is mocked with the row the real route builds for a
 * workspace whose saved memories hold one writing-style rule and one
 * step-by-step rule. The snippets/notes are what `findStalePromptPatterns`
 * returns for those memory bodies. The real audit over a temp HOME is covered
 * by tests/unit/cc-parity-2.1.354-prompt-audit-memory.test.ts.
 *
 * Screenshot target: docs/cc-parity/2.1.355/prompt-audit-memory.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.355");
mkdirSync(SHOTS_DIR, { recursive: true });

type Check = {
  id: string;
  label: string;
  status: "ok" | "warn" | "fail";
  detail?: string;
  link?: { href: string; label: string };
  category?: "prompt-audit" | "config-files";
};

// Exactly as `promptAuditChecks` joins them: counts (" · "), ". ", then the
// examples ("; "), findings formatted `${kind}:${name} — ${note} ("${snippet}")`.
const WRITING_STYLE_COUNT = "1 writing-style rule that makes Claude's writing worse";
const STALE_COUNT = "1 stale prompting pattern";
const MEMORY_WRITING_STYLE =
  "memory:feedback_style.md — writing-style rule that makes Claude's writing worse " +
  '("…Keep replies short. Sacrifice grammar for concision in st…")';
const MEMORY_COT =
  "memory:feedback_testing.md — chain-of-thought scaffolding — redundant with native extended thinking " +
  '("…eedback --- Always think step by step before touching a f…")';

function reportWith(workspaceId: string, workspaceName: string, promptAudit: Check[] | null) {
  const checks: Check[] = [
    { id: "node", label: "Node.js", status: "ok", detail: "v22.0.0" },
    { id: "agent-sdk", label: "@anthropic-ai/claude-agent-sdk", status: "ok", detail: "0.3.354 (Claude Code 2.1.354)" },
    { id: "auth", label: "Auth", status: "ok", detail: "ANTHROPIC_API_KEY set" },
    { id: "git", label: "git", status: "ok", detail: "git version 2.43.0" },
    {
      id: "config-file:agents-skills",
      label: "Agent and skill files",
      status: "ok",
      detail: "No broken agent or skill files found.",
      category: "config-files",
    },
    ...(promptAudit ?? [
      {
        id: `prompt-audit:${workspaceId}`,
        label: `Prompt audit — ${workspaceName}`,
        status: "warn" as const,
        detail: `${WRITING_STYLE_COUNT} · ${STALE_COUNT}. ${MEMORY_WRITING_STYLE}; ${MEMORY_COT}`,
        link: { href: `/${workspaceId}/memory`, label: "Review in Memory" },
        category: "prompt-audit" as const,
      },
    ]),
  ];
  return { runtime: { node: "22.0.0", platform: "darwin", arch: "arm64" }, sdk: { version: "0.3.354" }, checks };
}

async function activeWorkspace(page: Page): Promise<{ id: string; name: string }> {
  const list = (await page.request.get("/api/workspaces").then((r) => r.json())) as {
    activeId: string | null;
    workspaces: Array<{ id: string; name: string }>;
  };
  const ws = list.workspaces.find((w) => w.id === list.activeId) ?? list.workspaces[0];
  expect(ws).toBeDefined();
  return ws;
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test.describe("CC 2.1.354 — prompt audit of saved memories", () => {
  test("a saved memory's writing-style rule is flagged and links to Memory", async ({ page }) => {
    const ws = await activeWorkspace(page);
    await page.route("**/api/doctor", async (route: Route) => {
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(reportWith(ws.id, ws.name, null)),
      });
    });

    await page.goto("/doctor?section=prompt-audit");
    const section = page.getByTestId("doctor-prompt-audit-section");
    await expect(section).toBeVisible({ timeout: 15_000 });

    const row = section.locator("li", { hasText: `Prompt audit — ${ws.name}` });
    await expect(row).toBeVisible();
    // Writing-style rules are counted under their own name, ahead of stale patterns.
    await expect(row).toContainText(`${WRITING_STYLE_COUNT} · ${STALE_COUNT}.`);
    // The findings come from saved memories (`memory:` sources).
    await expect(row).toContainText(MEMORY_WRITING_STYLE);
    await expect(row).toContainText("Sacrifice grammar for concision");
    await expect(row).toContainText("memory:feedback_testing.md");

    const link = page.getByTestId(`doctor-link-prompt-audit:${ws.id}`);
    await expect(link).toBeVisible();
    await expect(link).toHaveText("Review in Memory");
    await expect(link).toHaveAttribute("href", `/${ws.id}/memory`);

    await row.scrollIntoViewIfNeeded();
    await page.waitForTimeout(200);
    await page.screenshot({ path: resolve(SHOTS_DIR, "prompt-audit-memory.png"), fullPage: false });

    await link.click();
    await expect(page).toHaveURL(new RegExp(`/${ws.id}/memory$`));
  });

  test("the empty state names saved memories among the audited sources", async ({ page }) => {
    const ws = await activeWorkspace(page);
    await page.route("**/api/doctor", async (route: Route) => {
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(reportWith(ws.id, ws.name, [])),
      });
    });

    await page.goto("/doctor?section=prompt-audit");
    const section = page.getByTestId("doctor-prompt-audit-section");
    await expect(section).toBeVisible({ timeout: 15_000 });
    await expect(section).toContainText(
      "No CLAUDE.md files, skills, agents, commands, or saved memories found to audit yet.",
    );
  });
});
