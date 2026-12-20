/**
 * CC 2.1.336 parity — "[VSCode] Improved Grep and Glob rows: found files open
 * as links under the row, and counts say what they count".
 *
 * Claudius showed Grep and Glob results only as text inside the collapsed
 * card. The row now reads the engine's structured output (`GlobOutput` /
 * `GrepOutput`, delivered as `tool_use_result`): the header says what the
 * count counts ("10 files", "15 matches in 3 files"), and the found files are
 * listed under the row as links into the Files view, eight at a time.
 *
 * Screenshot target: docs/cc-parity/2.1.336/search-found-files.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend, userText, type SdkEvent } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.336");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000002336g01";

const GLOB_FILES = [
  "lib/shared/cron.ts",
  "lib/shared/schedule-due.ts",
  "lib/shared/schedule-form.ts",
  "lib/shared/schedule-skip.ts",
  "lib/server/scheduler.ts",
  "lib/server/scheduler-store.ts",
  "components/schedule/ScheduleForm.tsx",
  "app/schedule/page.tsx",
  "tests/unit/cron.test.ts",
  "/etc/cron.d/system-job",
];

function call(id: string, name: string, input: Record<string, unknown>): SdkEvent {
  return {
    type: "sdk",
    message: {
      type: "assistant",
      uuid: `a-${id}`,
      parent_tool_use_id: null,
      message: { id: `msg_${id}`, role: "assistant", model: "claude-sonnet-4-6", content: [{ type: "tool_use", id, name, input }] },
    },
  };
}

function result(id: string, text: string, toolUseResult: Record<string, unknown>): SdkEvent {
  return {
    type: "sdk",
    message: {
      type: "user",
      uuid: `r-${id}`,
      parent_tool_use_id: null,
      message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, content: text, is_error: false }] },
      tool_use_result: toolUseResult,
    },
  };
}

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: SESSION },
  initEvent("sys-2336g"),
  userText("u-2336g", "Where is the cron scheduling code, and how often do we call nextFireAfter?"),
  call("toolu_2336_glob", "Glob", { pattern: "**/*{cron,schedul}*" }),
  result("toolu_2336_glob", GLOB_FILES.join("\n"), {
    durationMs: 12,
    numFiles: GLOB_FILES.length,
    filenames: GLOB_FILES,
    truncated: false,
  }),
  // Count and content modes list no files (`filenames: []` from the engine);
  // only files_with_matches does.
  call("toolu_2336_grep", "Grep", { pattern: "nextFireAfter" }),
  result("toolu_2336_grep", "Found 3 files\nlib/shared/cron.ts\nlib/server/scheduler.ts\ntests/unit/cron.test.ts", {
    mode: "files_with_matches",
    numFiles: 3,
    filenames: ["lib/shared/cron.ts", "lib/server/scheduler.ts", "tests/unit/cron.test.ts"],
  }),
  call("toolu_2336_count", "Grep", { pattern: "nextFireAfter", output_mode: "count" }),
  result("toolu_2336_count", "lib/shared/cron.ts:9\nlib/server/scheduler.ts:4\ntests/unit/cron.test.ts:2", {
    mode: "count",
    numFiles: 3,
    filenames: [],
    numMatches: 15,
  }),
  { type: "replay_done", hasMoreAbove: false },
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, EVENTS);
});

test("Grep and Glob rows count what they found and link the files", async ({ page }) => {
  await page.goto("/");
  const glob = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Glob"]'));
  const greps = page.getByTestId("tool-call").and(page.locator('[data-tool-name="Grep"]'));
  const grep = greps.nth(0);
  const count = greps.nth(1);
  await expect(glob).toHaveCount(1, { timeout: 15_000 });

  await expect(glob.getByTestId("tool-call-found-count")).toHaveText("10 files");
  await expect(grep.getByTestId("tool-call-found-count")).toHaveText("3 files");
  await expect(count.getByTestId("tool-call-found-count")).toHaveText("15 matches in 3 files");
  await expect(count.getByTestId("tool-call-found-files")).toHaveCount(0);

  // Eight listed up front, the rest behind "Show 2 more"; the path outside
  // the workspace is plain text, not a link.
  const globList = glob.getByTestId("tool-call-found-files");
  await expect(globList.getByTestId("tool-call-found-file")).toHaveCount(8);
  await expect(globList.getByTestId("tool-call-found-more")).toHaveText("Show 2 more");
  await expect(grep.getByTestId("tool-call-found-file")).toHaveCount(3);

  // Bring the Glob row's header into view for the shot.
  await glob.evaluate((el) => el.scrollIntoView({ block: "center" }));
  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "search-found-files.png") });

  await globList.getByTestId("tool-call-found-more").click();
  await expect(globList.getByTestId("tool-call-found-file")).toHaveCount(9);
  await expect(globList.getByTestId("tool-call-found-file-plain")).toHaveText("/etc/cron.d/system-job");

  // A found file opens in the Files view.
  await grep.getByTestId("tool-call-found-file").first().click();
  await expect(page).toHaveURL(/\/files\?path=lib%2Fshared%2Fcron\.ts/, { timeout: 15_000 });
});
