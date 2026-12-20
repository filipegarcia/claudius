/**
 * CC 2.1.352 parity — "Fixed cloud sessions starting a turn by themselves
 * right after you press Stop because a notification was waiting; it is now
 * read after your next turn".
 *
 * Claudius's copy lives in its own message queue: Stop holds what's queued
 * behind the turn (CC 2.1.316), and now every drain honours that hold, so
 * answering or dismissing a prompt after Stop no longer sends it
 * (unit-tested in tests/unit/cc-parity-2.1.352-no-turn-after-stop.test.ts).
 * The queue strip used to keep saying "sends after current response" though
 * nothing was running; held rows now read "Held after Stop · sends after your
 * next message".
 *
 * The chat backend is mocked; the queue snapshot carries `heldByStop`.
 *
 * Screenshot target: docs/cc-parity/2.1.352/queue-held-after-stop.png
 */
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { assistantText, initEvent, mockChatBackend, userText } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.352");
mkdirSync(SHOTS_DIR, { recursive: true });

const SESSION = "aaaaaaaa-bbbb-cccc-dddd-000000352q01";
const NOW = Date.now();

function queueEvent(held: boolean) {
  return {
    type: "queue:updated",
    at: NOW,
    sessionId: SESSION,
    queue: [
      { uuid: "q-1", text: "also bump the retry limit to 5", createdAtMs: NOW, ...(held ? { heldByStop: true } : {}) },
    ],
    sdkQueuedTurns: 0,
  };
}

const BASE = [
  { type: "ready", sessionId: SESSION },
  initEvent("sys-init-352q"),
  { type: "replay_done", hasMoreAbove: false },
  userText("u-1", "Run the full test suite and fix what breaks."),
  assistantText("a-1", "Running the suite now — two failures in the upload client so far."),
];

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
});

test("a queue held by Stop says it sends after the next message", async ({ page }) => {
  await mockChatBackend(page, SESSION, [...BASE, { type: "turn_status", status: "idle" }, queueEvent(true)]);
  await page.goto("/");

  const strip = page.getByTestId("queue-indicator");
  await expect(strip).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId("queue-held")).toHaveText("Held after Stop · sends after your next message");
  await expect(strip).not.toContainText("sends after current response");
  await expect(page.getByTestId("queue-item")).toContainText("also bump the retry limit to 5");

  await page.waitForTimeout(200);
  await page.screenshot({ path: resolve(SHOTS_DIR, "queue-held-after-stop.png"), fullPage: false });
});

test("control: an ordinary queue keeps its wording", async ({ page }) => {
  await mockChatBackend(page, SESSION, [...BASE, { type: "turn_status", status: "running" }, queueEvent(false)]);
  await page.goto("/");
  await expect(page.getByTestId("queue-indicator")).toContainText("Queued · sends after current response", {
    timeout: 15_000,
  });
  await expect(page.getByTestId("queue-held")).toHaveCount(0);
});
