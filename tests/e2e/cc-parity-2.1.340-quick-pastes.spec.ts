/**
 * CC 2.1.340 parity — "Fixed pasted text being lost when you paste twice in
 * quick succession".
 *
 * Claudius's composer reads a pasted image asynchronously, then inserted its
 * `[Image #N]` token into the draft as it was when the paste began. Text
 * pasted or typed during the read, or a second quick image paste's token,
 * was overwritten (the second image was then sent without its token). The
 * insertion now goes into the latest draft at the live caret.
 */

import { test, expect, type Page } from "../helpers/test";
import { activateClaudiusWorkspace } from "./helpers/workspace";
import { mockChatBackend, type SdkEvent } from "./helpers/mock-chat";

const FAKE_SESSION_ID = "aaaaaaaa-bbbb-cccc-dddd-000002340a01";
// 1×1 transparent PNG.
const PNG_BASE64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

const EVENTS: SdkEvent[] = [
  { type: "ready", sessionId: FAKE_SESSION_ID },
  { type: "sdk", message: { type: "system", subtype: "init", uuid: "sys-init-340", model: "claude-opus-5-5" } },
  { type: "replay_done", hasMoreAbove: false },
];

/**
 * Paste an image and then, in the same task (before the image read
 * finishes), paste text or a second image — two pastes in quick succession.
 */
async function quickPastes(page: Page, second: { text: string } | { image: true }): Promise<void> {
  await page.evaluate(
    ({ b64, second }) => {
      const ta = document.querySelector<HTMLTextAreaElement>('[data-testid="prompt-input"]')!;
      ta.focus();
      ta.setSelectionRange(ta.value.length, ta.value.length);
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const pasteImage = () => {
        const dt = new DataTransfer();
        dt.items.add(new File([bytes], "shot.png", { type: "image/png" }));
        ta.dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
      };
      pasteImage();
      if ("image" in second) {
        pasteImage();
      } else {
        const dt = new DataTransfer();
        dt.setData("text/plain", second.text);
        const ev = new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true });
        if (ta.dispatchEvent(ev)) document.execCommand("insertText", false, second.text);
      }
    },
    { b64: PNG_BASE64, second },
  );
}

test.beforeEach(async ({ page }) => {
  await activateClaudiusWorkspace(page);
  await mockChatBackend(page, FAKE_SESSION_ID, EVENTS);
});

test("text pasted right after an image survives the image's token insertion", async ({ page }) => {
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });
  await composer.fill("Look: ");

  await quickPastes(page, { text: "the header is misaligned" });

  await expect(composer).toHaveValue(/\[Image #1\]/, { timeout: 5_000 });
  const value = await composer.inputValue();
  expect(value.startsWith("Look: ")).toBe(true);
  expect(value).toContain("the header is misaligned");
});

test("two quick image pastes keep both tokens", async ({ page }) => {
  await page.goto("/");
  const composer = page.getByTestId("prompt-input");
  await expect(composer).toBeVisible({ timeout: 15_000 });
  await composer.fill("Compare ");

  await quickPastes(page, { image: true });

  await expect(composer).toHaveValue(/\[Image #2\]/, { timeout: 5_000 });
  const value = await composer.inputValue();
  expect(value).toContain("[Image #1]");
  expect(value).toContain("[Image #2]");
  expect(value.startsWith("Compare ")).toBe(true);
});
