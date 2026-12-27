"use client";

/**
 * Web-app keyboard shortcut registry.
 *
 * This is the in-browser counterpart to `app/keybindings/page.tsx` — that
 * page edits Claude Code's server-side `keybindings.json` (which the CLI
 * input area reads). The shortcuts in *this* file fire inside the Next.js
 * app: tab switching, side-nav navigation, workspace cycling. They are
 * persisted to localStorage with the same `useSyncExternalStore` pattern
 * as `theme.ts` / `ide.ts`, so SSR is safe and multiple components stay
 * in sync without prop drilling.
 *
 * Why a registry?
 *   Before this file each shortcut handler hard-coded its keys (⌘⇧← in
 *   `SessionTabs`, ⌥<letter> in `SideNav`, ⌘⇧[ in `WorkspaceSwitcher`).
 *   The settings UI cannot offer "change it" / "show collisions" without a
 *   single source of truth, so call-sites now read bindings from here.
 *
 * Why `event.code` and not `event.key`?
 *   macOS Option emits a combining dead-key character for `event.key`
 *   (Alt+C → "ç" on US layouts), so layout-independence requires `code`.
 *   This is the same reason `SideNav.tsx` already does it that way — we
 *   carry the convention through.
 *
 * Why a "mod" abstraction instead of explicit meta/ctrl?
 *   The pre-registry handlers treated `e.metaKey || e.ctrlKey` as one
 *   logical modifier so the bindings worked on both macOS and Windows
 *   without per-platform definitions. We keep that affordance: `mod:
 *   true` matches Cmd on macOS and Ctrl elsewhere.
 */

import { useCallback, useMemo, useSyncExternalStore } from "react";

// ── Types ────────────────────────────────────────────────────────────────

export type ShortcutBinding = {
  /** Primary modifier — matches Cmd OR Ctrl, depending on platform. */
  mod?: boolean;
  /**
   * The Control key itself (⌃), apart from `mod`. Only a menu role's
   * fixed chord needs it (`window.toggleFullscreen`'s ⌃⌘F on macOS); the
   * recorder never sets it and overrides don't store it. Off macOS `mod`
   * already is Ctrl, so there the two are one key.
   */
  ctrl?: boolean;
  /** ⌥ / Alt. */
  alt?: boolean;
  /** ⇧ / Shift. */
  shift?: boolean;
  /**
   * The `KeyboardEvent.code` value (e.g. "KeyC", "ArrowLeft", "BracketLeft").
   * `null` is a modifier-only binding — matched against a code range that
   * the action's handler decides (e.g. tab.selectByNumber matches Digit1..9).
   */
  code: string | null;
};

export type ShortcutCategory =
  | "tabs"
  | "workspaces"
  | "navigation"
  | "window"
  | "view"
  | "app";

export type ShortcutAction = {
  id: string;
  label: string;
  description?: string;
  category: ShortcutCategory;
  /** Default binding shipped with the app. `null` = no default (off). */
  default: ShortcutBinding | null;
  /**
   * The default off macOS, when it isn't `default`: a menu chord Electron
   * spells per platform (full screen is ⌃⌘F on macOS and F11 elsewhere).
   * Read both through `defaultBinding(action, platform)`.
   */
  defaultOther?: ShortcutBinding;
  /**
   * When true, the binding has `code: null` and the handler combines the
   * modifiers with a key range it owns (e.g. Digit1..9). Used by the tab
   * numeric selector. Surfaces in the settings UI as "(+ 1–9)" hint.
   */
  modifierOnly?: boolean;
  /**
   * When true, the canonical handler for this action is the OS menu in
   * the packaged Electron build. The renderer's web-side keydown
   * listener still fires it (so the browser build keeps working), but
   * the settings UI shows a "Owned by app menu" badge to set
   * expectations — the chord may be reserved by the browser when the
   * page is not running inside Electron.
   *
   * Phase 3 of docs/electron-conversion/PLAN.md.
   */
  electronMenuOwned?: boolean;
};

// ── Registry ─────────────────────────────────────────────────────────────
//
// Order matters for display — the settings UI groups by category and keeps
// items in this declared order. Keep IDs stable: they're the localStorage
// key suffix.

