/**
 * CC 2.1.348 parity — composer fixes:
 * - "Fixed a stray space being added to the prompt when a new line follows a
 *   pasted image" → `outgoingPromptText`.
 * - "Fixed … `↑` bringing back a stopped prompt without its image" →
 *   `buildPromptHistoryEntries` keeps each prompt's images (and their tokens).
 */
import { describe, expect, test } from "vitest";
import { outgoingPromptText } from "@/lib/shared/outgoing-prompt-text";
import {
  buildPromptHistory,
  buildPromptHistoryEntries,
  historyEntryIndex,
  stepPromptHistory,
  IDLE_HISTORY_CURSOR,
} from "@/lib/shared/prompt-history";

describe("outgoingPromptText — image token before a new line", () => {
  test("drops the space between an image token and a following line break", () => {
    expect(outgoingPromptText("[Image #1] \nwhat is this?")).toBe("[Image #1]\nwhat is this?");
    expect(outgoingPromptText("look [Image #2] \r\nand this")).toBe("look [Image #2]\r\nand this");
    expect(outgoingPromptText("[Image #1] [Image #2] \nboth")).toBe("[Image #1] [Image #2]\nboth");
  });

  test("keeps the space when text follows on the same line", () => {
    expect(outgoingPromptText("[Image #1] fix this")).toBe("[Image #1] fix this");
  });

  test("leaves trailing spaces after ordinary text alone mid-prompt", () => {
    expect(outgoingPromptText("  code() \n  more()")).toBe("  code() \n  more()");
  });

  test("is idempotent", () => {
    const once = outgoingPromptText("[Image #1] \nhi");
    expect(outgoingPromptText(once)).toBe(once);
  });
});

type Img = { ordinal: number; id: string };
const img = (ordinal: number): Img => ({ ordinal, id: `i${ordinal}` });

describe("buildPromptHistoryEntries — images ride along (CC 2.1.348)", () => {
  test("a prompt sent with an image keeps its token and image", () => {
    const entries = buildPromptHistoryEntries<Img>([
      { text: "first" },
      { text: "[Image #1] why is this red?", images: [img(1)] },
    ]);
    expect(entries).toEqual([
      { text: "first", images: [] },
      { text: "[Image #1] why is this red?", images: [img(1)] },
    ]);
  });

  test("tokens without a matching image are still stripped", () => {
    const [e] = buildPromptHistoryEntries<Img>([
      { text: "[Image #1] and [Image #2] compare", images: [img(2)] },
    ]);
    expect(e).toEqual({ text: "and [Image #2] compare", images: [img(2)] });
  });

  test("images whose token is gone from the text are dropped", () => {
    const [e] = buildPromptHistoryEntries<Img>([{ text: "no tokens here", images: [img(1)] }]);
    expect(e).toEqual({ text: "no tokens here", images: [] });
  });

  test("text-only callers keep the old token-stripping shape", () => {
    expect(buildPromptHistory([{ text: "[Image #1] fix this" }])).toEqual(["fix this"]);
  });

  test("a lifted text after the same prompt with images collapses, keeping the images", () => {
    const entries = buildPromptHistoryEntries<Img>(
      [{ text: "[Image #1] fix this", images: [img(1)], at: 1 }],
      [{ text: "fix this", at: 2 }],
    );
    expect(entries).toEqual([{ text: "[Image #1] fix this", images: [img(1)] }]);
  });

  test("historyEntryIndex compares like-for-like when the entry keeps its token", () => {
    const history = ["older", "[Image #1] fix this"];
    // The composer already holds the newest prompt (tokens or not) — skip it.
    expect(historyEntryIndex(history, "fix this")).toBe(0);
    expect(historyEntryIndex(history, "[Image #3] fix this")).toBe(0);
    expect(historyEntryIndex(history, "something else")).toBe(1);
  });

  test("stepping back shows the entry text with its token, and ↓ restores the stash", () => {
    const history = ["[Image #1] fix this"];
    const up = stepPromptHistory(history, IDLE_HISTORY_CURSOR, "half-written", -1);
    expect(up).toMatchObject({ kind: "show", text: "[Image #1] fix this", draft: false });
    if (up.kind !== "show") throw new Error("unreachable");
    // The stash is the half-written draft — what the composer persists while
    // browsing (see PromptInput's debounced save).
    expect(up.cursor.stash).toBe("half-written");
    const down = stepPromptHistory(history, up.cursor, up.text, 1);
    expect(down).toMatchObject({ kind: "show", text: "half-written", draft: true });
  });
});

describe("buildPromptHistoryEntries — duplicate collapse with images (CC 2.1.348 review)", () => {
  type DImg = { ordinal: number; data: string };
  const shot = (data: string): DImg => ({ ordinal: 1, data });

  test("the same words with a newer screenshot are a new entry, not a duplicate", () => {
    const entries = buildPromptHistoryEntries<DImg>([
      { text: "[Image #1] still broken", images: [shot("C")] },
      { text: "[Image #1] still broken", images: [shot("D")] },
    ]);
    expect(entries.map((e) => e.images[0]?.data)).toEqual(["C", "D"]);
  });

  test("an identical re-send (same image) still collapses", () => {
    const entries = buildPromptHistoryEntries<DImg>([
      { text: "[Image #1] still broken", images: [shot("C")] },
      { text: "[Image #1] still broken", images: [shot("C")] },
    ]);
    expect(entries).toHaveLength(1);
  });

  test("a text-only copy after the image copy keeps the image copy; the reverse upgrades to it", () => {
    expect(
      buildPromptHistoryEntries<DImg>([
        { text: "[Image #1] look", images: [shot("C")] },
        { text: "look" },
      ]),
    ).toEqual([{ text: "[Image #1] look", images: [shot("C")] }]);
    expect(
      buildPromptHistoryEntries<DImg>([
        { text: "look" },
        { text: "[Image #1] look", images: [shot("C")] },
      ]),
    ).toEqual([{ text: "[Image #1] look", images: [shot("C")] }]);
  });
});
