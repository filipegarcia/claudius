/**
 * CC 2.1.337 parity — "[VSCode] Fixed ordinary text showing as codes … in
 * command output".
 *
 * Claudius's `!` shell passed ANSI escapes straight into the chat block (and
 * the model's copy): `git -c color.ui=always log` rendered as `[33m3f56…[m`.
 * The block is now stripped where it's built, and the parser strips again so
 * transcripts written before the fix render clean too.
 */
import { describe, expect, test } from "vitest";

import { formatBashIOBlock } from "@/lib/server/pending-bash-output";
import { parseUserTextWithBashIO } from "@/lib/shared/bash-io";

const ESC = "\u001b";
const colored = `${ESC}[31mred${ESC}[0m\n${ESC}[33m3f5601ba${ESC}[m Merge branch\n`;
const osc = `${ESC}]8;;https://example.com${ESC}\\link${ESC}]8;;${ESC}\\ and ${ESC}]0;title\u0007done`;

describe("formatBashIOBlock strips ANSI escapes", () => {
  test("SGR colours, the bare reset and OSC links/titles are removed", () => {
    const block = formatBashIOBlock("git log -1", { stdout: colored, stderr: osc });
    expect(block).not.toContain(ESC);
    expect(block).toBe(
      "<bash-input>git log -1</bash-input>\n" +
        "<bash-stdout>red\n3f5601ba Merge branch\n</bash-stdout>" +
        "<bash-stderr>link and done</bash-stderr>",
    );
  });

  test("tput's charset reset and cursor save/restore go too", () => {
    // `tput sgr0` emits ESC ( B ESC [ m; ESC 7 / ESC 8 save and restore the cursor.
    const out = `${ESC}[31mred${ESC}(B${ESC}[m ${ESC}7saved${ESC}8 ${ESC}=keypad`;
    expect(formatBashIOBlock("x", { stdout: out, stderr: "" })).toContain("<bash-stdout>red saved keypad</bash-stdout>");
  });

  test("tabs, line breaks and curly quotes are ordinary text and stay", () => {
    const text = "a\tb\r\n\u201cquoted\u201d \u2018x\u2019\n";
    expect(formatBashIOBlock("cat f", { stdout: text, stderr: "" })).toContain(text);
  });

  test("the command itself is left as typed", () => {
    expect(formatBashIOBlock("printf '\\033[31m'", { stdout: "", stderr: "" })).toContain(
      "<bash-input>printf '\\033[31m'</bash-input>",
    );
  });
});

describe("parseUserTextWithBashIO strips ANSI from older transcripts", () => {
  test("a block persisted with raw escapes renders clean", () => {
    const raw =
      `<bash-input>ls --color=always</bash-input>\n` +
      `<bash-stdout>${ESC}[1;34msrc${ESC}[0m  README.md</bash-stdout>` +
      `<bash-stderr>${ESC}[31mwarn${ESC}[0m</bash-stderr>`;
    expect(parseUserTextWithBashIO(raw)).toEqual([
      { kind: "bash", command: "ls --color=always", stdout: "src  README.md", stderr: "warn" },
    ]);
  });
});
