/**
 * CC 2.1.335 parity — "[VSCode] Fixed voice dictation dropping the last words
 * spoken just before you stopped it or pressed Send".
 *
 * Pressing Send while dictating used to send at once and throw away the
 * transcript still in flight. Now the send is held until the upstream's final
 * transcript arrives (2.5 s fallback), and the composer footer says
 * "Finishing dictation…" while it waits. This spec captures that held state in
 * context: tab strip, session header, Activity rail and composer.
 *
 * Same harness as the 2.1.311 dictation spec: the voice-stream `EventSource`
 * is a fake the test drives, Chromium's fake mic feeds `getUserMedia`, and the
 * chat backend is mocked.
 *
 * Screenshot target: docs/cc-parity/2.1.335/voice-finishing-dictation.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.335");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-00000335vd01";

test.use({
  launchOptions: { args: ["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream"] },
});

async function mockChatBackend(page: Page): Promise<{ inputs: string[] }> {
  const inputs: string[] = [];
  const events = [
    { type: "ready", sessionId: FAKE_SESSION_ID },
    { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-init-335vd", model: "claude-sonnet-4-6" } },
    { type: "replay_done", hasMoreAbove: false },
  ];
  await page.route("**/api/sessions", async (route: Route) => {
    if (route.request().method() !== "POST") return route.fallback();
    return route.fulfill({ json: { id: FAKE_SESSION_ID } });
  });
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/stream*`, async (route: Route) =>
    route.fulfill({
      status: 200,
      headers: { "Content-Type": "text/event-stream", "Cache-Control": "no-cache", Connection: "keep-alive" },
      body: events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""),
    }),
  );
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/input`, (route: Route) => {
    const body = route.request().postDataJSON() as { text?: string };
    inputs.push(body.text ?? "");
    return route.fulfill({ json: { ok: true, queued: false, uuid: `u-${inputs.length}` } });
  });
  await page.route("**/api/sessions/open-tabs*", (route: Route) =>
    route.fulfill({ json: { activeId: null, tabs: [] } }),
  );
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/pending-prompts`, (route: Route) =>
    route.fulfill({ json: { asks: [], permissions: [] } }),
  );
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/prompt-draft`, (route: Route) =>
    route.request().method() === "GET"
      ? route.fulfill({ json: { text: "", images: [] } })
      : route.fulfill({ json: { ok: true } }),
  );
  await page.route("**/api/limits*", (route: Route) =>
    route.fulfill({ json: { limits: { sessionUsd: 0, projectDailyUsd: 0 } } }),
  );
  return { inputs };
}

async function mockVoice(page: Page): Promise<{ closes: string[] }> {
  const closes: string[] = [];
  await page.route("**/api/voice/chunk**", (route: Route) => route.fulfill({ status: 200, json: { ok: true } }));
  await page.route("**/api/voice/close**", (route: Route) => {
    closes.push(route.request().url());
    return route.fulfill({ status: 200, json: { ok: true } });
  });
  await page.addInitScript(() => {
    const Real = window.EventSource;
    class FakeVoiceES extends EventTarget {
      url: string;
      readyState = 1;
      constructor(url: string) {
        super();
        this.url = url;
        (window as unknown as { __voiceES?: FakeVoiceES }).__voiceES = this;
      }
      close() {
        this.readyState = 2;
      }
      emit(name: string, data: string) {
        if (this.readyState === 2) return;
        this.dispatchEvent(new MessageEvent(name, { data }));
      }
    }
    function Wrapped(this: unknown, url: string | URL, init?: EventSourceInit) {
      const u = String(url);
      if (u.includes("/api/voice/stream")) return new FakeVoiceES(u);
      return new Real(url, init);
    }
    Object.assign(Wrapped, { CONNECTING: 0, OPEN: 1, CLOSED: 2 });
    Wrapped.prototype = Real.prototype;
    window.EventSource = Wrapped as unknown as typeof EventSource;
  });
  return { closes };
}

async function emitVoice(page: Page, name: string, data: unknown): Promise<void> {
  await page.waitForFunction(() => Boolean((window as unknown as { __voiceES?: unknown }).__voiceES));
  await page.evaluate(
    ([n, d]) =>
      (window as unknown as { __voiceES: { emit: (n: string, d: string) => void } }).__voiceES.emit(
        n as string,
        d as string,
      ),
    [name, JSON.stringify(data)],
  );
}

test.beforeEach(async ({ context }, testInfo) => {
  if (testInfo.project.name === "chromium") await context.grantPermissions(["microphone"]);
});

test("Send while dictating shows 'Finishing dictation…' and holds the message until the last words arrive", async ({
  page,
}) => {
  await activateClaudiusWorkspace(page);
  const backend = await mockChatBackend(page);
  const { closes } = await mockVoice(page);
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  const mic = page.getByTestId("prompt-mic");
  await mic.click();
  await expect(mic).toHaveClass(/bg-red-500/);
  await emitVoice(page, "ready", { id: "x" });
  await emitVoice(page, "message", { type: "TranscriptText", data: "Add a retry to the upload worker" });
  await emitVoice(page, "message", { type: "TranscriptInterim", data: "with" });
  await expect(composer).toHaveValue("Add a retry to the upload worker with");

  await page.getByTestId("prompt-send").click();

  // Held: the upstream was asked to close, nothing has been sent, the draft
  // is still in the composer, and the footer says why.
  await expect.poll(() => closes.length).toBeGreaterThan(0);
  const held = page.getByTestId("prompt-voice-send-held");
  await expect(held).toBeVisible();
  await expect(held).toHaveText("Finishing dictation…");
  await expect(page.getByTestId("prompt-send")).toBeDisabled();
  await expect(composer).toHaveValue("Add a retry to the upload worker with");
  expect(backend.inputs).toEqual([]);

  await page.screenshot({ path: resolve(SHOTS_DIR, "voice-finishing-dictation.png"), fullPage: false });
  // Still held after the capture, so the PNG shows the held state.
  expect(backend.inputs).toEqual([]);

  // The final transcript for the tail utterance, then the upstream's close:
  // the message goes out with the last words and the status disappears.
  await emitVoice(page, "message", { type: "TranscriptText", data: "with exponential backoff" });
  await emitVoice(page, "close", { code: 1000, reason: "" });
  await expect
    .poll(() => backend.inputs)
    .toEqual(["Add a retry to the upload worker with exponential backoff"]);
  await expect(held).toHaveCount(0);
  await expect(composer).toHaveValue("");
});