export const SHORTCUT_ACTIONS: ShortcutAction[] = [
  // Tabs — chat session tabs at the top of the chat pane.
  {
    id: "tab.next",
    label: "Next tab",
    description: "Cycle to the next session tab. Wraps at the end.",
    category: "tabs",
    // ⌘⌥→ rather than ⌘⇧→ so the chord doesn't collide with macOS's
    // word-by-word text selection (Shift+Arrow extends a selection in
    // every text input, including the chat composer).
    default: { mod: true, alt: true, code: "ArrowRight" },
    // The OS menu's "Next Tab" item owns this chord in the packaged
    // build, so it fires even while the chat composer holds focus (the
    // renderer's keydown listener bails on `isTypingTarget`). The menu
    // accelerator is synced from this binding — see toElectronAccelerator
    // + lib/client/useElectronMenuSync.ts.
    electronMenuOwned: true,
  },
  {
    id: "tab.prev",
    label: "Previous tab",
    description: "Cycle to the previous session tab. Wraps at the start.",
    category: "tabs",
    // ⌘⌥← — see the note on tab.next above.
    default: { mod: true, alt: true, code: "ArrowLeft" },
    electronMenuOwned: true,
  },
  {
    id: "tab.selectByNumber",
    label: "Select tab by number",
    description:
      "Pressed with 1–9 selects that tab (or the last tab when 9 is pressed and >9 tabs are open).",
    category: "tabs",
    default: { mod: true, shift: true, code: null },
    modifierOnly: true,
  },

  // Workspaces — the rail tiles on the far left.
  {
    id: "workspace.next",
    label: "Next workspace",
    description: "Cycle to the next workspace in the rail.",
    category: "workspaces",
    default: { mod: true, shift: true, code: "BracketRight" },
  },
  {
    id: "workspace.prev",
    label: "Previous workspace",
    description: "Cycle to the previous workspace in the rail.",
    category: "workspaces",
    default: { mod: true, shift: true, code: "BracketLeft" },
  },
  // Direct jump to workspaces 1–9 by position in the rail. ⌘⌥<digit> was
  // picked because ⌘<digit> is already owned by session tabs (tab.go1..go8)
  // and ⌘⇧<digit> by `tab.selectByNumber`; ⌘⌥ stays out of the way of both
  // the browser's reserved chords (⌘<digit> selects browser tabs) and macOS
  // word-selection (⇧ extends a selection in any input). Workspaces beyond
  // index 9 are reachable via the rail or the ⌘⇧[ / ⌘⇧] cycle keys.
  ...workspaceGoAction(1),
  ...workspaceGoAction(2),
  ...workspaceGoAction(3),
  ...workspaceGoAction(4),
  ...workspaceGoAction(5),
  ...workspaceGoAction(6),
  ...workspaceGoAction(7),
  ...workspaceGoAction(8),
  ...workspaceGoAction(9),

  // Navigation — the icon strip immediately right of the workspace rail.
  // The defaults mirror the Alt+<letter> mnemonics declared in SideNav.tsx.
  ...navAction("nav.chat", "Open Chat", "KeyC"),
  ...navAction("nav.sessions", "Open Sessions", "KeyS"),
  ...navAction("nav.files", "Open Files", "KeyF"),
  ...navAction("nav.git", "Open Git", "KeyG"),
  ...navAction("nav.memory", "Open Memory", "KeyM"),
  ...navAction("nav.assets", "Open Assets", "KeyI"),
  ...navAction("nav.cost", "Open Cost", "KeyB"),
  ...navAction("nav.agents", "Open Agents", "KeyA"),
  ...navAction("nav.skills", "Open Skills", "KeyK"),
  ...navAction("nav.mcp", "Open MCP", "KeyN"),
  ...navAction("nav.hooks", "Open Hooks", "KeyH"),
  ...navAction("nav.schedule", "Open Schedule", "KeyL"),
  ...navAction("nav.permissions", "Open Permissions", "KeyP"),
  ...navAction("nav.docker", "Open Docker", "KeyD"),
  // "KeyT" (Cmd+Option+T) was reassigned to session.focusTitle (rename);
  // Tracker moved to Cmd+Option+R ("tRacker").
  ...navAction("nav.tracker", "Open Tracker", "KeyR"),
  ...navAction("nav.database", "Open Database", "KeyE"),
  ...navAction("nav.notebooks", "Open Notebooks", "KeyJ"),
  ...navAction("nav.workspace", "Open Workspace settings", "KeyW"),

  // ── Tab management (Phase 3 — Electron menu-owned where reserved) ──
  // The browser eats Cmd+T / Cmd+W / Cmd+Shift+T / Cmd+1..9. We register
  // them in the registry so:
  //   1. Electron's app menu can call into the same action ids the
  //      renderer's keydown listener uses (single source of truth).
  //   2. The web build still attempts the chord (some browsers / OSes
  //      let the page intercept depending on profile/extensions); when
  //      eaten by the browser, the user can remap to a non-reserved
  //      alternative in /settings.
  {
    id: "tab.new",
    label: "New tab",
    description:
      "Open a new chat session in a new tab. In the browser build this chord is reserved — remap to Cmd+Shift+N if needed.",
    category: "tabs",
    default: { mod: true, code: "KeyT" },
    electronMenuOwned: true,
  },
  {
    id: "tab.close",
    label: "Close tab",
    description:
      "Close the active tab. On the last remaining tab, opens a fresh chat instead of closing the window.",
    category: "tabs",
    default: { mod: true, code: "KeyW" },
    electronMenuOwned: true,
  },
  {
    id: "tab.reopen",
    label: "Reopen closed tab",
    description: "Restore the most recently closed tab.",
    category: "tabs",
    default: { mod: true, shift: true, code: "KeyT" },
    electronMenuOwned: true,
  },
  {
    id: "tab.last",
    label: "Last tab",
    description: "Jump to the rightmost tab.",
    category: "tabs",
    default: { mod: true, code: "Digit9" },
    electronMenuOwned: true,
  },
  ...tabGoAction(1),
  ...tabGoAction(2),
  ...tabGoAction(3),
  ...tabGoAction(4),
  ...tabGoAction(5),
  ...tabGoAction(6),
  ...tabGoAction(7),
  ...tabGoAction(8),

  // ── Cross-cut navigation ───────────────────────────────────────────
  {
    id: "nav.commandPalette",
    label: "Open command palette",
    description: "Fuzzy-search across nav, sessions, slash commands, and shortcuts.",
    category: "navigation",
    default: { mod: true, code: "KeyK" },
  },
  {
    id: "nav.toggleSidebar",
    label: "Toggle sidebar",
    description: "Show or hide the left navigation rail.",
    category: "navigation",
    default: { mod: true, code: "KeyB" },
  },
  {
    id: "nav.cheatsheet",
    label: "Show keyboard cheatsheet",
    description: "Open the keyboard-shortcut help overlay.",
    category: "navigation",
    default: { mod: true, code: "Slash" },
  },
  {
    // CC 2.1.287/2.1.288 (H1) — focus the Sessions page search box (the
    // browser analog of the agents-view Ctrl+F "find session"). Only the
    // Sessions page listens for it; rebindable like every other action.
    id: "nav.findSession",
    label: "Find session",
    description: "Focus the search box on the Sessions page.",
    category: "navigation",
    default: { mod: true, code: "KeyF" },
  },
  {
    id: "view.focusMode",
    label: "Cycle focus mode",
    description: "Cycle off → focus → zen (hide rails, then everything but chat).",
    category: "navigation",
    default: { mod: true, code: "Period" },
  },
  {
    id: "view.splitChat",
    label: "Toggle split view",
    description:
      "Show two chats side by side (opens the next tab in a right-hand pane), or close the split.",
    category: "view",
    // VS Code's "split editor" chord.
    default: { mod: true, code: "Backslash" },
  },
  {
    id: "session.focusTitle",
    label: "Rename session",
    description:
      "Focus the session title input so you can rename the current session.",
    category: "navigation",
    // Cmd+Option+T — picked over the F2 rename convention by request. The
    // chord produces no character on any keyboard layout, so the
    // window-level listener can fire it even while the chat composer holds
    // focus (no `isTypingTarget` gate needed). Cmd+Option+T was previously
    // nav.tracker's default; that action moved to Cmd+Option+R.
    default: { mod: true, alt: true, code: "KeyT" },
  },

  // ── Window controls (Electron-only; web build no-ops) ──────────────
  {
    id: "window.minimize",
    label: "Minimize window",
    category: "window",
    default: { mod: true, code: "KeyM" },
    electronMenuOwned: true,
  },
  {
    id: "window.zoom",
    label: "Zoom window",
    description: "macOS only — toggle the green traffic-light zoom.",
    category: "window",
    default: null,
    electronMenuOwned: true,
  },
  {
    id: "window.toggleFullscreen",
    label: "Toggle fullscreen",
    category: "window",
    // The menu's `togglefullscreen` role chord: Ctrl+Cmd+F on macOS, F11
    // on Windows / Linux. It used to say Cmd+F, which the role never
    // fires, and the settings card reported a collision with Find session
    // that couldn't happen.
    default: { mod: true, ctrl: true, code: "KeyF" },
    defaultOther: { code: "F11" },
    electronMenuOwned: true,
  },

  // ── View ───────────────────────────────────────────────────────────
  {
    id: "view.toggleDevTools",
    label: "Toggle developer tools",
    category: "view",
    // menu.ts's accelerator: Alt+Cmd+I on macOS, Ctrl+Shift+I elsewhere.
    default: { mod: true, alt: true, code: "KeyI" },
    defaultOther: { mod: true, shift: true, code: "KeyI" },
    electronMenuOwned: true,
  },
  {
    id: "view.reload",
    label: "Reload window",
    category: "view",
    default: { mod: true, code: "KeyR" },
    electronMenuOwned: true,
  },
  {
    id: "view.zoomIn",
    label: "Zoom in",
    category: "view",
    default: { mod: true, code: "Equal" },
    electronMenuOwned: true,
  },
  {
    id: "view.zoomOut",
    label: "Zoom out",
    category: "view",
    default: { mod: true, code: "Minus" },
    electronMenuOwned: true,
  },
  {
    id: "view.zoomReset",
    label: "Actual size",
    category: "view",
    default: { mod: true, code: "Digit0" },
    electronMenuOwned: true,
  },

  // ── App lifecycle (mostly Electron-menu-owned) ─────────────────────
  {
    id: "app.preferences",
    label: "Open Settings",
    category: "app",
    default: { mod: true, code: "Comma" },
    electronMenuOwned: true,
  },
  {
    id: "app.openWorkspace",
    label: "Open Workspace…",
    description: "Pick a folder to add as a workspace.",
    category: "app",
    default: { mod: true, code: "KeyO" },
    electronMenuOwned: true,
  },
  {
    id: "app.quit",
    label: "Quit Claudius",
    category: "app",
    default: { mod: true, code: "KeyQ" },
    electronMenuOwned: true,
  },
];

