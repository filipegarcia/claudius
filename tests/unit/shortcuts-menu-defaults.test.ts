/**
 * The registry's defaults for the rows the native menu owns are the chords
 * that menu really fires (U18a5).
 *
 * `window.toggleFullscreen` used to default to Cmd+F while Electron's
 * `togglefullscreen` role fires Ctrl+Cmd+F on macOS and F11 elsewhere, so
 * the settings card drew a chord that did nothing and reported a collision
 * with Find session (Cmd+F) that couldn't happen. This runs
 * `electron/menu.ts` against a stub `electron`, for macOS and Linux, and
 * checks every menu item that stands for a registry row against the row's
 * default on that platform (`defaultBinding`): the item's own accelerator,
 * or its role's (Electron's `menu-item-roles.ts`, which menu.ts doesn't
 * spell out).
 */
import { afterEach, describe, expect, test, vi } from "vitest";

import { installAppMenu } from "@/electron/menu";
import {
  bindingsEqual,
  canonicalKey,
  codeToAcceleratorToken,
  defaultBinding,
  formatBinding,
  matchBinding,
  resolveBinding,
  SHORTCUT_ACTIONS,
  SHORTCUT_BY_ID,
  toElectronAccelerator,
  type ShortcutBinding,
} from "@/lib/client/shortcuts";

type Item = {
  label?: string;
  role?: string;
  type?: string;
  accelerator?: string;
  click?: () => unknown;
  submenu?: Item[];
};

const stub = vi.hoisted(() => ({
  template: null as Item[] | null,
  sent: [] as string[],
}));

vi.mock("electron", () => {
  const win = {
    webContents: {
      send: (_topic: string, action: string) => stub.sent.push(action),
      reload: () => {},
      reloadIgnoringCache: () => {},
      toggleDevTools: () => {},
    },
  };
  return {
    app: { name: "Claudius", getVersion: () => "0.0.0", quit: () => {} },
    BrowserWindow: { getFocusedWindow: () => win, getAllWindows: () => [win] },
    dialog: { showMessageBox: async () => ({ response: 0 }) },
    shell: { openExternal: async () => {} },
    Menu: {
      buildFromTemplate: (t: Item[]) => {
        stub.template = t;
        return {};
      },
      setApplicationMenu: () => {},
    },
  };
});

/** Electron's role defaults (menu-item-roles.ts) for the roles that stand for registry rows. */
const ROLES: Record<string, { id: string; mac: string | null; other: string | null }> = {
  minimize: { id: "window.minimize", mac: "CommandOrControl+M", other: "CommandOrControl+M" },
  zoom: { id: "window.zoom", mac: null, other: null },
  togglefullscreen: { id: "window.toggleFullscreen", mac: "Control+Command+F", other: "F11" },
  resetZoom: { id: "view.zoomReset", mac: "CommandOrControl+0", other: "CommandOrControl+0" },
  zoomIn: { id: "view.zoomIn", mac: "CommandOrControl+Plus", other: "CommandOrControl+Plus" },
  zoomOut: { id: "view.zoomOut", mac: "CommandOrControl+-", other: "CommandOrControl+-" },
};

/** menu.ts's literal items that stand for registry rows (their click isn't `send(id)`). */
const LITERAL: Record<string, string> = {
  "Quit Claudius": "app.quit",
  Reload: "view.reload",
  "Toggle Developer Tools": "view.toggleDevTools",
};

type Platform = "mac" | "other";

const realPlatform = process.platform;
afterEach(() => {
  Object.defineProperty(process, "platform", { value: realPlatform, configurable: true });
});

/** The menu's items that stand for a registry row, with the chord each fires (null: none). */
function menuChords(platform: Platform): Map<string, string | null> {
  Object.defineProperty(process, "platform", {
    value: platform === "mac" ? "darwin" : "linux",
    configurable: true,
  });
  installAppMenu();
  const out = new Map<string, string | null>();
  const walk = (items: Item[]) => {
    for (const it of items) {
      if (it.submenu) walk(it.submenu);
      if (it.type === "separator") continue;
      let id: string | undefined;
      let accel = it.accelerator ?? null;
      if (it.role && ROLES[it.role]) {
        id = ROLES[it.role].id;
        accel ??= ROLES[it.role][platform];
      } else if (it.label && LITERAL[it.label]) {
        id = LITERAL[it.label];
      } else if (it.click && it.accelerator) {
        stub.sent = [];
        void it.click();
        id = stub.sent[0];
      }
      if (!id) continue;
      expect(SHORTCUT_BY_ID[id], `${it.label ?? it.role} names a registry row`).toBeDefined();
      expect(out.has(id), `${id} has one item`).toBe(false);
      out.set(id, accel);
    }
  };
  walk(stub.template ?? []);
  return out;
}

