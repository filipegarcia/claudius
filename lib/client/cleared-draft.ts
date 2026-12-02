/**
 * CC 2.1.288 — "Ctrl+C-cleared prompt: Up on an empty prompt restores the
 * draft (text + pasted images)." Ctrl+C (when idle) and double-Esc both wipe
 * the composer; this stashes what was there so a plain ↑ on the now-empty
 * composer can bring it back, the browser analogue of the CLI's draft
 * recovery. Pure predicates so the keyboard logic stays unit-testable.
 */

import type { PasteRange } from "@/lib/shared/large-paste";

/** Only stash a draft worth restoring — a non-empty composer. */
export function shouldStashClearedDraft(text: string, imageCount: number): boolean {
  return text !== "" || imageCount > 0;
}

/**
 * Plain ↑ restores the cleared draft only on an empty composer with nothing
 * else claiming the key: no picker open, not browsing history, and a stash to
 * restore. Otherwise ↑ is ordinary caret movement / history recall.
 */
export function canRestoreClearedDraft(s: {
  value: string;
  imageCount: number;
  pickerOpen: boolean;
  atActive: boolean;
  emojiActive: boolean;
  browsingHistory: boolean;
  hasStash: boolean;
}): boolean {
  return (
    s.value === "" &&
    s.imageCount === 0 &&
    !s.pickerOpen &&
    !s.atActive &&
    !s.emojiActive &&
    !s.browsingHistory &&
    s.hasStash
  );
}

/*
 * CC 2.1.326 parity — "Fixed pasted text and images being dropped when ↑
 * recalls a draft cleared with Esc Esc". The stash held only text + images,
 * so ↑ put the paste back as if it had been typed (its `inline_pastes`
 * marking lost), and the image-ordinal counter — zeroed by the clear — wasn't
 * raised past the restored images, so the next attach reused `#1` and
 * removing either image stripped both tokens. The stash now carries the paste
 * ranges, and the restore lifts the counter past every restored ordinal.
 */

/** What a clear wipes and ↑ brings back. */
export type ClearedDraft<I extends { ordinal: number }> = {
  text: string;
  images: I[];
  pasteRanges: PasteRange[];
};

/** Snapshot the composer for ↑-restore; ranges are copied so the stash can't alias live state. */
export function stashClearedDraft<I extends { ordinal: number }>(
  text: string,
  images: I[],
  pasteRanges: PasteRange[],
): ClearedDraft<I> {
  return { text, images, pasteRanges: pasteRanges.map((r) => ({ ...r })) };
}

/** The image-ordinal counter after restoring `images`: past every restored `#N`. */
export function ordinalFloorAfterRestore(counter: number, images: { ordinal: number }[]): number {
  return images.reduce((m, im) => Math.max(m, im.ordinal), counter);
}

/*
 * CC 2.1.334 parity — "[VSCode] Fixed 'Edit prompt and retry' on a paused
 * response replacing the text in the message box." Edit & retry on a
 * refusal pill used to drop the refused prompt into the composer in replace
 * mode, so whatever the user was already typing vanished from view (it was
 * only recoverable via the 2.1.295 ↑ stash). Now a retry that lands on a
 * non-empty composer keeps the draft (text + images) and appends the
 * recalled prompt below it; an empty composer is still simply filled.
 */

/** Join `text` onto `draft` the way append-mode injections do: one separator newline when both sides are non-empty. */
export function appendToDraft(draft: string, text: string): string {
  if (draft.length === 0) return text;
  return `${draft}${draft.endsWith("\n") ? "" : "\n"}${text}`;
}

/** How an incoming injection lands on the composer. */
export type InjectionMerge = "replace" | "append" | "keep";

/**
 * Decide how an incoming draft injection meets the composer's current draft:
 * - `"append"` — keep the draft (text + images) and join the injected text
 *   below it. Explicit append mode always does this; a `keepDraft` replace
 *   (Edit & retry) does it when there's a draft worth keeping —
 *   whitespace-only text with no images counts as empty.
 * - `"keep"` — the draft already is, or already ends with, the recalled text
 *   (a second click on Edit & retry): leave it, images included, rather than
 *   stack a duplicate.
 * - `"replace"` — everything else, including every injection without
 *   `keepDraft` (the queued-message Edit lift keeps its 2.1.295 replace +
 *   ↑-stash behaviour).
 */
export function resolveInjectionMerge(
  injection: { text: string; mode?: "replace" | "append"; keepDraft?: boolean },
  value: string,
  imageCount: number,
): InjectionMerge {
  if (injection.mode === "append") return "append";
  if (!injection.keepDraft) return "replace";
  if (value.trim() === "" && imageCount === 0) return "replace";
  const recalled = injection.text;
  if (recalled && (value === recalled || value.endsWith(`\n${recalled}`))) return "keep";
  return "append";
}