function navAction(id: string, label: string, code: string): ShortcutAction[] {
  return [
    {
      id,
      label,
      category: "navigation",
      // Cmd+Option+<letter> — was bare Alt+<letter>. The bare-Alt default
      // had two problems:
      //   1. macOS Option is a dead-key compose modifier; Alt+C in any
      //      input inserts `ç`. We could only gate around that by
      //      refusing the chord when focus is in a textarea, which
      //      defeated the "from anywhere" feel of nav shortcuts.
      //   2. SideNav's keydown handler used to early-return on
      //      `isTypingTarget` for the same reason. With the Cmd
      //      half added, the chord is safe inside inputs (Cmd+Option
      //      doesn't produce a character on any keyboard layout) so
      //      we drop the typing-target gate too — see `SideNav.tsx`.
      default: { mod: true, alt: true, code },
    },
  ];
}

function tabGoAction(n: number): ShortcutAction[] {
  return [
    {
      id: `tab.go${n}`,
      label: `Go to tab ${n}`,
      category: "tabs",
      default: { mod: true, code: `Digit${n}` },
      electronMenuOwned: true,
    },
  ];
}

function workspaceGoAction(n: number): ShortcutAction[] {
  return [
    {
      id: `workspace.go${n}`,
      label: `Go to workspace ${n}`,
      description: `Jump to the workspace in position ${n} of the rail. No-op when fewer workspaces are configured.`,
      category: "workspaces",
      default: { mod: true, alt: true, code: `Digit${n}` },
    },
  ];
}

