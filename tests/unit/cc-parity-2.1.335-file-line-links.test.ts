import { describe, expect, test } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { Markdown } from "@/components/chat/Markdown";
import { markLine } from "@/components/files/HighlightedEditor";
import { FileLinkProvider } from "@/lib/client/file-link-context";
import {
  filesHref,
  linkHrefWorkspacePath,
  linkHrefWorkspaceTarget,
  looksLikeFilePath,
  parseLineParam,
  parseLineSuffix,
  stripLineSuffix,
} from "@/lib/client/file-paths";

/**
 * CC 2.1.335 parity — "Added click to view: … click a file path in a reply or
 * tool row to see the file beside the chat, at the line named".
 *
 * Chat file links used to drop the line (`src/a.ts:42` → `?path=src/a.ts`),
 * and `[x](src/a.ts#L42)` fell through to an external `<a target="_blank">`.
 * The line now rides along as `&line=42` and the Files view scrolls to and
 * highlights it.
 */
const CWD = "/Users/me/repo";

describe("parseLineSuffix", () => {
  test("compiler-style :line and :line:col", () => {
    expect(parseLineSuffix("src/a.ts:42")).toEqual({ path: "src/a.ts", line: 42 });
    expect(parseLineSuffix("src/a.ts:42:7")).toEqual({ path: "src/a.ts", line: 42, col: 7 });
  });

  test("GitHub-style #L42, #L42C7 and #L10-L20 (→ first line)", () => {
    expect(parseLineSuffix("src/a.ts#L42")).toEqual({ path: "src/a.ts", line: 42 });
    expect(parseLineSuffix("src/a.ts#L42C7")).toEqual({ path: "src/a.ts", line: 42, col: 7 });
    expect(parseLineSuffix("src/a.ts#L10-L20")).toEqual({ path: "src/a.ts", line: 10 });
    expect(parseLineSuffix("src/a.ts#L10-20")).toEqual({ path: "src/a.ts", line: 10 });
    expect(parseLineSuffix("src/a.ts#L10C2-L20C5")).toEqual({ path: "src/a.ts", line: 10, col: 2 });
  });

  test("a compiler-style range :42-50 names its first line", () => {
    expect(parseLineSuffix("src/a.ts:42-50")).toEqual({ path: "src/a.ts", line: 42 });
    expect(looksLikeFilePath("src/a.ts:42-50")).toBe(true);
  });

  test("a path without a suffix is returned as-is", () => {
    expect(parseLineSuffix("src/a.ts")).toEqual({ path: "src/a.ts" });
    expect(parseLineSuffix("README.md#install")).toEqual({ path: "README.md#install" });
    expect(parseLineSuffix("Makefile")).toEqual({ path: "Makefile" });
  });

  test("a Windows drive path keeps its drive letter; only the trailing :42 is a line", () => {
    expect(parseLineSuffix("C:\\x\\a.ts:42")).toEqual({ path: "C:\\x\\a.ts", line: 42 });
    expect(parseLineSuffix("C:\\x\\a.ts")).toEqual({ path: "C:\\x\\a.ts" });
  });

  test("out-of-range lines are stripped but not kept", () => {
    expect(parseLineSuffix("src/a.ts:0")).toEqual({ path: "src/a.ts" });
    expect(parseLineSuffix("src/a.ts#L0")).toEqual({ path: "src/a.ts" });
    expect(parseLineSuffix("src/a.ts:10000001")).toEqual({ path: "src/a.ts" });
    expect(parseLineSuffix("src/a.ts:999999999999")).toEqual({ path: "src/a.ts" });
    expect(parseLineSuffix("src/a.ts:10000000")).toEqual({ path: "src/a.ts", line: 10_000_000 });
    // A bad column drops just the column.
    expect(parseLineSuffix("src/a.ts:5:0")).toEqual({ path: "src/a.ts", line: 5 });
  });

  test("non-numeric suffixes are not lines", () => {
    expect(parseLineSuffix("src/a.ts:-3")).toEqual({ path: "src/a.ts:-3" });
    expect(parseLineSuffix("src/a.ts:4.5")).toEqual({ path: "src/a.ts:4.5" });
    expect(parseLineSuffix(":42")).toEqual({ path: ":42" });
  });

  test("stripLineSuffix stays a string wrapper and now also drops #L…", () => {
    expect(stripLineSuffix("src/a.ts:42:7")).toBe("src/a.ts");
    expect(stripLineSuffix("src/a.ts#L42")).toBe("src/a.ts");
    expect(looksLikeFilePath("src/a.ts#L42")).toBe(true);
    expect(looksLikeFilePath("README#install")).toBe(false);
  });
});

describe("parseLineParam", () => {
  test("accepts a positive integer in range only", () => {
    expect(parseLineParam("42")).toBe(42);
    expect(parseLineParam(" 7 ")).toBe(7);
    for (const bad of [null, undefined, "", "0", "-1", "4.2", "1e3", "abc", "10000001", "99999999999"]) {
      expect(parseLineParam(bad), String(bad)).toBeUndefined();
    }
  });
});

