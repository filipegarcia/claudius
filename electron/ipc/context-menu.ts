/**
 * Right-click context menu for the renderer.
 *
 * Without this Electron suppresses Chromium's built-in context menu and the
 * user has no way to copy selected text with the mouse (Cmd+C still works
 * via the Edit menu, but right-click → Copy is the natural reflex and was
 * dead before this handler landed).
 *
 * The menu is built dynamically from the `params` Chromium hands us so the
 * items match the click target: link items appear on links, spelling
 * suggestions appear in editable fields, and the "Start new chat with
 * selected text" entry only shows up when there *is* selected text.
 *
 * Pure-builder split — `buildContextMenuTemplate(params, cb)` returns the
 * `MenuItemConstructorOptions[]` array without touching `Menu.popup`, so
 * unit tests can pin the menu shape (link vs selection vs editable) without
 * mounting an Electron `webContents`. The popup site (`registerContextMenu`)
 * stays a thin wrapper.
 */
import {
  BrowserWindow,
  clipboard,
  Menu,
  shell,
  type ContextMenuParams,
  type MenuItemConstructorOptions,
  type WebContents,
} from "electron";

import { isSafeExternalUrl } from "./link-target";

/** TOPIC strings exported so preload + main stay in lockstep. */
export const TOPIC_NEW_WITH_TEXT = "chat:new-with-text";
export const TOPIC_APPEND_TO_COMPOSER = "chat:append-to-composer";

/**
 * Quick-action prompt templates used by the "Explain / Summarize" menu
 * entries. Kept as plain strings so unit tests can pin the exact wording —
 * if a future tweak changes a template, the corresponding test fails and
 * the change is intentional rather than accidental.
 */
export const QUICK_ACTION_TEMPLATES = {
  explain: "Explain this in plain language:\n\n",
  summarize: "Summarize this concisely (bullet points if useful):\n\n",
} as const;

export type QuickActionId = keyof typeof QUICK_ACTION_TEMPLATES;

/**
 * Search engines offered by the "Search on the web" submenu. URL builders
 * are pure so the same module is testable without electron's `shell`.
 */
export const WEB_SEARCH_ENGINES = {
  google: (q: string) => `https://www.google.com/search?q=${encodeURIComponent(q)}`,
  duckduckgo: (q: string) => `https://duckduckgo.com/?q=${encodeURIComponent(q)}`,
} as const;

export type WebSearchEngine = keyof typeof WEB_SEARCH_ENGINES;

/**
 * Wrap each line of `text` in `> ` for Markdown blockquote semantics.
 * Empty lines become bare `>` so the block stays continuous when pasted.
 * Pure — exported for unit coverage.
 */
export function toMarkdownQuote(text: string): string {
  return text
    .split(/\r?\n/)
    .map((line) => (line.length === 0 ? ">" : `> ${line}`))
    .join("\n");
}

/**
 * Callbacks the pure builder needs. Kept as a struct (rather than reading
 * Electron globals directly) so vitest can stub each leaf independently.
 */
export type ContextMenuCallbacks = {
  /**
   * Open `url` in the user's default browser. The real one refuses anything
   * `isSafeExternalUrl` doesn't allow.
   */
  openExternal: (url: string) => void;
  /** Copy raw text to the system clipboard. */
  copyText: (text: string) => void;
  /**
   * Ask the renderer to spawn a brand-new chat session and prefill its
   * composer with `text`. Implemented as a renderer-side reaction to the
   * `chat:new-with-text` push channel.
   */
  startNewChatWithText: (text: string) => void;
  /**
   * Append `text` to the CURRENT chat session's composer (no new tab).
   * Sent over the `chat:append-to-composer` push channel so the renderer
   * can fan it into the open composer's draft state.
   */
  appendToCurrentComposer: (text: string) => void;
  /** Tell the focused webContents to replace its misspelt word. */
  replaceMisspelling: (replacement: string) => void;
  /**
   * Persist `word` to the renderer's per-session spell-checker dictionary
   * so it stops getting flagged. Used by the "Add to Dictionary" entry
   * shown alongside the suggestions. Best-effort — on macOS this writes
   * through to NSSpellChecker; on Windows/Linux it persists into the
   * Hunspell custom dictionary file for the current session.
   */
  addToDictionary: (word: string) => void;
  /** Open / focus the dev tools at the click coordinates. */
  inspectElement: (x: number, y: number) => void;
  /** Reload the renderer (only shown when no selection / not editable). */
  reload: () => void;
};

