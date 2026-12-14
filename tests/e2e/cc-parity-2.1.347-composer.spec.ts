/**
 * CC 2.1.347 parity — composer fixes:
 *   - "[VSCode] Fixed code pasted at the start of a line losing its first
 *     line's indentation when you send it". The composer sent `text.trim()`;
 *     now only leading blank lines and trailing whitespace go.
 *   - "Fixed path lists such as @./ … Enter or Tab could overwrite another
 *     word or pick a file with a similar name". The open @ (and /) menu
 *     follows the caret only within the token being typed and closes when
 *     the caret lands anywhere else, a completed mention included; accepting
 *     a row only ever replaces the token it was showing (all of it, so a
 *     mid-token caret leaves no stray tail).
 *   - "[VSCode] Fixed the microphone button looking ready before it was
 *     recording, so that your first words were lost". The mic only turns red
 *     once audio flows; until then it shows a neutral "starting" spinner, and
 *     a click on it cancels at once.
 *
 * The chat backend, `/api/fs/list` and the voice routes are mocked; the
 * voice-stream `EventSource` is the same fake the 2.1.311 voice specs use, and
 * `getUserMedia` is held behind a gate the test releases.
 *
 * Screenshot target: docs/cc-parity/2.1.347/mic-starting.png
 */

import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type Page, type Route } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { initEvent, mockChatBackend } from "./helpers/mock-chat";

const SHOTS_DIR = resolve(process.cwd(), "docs/cc-parity/2.1.347");
mkdirSync(SHOTS_DIR, { recursive: true });

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-00000347cp01";

test.use({
  launchOptions: { args: ["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream"] },
});

type FsEntry = { relPath: string; absPath: string; type: "file" | "dir" };
const file = (relPath: string): FsEntry => ({ relPath, absPath: `/repo/${relPath}`, type: "file" });
const dir = (relPath: string): FsEntry => ({ relPath, absPath: `/repo/${relPath}`, type: "dir" });

async function setup(page: Page, fsAnswer: (q: string) => FsEntry[] = () => []): Promise<{ inputs: string[] }> {
  const inputs: string[] = [];
  await mockChatBackend(page, FAKE_SESSION_ID, [
    { type: "ready", sessionId: FAKE_SESSION_ID },
    initEvent("sys-init-347cp"),
    { type: "replay_done", hasMoreAbove: false },
  ]);
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/prompt-draft`, (route: Route) =>
    route.request().method() === "GET"
      ? route.fulfill({ json: { text: "", images: [] } })
      : route.fulfill({ json: { ok: true } }),
  );
  await page.route(`**/api/sessions/${FAKE_SESSION_ID}/input`, (route: Route) => {
    const body = route.request().postDataJSON() as { text?: string };
    inputs.push(body?.text ?? "");
    return route.fulfill({ json: { ok: true, queued: false, uuid: `u-${inputs.length}` } });
  });
  await page.route("**/api/fs/list**", (route: Route) => {
    const q = new URL(route.request().url()).searchParams.get("q") ?? "";
    return route.fulfill({ json: { entries: fsAnswer(q) } }).catch(() => {});
  });
  return { inputs };
}

async function mockVoice(page: Page): Promise<void> {
  await page.route("**/api/voice/chunk**", (route: Route) => route.fulfill({ status: 200, json: { ok: true } }));
  await page.route("**/api/voice/close**", (route: Route) => route.fulfill({ status: 200, json: { ok: true } }));
  await page.addInitScript(() => {
    // The voice-stream SSE, driven by the test (see the 2.1.311 specs).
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

    // The mic stays "being acquired" (as behind a permission prompt or a
    // slow device) until the test calls `__releaseMic()`.
    const md = navigator.mediaDevices;
    if (md?.getUserMedia) {
      const real = md.getUserMedia.bind(md);
      let release: () => void = () => {};
      const gate = new Promise<void>((r) => {
        release = r;
      });
      (window as unknown as { __releaseMic?: () => void }).__releaseMic = () => release();
      const streams: MediaStream[] = [];
      (window as unknown as { __micStreams?: MediaStream[] }).__micStreams = streams;
      md.getUserMedia = async (constraints?: MediaStreamConstraints) => {
        await gate;
        const stream = await real(constraints);
        streams.push(stream);
        return stream;
      };
    }
  });
}

test.beforeEach(async ({ page, context }, testInfo) => {
  if (testInfo.project.name === "chromium") await context.grantPermissions(["microphone"]);
  await activateClaudiusWorkspace(page);
});

test("sending code keeps its first line's indentation", async ({ page }) => {
  const { inputs } = await setup(page);
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  await composer.fill("    const x = 1;\n    y()");
  await page.getByTestId("prompt-send").click();

  await expect.poll(() => inputs.length).toBe(1);
  expect(inputs[0]).toBe("    const x = 1;\n    y()");
  expect(inputs[0].startsWith("    ")).toBe(true);
  await expect(composer).toHaveValue("");
});

test("leading blank lines and trailing whitespace are still dropped", async ({ page }) => {
  const { inputs } = await setup(page);
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  await composer.fill("\n\n  if (x) {\n    run()\n  }\n\n  ");
  await page.getByTestId("prompt-send").click();
  await expect.poll(() => inputs.length).toBe(1);
  expect(inputs[0]).toBe("  if (x) {\n    run()\n  }");
});

test("moving the caret onto a completed @mention never lets Enter overwrite it", async ({ page }) => {
  const { inputs } = await setup(page, (q) => {
    if (q === "sr") return [dir("src/"), file("src/index.ts")];
    // No exact `a.ts` row: a menu reopened on `@a.ts` would pick `lib/a.ts`.
    if (q === "a.ts") return [file("lib/a.ts")];
    return [];
  });
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  await composer.focus();
  await composer.pressSequentially("see @a.ts and @sr");
  await expect(page.getByText("src/index.ts")).toBeVisible();

  // Click right after `@a.ts` (measured with the textarea's own font).
  const at = await composer.evaluate((el: HTMLTextAreaElement) => {
    const cs = getComputedStyle(el);
    const ctx = document.createElement("canvas").getContext("2d")!;
    ctx.font = `${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
    const r = el.getBoundingClientRect();
    return {
      x: r.left + parseFloat(cs.paddingLeft) + ctx.measureText("see @a.ts").width + 1,
      y: r.top + parseFloat(cs.paddingTop) + parseFloat(cs.lineHeight) / 2,
    };
  });
  await page.mouse.click(at.x, at.y);
  await expect
    .poll(() => composer.evaluate((el: HTMLTextAreaElement) => el.selectionStart))
    .toBe("see @a.ts".length);

  // `@a.ts` was completed earlier, not being typed: the menu closes rather
  // than reopening there, and `sr`'s rows are gone too.
  await expect(page.getByText("src/index.ts")).toHaveCount(0);
  await page.waitForTimeout(300);
  await expect(page.getByText("lib/a.ts")).toHaveCount(0);

  // So Enter just sends the prompt as written: neither mention is rewritten.
  await page.keyboard.press("Enter");
  await expect.poll(() => inputs.length).toBe(1);
  expect(inputs[0]).toBe("see @a.ts and @sr");
});

