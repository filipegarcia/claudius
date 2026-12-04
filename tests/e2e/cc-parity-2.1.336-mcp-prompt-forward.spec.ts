/**
 * CC 2.1.336 parity — "Fixed typed `/mcp__server__prompt` commands going out
 * as plain text in headless sessions while the server was still connecting".
 *
 * Claudius checks a typed command against the session's command list before
 * the engine sees it. While an MCP server is still connecting its prompts are
 * not in that list, so `/mcp__srv__prompt` was refused with "Unknown command"
 * and the text was lost. It is now forwarded as a slash command, and the
 * engine waits for the server (or reports an unknown prompt inline).
 *
 * No new UI: the spec asserts the POST and the absence of the toast.
 */

import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend } from "./helpers/mock-chat";

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002336m01";

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    // The session's command list doesn't have the prompt yet.
    initEvent("sys-2336m"),
    { type: "replay_done", hasMoreAbove: false },
  ]);
});

test("a typed MCP prompt is forwarded while its server is still connecting", async ({ page }) => {
  const posts: Array<Record<string, unknown>> = [];
  await page.route(`**/api/sessions/${SESSION}/input`, async (route: Route) => {
    posts.push(route.request().postDataJSON() as Record<string, unknown>);
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });

  await composer.fill("/mcp__github__review_pr 412");
  await page.getByTestId("prompt-send").click();

  await expect.poll(() => posts.length, { timeout: 10_000 }).toBe(1);
  expect(posts[0]).toMatchObject({ text: "/mcp__github__review_pr 412", slash: true });
  await expect(page.getByText("Unknown command: /mcp__github__review_pr")).toHaveCount(0);
});

test("Enter sends a bare MCP prompt head the picker has no row for", async ({ page }) => {
  const posts: Array<Record<string, unknown>> = [];
  await page.route(`**/api/sessions/${SESSION}/input`, async (route: Route) => {
    posts.push(route.request().postDataJSON() as Record<string, unknown>);
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });

  await composer.click();
  await composer.pressSequentially("/mcp__fs__summarize");
  await composer.press("Enter");

  await expect.poll(() => posts.length, { timeout: 10_000 }).toBe(1);
  expect(posts[0]).toMatchObject({ text: "/mcp__fs__summarize", slash: true });
  await expect(page.getByText("Unknown command: /mcp__fs__summarize")).toHaveCount(0);
});

test("a typo that isn't an MCP prompt is still refused", async ({ page }) => {
  const posts: unknown[] = [];
  await page.route(`**/api/sessions/${SESSION}/input`, async (route: Route) => {
    posts.push(route.request().postDataJSON());
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
  });
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });
  await composer.fill("/lkjasdf");
  await page.getByTestId("prompt-send").click();
  await expect(page.getByText("Unknown command: /lkjasdf")).toBeVisible();
  expect(posts).toHaveLength(0);
});
