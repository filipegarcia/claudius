import { describe, expect, test } from "vitest";
import {
  applyEditToRanges,
  diffEdit,
  inlinePastesInText,
  isLargePaste,
  LARGE_PASTE_MIN_CHARS,
  pastedSpans,
  stripPastedContentTags,
  type PasteRange,
} from "@/lib/shared/large-paste";

/**
 * CC 2.1.280 — a paste is "large" (and gets marked as inline_pastes) when it
 * exceeds 800 chars OR has more than 2 line breaks.
 */
describe("isLargePaste (CC 2.1.280 — D6)", () => {
  test("long text (>800 chars) qualifies", () => {
    expect(isLargePaste("a".repeat(LARGE_PASTE_MIN_CHARS + 1))).toBe(true);
    expect(isLargePaste("a".repeat(LARGE_PASTE_MIN_CHARS))).toBe(false);
  });

  test("more than two line breaks qualifies", () => {
    expect(isLargePaste("one\ntwo\nthree\nfour")).toBe(true); // 3 newlines
    expect(isLargePaste("one\ntwo\nthree")).toBe(false); // 2 newlines
  });

  test("short, few-line text does not qualify", () => {
    expect(isLargePaste("just a line")).toBe(false);
    expect(isLargePaste("line1\nline2")).toBe(false);
    expect(isLargePaste("")).toBe(false);
  });
});

describe("inlinePastesInText (CC 2.1.280 — D6)", () => {
  test("matches a trailing-newline paste against the trimmed, sent text", () => {
    const seg = "a huge log\nwith lines\n"; // pasted with a trailing newline
    const wire = "see:\na huge log\nwith lines"; // composer trimmed the tail
    expect(inlinePastesInText([seg], wire)).toEqual(["a huge log\nwith lines"]);
  });

  test("drops a segment the user deleted before sending", () => {
    expect(inlinePastesInText(["gone now"], "something else entirely")).toEqual([]);
  });

  test("keeps only the segments still present", () => {
    const wire = "kept paste text and more";
    expect(inlinePastesInText(["kept paste text", "removed"], wire)).toEqual(["kept paste text"]);
  });
});

/**
 * CC 2.1.292 — "pasted text reaching Claude as typed text when several pastes
 * overlapped in one prompt". Drive the helpers the way the composer does:
 * every text change is one diffEdit applied to the recorded ranges.
 */
describe("paste ranges (CC 2.1.292)", () => {
  function change(ranges: PasteRange[], prev: string, next: string, caret?: number): PasteRange[] {
    return applyEditToRanges(ranges, diffEdit(prev, next, caret));
  }

  test("a paste dropped inside an earlier paste keeps both as one pasted block", () => {
    const A = "line a1\nline a2\nline a3\nline a4";
    const B = "line b1\nline b2\nline b3\nline b4";
    let text = "intro: " + A;
    let ranges: PasteRange[] = [{ start: 7, end: 7 + A.length }];
    const at = 7 + A.indexOf("line a3");
    const next = text.slice(0, at) + B + text.slice(at);
    // The composer knows a paste's exact edit (its selection), not a diff.
    ranges = applyEditToRanges(ranges, { at, removed: 0, inserted: B.length });
    ranges.push({ start: at, end: at + B.length }); // B's own range
    text = next;
    const spans = pastedSpans(ranges, text);
    expect(spans).toEqual([text.slice(7)]);
    // The old string matching lost A entirely (it is no longer contiguous).
    expect(inlinePastesInText([A, B], text)).toEqual([B]);
  });

  test("typing before a paste shifts it; typing after leaves it", () => {
    const text = "PASTED";
    let ranges: PasteRange[] = [{ start: 0, end: 6 }];
    ranges = change(ranges, text, "hi PASTED");
    expect(pastedSpans(ranges, "hi PASTED")).toEqual(["PASTED"]);
    ranges = change(ranges, "hi PASTED", "hi PASTED!");
    expect(pastedSpans(ranges, "hi PASTED!")).toEqual(["PASTED"]);
  });

  test("typed text inside a paste is not marked as pasted", () => {
    let ranges: PasteRange[] = [{ start: 0, end: 8 }];
    ranges = change(ranges, "ABCDEFGH", "ABCDxEFGH");
    expect(pastedSpans(ranges, "ABCDxEFGH")).toEqual(["ABCD", "EFGH"]);
  });

  test("deleting inside a paste keeps the rest as one span", () => {
    let ranges: PasteRange[] = [{ start: 0, end: 8 }];
    ranges = change(ranges, "ABCDEFGH", "ABCEFGH");
    expect(pastedSpans(ranges, "ABCEFGH")).toEqual(["ABCEFGH"]);
  });

  test("the caret settles an insert inside a run of repeats", () => {
    // "xPASTED" → type "P" at 1: prefix matching alone says index 2.
    expect(diffEdit("xPASTED", "xPPASTED")).toEqual({ at: 2, removed: 0, inserted: 1 });
    expect(diffEdit("xPASTED", "xPPASTED", 2)).toEqual({ at: 1, removed: 0, inserted: 1 });
    const ranges = change([{ start: 1, end: 7 }], "xPASTED", "xPPASTED", 2);
    expect(pastedSpans(ranges, "xPPASTED")).toEqual(["PASTED"]);
    // A caret outside the ambiguous run is ignored.
    expect(diffEdit("xPASTED", "xPPASTED", 7)).toEqual({ at: 2, removed: 0, inserted: 1 });
  });

  test("deleting the whole paste drops it; a replace of part of it keeps the rest", () => {
    expect(pastedSpans(change([{ start: 3, end: 9 }], "hi PASTED", "hi "), "hi ")).toEqual([]);
    const ranges = change([{ start: 0, end: 6 }], "PASTED", "PAzzED");
    expect(pastedSpans(ranges, "PAzzED")).toEqual(["PA", "ED"]);
  });
});

