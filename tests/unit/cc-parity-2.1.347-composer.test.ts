/**
 * CC 2.1.347 parity — composer fixes:
 * - "[VSCode] Fixed code pasted at the start of a line losing its first line's
 *   indentation when you send it" → `outgoingPromptText`.
 * - "Fixed path lists such as @./ … Enter or Tab could overwrite another word
 *   or pick a file with a similar name" → `spliceCaretToken`.
 */
import { describe, expect, test } from "vitest";
import { outgoingPromptText } from "@/lib/shared/outgoing-prompt-text";
import { atTokenBeforeCaret, caretToken, followCaretToken, spliceCaretToken } from "@/components/chat/at-mention";
import { micToggleAction } from "@/lib/shared/voice-stop-notice";

describe("outgoingPromptText", () => {
  test("keeps the first line's indentation", () => {
    expect(outgoingPromptText("    const x = 1;\n    y()")).toBe("    const x = 1;\n    y()");
    expect(outgoingPromptText("\tfoo()\n\tbar()")).toBe("\tfoo()\n\tbar()");
  });

  test("drops leading blank lines and trailing whitespace", () => {
    expect(outgoingPromptText("\n  \n\t\n    foo()\n    bar()  \n\n")).toBe("    foo()\n    bar()");
    expect(outgoingPromptText("\r\n  \r\n  x\r\n")).toBe("  x");
    expect(outgoingPromptText("hello   ")).toBe("hello");
  });

  test("plain text is unchanged apart from the outer whitespace", () => {
    expect(outgoingPromptText("fix the bug")).toBe("fix the bug");
    expect(outgoingPromptText("fix\n\nthe bug\n")).toBe("fix\n\nthe bug");
  });

  test("a / or ! head is still fully trimmed", () => {
    expect(outgoingPromptText("  /compact  ")).toBe("/compact");
    expect(outgoingPromptText("\n   /model opus\n")).toBe("/model opus");
    expect(outgoingPromptText(" !ls -la ")).toBe("!ls -la");
  });

  test("code opening with a comment keeps its indent (not a command head)", () => {
    expect(outgoingPromptText("  // note\n  x()")).toBe("  // note\n  x()");
    expect(outgoingPromptText("\n    /* block */\n    y()\n")).toBe("    /* block */\n    y()");
    expect(outgoingPromptText("  / spaced")).toBe("  / spaced");
    // A real command head is still fully trimmed.
    expect(outgoingPromptText("  /compact")).toBe("/compact");
    expect(outgoingPromptText("  /path/to/file")).toBe("/path/to/file");
  });

  test("whitespace-only text becomes empty", () => {
    expect(outgoingPromptText("   \n\t \n ")).toBe("");
    expect(outgoingPromptText("")).toBe("");
  });

  test("is idempotent (the queue path applies it to text the composer already shaped)", () => {
    for (const s of ["    const x = 1;\n    y()", "\n\n  a\n", "  /compact ", " !ls", "plain", "  \n", "  // c\n  x()", "  /* b */"]) {
      const once = outgoingPromptText(s);
      expect(outgoingPromptText(once)).toBe(once);
    }
  });
});

describe("atTokenBeforeCaret", () => {
  test("reads the @token ending at the caret", () => {
    expect(atTokenBeforeCaret("see @a.ts")).toBe("a.ts");
    expect(atTokenBeforeCaret("@")).toBe("");
    expect(atTokenBeforeCaret("see @a.ts and")).toBeNull();
    expect(atTokenBeforeCaret("mail@host")).toBeNull();
  });
});

