import { describe, expect, test } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { Markdown } from "@/components/chat/Markdown";
import { urlEndBeforeCjkAfterPort } from "@/lib/shared/cjk-url-boundary";
import { linkifyUrls } from "@/lib/client/linkify-urls";

/**
 * CC 2.1.353 — "Fixed links such as `http://localhost:3000` breaking when
 * Chinese, Japanese or Korean text follows the port".
 */
describe("urlEndBeforeCjkAfterPort", () => {
  test("ends the URL at the port when CJK text follows it", () => {
    const ja = "http://localhost:3000で動いています";
    expect(ja.slice(0, urlEndBeforeCjkAfterPort(ja)!)).toBe("http://localhost:3000");
    const ko = "http://127.0.0.1:8080을";
    expect(ko.slice(0, urlEndBeforeCjkAfterPort(ko)!)).toBe("http://127.0.0.1:8080");
    const zh = "https://example.com:443。";
    expect(zh.slice(0, urlEndBeforeCjkAfterPort(zh)!)).toBe("https://example.com:443");
  });

  test("leaves URLs without CJK after the port alone", () => {
    expect(urlEndBeforeCjkAfterPort("http://localhost:3000")).toBeNull();
    expect(urlEndBeforeCjkAfterPort("http://localhost:3000/path")).toBeNull();
    // CJK in a path is a legitimate URL.
    expect(urlEndBeforeCjkAfterPort("https://example.com/页面")).toBeNull();
    expect(urlEndBeforeCjkAfterPort("http://localhost:3000/中文")).toBeNull();
    expect(urlEndBeforeCjkAfterPort("http://localhost:3000?q=中文")).toBeNull();
    expect(urlEndBeforeCjkAfterPort("not a url")).toBeNull();
  });
});

describe("chat Markdown autolinks (CC 2.1.353)", () => {
  const render = (md: string) => renderToStaticMarkup(createElement(Markdown, null, md));

  test("an autolink followed by Japanese text stops at the port", () => {
    const html = render("サーバーは http://localhost:3000で動いています");
    expect(html).toContain('href="http://localhost:3000"');
    expect(html).not.toContain("3000で動いています</a>");
    expect(html).toContain("で動いています");
  });

  test("an autolink followed by Korean text stops at the port", () => {
    const html = render("open http://localhost:5173을 확인하세요");
    expect(html).toContain('href="http://localhost:5173"');
    expect(html).toContain("을 확인하세요");
  });

  test("a CJK path stays in the link", () => {
    expect(render("see http://localhost:3000/中文 now")).toContain("localhost:3000/中文");
  });

  test("a labelled link is never split", () => {
    const html = render("[docs](http://localhost:3000)で確認");
    expect(html).toContain('href="http://localhost:3000"');
    expect(html).toContain(">docs</a>");
  });
});

describe("linkifyUrls (community messages, CC 2.1.353)", () => {
  test("splits CJK text off the port", () => {
    expect(linkifyUrls("見て http://localhost:3000で動く")).toEqual([
      { type: "text", value: "見て " },
      { type: "url", href: "http://localhost:3000" },
      { type: "text", value: "で動く" },
    ]);
  });

  test("still finds a later URL after a split one", () => {
    const segs = linkifyUrls("http://localhost:3000と http://localhost:4000");
    expect(segs.filter((s) => s.type === "url")).toEqual([
      { type: "url", href: "http://localhost:3000" },
      { type: "url", href: "http://localhost:4000" },
    ]);
  });
});