export const SHORTCUT_BY_ID: Record<string, ShortcutAction> = Object.fromEntries(
  SHORTCUT_ACTIONS.map((a) => [a.id, a]),
);

// ── Persistence ──────────────────────────────────────────────────────────
//
// We store the overrides as a single JSON object so the storage event +
// re-render flow lights up every consumer in one tick, no matter how many
// individual actions are remapped.

const STORAGE_KEY = "claudius.shortcuts.v1";
const SAME_TAB_EVENT = "claudius.shortcuts.changed";

type Overrides = Record<string, ShortcutBinding | null>;

function readOverrides(): Overrides {
  if (typeof window === "undefined") return EMPTY_OVERRIDES;
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return EMPTY_OVERRIDES;
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== "object") return EMPTY_OVERRIDES;
    // Shallow-validate each value. Anything malformed is dropped.
    const out: Overrides = {};
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (v === null) {
        out[k] = null; // explicit "disabled" override
      } else if (v && typeof v === "object") {
        const b = v as Partial<ShortcutBinding>;
        out[k] = {
          mod: Boolean(b.mod),
          alt: Boolean(b.alt),
          shift: Boolean(b.shift),
          code: typeof b.code === "string" ? b.code : null,
        };
      }
    }
    return out;
  } catch {
    return EMPTY_OVERRIDES;
  }
}

