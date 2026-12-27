/**
 * Toggle Sidebar (⌘B, U18a2): the flag `lib/client/useSidebarHidden.ts`
 * keeps in localStorage, the `<html>` attribute it keeps in step, and the
 * root layout's bootstrap + globals.css rule that read the same names
 * before hydration. The rail itself (and a reload) is
 * `tests/e2e/sidebar-toggle.spec.ts`'s.
 *
 * Plain Node (no jsdom): `window`, `localStorage` and `document` are
 * stubbed per test, as use-electron.test.ts stubs `window`.
 */
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import {
  SIDEBAR_HIDDEN_ATTR,
  SIDEBAR_HIDDEN_KEY,
  isSidebarHidden,
  setSidebarHidden,
  toggleSidebar,
} from "@/lib/client/useSidebarHidden";
import { SHORTCUT_BY_ID } from "@/lib/client/shortcuts";
import { isElectronMenuOwned } from "@/lib/client/useKeydownBinding";

type Stubbed = { window?: unknown; document?: unknown };

const SIDEBAR_ACTION = "nav.toggleSidebar";

let store: Map<string, string>;
let attrs: Map<string, string>;
let events: string[];

beforeEach(() => {
  store = new Map();
  attrs = new Map();
  events = [];
  const target = new EventTarget();
  const g = globalThis as unknown as Stubbed;
  g.window = {
    localStorage: {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, String(v)),
      removeItem: (k: string) => void store.delete(k),
    },
    addEventListener: target.addEventListener.bind(target),
    removeEventListener: target.removeEventListener.bind(target),
    dispatchEvent: (e: Event) => {
      events.push(e.type);
      return target.dispatchEvent(e);
    },
  };
  g.document = {
    documentElement: {
      setAttribute: (k: string, v: string) => void attrs.set(k, v),
      removeAttribute: (k: string) => void attrs.delete(k),
    },
  };
});

afterEach(() => {
  const g = globalThis as unknown as Stubbed;
  delete g.window;
  delete g.document;
});

describe("the sidebar flag", () => {
  test("⌘B toggles it: stored as \"1\" and on <html>, then removed", () => {
    toggleSidebar();
    expect(store.get(SIDEBAR_HIDDEN_KEY)).toBe("1");
    expect(attrs.get(SIDEBAR_HIDDEN_ATTR)).toBe("1");
    toggleSidebar();
    expect(store.has(SIDEBAR_HIDDEN_KEY)).toBe(false);
    expect(attrs.has(SIDEBAR_HIDDEN_ATTR)).toBe(false);
    // Each write tells this tab's subscribers.
    expect(events).toEqual(["claudius.sidebar.changed", "claudius.sidebar.changed"]);
  });

  test("it starts from what was stored", () => {
    store.set(SIDEBAR_HIDDEN_KEY, "1");
    toggleSidebar();
    expect(store.has(SIDEBAR_HIDDEN_KEY)).toBe(false);
    setSidebarHidden(true);
    setSidebarHidden(true);
    expect(store.get(SIDEBAR_HIDDEN_KEY)).toBe("1");
    expect(attrs.get(SIDEBAR_HIDDEN_ATTR)).toBe("1");
  });

  test("only \"1\" means hidden", () => {
    expect(isSidebarHidden("1")).toBe(true);
    for (const raw of [null, "", "0", "true", "hidden"]) {
      expect(isSidebarHidden(raw)).toBe(false);
    }
  });

  test("the chord is the registry's ⌘B, which the menu fires in Electron", () => {
    expect(SHORTCUT_BY_ID[SIDEBAR_ACTION]?.default).toEqual({ mod: true, code: "KeyB" });
    // So the keydown path stays inert there and the menu action toggles once.
    expect(isElectronMenuOwned(SIDEBAR_ACTION)).toBe(true);
  });
});

function source(path: string): string {
  return readFileSync(fileURLToPath(new URL(`../../${path}`, import.meta.url)), "utf8");
}

describe("before hydration", () => {
  test("the root layout's bootstrap reads the same key and sets the same attribute", () => {
    const layout = source("app/layout.tsx");
    expect(layout).toContain(`localStorage.getItem('${SIDEBAR_HIDDEN_KEY}') === '1'`);
    expect(layout).toContain(`setAttribute('${SIDEBAR_HIDDEN_ATTR}', '1')`);
  });

  test("globals.css keeps the left nav out of the first paint", () => {
    const css = source("app/globals.css");
    expect(css).toMatch(
      new RegExp(`html\\[${SIDEBAR_HIDDEN_ATTR}\\] \\[data-pane-name="left-nav"\\] \\{\\s*display: none;`),
    );
  });
});
