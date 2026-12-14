/**
 * CC 2.1.347 parity — composer fixes:
 * - "[VSCode] Fixed code pasted at the start of a line losing its first line's
 *   indentation when you send it" → `outgoingPromptText`.
 * - "Fixed path lists such as @./ … Enter or Tab could overwrite another word
 *   or pick a file with a similar name" → `spliceCaretToken`.
 */
import { describe, expect, test } from "vitest";
import { outgoingPromptText } from "@/lib/shared/outgoing-prompt-text";
import { atTokenBeforeCaret, spliceCaretToken } from "@/components/chat/at-mention";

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

  test("whitespace-only text becomes empty", () => {
    expect(outgoingPromptText("   \n\t \n ")).toBe("");
    expect(outgoingPromptText("")).toBe("");
  });

  test("is idempotent (the queue path applies it to text the composer already shaped)", () => {
    for (const s of ["    const x = 1;\n    y()", "\n\n  a\n", "  /compact ", " !ls", "plain", "  \n"]) {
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