const EMPTY_OVERRIDES: Overrides = Object.freeze({}) as Overrides;

// `useSyncExternalStore` requires snapshot reads to be referentially stable
// when nothing changed. We memoize the parsed overrides by the raw JSON
// string so two reads of an unchanged storage value return the same object.
let snapshotCache: { raw: string; value: Overrides } | null = null;

function getSnapshot(): Overrides {
  if (typeof window === "undefined") return EMPTY_OVERRIDES;
  let raw = "";
  try {
    raw = window.localStorage.getItem(STORAGE_KEY) ?? "";
  } catch {
    return EMPTY_OVERRIDES;
  }
  if (snapshotCache && snapshotCache.raw === raw) return snapshotCache.value;
  const value = readOverrides();
  snapshotCache = { raw, value };
  return value;
}

function getServerSnapshot(): Overrides {
  return EMPTY_OVERRIDES;
}

function subscribe(cb: () => void) {
  if (typeof window === "undefined") return () => {};
  window.addEventListener("storage", cb);
  window.addEventListener(SAME_TAB_EVENT, cb);
  return () => {
    window.removeEventListener("storage", cb);
    window.removeEventListener(SAME_TAB_EVENT, cb);
  };
}

function writeOverrides(next: Overrides): void {
  try {
    if (Object.keys(next).length === 0) {
      window.localStorage.removeItem(STORAGE_KEY);
    } else {
      window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
    }
  } catch {
    // Quota / private-mode — swallow.
  }
  window.dispatchEvent(new Event(SAME_TAB_EVENT));
}

// ── Resolution & matching ────────────────────────────────────────────────

/** The platform a binding is read for when the caller doesn't say. */
function sniffPlatform(): "mac" | "other" {
  return typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform)
    ? "mac"
    : "other";
}

/**
 * An action's shipped default on `platform`: `defaultOther` off macOS when
 * the action has one, else `default`.
 */
export function defaultBinding(
  action: ShortcutAction | undefined,
  platform: "mac" | "other",
): ShortcutBinding | null {
  if (!action) return null;
  if (platform === "other" && action.defaultOther) return action.defaultOther;
  return action.default;
}

/**
 * Resolve the effective binding for an action: override if present (and not
 * explicitly disabled via `null`), otherwise the registered default for the
 * platform (sniffed from `navigator`, as `formatBinding` does, when not
 * given; the hooks pass `useBindingPlatform()`). Returns `null` for "no
 * binding — action is off".
 */
export function resolveBinding(
  id: string,
  overrides: Overrides,
  platform?: "mac" | "other",
): ShortcutBinding | null {
  if (id in overrides) return overrides[id] ?? null;
  return defaultBinding(SHORTCUT_BY_ID[id], platform ?? sniffPlatform());
}

/**
 * Compare a binding against a live KeyboardEvent. Treats `mod` as "either
 * Cmd or Ctrl is pressed" so a single binding works on macOS and other
 * platforms — same convention the pre-registry handlers used inline.
 *
 * `modifierOnly` bindings (code: null) match purely on modifier shape and
 * leave the key check to the handler.
 */
