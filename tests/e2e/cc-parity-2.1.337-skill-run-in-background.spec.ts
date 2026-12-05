/**
 * CC 2.1.337 parity — "Added 'Run in background' for a running skill in
 * Desktop, cloud and Remote Control sessions, except on third-party
 * providers; `background: false` in its frontmatter keeps it in the
 * conversation".
 *
 * A running Skill row now carries a "Run in background" button beside its
 * timer. It posts `{ toolUseId }` to the session's background-task route
 * (the SDK's `backgroundTasks(toolUseId)`). When the engine refuses (a
 * third-party provider, or `background: false`), the row says so. The engine
 * answer is mocked here (no live engine in e2e). The engine's own ack text
 * for a forked skill that went to the background (2.1.337,
 * `Skill "<name>" launched (forked execution, running in the background).`)
 * keeps the "Continuing in background" badge after a reload.
 *
 * Screenshot target: docs/cc-parity/2.1.337/skill-run-in-background.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.337");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002337b01";

function skillCall(id: string, skill: string, args: string): SdkEvent {
  return {
    type: "sdk",
    message: {
      type: "assistant",
      uuid: `a-${id}`,
      parent_tool_use_id: null,
      message: {
        id: `msg_${id}`,
        role: "assistant",
        model: "claude-sonnet-4-6",
        content: [{ type: "tool_use", id, name: "Skill", input: { skill, args } }],
      },
    },
  };
}

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: SESSION },
  initEvent("sys-2337b"),
  { type: "replay_done", hasMoreAbove: false },
  userText("u-2337b", "Audit the dependencies, then draft the release notes."),
  assistantText("a-2337b-0", "Starting the dependency audit — it walks every lockfile, so it takes a while."),
  skillCall("toolu_2337_audit", "dependency-audit", "--all-workspaces"),
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a running skill can be moved to the background", async ({ page }) => {
  const posted: unknown[] = [];
  await mockChatBackend(page, SESSION, EVENTS);
  await page.route(`**/api/sessions/${SESSION}/background-task`, async (route: Route) => {
    posted.push(route.request().postDataJSON());
    return route.fulfill({ json: { ok: true, backgrounded: true } });
  });
  await page.goto("/");

  const row = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Skill"]'));
  await expect(row).toHaveCount(1, { timeout: 15_000 });
  const button = row.getByTestId("tool-call-run-in-background");
  await expect(button).toBeVisible();
  await expect(button).toHaveText("Run in background");

  await row.evaluate((el) => el.scrollIntoView({ block: "center" }));
  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "skill-run-in-background.png") });

  await button.click();
  await expect(row.getByTestId("tool-call-run-in-background-moved")).toHaveText("Moving to background…");
  expect(posted).toEqual([{ toolUseId: "toolu_2337_audit" }]);
  // Clicking the button didn't toggle the row open.
  await expect(row).toHaveAttribute("data-open", "0");
});

test("the engine's refusal shows on the row", async ({ page }) => {
  await mockChatBackend(page, SESSION, EVENTS);
  await page.route(`**/api/sessions/${SESSION}/background-task`, (route: Route) =>
    route.fulfill({ json: { ok: true, backgrounded: false } }),
  );
  await page.goto("/");

  const row = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Skill"]'));
  await row.getByTestId("tool-call-run-in-background").click({ timeout: 15_000 });
  await expect(row.getByTestId("tool-call-run-in-background-refused")).toHaveText(
    "This skill can't move to the background",
  );
});

test("a failed request can be tried again", async ({ page }) => {
  await mockChatBackend(page, SESSION, EVENTS);
  let calls = 0;
  await page.route(`**/api/sessions/${SESSION}/background-task`, (route: Route) => {
    calls += 1;
    return calls === 1
      ? route.fulfill({ status: 503, json: { error: "no active query" } })
      : route.fulfill({ json: { ok: true, backgrounded: true } });
  });
  await page.goto("/");

  const row = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Skill"]'));
  await row.getByTestId("tool-call-run-in-background").click({ timeout: 15_000 });
  await expect(row.getByTestId("tool-call-run-in-background-failed")).toHaveText("Couldn't reach the session");
  await row.getByTestId("tool-call-run-in-background").click();
  await expect(row.getByTestId("tool-call-run-in-background-moved")).toBeVisible();
  expect(calls).toBe(2);
});

test("the engine's background ack keeps the badge on a reloaded skill row", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    ...EVENTS,
    {
      type: "sdk",
      message: {
        type: "user",
        uuid: "r-2337b-ack",
        parent_tool_use_id: null,
        message: {
          role: "user",
          content: [
            {
              type: "tool_result",
              tool_use_id: "toolu_2337_audit",
              content:
                'Skill "dependency-audit" launched (forked execution, running in the background). It will report back when it finishes.',
              is_error: false,
            },
          ],
        },
      },
    },
  ]);
  await page.goto("/");
  const row = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Skill"]'));
  await expect(row).toHaveCount(1, { timeout: 15_000 });
  await expect(row.getByTestId("tool-call-detached-badge")).toHaveText("Continuing in background");
  await expect(row.getByTestId("tool-call-run-in-background")).toHaveCount(0);
});

test("a skill row left running by an ended turn offers nothing to move", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    ...EVENTS,
    {
      type: "sdk",
      message: { type: "result", uuid: "r-2337b", subtype: "success", num_turns: 1, duration_ms: 500, total_cost_usd: 0 },
    },
  ]);
  await page.goto("/");
  const row = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Skill"]'));
  await expect(row).toHaveCount(1, { timeout: 15_000 });
  await expect(page.getByTestId("tool-call-run-in-background")).toHaveCount(0);
});

test("other running tools get no button", async ({ page }) => {
  await mockChatBackend(page, SESSION, [
    ...EVENTS.slice(0, -1),
    {
      type: "sdk",
      message: {
        type: "assistant",
        uuid: "a-bash",
        parent_tool_use_id: null,
        message: {
          id: "msg_bash",
          role: "assistant",
          model: "claude-sonnet-4-6",
          content: [{ type: "tool_use", id: "toolu_2337_bash", name: "Bash", input: { command: "sleep 30" } }],
        },
      },
    },
  ]);
  await page.goto("/");
  const bash = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Bash"]'));
  await expect(bash).toHaveCount(1, { timeout: 15_000 });
  await expect(page.getByTestId("tool-call-run-in-background")).toHaveCount(0);
});
