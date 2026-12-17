/**
 * CC 2.1.352 — "Fixed the `/` menu closing when typing a command or skill
 * name with accented, Japanese, Chinese, Korean or Cyrillic letters", and
 * "Added `/code-review --stack` …".
 *
 * Claudius's composer had its own copy of the menu bug: the picker lowercased
 * only the typed query and never NFC-folded either side, so a capitalised
 * Cyrillic name (`Обзор`) or an NFD-stored accented name (`café` read off
 * APFS) matched nothing and the menu closed. Matching is now folded
 * (unit-tested in tests/unit/cc-parity-2.1.352-slash-non-ascii.test.ts).
 * The `/code-review` row's hint now lists `--stack` and the other flags.
 *
 * The chat backend is mocked; the session's commands come from a
 * `session_snapshot` init.
 *
 * Screenshot target: docs/cc-parity/2.1.352/slash-non-ascii.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.352");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000000352001";
const CYRILLIC = "Обзор-кода";
const NFD_CAFE = "cafe\u0301-notes";
const JAPANESE = "レビュー";

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, SESSION, [
    { type: "ready", sessionId: SESSION },
    initEvent("sys-init-352"),
    { type: "session_snapshot", init: { slashCommands: [CYRILLIC, NFD_CAFE, JAPANESE, "compact"], agents: [], skills: [] } },
    { type: "replay_done", hasMoreAbove: false },
  ]);
});

test("the / menu stays open for non-ASCII command names", async ({ page }) => {
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 30_000 });
  const rows = page.getByTestId("slash-command-row");

  // NFD-stored "café" found by an NFC query.
  await composer.click();
  await composer.pressSequentially("/caf\u00e9", { delay: 20 });
  await expect(rows.filter({ hasText: "café-notes" })).toHaveCount(1, { timeout: 10_000 });

  // Japanese.
  await composer.fill("");
  await composer.pressSequentially(`/${JAPANESE}`, { delay: 20 });
  await expect(rows.filter({ hasText: JAPANESE })).toHaveCount(1);

  // The /code-review row lists --stack and --comment.
  await composer.fill("");
  await composer.pressSequentially("/code-rev", { delay: 20 });
  const review = rows.filter({ hasText: "--stack" }).first();
  await expect(review).toBeVisible();
  await expect(review).toContainText("--comment");

  // A lowercase query finds the capitalised Cyrillic name, its typed letters bolded.
  await composer.fill("");
  await composer.pressSequentially("/обз", { delay: 20 });
  const row = rows.filter({ hasText: CYRILLIC });
  await expect(row).toHaveCount(1);
  expect((await row.locator("span.font-semibold").allTextContents()).join("")).toBe("Обз");

  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "slash-non-ascii.png"), fullPage: false });
});
