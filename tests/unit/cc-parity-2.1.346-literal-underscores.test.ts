import { describe, expect, test } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { Markdown } from "@/components/chat/Markdown";
import { keepLiteralUnderscores } from "@/lib/shared/literal-underscores";

/**
 * CC 2.1.346 parity — "[VSCode] Fixed file links such as `__init__.py` in
 * Claude's replies losing their underscores".
 */

const render = (text: string, props: Record<string, unknown> = { math: true }): string =>
  renderToStaticMarkup(createElement(Markdown, props as never, text));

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

describe("keepLiteralUnderscores", () => {
  test("same string back when there is no underscore", () => {
    const s = "plain reply with src/pkg/a.py";
    expect(keepLiteralUnderscores(s)).toBe(s);
  });

  test("escapes delimiter underscores in file names and paths", () => {
    expect(keepLiteralUnderscores("[__init__.py](src/pkg/__init__.py)")).toBe("[\\_\\_init\\_\\_.py](src/pkg/__init__.py)");
    expect(keepLiteralUnderscores("see src/pkg/__init__.py")).toBe("see src/pkg/\\_\\_init\\_\\_.py");
    expect(keepLiteralUnderscores("at __main__.py:12")).toBe("at \\_\\_main\\_\\_.py:12");
    expect(keepLiteralUnderscores("src/__tests__/a.ts")).toBe("src/\\_\\_tests\\_\\_/a.ts");
  });

  test("intraword underscores are left alone", () => {
    expect(keepLiteralUnderscores("my_var_name.py")).toBe("my_var_name.py");
  });

  test("prose emphasis and non-path tokens are untouched", () => {
    for (const s of [
      "__bold__ text",
      "__Note:__ text",
      "some _emphasis_ here",
      "__src/a.py__",
      "_see src/a.py_",
      "**src/a.py**",
      "snake_case and __dunder__",
    ]) {
      expect(keepLiteralUnderscores(s)).toBe(s);
    }
  });

  test("code, link destinations, URLs and reference definitions are untouched", () => {
    for (const s of [
      "`__init__.py`",
      "```\nsrc/__init__.py\n```",
      "https://example.com/__init__.py",
      "<https://example.com/__a__/b.py>",
      "www.example.com/__a__.py",
      "my__name@example.com",
      "[x]: src/__init__.py",
      "$$a_1/b_2$$",
    ]) {
      expect(keepLiteralUnderscores(s, { math: true })).toBe(s);
    }
  });
});

describe("Markdown — file names keep their underscores", () => {
  test("link label renders as typed and the href is unchanged", () => {
    const html = render("Edit [__init__.py](src/pkg/__init__.py) now.");
    expect(html).not.toContain("<strong>");
    expect(visible(html)).toContain("Edit __init__.py now.");
    expect(html).toContain('href="src/pkg/__init__.py"');
  });

  test("link label with a URL or file:// destination renders as typed, href unchanged", () => {
    for (const href of [
      "https://github.com/o/r/blob/main/src/pkg/__init__.py",
      "file:///home/me/src/pkg/__init__.py",
    ]) {
      const md = `Open [see __init__.py](${href}) now.`;
      expect(keepLiteralUnderscores(md)).toBe(`Open [see \\_\\_init\\_\\_.py](${href}) now.`);
      const html = render(md);
      expect(html).not.toContain("<strong>");
      expect(visible(html)).toContain("Open see __init__.py now.");
    }
    expect(render("[__init__.py](https://github.com/o/r/blob/main/src/pkg/__init__.py)")).toContain(
      'href="https://github.com/o/r/blob/main/src/pkg/__init__.py"',
    );
    // Outside a workspace a `file://` link renders as text titled with its path.
    expect(render("[__init__.py](file:///home/me/src/pkg/__init__.py)")).toContain("/home/me/src/pkg/__init__.py — outside");
  });

  test("scoped-package paths are paths, not e-mails", () => {
    expect(keepLiteralUnderscores("packages/@app/__tests__/x.ts")).toBe("packages/@app/\\_\\_tests\\_\\_/x.ts");
    expect(visible(render("Edit packages/@app/__tests__/x.ts now."))).toContain("packages/@app/__tests__/x.ts");
  });

  test("bare path and path:line render as typed", () => {
    const html = render("Look at src/pkg/__init__.py and __main__.py:12 and src/__tests__/a.ts.");
    expect(html).not.toContain("<strong>");
    expect(visible(html)).toContain("Look at src/pkg/__init__.py and __main__.py:12 and src/__tests__/a.ts.");
  });

  test("also for the user's own prompt", () => {
    const html = render("fix src/pkg/__init__.py", { breaks: true, literalAsterisks: true, allowExecute: false });
    expect(html).not.toContain("<strong>");
    expect(visible(html)).toContain("fix src/pkg/__init__.py");
  });

  test("backticked __init__.py shows no backslash", () => {
    const html = render("Run `__init__.py` here.");
    expect(html).toContain("<code");
    expect(visible(html)).toContain("__init__.py");
    expect(visible(html)).not.toContain("\\");
  });

  test("__bold__ stays bold, _emphasis_ stays italic", () => {
    const html = render("This is __bold__ and _emphasis_ and __Note:__ ok.");
    expect(html).toContain("<strong>bold</strong>");
    expect(html).toContain("<em>emphasis</em>");
    expect(html).toContain("<strong>Note:</strong>");
  });

  test("bold wrapped around a path stays bold", () => {
    const html = render("Open **src/pkg/__init__.py** first.");
    expect(html).toContain("<strong>src/pkg/__init__.py</strong>");
  });

  test("URL with __ keeps its href and text", () => {
    const html = render("See https://example.com/__init__.py today.");
    expect(html).toContain('href="https://example.com/__init__.py"');
    expect(visible(html)).toContain("https://example.com/__init__.py");
  });

  test("Windows paths keep both the separator and the underscores", () => {
    expect(visible(render("Open D:\\repo\\__init__.py now"))).toContain("D:\\repo\\__init__.py");
    expect(visible(render("Open C:\\proj\\my__init__.py now"))).toContain("C:\\proj\\my__init__.py");
  });

  test("math subscripts are not escaped", () => {
    const html = render("Ratio \\(a_{i}/b_2\\) here.");
    expect(html).toContain("katex");
    expect(visible(html)).not.toContain("\\_");
  });
});