export function matchBinding(
  binding: ShortcutBinding | null,
  e: KeyboardEvent,
): boolean {
  if (!binding) return false;
  if (binding.ctrl) {
    // ⌃ is its own key here: Control must be down, and Cmd exactly when
    // `mod` asks for it (⌃⌘F is not ⌘F, nor ⌃F).
    if (!e.ctrlKey || Boolean(binding.mod) !== e.metaKey) return false;
  } else if (Boolean(binding.mod) !== (e.metaKey || e.ctrlKey)) {
    return false;
  }
  if (Boolean(binding.alt) !== e.altKey) return false;
  if (Boolean(binding.shift) !== e.shiftKey) return false;
  if (binding.code != null && e.code !== binding.code) return false;
  return true;
}

/** True when the event target is a text input the user is typing into. */
export function isTypingTarget(target: EventTarget | null): boolean {
  const el = target as HTMLElement | null;
  if (!el) return false;
  const tag = el.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || el.isContentEditable;
}

// ── Hooks ────────────────────────────────────────────────────────────────

/**
 * Read the resolved binding for a single action. Re-renders when overrides
 * change. Use in handler-effects: read once at top of effect, then `matchBinding`.
 */
export function useShortcut(id: string): ShortcutBinding | null {
  const overrides = useSyncExternalStore(subscribe, getSnapshot, getServerSnapshot);
  const platform = useBindingPlatform();
  return useMemo(() => resolveBinding(id, overrides, platform), [id, overrides, platform]);
}

/**
 * Full registry-aware hook for the settings UI. Returns all actions with
 * their current bindings plus mutation helpers and a precomputed collision
 * map. The collision map keys are the canonical binding string; the values
 * are the lists of action IDs sharing that key.
 */
export function useShortcutRegistry() {
  const overrides = useSyncExternalStore(subscribe, getSnapshot, getServerSnapshot);
  // The platform picks each action's default (`defaultBinding`).
  const platform = useBindingPlatform();

  const items = useMemo(
    () =>
      SHORTCUT_ACTIONS.map((a) => ({
        action: a,
        binding: resolveBinding(a.id, overrides, platform),
        isCustom: a.id in overrides,
      })),
    [overrides, platform],
  );

  const collisions = useMemo(() => {
    const byKey = new Map<string, string[]>();
    for (const { action, binding } of items) {
      if (!binding) continue;
      const key = canonicalKey(binding);
      const list = byKey.get(key) ?? [];
      list.push(action.id);
      byKey.set(key, list);
    }
    // Only keep keys with more than one action.
    const out: Record<string, string[]> = {};
    for (const [k, v] of byKey) if (v.length > 1) out[k] = v;
    return out;
  }, [items]);

  const setBinding = useCallback((id: string, binding: ShortcutBinding | null) => {
    const cur = readOverrides();
    const next: Overrides = { ...cur };
    // Heuristic: if the new binding deep-equals the default, drop the
    // override so the storage doesn't accumulate dead entries.
    const def = defaultBinding(SHORTCUT_BY_ID[id], platform);
    if (bindingsEqual(binding, def)) {
      delete next[id];
    } else {
      next[id] = binding;
    }
    writeOverrides(next);
  }, [platform]);

  const resetAll = useCallback(() => {
    writeOverrides({});
  }, []);

  const resetOne = useCallback((id: string) => {
    const cur = readOverrides();
    if (!(id in cur)) return;
    const { [id]: _drop, ...rest } = cur;
    void _drop;
    writeOverrides(rest);
  }, []);

  return { items, collisions, setBinding, resetAll, resetOne };
}

// ── Formatting & comparison ──────────────────────────────────────────────

/** A canonical string used as the collision-map key. Format: `ctrl+mod+alt+shift+CODE`. */
export function canonicalKey(b: ShortcutBinding): string {
  const parts: string[] = [];
  if (b.ctrl) parts.push("ctrl");
  if (b.mod) parts.push("mod");
  if (b.alt) parts.push("alt");
  if (b.shift) parts.push("shift");
  parts.push(b.code ?? "(modifier-only)");
  return parts.join("+");
}

export function bindingsEqual(
  a: ShortcutBinding | null,
  b: ShortcutBinding | null,
): boolean {
  if (a === null || b === null) return a === b;
  return (
    Boolean(a.mod) === Boolean(b.mod) &&
    Boolean(a.ctrl) === Boolean(b.ctrl) &&
    Boolean(a.alt) === Boolean(b.alt) &&
    Boolean(a.shift) === Boolean(b.shift) &&
    (a.code ?? null) === (b.code ?? null)
  );
}

