/**
 * CC 2.1.354 — "Added a start-up warning and a /status line when auto
 * memory's MEMORY.md is over its 200-line or 25KB load limit".
 *
 * `GET /api/doctor/files` now reports a `memory` problem per project whose
 * MEMORY.md is over a limit. /status counts it with the others and, when it
 * is this session's own project (matched by workspace id, falling back to
 * `projectRoot` against the session cwd), shows its text. Another project's MEMORY.md only adds to the count.
 * /doctor's Config files section lists it with an "Open Memory" link.
 *
 * Both endpoints are mocked; the real problem list (temp HOME, 240-line
 * MEMORY.md, auto memory on/off) is covered by
 * tests/unit/cc-parity-2.1.354-memory-limit.test.ts.
 *
 * Screenshot targets: docs/cc-parity/2.1.355/memory-limit-status.png,
 * docs/cc-parity/2.1.355/memory-limit-doctor.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.355");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "cccccccc-1111-2222-3333-0000003354me";
const CWD = process.cwd();
const OTHER_ROOT = "/Users/me/other-project";

type SdkEvent = Record<string, unknown>;

function sseBody(events: SdkEvent[]): string {
  return events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join("");
}

const PRELUDE: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  {
    type: "sdk",
    message: { type: "system", subtype: "init", uuid: "sys-init-0", model: "claude-sonnet-4-6", cwd: CWD },
  },
  { type: "replay_done", hasMoreAbove: false },
];

async function mockChatBackend(page: Page): Promise<void> {
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "POST") return route.fallback();
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ id: FAKE_SESSION_ID }) });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/stream*`, async (route: Route) => {
    return route.fulfill({
      status: 200,
      headers: { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" },
      body: sseBody(PRELUDE),
    });
  });
  await page.route("**/api/sessions/open-tabs*", async (route: Route) => {
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ activeId: null, tabs: [] }) });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/pending-prompts`, async (route: Route) => {
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ asks: [], permissions: [] }) });
  });
  await page.route("**/api/limits*", async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      // With a session cwd, ChatSurface reads `overrides` off the limits state.
      body: JSON.stringify({ limits: { sessionUsd: 0, projectDailyUsd: 0 }, overrides: {}, audit: [] }),
    });
  });
}

const OWN_REASON =
  "MEMORY.md is 240 lines — only the first 200 load. Move detail into topic files and keep MEMORY.md a short index.";
const OTHER_REASON =
  "MEMORY.md is 31.2KB — only the first 25KB load. Move detail into topic files and keep MEMORY.md a short index.";

const PROBLEMS = [
  {
    kind: "memory",
    scope: "project",
    name: "MEMORY.md",
    path: "/Users/me/.claude/projects/-this-project/memory/MEMORY.md",
    reason: OWN_REASON,
    workspace: { id: "ws-this", name: "claudius" },
    projectRoot: CWD,
  },
  {
    kind: "memory",
    scope: "project",
    name: "MEMORY.md",
    path: "/Users/me/.claude/projects/-Users-me-other-project/memory/MEMORY.md",
    reason: OTHER_REASON,
    workspace: { id: "ws-other", name: "other-project" },
    projectRoot: OTHER_ROOT,
  },
];

function doctorReport() {
  return {
    runtime: { node: "22.0.0", platform: "darwin", arch: "arm64" },
    sdk: { version: "0.3.354" },
    checks: [
      { id: "node", label: "Node.js", status: "ok", detail: "v22.0.0" },
      { id: "auth", label: "Auth", status: "ok", detail: "ANTHROPIC_API_KEY set" },
      {
        id: "config-file:memory:ws-this",
        label: "MEMORY.md over its load limit — claudius",
        status: "warn",
        detail: `${PROBLEMS[0].path} — ${OWN_REASON}`,
        link: { href: "/ws-this/memory", label: "Open Memory" },
        category: "config-files",
      },
      {
        id: "config-file:agents-skills",
        label: "Agent and skill files",
        status: "ok",
        detail: "No broken agent or skill files found.",
        category: "config-files",
      },
    ],
  };
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  // /status picks the session's own MEMORY.md problem by workspace id, so
  // "this project's" problem carries the active workspace's real id.
  const { activeId } = (await page.request.get("/api/workspaces").then((r) => r.json())) as { activeId: string | null };
  if (activeId) PROBLEMS[0].workspace.id = activeId;
});

test("/status shows this project's MEMORY.md load-limit line", async ({ page }) => {
  await mockChatBackend(page);
  await page.route("**/api/doctor/files*", async (route: Route) => {
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ problems: PROBLEMS, checks: [] }),
    });
  });
  await page.route("**/api/doctor", async (route: Route) => {
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(doctorReport()) });
  });

  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });
  await composer.fill("/status");
  await page.getByTestId("prompt-send").click();
  await expect(page.getByText("Session status")).toBeVisible({ timeout: 5_000 });

  const problems = page.getByTestId("status-problems");
  await expect(problems).toBeVisible({ timeout: 5_000 });
  // Both count; only this session's project gets its line.
  await expect(problems).toContainText("2 problems");
  const line = page.getByTestId("status-memory-limit");
  await expect(line).toHaveCount(1);
  await expect(line).toHaveText(OWN_REASON);
  await expect(line).toContainText("MEMORY.md is 240 lines — only the first 200 load");
  await expect(page.getByText(OTHER_REASON)).toHaveCount(0);

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "memory-limit-status.png"), fullPage: false });

  await page.getByTestId("status-problems-link").click();
  await expect(page).toHaveURL(/\/doctor\?section=config-files$/);
  const section = page.getByTestId("doctor-config-files-section");
  await expect(section).toBeVisible({ timeout: 15_000 });
  const row = section.locator("li", { hasText: "MEMORY.md over its load limit — claudius" });
  await expect(row).toBeVisible();
  await expect(row).toContainText("only the first 200 load");
  await expect(page.getByTestId("doctor-link-config-file:memory:ws-this")).toHaveText("Open Memory");

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "memory-limit-doctor.png"), fullPage: false });
});

test("the chat shows a start-up warning for this workspace's MEMORY.md, and it dismisses", async ({ page }) => {
  await mockChatBackend(page);
  const memoryQueries: URL[] = [];
  await page.route("**/api/doctor/files*", async (route: Route) => {
    const url = new URL(route.request().url());
    // The notice asks for this workspace's memory problem only.
    if (url.searchParams.get("kind") === "memory") memoryQueries.push(url);
    const problems = url.searchParams.get("kind") === "memory" ? [PROBLEMS[0]] : PROBLEMS;
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ problems, checks: [] }) });
  });

  await page.goto("/");
  await expect(page.getByTestId("prompt-input")).toBeVisible({ timeout: 15_000 });
  const notice = page.getByTestId("memory-index-limit-notice");
  await expect(notice).toBeVisible({ timeout: 10_000 });
  await expect(notice).toContainText("MEMORY.md is 240 lines — only the first 200 load");
  await expect(notice).not.toContainText(OTHER_REASON);
  expect(memoryQueries.length).toBeGreaterThan(0);
  expect(memoryQueries.every((u) => !!u.searchParams.get("workspaceId"))).toBe(true);

  await page.waitForTimeout(150);
  await page.screenshot({ path: resolve(SHOTS_DIR, "memory-limit-startup.png"), fullPage: false });

  await page.getByTestId("memory-index-limit-dismiss").click();
  await expect(notice).toHaveCount(0);
});