describe("filesHref", () => {
  test("appends &line=N when a valid line is given", () => {
    expect(filesHref("wks_1", "a/b.md")).toBe("/wks_1/files?path=a%2Fb.md");
    expect(filesHref("wks_1", "a/b.md", 42)).toBe("/wks_1/files?path=a%2Fb.md&line=42");
    expect(filesHref("wks_1", "my notes.md", 3)).toBe("/wks_1/files?path=my%20notes.md&line=3");
  });

  test("drops an invalid line", () => {
    for (const bad of [0, -1, 1.5, Number.NaN, Infinity, 10_000_001]) {
      expect(filesHref("wks_1", "a.ts", bad), String(bad)).toBe("/wks_1/files?path=a.ts");
    }
  });
});

describe("linkHrefWorkspaceTarget", () => {
  test("keeps the line for :N and #LN hrefs", () => {
    expect(linkHrefWorkspaceTarget("src/a.ts:42", CWD)).toEqual({ path: "src/a.ts", line: 42 });
    expect(linkHrefWorkspaceTarget("./src/a.ts#L42", CWD)).toEqual({ path: "src/a.ts", line: 42 });
    expect(linkHrefWorkspaceTarget("src/a.ts#L42C7", CWD)).toEqual({ path: "src/a.ts", line: 42, col: 7 });
    expect(linkHrefWorkspaceTarget(`${CWD}/src/a.ts#L10-L20`, CWD)).toEqual({ path: "src/a.ts", line: 10 });
    expect(linkHrefWorkspaceTarget("file:///Users/me/repo/a.ts:9", CWD)).toEqual({ path: "a.ts", line: 9 });
    expect(linkHrefWorkspaceTarget("C:%5Crepo%5Ca.ts:42", "C:\\repo")).toEqual({ path: "a.ts", line: 42 });
    expect(linkHrefWorkspaceTarget("Makefile", CWD)).toEqual({ path: "Makefile" });
  });

  test("other fragments, URLs and escapes stay unlinked", () => {
    for (const href of ["README#install", "#L42", "https://x.dev/a.ts#L42", "../a.ts#L4", "/etc/hosts:3"]) {
      expect(linkHrefWorkspaceTarget(href, CWD), href).toBeNull();
    }
  });

  test("linkHrefWorkspacePath still returns the bare path", () => {
    expect(linkHrefWorkspacePath("src/a.ts#L42", CWD)).toBe("src/a.ts");
    expect(linkHrefWorkspacePath("bin/claudius:12:4", CWD)).toBe("bin/claudius");
  });
});

function render(md: string): string {
  return renderToStaticMarkup(
    createElement(FileLinkProvider, { value: { workspaceId: "wks_1", cwd: CWD } }, createElement(Markdown, null, md)),
  );
}

describe("chat rendering", () => {
  test("a backticked path:line links to the Files view at that line", () => {
    const html = render("See `src/app.ts:42` and `src/app.ts#L7`.");
    expect(html).toContain('href="/wks_1/files?path=src%2Fapp.ts&amp;line=42"');
    expect(html).toContain('href="/wks_1/files?path=src%2Fapp.ts&amp;line=7"');
  });

  test("[x](src/a.ts#L42) is an in-app link, not an external new window", () => {
    const html = render("[the handler](src/a.ts#L42)");
    expect(html).toContain('href="/wks_1/files?path=src%2Fa.ts&amp;line=42"');
    expect(html).not.toContain('target="_blank"');
  });

  test("a path without a line keeps the plain Files URL", () => {
    const html = render("See `src/app.ts` and [Makefile](Makefile).");
    expect(html).toContain('href="/wks_1/files?path=src%2Fapp.ts"');
    expect(html).toContain('href="/wks_1/files?path=Makefile"');
  });
});

describe("markLine", () => {
  const html = [
    '<span class="line"><span>one</span></span>',
    '<span class="line"><span>two</span></span>',
    '<span class="line"><span>three</span></span>',
  ].join("\n");

  test("tags the Nth shiki line span with attributes only", () => {
    const out = markLine(html, 2);
    expect(out).toContain(
      '<span class="line" data-highlighted-line="2" data-testid="files-highlighted-line"><span>two</span></span>',
    );
    expect(out.match(/data-highlighted-line/g)).toHaveLength(1);
    // Attributes only: dropping them gives the input back byte for byte, so
    // the text and line count are unchanged — nothing that moves the caret.
    // (Not a `/<[^>]+>/g` tag strip: CodeQL flags that as incomplete
    // multi-character sanitization, js/incomplete-multi-character-sanitization.)
    expect(
      out.replace(' data-highlighted-line="2" data-testid="files-highlighted-line"', ""),
    ).toBe(html);
  });

  test("no-op for no line, a line past the end, or output without line spans", () => {
    expect(markLine(html, undefined)).toBe(html);
    expect(markLine(html, 4)).toBe(html);
    expect(markLine("plain &lt;text&gt;", 1)).toBe("plain &lt;text&gt;");
  });
});