/**
 * CC 2.1.334 — "[VSCode] Fixed raw <pasted_content> tags showing in prompts
 * after forking or rewinding a session." Expected strings are the CLI's own
 * user-message display output for the same input (diffed against its code).
 */
describe("stripPastedContentTags (CC 2.1.334)", () => {
  const block = (id: string, body: string) =>
    `<pasted_content id="${id}">\n${body}\n</pasted_content id="${id}">`;

  test("text with no wrapper comes back identical", () => {
    expect(stripPastedContentTags("")).toBe("");
    expect(stripPastedContentTags("plain prompt\n\nwith lines")).toBe("plain prompt\n\nwith lines");
    expect(stripPastedContentTags("mentions <pasted_content> literally")).toBe(
      "mentions <pasted_content> literally",
    );
  });

  test("a multi-line paste between typed text goes on its own lines", () => {
    const body = "line one\nline two\nline three";
    expect(stripPastedContentTags(`Explain this:\n\n${block("1a2b", body)}\n\nThanks`)).toBe(
      `Explain this:\n${body}\nThanks`,
    );
    // The CLI's stored shape: two newlines before, one after.
    expect(stripPastedContentTags(`Explain this:\n\n${block("1a2b", body)}\nThanks`)).toBe(
      `Explain this:\n${body}\nThanks`,
    );
    expect(stripPastedContentTags(`before\n\n\n${block("00ff", "body")}\n\n\nafter`)).toBe("before\nbody\nafter");
  });

  test("a short paste mid-sentence stays inline", () => {
    expect(stripPastedContentTags(`fix the word ${block("abcd", "teh")} please`)).toBe("fix the word teh please");
    expect(stripPastedContentTags(`fix the word ${block("abcd", "teh")}, please`)).toBe("fix the word teh, please");
    expect(stripPastedContentTags(`fix (${block("abcd", "teh")}) please`)).toBe("fix (teh) please");
    expect(stripPastedContentTags(`say "${block("abcd", "hello")}"`)).toBe('say "hello"');
  });

  test("a paste glued to a word, or followed by an indent, breaks the line", () => {
    expect(stripPastedContentTags(`glued${block("abcd", "word")}tail`)).toBe("glued\nword\ntail");
    expect(stripPastedContentTags(`two spaces ${block("abcd", "x")}  after`)).toBe("two spaces x\nafter");
  });

  test("a paste at the very start (and the whole prompt) unwraps", () => {
    expect(stripPastedContentTags(`${block("abcd", "pasted")}\n\nwhat is this?`)).toBe("pasted\nwhat is this?");
    expect(stripPastedContentTags(block("abcd", "only the paste"))).toBe("only the paste");
  });

  test("two blocks both unwrap, whatever their id", () => {
    expect(stripPastedContentTags(`${block("aaaa", "first")}\n\nand\n\n${block("aaaa", "second")}`)).toBe(
      "first\nand\nsecond",
    );
    expect(stripPastedContentTags(`${block("aaaa", "first\nx")}${block("aaaa", "second")}`)).toBe("first\nx\nsecond");
    // A forked/rewound session's records carry an older session's id.
    expect(stripPastedContentTags(`${block("aaaa", "first")}\n\nand ${block("bbbb", "second")}`)).not.toContain(
      "pasted_content",
    );
  });

  test("an empty body unwraps to nothing", () => {
    expect(stripPastedContentTags(`hi\n\n<pasted_content id="1234">\n</pasted_content id="1234">`)).toBe("hi\n");
  });

  test("the body keeps markup that looks like another close tag", () => {
    const body = 'x\n</pasted_content id="ffff">\ny';
    expect(stripPastedContentTags(block("aaaa", body))).toBe(body);
  });

  test("an invalid id (uppercase, wrong length, non-hex) is left alone", () => {
    for (const id of ["ABCD", "abc", "abcde", "wxyz"]) {
      const text = block(id, "body");
      expect(stripPastedContentTags(text)).toBe(text);
    }
  });

  test("an open tag without the newline after it is left alone", () => {
    const text = '<pasted_content id="abcd">body\n</pasted_content id="abcd">';
    expect(stripPastedContentTags(text)).toBe(text);
  });

  test("a mismatched closing id never matches", () => {
    const text = '<pasted_content id="abcd">\nbody\n</pasted_content id="dcba">';
    expect(stripPastedContentTags(text)).toBe(text);
  });

  test("an unclosed block after a valid one stays raw; the valid one still unwraps", () => {
    const tail = '<pasted_content id="bbbb">\nnever closed';
    expect(stripPastedContentTags(`${block("aaaa", "ok")}\n\n${tail}`)).toBe(`ok\n${tail}`);
  });

  test("an invalid open tag before a valid block doesn't stop the scan", () => {
    expect(stripPastedContentTags(`<pasted_content id="XYZ1">\n${block("abcd", "body")}`)).toBe(
      '<pasted_content id="XYZ1">\nbody',
    );
  });
});
