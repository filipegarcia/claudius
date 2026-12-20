/**
 * Detached chat window URLs (lib/shared/chat-window-path.ts) and the Electron
 * main process's mirror of the path test (electron/ipc/chat-window.ts) — the
 * two are separate copies (Electron compiles on its own), so pin them to the
 * same shapes here.
 */
import { describe, expect, test } from "vitest";
import {
  chatWindowPath,
  chatWindowUrl,
  isChatWindowPath,
  isSessionUrlPath,
  mainChatUrl,
} from "@/lib/shared/chat-window-path";
import { chatWindowOptions, isChatWindowUrl } from "../../electron/ipc/chat-window";

const WKS = "wks_0123456789ab";
const CUST = "cust_abcdef012345";

describe("chat window URLs", () => {
  test("workspace and customization shapes", () => {
    expect(chatWindowPath("workspace", WKS)).toBe(`/${WKS}/chat`);
    expect(chatWindowPath("customization", CUST)).toBe(`/customize/${CUST}/chat/window`);
    expect(chatWindowUrl("workspace", WKS, "s-1")).toBe(`/${WKS}/chat?session=s-1`);
  });

  test("ids are encoded into the URL", () => {
    expect(chatWindowUrl("workspace", WKS, "a b&c")).toBe(`/${WKS}/chat?session=a%20b%26c`);
  });

  test("main chat URL (dock-back fallback)", () => {
    expect(mainChatUrl("workspace", WKS, "s-1")).toBe(`/${WKS}?session=s-1`);
    expect(mainChatUrl("customization", CUST, "s-1")).toBe(`/customize/${CUST}/chat?session=s-1`);
  });
});

describe("path predicates", () => {
  test("isChatWindowPath only matches the detached window", () => {
    expect(isChatWindowPath(`/${WKS}/chat`)).toBe(true);
    expect(isChatWindowPath(`/${WKS}/chat/`)).toBe(true);
    expect(isChatWindowPath(`/customize/${CUST}/chat/window`)).toBe(true);
    expect(isChatWindowPath(`/${WKS}`)).toBe(false);
    expect(isChatWindowPath(`/${WKS}/git`)).toBe(false);
    expect(isChatWindowPath(`/customize/${CUST}/chat`)).toBe(false);
  });

  test("isSessionUrlPath = every chat that reflects ?session=", () => {
    for (const p of ["/", `/${WKS}`, `/${WKS}/`, `/customize/${CUST}/chat`, `/${WKS}/chat`, `/customize/${CUST}/chat/window`]) {
      expect(isSessionUrlPath(p), p).toBe(true);
    }
    for (const p of [`/${WKS}/git`, "/settings", `/${WKS}/sessions`, "", null, undefined]) {
      expect(isSessionUrlPath(p), String(p)).toBe(false);
    }
  });

  test("Electron's mirror agrees on full URLs", () => {
    const origin = "https://127.0.0.1:43123";
    for (const path of [`/${WKS}/chat`, `/customize/${CUST}/chat/window`]) {
      expect(isChatWindowUrl(`${origin}${path}?session=x`)).toBe(isChatWindowPath(path));
    }
    for (const path of [`/${WKS}`, `/${WKS}/git`, "/settings"]) {
      expect(isChatWindowUrl(`${origin}${path}?session=x`)).toBe(false);
    }
    expect(isChatWindowUrl("not a url")).toBe(false);
  });

  test("Electron chat window keeps the app chrome and webPreferences", () => {
    const chrome = { frame: false, titleBarStyle: "hiddenInset" as const, backgroundColor: "#000" };
    const prefs = { contextIsolation: true, sandbox: true };
    const opts = chatWindowOptions(chrome, prefs);
    expect(opts).toMatchObject({ ...chrome, webPreferences: prefs });
    expect(opts.width).toBeGreaterThan(0);
  });
});
