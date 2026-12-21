import { describe, expect, test } from "vitest";
import { isBashIOOnlyText, shouldAnchorToLatestUser } from "@/lib/client/scroll-gate";

/**
 * CC 2.1.354 parity — "Fixed … the new look scrolling away from what you read
 * when a command finished".
 *
 * A finished `!` command lands as a user message that is only a bash-IO block
 * (`formatBashIOBlock` in lib/server/pending-bash-output.ts). MessageList's
 * activation anchor must not jump a scrolled-up reader to the bottom for it,
 * while a typed prompt — and command output for a reader already at the
 * bottom — still anchors.
 */

const IO = "<bash-input>ls</bash-input>\n<bash-stdout>a\nb</bash-stdout><bash-stderr></bash-stderr>";

describe("isBashIOOnlyText", () => {
  test("a single bash-IO block (the live `!cmd` broadcast)", () => {
    expect(isBashIOOnlyText(IO)).toBe(true);
  });

  test("several blocks separated by whitespace", () => {
    expect(isBashIOOnlyText(`${IO}\n${IO}\n`)).toBe(true);
  });

  test("a typed prompt is not bash output", () => {
    expect(isBashIOOnlyText("why does ls show b?")).toBe(false);
  });

  test("a block followed by the user's own text is a real prompt", () => {
    // pending-bash-output drains queued blocks ahead of the next typed prompt.
    expect(isBashIOOnlyText(`${IO}\nwhy does ls show b?`)).toBe(false);
  });

  test("empty text is not bash output", () => {
    expect(isBashIOOnlyText("")).toBe(false);
  });

  test("an unterminated block is not bash output", () => {
    expect(isBashIOOnlyText("<bash-input>ls</bash-input>")).toBe(false);
  });
});

describe("shouldAnchorToLatestUser", () => {
  test("command output does NOT yank a reader scrolled up into history", () => {
    expect(
      shouldAnchorToLatestUser({ bashIOOnly: true, nearBottom: false, previouslyAnchored: true }),
    ).toBe(false);
  });

  test("command output still anchors a reader already at the bottom", () => {
    expect(
      shouldAnchorToLatestUser({ bashIOOnly: true, nearBottom: true, previouslyAnchored: true }),
    ).toBe(true);
  });

  test("a typed prompt always anchors, even for a scrolled-up reader", () => {
    expect(
      shouldAnchorToLatestUser({ bashIOOnly: false, nearBottom: false, previouslyAnchored: true }),
    ).toBe(true);
    expect(
      shouldAnchorToLatestUser({ bashIOOnly: false, nearBottom: true, previouslyAnchored: true }),
    ).toBe(true);
  });

  test("the first anchor of a transcript always lands at the bottom", () => {
    // A stale gate from the previous session must not strand a fresh load
    // whose newest user message happens to be command output.
    expect(
      shouldAnchorToLatestUser({ bashIOOnly: true, nearBottom: false, previouslyAnchored: false }),
    ).toBe(true);
  });
});