/** A trimmed shape of Electron's `ContextMenuParams` so the builder is testable. */
export type ContextMenuParamsLike = Pick<
  ContextMenuParams,
  | "x"
  | "y"
  | "linkURL"
  | "selectionText"
  | "isEditable"
  | "editFlags"
  | "misspelledWord"
  | "dictionarySuggestions"
  | "mediaType"
>;

/** Soft cap on the selection-text preview shown in the menu label. */
const SELECTION_LABEL_MAX = 30;

/**
 * Build the menu template for the given click. Pure — no Electron globals,
 * no Menu.popup, no clipboard side effects. Items are appended in click-context
 * priority so the most-relevant action sits closest to the cursor.
 */
export function buildContextMenuTemplate(
  params: ContextMenuParamsLike,
  cb: ContextMenuCallbacks,
): MenuItemConstructorOptions[] {
  const items: MenuItemConstructorOptions[] = [];
  const hasSelection = params.selectionText.trim().length > 0;
  const isLink = params.linkURL.length > 0;
  const isEditable = params.isEditable === true;
  const editFlags = params.editFlags;
  const suggestions = params.dictionarySuggestions ?? [];
  const misspelled = params.misspelledWord?.length ? params.misspelledWord : "";

  // ── Spelling suggestions (editable + misspelt word) ─────────────────────
  // Chromium populates `misspelledWord` + `dictionarySuggestions` when the
  // OS-level spell-checker flags the word under the cursor; we surface the
  // suggestions at the very top of the menu so they're closest to the
  // cursor (this is the macOS / system convention). An "Add to Dictionary"
  // entry follows so proper nouns / project terms can be whitelisted.
  if (isEditable && misspelled) {
    if (suggestions.length > 0) {
      for (const word of suggestions.slice(0, 5)) {
        items.push({
          label: word,
          click: () => cb.replaceMisspelling(word),
        });
      }
    } else {
      items.push({ label: "No spelling suggestions", enabled: false });
    }
    items.push({
      label: "Add to Dictionary",
      click: () => cb.addToDictionary(misspelled),
    });
    items.push({ type: "separator" });
  }

  // ── Link items (link target trumps selection) ───────────────────────────
  // "Open Link in Browser" only for a link the OS may open (http, https,
  // mailto: `isSafeExternalUrl`); a `file:` / `javascript:` / custom-scheme
  // link keeps "Copy Link Address" alone.
  if (isLink) {
    if (isSafeExternalUrl(params.linkURL)) {
      items.push({
        label: "Open Link in Browser",
        click: () => cb.openExternal(params.linkURL),
      });
    }
    items.push({
      label: "Copy Link Address",
      click: () => cb.copyText(params.linkURL),
    });
    items.push({ type: "separator" });
  }

  // ── Standard clipboard ──────────────────────────────────────────────────
  // Editable: full Cut/Copy/Paste/SelectAll. Roles honour `editFlags`
  // automatically so we never hand-roll the disabled state.
  if (isEditable) {
    items.push({ role: "cut", enabled: editFlags?.canCut !== false });
    items.push({ role: "copy", enabled: editFlags?.canCopy !== false });
    items.push({ role: "paste", enabled: editFlags?.canPaste !== false });
    items.push({ role: "selectAll", enabled: editFlags?.canSelectAll !== false });
  } else if (hasSelection) {
    items.push({ role: "copy" });
    items.push({ role: "selectAll" });
  }
  // "Copy Image" is intentionally omitted in V1 — Electron exposes no
  // matching role; we'd need a click handler that calls
  // `webContents.copyImageAt(x, y)`. Cheap follow-up if it lands as a real
  // user need.

  // ── Claudius-specific power moves on selected text ──────────────────────
  if (hasSelection) {
    const sel = params.selectionText;
    const preview = truncatePreview(sel);
    items.push({ type: "separator" });
    items.push({
      label: `Start New Chat With "${preview}"`,
      click: () => cb.startNewChatWithText(sel),
    });
    items.push({
      label: "Append Selection to Current Chat",
      click: () => cb.appendToCurrentComposer(sel),
    });
    items.push({
      label: "Copy as Quoted Markdown",
      click: () => cb.copyText(toMarkdownQuote(sel)),
    });
    items.push({
      label: "Quick Actions",
      submenu: [
        {
          label: "Explain This",
          click: () =>
            cb.startNewChatWithText(QUICK_ACTION_TEMPLATES.explain + sel),
        },
        {
          label: "Summarize This",
          click: () =>
            cb.startNewChatWithText(QUICK_ACTION_TEMPLATES.summarize + sel),
        },
      ],
    });
    items.push({
      label: "Search Web For Selection",
      submenu: [
        {
          label: "Google",
          click: () => cb.openExternal(WEB_SEARCH_ENGINES.google(sel)),
        },
        {
          label: "DuckDuckGo",
          click: () => cb.openExternal(WEB_SEARCH_ENGINES.duckduckgo(sel)),
        },
      ],
    });
  }

  // ── Page-level fallback when there's nothing else to do ─────────────────
  // Reload + Inspect are always useful for power users; keep them last so
  // they don't crowd the common actions.
  if (items.length > 0) items.push({ type: "separator" });

  if (!isEditable && !hasSelection && !isLink) {
    items.push({
      label: "Reload",
      click: () => cb.reload(),
      accelerator: "CommandOrControl+R",
    });
  }
  items.push({
    label: "Inspect Element",
    click: () => cb.inspectElement(params.x, params.y),
  });

  return items;
}