test("moving the caret off the @token closes the menu", async ({ page }) => {
  await setup(page, (q) => (q === "sr" || q === "s" || q === "" ? [dir("src/"), file("src/index.ts")] : []));
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  await composer.focus();
  await composer.pressSequentially("see @a.ts and @sr");
  await expect(page.getByText("src/index.ts")).toBeVisible();

  // ←×3 steps out of `@sr` onto the space before it: no token there.
  for (let i = 0; i < 3; i++) await page.keyboard.press("ArrowLeft");
  await expect(page.getByText("src/index.ts")).toHaveCount(0);
  await page.keyboard.press("Tab");
  await expect(composer).not.toHaveValue(/@src/);
});

test("moving the caret off the /token closes the slash menu", async ({ page }) => {
  await setup(page);
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  await composer.focus();
  await composer.pressSequentially("see /comp");
  await expect(page.getByTestId("slash-command-row").first()).toBeVisible();

  // ←×5 steps out of `/comp` onto the space before it: no token there.
  for (let i = 0; i < 5; i++) await page.keyboard.press("ArrowLeft");
  await expect(page.getByTestId("slash-command-row")).toHaveCount(0);
  await page.keyboard.press("Tab");
  await expect(composer).toHaveValue("see /comp");
});

test("a pick with the caret mid-token replaces the whole token, leaving no stray tail", async ({ page }) => {
  await setup(page, (q) => {
    if (q === "foobar") return [file("foobar.ts")];
    if (q === "foo") return [file("foo.ts")];
    return [];
  });
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  await composer.focus();
  await composer.pressSequentially("@foobar");
  await expect(page.getByText("foobar.ts")).toBeVisible();

  for (let i = 0; i < 3; i++) await page.keyboard.press("ArrowLeft");
  await expect(page.getByText("foo.ts", { exact: true })).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(composer).toHaveValue("@foo.ts ");
});