/**
 * The platform `formatBinding` should render for, resolved in an
 * SSR-safe way.
 *
 * WHY A HOOK AND NOT A BARE `navigator.platform` SNIFF: `formatBinding`
 * falls back to sniffing `navigator`, which does not exist during the
 * server render. So the server emitted "Ctrl+Alt+L" while the browser's
 * hydration pass produced "⌘⌥L", and React tore the whole subtree down
 * with "Hydration failed because the server rendered text didn't match
 * the client" — logged on every settings / side-nav paint in the e2e run.
 *
 * `useSyncExternalStore` with a server snapshot fixes it the same way the
 * theme/ide stores in this codebase do: hydration renders the *server*
 * value (so the trees match), then React immediately re-renders with the
 * client value. The store never actually changes — the platform can't —
 * so `subscribe` is a no-op.
 */
const noopSubscribe = () => () => {};
const getPlatformSnapshot = sniffPlatform;
const getPlatformServerSnapshot = (): "mac" | "other" => "other";

export function useBindingPlatform(): "mac" | "other" {
  return useSyncExternalStore(
    noopSubscribe,
    getPlatformSnapshot,
    getPlatformServerSnapshot,
  );
}

/**
 * Pretty-print a binding for display. Uses platform-appropriate glyphs on
 * macOS (⌃ ⌘ ⇧ ⌥ ↩︎) and spelled-out names elsewhere. `ctrl` leads (⌃⌘F,
 * as the macOS menu draws it); off macOS it is the same key as `mod`, so
 * "Ctrl" shows once.
 */
export function formatBinding(b: ShortcutBinding | null, opts?: { platform?: "mac" | "other" }): string {
  if (!b) return "—";
  const mac =
    opts?.platform === "mac" ||
    (opts?.platform == null &&
      typeof navigator !== "undefined" &&
      /Mac|iPhone|iPad/.test(navigator.platform));
  const parts: string[] = [];
  if (b.ctrl && mac) parts.push("⌃");
  if (b.mod || (b.ctrl && !mac)) parts.push(mac ? "⌘" : "Ctrl");
  if (b.alt) parts.push(mac ? "⌥" : "Alt");
  if (b.shift) parts.push(mac ? "⇧" : "Shift");
  if (b.code) parts.push(formatCode(b.code, mac));
  else parts.push(mac ? "1…9" : "1-9");
  return mac ? parts.join("") : parts.join("+");
}

function formatCode(code: string, mac: boolean): string {
  // Letters: KeyA → "A".
  if (code.startsWith("Key")) return code.slice(3);
  // Digits: Digit1 → "1".
  if (code.startsWith("Digit")) return code.slice(5);
  // Arrows.
  if (code === "ArrowLeft") return mac ? "←" : "Left";
  if (code === "ArrowRight") return mac ? "→" : "Right";
  if (code === "ArrowUp") return mac ? "↑" : "Up";
  if (code === "ArrowDown") return mac ? "↓" : "Down";
  // Brackets.
  if (code === "BracketLeft") return "[";
  if (code === "BracketRight") return "]";
  // Common punctuation.
  if (code === "Comma") return ",";
  if (code === "Period") return ".";
  if (code === "Slash") return "/";
  if (code === "Backslash") return "\\";
  if (code === "Semicolon") return ";";
  if (code === "Quote") return "'";
  if (code === "Minus") return "-";
  if (code === "Equal") return "=";
  if (code === "Backquote") return "`";
  if (code === "Space") return mac ? "Space" : "Space";
  if (code === "Enter") return mac ? "↩︎" : "Enter";
  if (code === "Escape") return "Esc";
  if (code === "Tab") return "Tab";
  if (code === "Backspace") return mac ? "⌫" : "Backspace";
  return code;
}

/**
 * Map a `KeyboardEvent.code` to the key token Electron's accelerator
 * parser expects (https://www.electronjs.org/docs/latest/api/accelerator).
 * Returns `null` for codes Electron can't express as an accelerator key.
 *
 * Kept deliberately close to `formatCode` above, but the output is the
 * machine token ("Right", "Plus") rather than the display glyph ("→").
 */