/** `ctrl+cmd+alt+shift+KEY` of an Electron accelerator, read for the platform. */
function fromAccelerator(accel: string, platform: Platform): string {
  const parts = accel.split("+");
  const key = parts.pop()!;
  const m = { ctrl: false, cmd: false, alt: false, shift: false };
  for (const p of parts.map((x) => x.toLowerCase())) {
    if (p === "commandorcontrol" || p === "cmdorctrl") {
      if (platform === "mac") m.cmd = true;
      else m.ctrl = true;
    } else if (p === "command" || p === "cmd") m.cmd = true;
    else if (p === "control" || p === "ctrl") m.ctrl = true;
    else if (p === "alt" || p === "option") m.alt = true;
    else if (p === "shift") m.shift = true;
    else throw new Error(`unknown modifier ${p} in ${accel}`);
  }
  return chord(m, key === "Plus" ? "=" : key);
}

/** The same for a registry binding: `mod` is Cmd on macOS and Ctrl elsewhere. */
function fromBinding(b: ShortcutBinding, platform: Platform): string {
  const mac = platform === "mac";
  const key = codeToAcceleratorToken(b.code!) ?? b.code!;
  return chord(
    { ctrl: !!b.ctrl || (!mac && !!b.mod), cmd: mac && !!b.mod, alt: !!b.alt, shift: !!b.shift },
    key,
  );
}

function chord(m: { ctrl: boolean; cmd: boolean; alt: boolean; shift: boolean }, key: string): string {
  const parts: string[] = [];
  if (m.ctrl) parts.push("ctrl");
  if (m.cmd) parts.push("cmd");
  if (m.alt) parts.push("alt");
  if (m.shift) parts.push("shift");
  parts.push(key.toUpperCase());
  return parts.join("+");
}

/** The registry's default collisions on a platform: canonical key → ids. */
function defaultCollisions(platform: Platform): Record<string, string[]> {
  const byKey: Record<string, string[]> = {};
  for (const a of SHORTCUT_ACTIONS) {
    const b = defaultBinding(a, platform);
    if (b) (byKey[canonicalKey(b)] ??= []).push(a.id);
  }
  return Object.fromEntries(Object.entries(byKey).filter(([, ids]) => ids.length > 1));
}