describe("spliceCaretToken (@)", () => {
  test("normal end-of-token pick replaces the token and adds a space", () => {
    const value = "see @sr";
    expect(spliceCaretToken(value, value.length, "@", "sr", "src/index.ts")).toEqual({
      next: "see @src/index.ts ",
      caret: "see @src/index.ts ".length,
    });
  });

  test("caret moved onto another @token: no edit", () => {
    const value = "see @a.ts and @sr";
    const caret = "see @a.ts".length;
    // The menu is still showing rows for `sr`.
    expect(spliceCaretToken(value, caret, "@", "sr", "src/index.ts")).toBeNull();
  });

  test("caret moved off any token: no edit", () => {
    const value = "see @a.ts and @sr";
    expect(spliceCaretToken(value, "see @a.ts and".length, "@", "sr", "src/index.ts")).toBeNull();
    expect(spliceCaretToken("plain words", 5, "@", "", "x.ts")).toBeNull();
  });

  test("mid-token caret consumes the rest of the token instead of leaving a stray tail", () => {
    const value = "@foobar";
    const caret = "@foo".length;
    expect(spliceCaretToken(value, caret, "@", "foo", "foo.ts")).toEqual({ next: "@foo.ts ", caret: 8 });
  });

  test("text after the token keeps its own space (no double space)", () => {
    const value = "see @a and more";
    expect(spliceCaretToken(value, "see @a".length, "@", "a", "a.ts")).toEqual({
      next: "see @a.ts and more",
      caret: "see @a.ts ".length,
    });
    const mid = "x @fo|o y".replace("|", "");
    expect(spliceCaretToken(mid, "x @fo".length, "@", "fo", "foo.ts")?.next).toBe("x @foo.ts y");
  });

  test("picking the token already at the caret leaves the text as it was", () => {
    const value = "see @a.ts and @sr";
    expect(spliceCaretToken(value, "see @a.ts".length, "@", "a.ts", "a.ts")?.next).toBe(value);
  });

  test("an @ token stops at another @", () => {
    expect(spliceCaretToken("@ab@cd", 3, "@", "ab", "x")?.next).toBe("@x @cd");
    // A caret after a mid-word `@` (an email) is no token at all.
    expect(spliceCaretToken("me@host", 7, "@", "host", "x")).toBeNull();
    expect(spliceCaretToken("x @ab@cd", 5, "@", "ab", "abc.ts")?.next).toBe("x @abc.ts @cd");
  });
});

describe("spliceCaretToken (/)", () => {
  test("first-line command completes with a trailing space", () => {
    expect(spliceCaretToken("/mo", 3, "/", "mo", "model")).toEqual({ next: "/model ", caret: 7 });
  });

  test("mid-prompt command keeps the rest of the prompt", () => {
    const value = "please /comp then stop";
    expect(spliceCaretToken(value, "please /comp".length, "/", "comp", "compact")?.next).toBe(
      "please /compact then stop",
    );
  });

  test("mid-token caret consumes the token tail", () => {
    expect(spliceCaretToken("/compxx", 5, "/", "comp", "compact")?.next).toBe("/compact ");
  });

  test("caret on a different word: no edit", () => {
    const value = "/rev and /comp";
    expect(spliceCaretToken(value, "/rev".length, "/", "comp", "compact")).toBeNull();
  });
});

describe("caretToken / followCaretToken (CC 2.1.347 caret-follow)", () => {
  test("caretToken reads the token body and its sigil index", () => {
    expect(caretToken("see @a.ts and @sr", 17, "@")).toEqual({ query: "sr", start: 14 });
    expect(caretToken("see @a.ts and @sr", 9, "@")).toEqual({ query: "a.ts", start: 4 });
    expect(caretToken("see @a.ts and @sr", 13, "@")).toBeNull();
    expect(caretToken("x /comp", 7, "/")).toEqual({ query: "comp", start: 2 });
  });

  test("follows the caret within the token being typed", () => {
    // `@foobar`, opened at 0; the caret arrows back to `@foo|bar`.
    expect(followCaretToken("@foobar", 4, "@", 0)).toBe("foo");
    expect(followCaretToken("@foobar", 7, "@", 0)).toBe("foobar");
    expect(followCaretToken("/compact", 5, "/", 0)).toBe("comp");
  });

  test("landing at the end of a completed mention closes instead of reopening", () => {
    // The menu was opened for `@sr` (sigil at 14); a click lands after `@a.ts`.
    expect(followCaretToken("see @a.ts and @sr", 9, "@", 14)).toBeNull();
  });

  test("moving off every token closes the menu", () => {
    expect(followCaretToken("see @a.ts and @sr", 13, "@", 14)).toBeNull();
    expect(followCaretToken("x /comp y", 9, "/", 2)).toBeNull();
  });

  test("a closed menu (no open token) never reopens on a caret move", () => {
    expect(followCaretToken("see @a.ts", 9, "@", null)).toBeNull();
  });
});

describe("micToggleAction (CC 2.1.347)", () => {
  test("idle starts, starting cancels, recording stops", () => {
    expect(micToggleAction({ listening: false, recording: false })).toBe("start");
    expect(micToggleAction({ listening: true, recording: false })).toBe("cancel");
    expect(micToggleAction({ listening: true, recording: true })).toBe("stop");
  });
});