export function codeToAcceleratorToken(code: string): string | null {
  if (code.startsWith("Key")) return code.slice(3); // KeyA → "A"
  if (code.startsWith("Digit")) return code.slice(5); // Digit1 → "1"
  switch (code) {
    case "ArrowLeft":
      return "Left";
    case "ArrowRight":
      return "Right";
    case "ArrowUp":
      return "Up";
    case "ArrowDown":
      return "Down";
    case "BracketLeft":
      return "[";
    case "BracketRight":
      return "]";
    case "Comma":
      return ",";
    case "Period":
      return ".";
    case "Slash":
      return "/";
    case "Backslash":
      return "\\";
    case "Semicolon":
      return ";";
    case "Quote":
      return "'";
    case "Backquote":
      return "`";
    case "Minus":
      return "-";
    // Electron renders "=" as "Plus" only with the Shift glyph; the bare
    // key is "=" and that's what the zoom-in default (Cmd+=) expects.
    case "Equal":
      return "=";
    case "Space":
      return "Space";
    case "Enter":
      return "Return";
    case "Escape":
      return "Esc";
    case "Tab":
      return "Tab";
    case "Backspace":
      return "Backspace";
    case "Delete":
      return "Delete";
    default:
      return null;
  }
}

/**
 * Convert a resolved binding into an Electron accelerator string (e.g.
 * `{ mod, shift, code: "ArrowRight" }` → `"CommandOrControl+Shift+Right"`).
 *
 * Returns `null` when the binding can't be expressed as a single
 * accelerator — a disabled binding (`null`), a modifier-only binding
 * (`code: null`, e.g. the 1–9 tab selector), or a key Electron can't
 * name. The native menu falls back to its hardcoded default in those
 * cases. `mod` maps to `CommandOrControl` so the one string resolves to
 * Cmd on macOS and Ctrl elsewhere, matching the registry's convention.
 */
export function toElectronAccelerator(binding: ShortcutBinding | null): string | null {
  if (!binding || binding.code == null) return null;
  const token = codeToAcceleratorToken(binding.code);
  if (token == null) return null;
  const parts: string[] = [];
  if (binding.ctrl) parts.push("Control");
  if (binding.mod) parts.push("CommandOrControl");
  if (binding.alt) parts.push("Alt");
  if (binding.shift) parts.push("Shift");
  parts.push(token);
  return parts.join("+");
}

/**
 * Build a binding from a live KeyboardEvent — for the "press to record"
 * widget. Returns `null` if the event is a bare modifier press (the user
 * hasn't completed the chord yet).
 */
export function bindingFromEvent(e: KeyboardEvent): ShortcutBinding | null {
  // Modifier-only keypresses arrive with code === "ShiftLeft", etc. Treat
  // those as "still building the chord" so the recorder doesn't fire on a
  // bare Shift press.
  if (
    e.code === "ShiftLeft" ||
    e.code === "ShiftRight" ||
    e.code === "ControlLeft" ||
    e.code === "ControlRight" ||
    e.code === "AltLeft" ||
    e.code === "AltRight" ||
    e.code === "MetaLeft" ||
    e.code === "MetaRight"
  ) {
    return null;
  }
  return {
    mod: e.metaKey || e.ctrlKey,
    alt: e.altKey,
    shift: e.shiftKey,
    code: e.code,
  };
}

/**
 * Reserved browser combos that the page cannot reliably intercept. We
 * surface these in the recorder as a "this won't fire — your browser will
 * eat it" warning rather than block, because some browsers do let the page
 * preventDefault depending on profile / extensions.
 */
const RESERVED_BROWSER_KEYS: ReadonlyArray<{ binding: ShortcutBinding; label: string }> = [
  { binding: { mod: true, code: "KeyW" }, label: "Close tab" },
  { binding: { mod: true, code: "KeyT" }, label: "New tab" },
  { binding: { mod: true, code: "KeyN" }, label: "New window" },
  { binding: { mod: true, code: "KeyR" }, label: "Reload" },
  { binding: { mod: true, code: "KeyL" }, label: "Focus address bar" },
  { binding: { mod: true, code: "KeyQ" }, label: "Quit (macOS)" },
  { binding: { mod: true, shift: true, code: "KeyT" }, label: "Reopen closed tab" },
];

export function reservedConflictFor(binding: ShortcutBinding | null): string | null {
  if (!binding || binding.code == null) return null;
  const hit = RESERVED_BROWSER_KEYS.find((r) => bindingsEqual(r.binding, binding));
  return hit?.label ?? null;
}