describe("the menu-owned defaults are the menu's chords", () => {
  for (const platform of ["mac", "other"] as const) {
    test(`every menu item's registry row defaults to its chord (${platform})`, () => {
      const chords = menuChords(platform);
      for (const [id, accel] of chords) {
        const def = defaultBinding(SHORTCUT_BY_ID[id], platform);
        if (accel == null) {
          expect(def, `${id} has no chord in the menu`).toBeNull();
          continue;
        }
        expect(def, `${id} has a default`).not.toBeNull();
        expect(fromBinding(def!, platform), id).toBe(fromAccelerator(accel, platform));
      }
      // Every row the registry flags as menu-owned has an item, but the
      // Window menu's Zoom, which is macOS's alone (no default either way).
      const missing = SHORTCUT_ACTIONS.filter((a) => a.electronMenuOwned && !chords.has(a.id)).map(
        (a) => a.id,
      );
      expect(missing).toEqual(platform === "mac" ? [] : ["window.zoom"]);
      expect(defaultBinding(SHORTCUT_BY_ID["window.zoom"], platform)).toBeNull();
    });
  }

  test("full screen is Ctrl+Cmd+F on macOS and F11 elsewhere", () => {
    const fs = SHORTCUT_BY_ID["window.toggleFullscreen"];
    expect(formatBinding(defaultBinding(fs, "mac"), { platform: "mac" })).toBe("⌃⌘F");
    expect(formatBinding(defaultBinding(fs, "other"), { platform: "other" })).toBe("F11");
    expect(resolveBinding(fs.id, {}, "mac")).toEqual({ mod: true, ctrl: true, code: "KeyF" });
    expect(resolveBinding(fs.id, {}, "other")).toEqual({ code: "F11" });
    // An override still wins, on either platform.
    const o = { [fs.id]: { mod: true, code: "KeyY" } };
    expect(resolveBinding(fs.id, o, "other")).toEqual({ mod: true, code: "KeyY" });
    expect(resolveBinding(fs.id, { [fs.id]: null }, "mac")).toBeNull();
  });

  test("developer tools are Alt+Cmd+I on macOS and Ctrl+Shift+I elsewhere", () => {
    const dt = SHORTCUT_BY_ID["view.toggleDevTools"];
    expect(formatBinding(defaultBinding(dt, "mac"), { platform: "mac" })).toBe("⌘⌥I");
    expect(formatBinding(defaultBinding(dt, "other"), { platform: "other" })).toBe("Ctrl+Shift+I");
  });

  test("full screen no longer collides with Find session", () => {
    // macOS keeps one real collision: Electron's menu fires Alt+Cmd+I for
    // the developer tools, the chord nav.assets also defaults to.
    expect(defaultCollisions("mac")).toEqual({ "mod+alt+KeyI": ["nav.assets", "view.toggleDevTools"] });
    expect(defaultCollisions("other")).toEqual({});
  });
});

describe("the Control key apart from mod", () => {
  const ctrlCmdF: ShortcutBinding = { mod: true, ctrl: true, code: "KeyF" };
  const key = (mods: { meta?: boolean; ctrl?: boolean; alt?: boolean; shift?: boolean }, code: string) =>
    ({
      metaKey: !!mods.meta,
      ctrlKey: !!mods.ctrl,
      altKey: !!mods.alt,
      shiftKey: !!mods.shift,
      code,
    }) as KeyboardEvent;

  test("matches only with Control and Cmd both down", () => {
    expect(matchBinding(ctrlCmdF, key({ meta: true, ctrl: true }, "KeyF"))).toBe(true);
    expect(matchBinding(ctrlCmdF, key({ meta: true }, "KeyF"))).toBe(false);
    expect(matchBinding(ctrlCmdF, key({ ctrl: true }, "KeyF"))).toBe(false);
    expect(matchBinding(ctrlCmdF, key({ meta: true, ctrl: true, shift: true }, "KeyF"))).toBe(false);
    // A plain mod binding still takes either Cmd or Ctrl.
    const cmdF: ShortcutBinding = { mod: true, code: "KeyF" };
    expect(matchBinding(cmdF, key({ meta: true }, "KeyF"))).toBe(true);
    expect(matchBinding(cmdF, key({ ctrl: true }, "KeyF"))).toBe(true);
    // A bare key.
    expect(matchBinding({ code: "F11" }, key({}, "F11"))).toBe(true);
    expect(matchBinding({ code: "F11" }, key({ ctrl: true }, "F11"))).toBe(false);
  });

  test("is its own part of the key, the chord and the accelerator", () => {
    expect(canonicalKey(ctrlCmdF)).toBe("ctrl+mod+KeyF");
    expect(canonicalKey({ mod: true, code: "KeyF" })).toBe("mod+KeyF");
    expect(bindingsEqual(ctrlCmdF, { mod: true, code: "KeyF" })).toBe(false);
    expect(bindingsEqual(ctrlCmdF, { ctrl: true, mod: true, alt: false, code: "KeyF" })).toBe(true);
    expect(formatBinding(ctrlCmdF, { platform: "mac" })).toBe("⌃⌘F");
    // Off macOS mod already is Ctrl: it shows once.
    expect(formatBinding(ctrlCmdF, { platform: "other" })).toBe("Ctrl+F");
    expect(formatBinding({ ctrl: true, code: "KeyF" }, { platform: "other" })).toBe("Ctrl+F");
    expect(toElectronAccelerator(ctrlCmdF)).toBe("Control+CommandOrControl+F");
  });
});