/**
 * Truncate selection text for display in a menu label. Strips newlines and
 * inserts an ellipsis when over `SELECTION_LABEL_MAX` chars.
 */
function truncatePreview(text: string): string {
  const flat = text.replace(/\s+/g, " ").trim();
  if (flat.length <= SELECTION_LABEL_MAX) return flat;
  return flat.slice(0, SELECTION_LABEL_MAX - 1) + "…";
}

/**
 * Attach the Chromium `context-menu` listener for a single window. Call
 * once per `BrowserWindow` from `createWindow` in `electron/main.ts`.
 *
 * When the user right-clicks "Start New Chat With …" we push the selection
 * text to the renderer over the `chat:new-with-text` channel — the
 * renderer (app/[workspaceId]/page.tsx) listens via `useElectronSubscription`
 * and reacts by creating a session + injecting the text as a composer draft.
 */
export function registerContextMenu(window: BrowserWindow): void {
  window.webContents.on("context-menu", (_event, params) => {
    const wc = window.webContents;
    const template = buildContextMenuTemplate(params, {
      openExternal: (url) => {
        // The builder only offers safe links, but every caller of this
        // callback goes through the same allowlist.
        if (!isSafeExternalUrl(url)) {
          console.warn(`[electron/context-menu] refused to open a non-http(s)/mailto link: ${url}`);
          return;
        }
        void shell.openExternal(url).catch((err) => {
          console.error("[electron/context-menu] openExternal failed:", err);
        });
      },
      copyText: (text) => {
        try {
          clipboard.writeText(text);
        } catch (err) {
          console.error("[electron/context-menu] clipboard.writeText failed:", err);
        }
      },
      startNewChatWithText: (text) => {
        sendNewChatWithText(wc, text);
      },
      appendToCurrentComposer: (text) => {
        sendAppendToComposer(wc, text);
      },
      replaceMisspelling: (replacement) => {
        try {
          wc.replaceMisspelling(replacement);
        } catch (err) {
          console.error("[electron/context-menu] replaceMisspelling failed:", err);
        }
      },
      addToDictionary: (word) => {
        try {
          // Per-session dictionary write — survives until the session is
          // cleared. macOS routes this through NSSpellChecker; Win/Linux
          // append to the Hunspell custom dictionary on disk.
          void wc.session.addWordToSpellCheckerDictionary(word);
        } catch (err) {
          console.error("[electron/context-menu] addToDictionary failed:", err);
        }
      },
      inspectElement: (x, y) => {
        try {
          wc.inspectElement(x, y);
        } catch (err) {
          console.error("[electron/context-menu] inspectElement failed:", err);
        }
      },
      reload: () => {
        try {
          wc.reload();
        } catch (err) {
          console.error("[electron/context-menu] reload failed:", err);
        }
      },
    });
    if (template.length === 0) return;
    const menu = Menu.buildFromTemplate(template);
    menu.popup({ window });
  });
}

/**
 * Push selection text into the focused renderer over the
 * `chat:new-with-text` channel. Exported so a future "Send selection to
 * specific session" entrypoint (e.g. from the system tray) can reuse it.
 */
export function sendNewChatWithText(wc: WebContents, text: string): void {
  if (!text) return;
  try {
    wc.send(TOPIC_NEW_WITH_TEXT, text);
  } catch (err) {
    console.error("[electron/context-menu] send failed:", err);
  }
}

/**
 * Push selection text to the renderer for it to append to the CURRENT
 * chat composer (no new session). Renderer fans this into the
 * PromptInput's existing draft-injection plumbing.
 */
export function sendAppendToComposer(wc: WebContents, text: string): void {
  if (!text) return;
  try {
    wc.send(TOPIC_APPEND_TO_COMPOSER, text);
  } catch (err) {
    console.error("[electron/context-menu] append send failed:", err);
  }
}
