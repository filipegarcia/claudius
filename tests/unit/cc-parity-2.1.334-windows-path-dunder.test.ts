import { describe, expect, test } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { Markdown } from "@/components/chat/Markdown";
import { preserveLoneBackslashes } from "@/lib/shared/lone-backslash";

/**
 * CC 2.1.334 parity — "[VSCode] Fixed Windows paths in replies and plans losing
 * the backslash before folders such as .claude or __tests__".
 *
 * The 2.1.326 fix keeps the separator (`\\`), but a folder that starts with
 * `__` then opened strong emphasis: `src\__tests__\a.ts` rendered as
 * `src\<strong>tests</strong>\a.ts`. The leading `_` run is escaped too.
 */

const render = (text: string, math = true): string =>
  renderToStaticMarkup(createElement(Markdown, { math } as { math: boolean; children: string }, text));

/** Visible text of the rendered HTML (tags skipped with a scanner, entities decoded). */
const visible = (html: string): string => {
  let out = "";
  let inTag = false;
  for (const ch of html) {
    if (ch === "<") inTag = true;
    else if (ch === ">" && inTag) inTag = false;
    else if (!inTag) out += ch;
  }
  return out.replace(/&quot;/g, '"').replace(/&#x27;|&#39;/g, "'").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
};

describe("preserveLoneBackslashes — dunder folders after a Windows separator", () => {
  test("escapes the leading underscore run after the kept separator", () => {
    expect(preserveLoneBackslashes("See C:\\repo\\src\\__tests__\\a.ts here.")).toBe(
      "See C:\\repo\\src\\\\\\_\\_tests__\\a.ts here.",
    );
    expect(preserveLoneBackslashes("C:\\proj\\pkg\\__init__.py")).toBe("C:\\proj\\pkg\\\\\\_\\_init__.py");
  });

  test("non-path emphasis and escapes are left alone", () => {
    for (const s of ["this is __bold__ text", "snake\\_case", "a__b__c", "\\_\\_init\\_\\_"]) {
      expect(preserveLoneBackslashes(s)).toBe(s);
    }
  });
});

describe("Markdown renders dunder folders in Windows paths as written", () => {
  test("__tests__ keeps its backslash and underscores, no <strong>", () => {
    const html = render("See C:\\repo\\src\\__tests__\\a.ts here.");
    expect(html).not.toContain("<strong>");
    expect(visible(html)).toContain("C:\\repo\\src\\__tests__\\a.ts");
  });

  test("__init__.py keeps its backslash and underscores", () => {
    const html = render("C:\\proj\\pkg\\__init__.py");
    expect(html).not.toContain("<strong>");
    expect(visible(html)).toContain("C:\\proj\\pkg\\__init__.py");
  });

  test("several dunder folders in one path, also without math", () => {
    const html = render("C:\\a\\__tests__\\__snapshots__\\x.snap", false);
    expect(html).not.toContain("<strong>");
    expect(html).not.toContain("<em>");
    expect(visible(html)).toContain("C:\\a\\__tests__\\__snapshots__\\x.snap");
  });

  test("__bold__ in prose still bolds", () => {
    const html = render("this is __bold__ text");
    expect(html).toContain("<strong>bold</strong>");
  });

  test("_build and .claude still render as written", () => {
    const out = visible(render("C:\\Users\\me\\.claude and D:\\repo\\_build."));
    expect(out).toContain("C:\\Users\\me\\.claude");
    expect(out).toContain("D:\\repo\\_build");
  });

  test("an author's asterisk emphasis around a path ending in _ still renders", () => {
    expect(render("see *D:\\repo\\_* now")).toContain("<em>");
    expect(render("see **D:\\out\\_** now")).toContain("<strong>");
  });
});