test("the mic shows a starting state until it is actually recording", async ({ page }) => {
  await mockVoice(page);
  await setup(page);
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  await composer.fill("Rename the billing helper");

  const mic = page.getByTestId("prompt-mic");
  await expect(mic).toHaveAttribute("data-state", "idle");
  await mic.click();

  // The mic is still being acquired: no red "recording" look yet.
  await expect(mic).toHaveAttribute("data-state", "starting");
  await expect(mic).toHaveAttribute("title", "Starting microphone… Click to cancel.");
  await expect(mic).toHaveAttribute("aria-busy", "true");
  await expect(mic).not.toHaveClass(/bg-red-500/);
  await expect(mic).not.toHaveClass(/animate-pulse/);
  await expect(mic.locator("svg.animate-spin")).toBeVisible();
  // It stays that way while the mic is held.
  await page.waitForTimeout(400);
  await expect(mic).toHaveAttribute("data-state", "starting");

  await mic.hover();
  await page.screenshot({ path: resolve(SHOTS_DIR, "mic-starting.png"), fullPage: false });

  // Audio starts flowing: now it's recording.
  await page.evaluate(() => (window as unknown as { __releaseMic: () => void }).__releaseMic());
  await expect(mic).toHaveAttribute("data-state", "recording");
  await expect(mic).toHaveClass(/bg-red-500/);
  await expect(mic).toHaveAttribute("title", "Stop dictation");
  await expect(mic).toHaveAttribute("aria-busy", "false");
});

/** Record every `data-state` the mic button takes from here on. */
async function watchMicStates(page: Page): Promise<void> {
  await page.evaluate(() => {
    const el = document.querySelector('[data-testid="prompt-mic"]')!;
    const seen: string[] = [el.getAttribute("data-state") ?? ""];
    (window as unknown as { __micStates?: string[] }).__micStates = seen;
    new MutationObserver(() => seen.push(el.getAttribute("data-state") ?? "")).observe(el, {
      attributes: true,
      attributeFilter: ["data-state"],
    });
  });
}

const micStates = (page: Page) =>
  page.evaluate(() => (window as unknown as { __micStates: string[] }).__micStates);

const liveMicTracks = (page: Page) =>
  page.evaluate(() =>
    ((window as unknown as { __micStreams?: MediaStream[] }).__micStreams ?? []).flatMap((s) =>
      s.getTracks().filter((t) => t.readyState === "live").map((t) => t.kind),
    ),
  );

test("clicking the mic while it's starting cancels dictation", async ({ page }) => {
  await mockVoice(page);
  await setup(page);
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  const mic = page.getByTestId("prompt-mic");
  await mic.click();
  await expect(mic).toHaveAttribute("data-state", "starting");

  await watchMicStates(page);
  const closed = page.waitForRequest((r) => r.url().includes("/api/voice/close") && r.method() === "POST");
  await mic.click();
  // Nothing was captured yet, so there's nothing to wait for: the cancel
  // tears dictation down at once, without the upstream's close.
  await expect(mic).toHaveAttribute("data-state", "idle", { timeout: 1_000 });
  await expect(mic).toHaveAttribute("title", "Voice dictation");
  await closed;

  // The permission prompt is answered (mic granted) afterwards, with no
  // upstream close ever arriving: the mic is never wired up.
  await page.evaluate(() => (window as unknown as { __releaseMic: () => void }).__releaseMic());
  await expect.poll(() => page.evaluate(() => (window as unknown as { __micStreams: MediaStream[] }).__micStreams.length)).toBe(1);
  await page.waitForTimeout(400);
  await expect(mic).toHaveAttribute("data-state", "idle");
  await expect(mic).not.toHaveClass(/bg-red-500/);
  expect(await micStates(page)).not.toContain("recording");
  expect(await liveMicTracks(page)).toEqual([]);
});

test("a mic granted just as the cancel lands never reaches recording", async ({ page }) => {
  await mockVoice(page);
  await setup(page);
  await page.goto("/");

  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeEnabled({ timeout: 15_000 });
  const mic = page.getByTestId("prompt-mic");
  await mic.click();
  await expect(mic).toHaveAttribute("data-state", "starting");
  await watchMicStates(page);

  // Grant the mic and click cancel in the same task: the click lands first,
  // the grant resolves right behind it, before any close from the upstream.
  await page.evaluate(() => {
    (window as unknown as { __releaseMic: () => void }).__releaseMic();
    (document.querySelector('[data-testid="prompt-mic"]') as HTMLButtonElement).click();
  });
  await expect(mic).toHaveAttribute("data-state", "idle", { timeout: 1_000 });
  await expect.poll(() => page.evaluate(() => (window as unknown as { __micStreams: MediaStream[] }).__micStreams.length)).toBe(1);
  await page.waitForTimeout(400);
  await expect(mic).toHaveAttribute("data-state", "idle");
  expect(await micStates(page)).not.toContain("recording");
  // The granted stream was released, so the OS mic indicator goes off.
  expect(await liveMicTracks(page)).toEqual([]);
});
