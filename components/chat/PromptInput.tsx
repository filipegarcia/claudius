"use client";

import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type ClipboardEvent,
  type CSSProperties,
  type DragEvent,
  type KeyboardEvent,
} from "react";
import { createPortal } from "react-dom";
import { ArrowUp, Hourglass, Image as ImageIcon, Loader2, Mic, MicOff, Paperclip, Square, X } from "lucide-react";
import { cn } from "@/lib/utils/cn";
import { SlashArgPicker, SlashCommandPicker } from "./SlashCommandPicker";
import { AtMentionPicker } from "./AtMentionPicker";
import { EmojiShortcodePicker } from "./EmojiShortcodePicker";
import { filterEmojiShortcodes, lookupEmojiShortcode, parseEmojiTrigger } from "@/lib/shared/emoji-shortcodes";
import { atMentionToken, atTokenBlocksEnter, caretToken, followCaretToken, spliceCaretToken } from "./at-mention";
import { ImageLightbox } from "./ImageLightbox";
import { useVoice } from "@/lib/client/useVoice";
import { useSdkCommands } from "@/lib/client/useSdkCommands";
import { commandNeedsSudo, sendBash } from "@/lib/client/sendBash";
import { readBridgeOnClient } from "@/lib/client/useElectron";
import { resolveDroppedPath } from "@/lib/client/file-paths";
import { bashModeFileInsert } from "@/lib/shared/bash-mode-paths";
import type { AttachedImage, SendResult } from "@/lib/client/types";
import {
  BULLET_GLYPH,
  bulletsToMarkdown,
  computeListContinuation,
  isListLine,
} from "@/lib/shared/markdown-list";
import {
  invisibleStripNeedsReview,
  rebaseRangesThroughStrip,
  stripInvisibleUnicode,
} from "@/lib/shared/invisible-unicode";
import { isMcpPromptHead, slashTokenBeforeCaret } from "@/lib/shared/slash-commands";
import { outgoingPromptText } from "@/lib/shared/outgoing-prompt-text";
import { micToggleAction } from "@/lib/shared/voice-stop-notice";
import {
  applySlashArg,
  slashArgNeedsModels,
  slashArgOptions,
  slashArgTokenBeforeCaret,
  type SlashArgToken,
} from "@/lib/shared/slash-args";
import { useSessionModelCatalog } from "@/lib/client/use-session-model-catalog";
import { useMaxEffortLevel } from "@/lib/client/useMaxEffortLevel";
import {
  heldVoiceSendStep,
  voiceSendAction,
  VOICE_SEND_TAIL_TIMEOUT_MS,
  type PendingVoiceSend,
} from "@/lib/client/voice-send-tail";
import {
  appendToDraft,
  canRestoreClearedDraft,
  ordinalFloorAfterRestore,
  resolveInjectionMerge,
  shouldStashClearedDraft,
  stashClearedDraft,
  type ClearedDraft,
} from "@/lib/client/cleared-draft";
import { flushPendingDraft, type PendingDraft } from "@/lib/client/pending-draft";
import {
  mergeIntoDraft,
  placeFailedSend,
  sendFailedNotice as sendFailedCopy,
  sendOutcome,
} from "@/lib/client/send-outcome";
import {
  IDLE_HISTORY_CURSOR,
  isHistoryRecallKey,
  stepPromptHistory,
  type HistoryCursor,
  type PromptHistoryEntry,
} from "@/lib/shared/prompt-history";
import {
  applyEditToRanges,
  diffEdit,
  inlinePastesInText,
  isLargePaste,
  pastedSpans,
  type PasteRange,
} from "@/lib/shared/large-paste";
import { describeOversizedImages } from "@/lib/client/image-intake";
import { isLetterKey } from "@/lib/client/key-match";
import { isHeldRepeat } from "@/lib/client/composer-keys";
import { useChatPaneActiveRef } from "@/lib/client/chat-pane";
import { useRefocusAfterPromptCards } from "@/lib/client/focus-return";

type Props = {
  pending: boolean;
  ready: boolean;
  slashCommands: string[];
  skills: string[];
  cwd: string | null;
  /**
   * Identifies the current chat. Drives the per-session draft store: when this
   * changes we fetch the saved draft for the new session (so switching tabs
   * doesn't carry the textarea over) and persist edits keyed to the same id.
   * `null` while a fresh session is being created — the composer behaves as
   * a transient ephemeral input until the id resolves.
   */
  sessionId: string | null;
  /**
   * Per-session prompt-bar accent set via `/color`, as a resolved CSS color
   * (hex), or `null` to use the theme default. Recolors the composer border
   * only (idle + focus) so each tab can be told apart at a glance.
   */
  promptColor?: string | null;
  /**
   * Hand the composed message to the parent. May report delivery (CC 2.1.299
   * parity): return / resolve `false` — or a `SendResult` with `ok: false`,
   * whose `error` picks the hint's wording — when the message never reached
   * the server, and the composer puts the text + images back in the box with
   * an inline hint. `undefined` / `true` / `{ ok: true }` (and plain `void`
   * callers) mean it was consumed — the composer stays cleared, the
   * historical behaviour.
   */
  onSend: (
    text: string,
    images?: AttachedImage[],
    inlinePastes?: string[],
  ) => void | boolean | SendResult | Promise<boolean | void | SendResult>;
  onInterrupt: () => void;
  /**
   * Set by the parent to inject text into the input (e.g. when the user lifts
   * a queued message back into the prompt). Bumping this token applies the
   * value once. May also carry images that were attached to the queued message.
   *
   * `mode` defaults to `"replace"` — the historical behaviour. `"append"`
   * concatenates the injected text onto whatever the user currently has in
   * the textarea (joined with a space when non-empty), used by the Electron
   * right-click "Append Selection to Current Chat" path so a series of
   * right-clicks can stitch quotes into one prompt.
   */
  draftInjection?: {
    token: number;
    text: string;
    images?: AttachedImage[];
    mode?: "replace" | "append";
    /**
     * CC 2.1.300 — the text is a prompt the user already wrote (Edit & retry
     * on a refused message, a lifted queued message), not a prefill to keep
     * composing. The slash / @-file / :emoji menus stay closed over it until
     * the user edits, so Enter sends it as written instead of picking the
     * highlighted menu item. Replace mode only.
     */
    recalled?: boolean;
    /**
     * CC 2.1.334 parity — "[VSCode] Fixed 'Edit prompt and retry' on a
     * paused response replacing the text in the message box." A replace
     * injection flagged `keepDraft` (Edit & retry on a refusal pill) keeps a
     * non-empty draft — text and images — and appends the recalled text
     * below it instead of overwriting it. An empty composer is filled as
     * before. See `resolveInjectionMerge`.
     */
    keepDraft?: boolean;
  };
  /**
   * Previously sent user prompts for the current session, oldest → newest.
   * Drives shell-style history recall: Cmd/Ctrl+↑ walks back through these,
   * Cmd/Ctrl+↓ walks forward and finally restores the in-progress draft.
   * CC 2.1.348 — each entry carries the images it was sent with.
   */
  promptHistory?: PromptHistoryEntry<AttachedImage>[];
  /** When true, Send is force-disabled (e.g. session spending cap reached). */
  sendDisabled?: boolean;
  /**
   * Suppress the slash-command picker entirely. Used when the composer is
   * reused outside the chat (e.g. the goal input), where `/` should be plain
   * text rather than a command trigger.
   */
  disableSlash?: boolean;
  /**
   * Whether `:shortcode:` emoji autocomplete is active in this composer.
   * Mirrors the `emojiCompletionEnabled` setting (Claude Code 2.1.217
   * parity): on by default, gates both the suggestion picker and the
   * auto-replace-on-closing-colon behavior. Threaded down from
   * `useEmojiCompletionEnabled` by the parent, same shape as
   * `useDisableAutoMode`.
   */
  emojiCompletionEnabled?: boolean;
  /**
   * Whether the textarea underlines misspelled words as you type. Mirrors
   * the `spellcheck` setting (Claude Code 2.1.235 parity): on by default,
   * matching the browser's native behavior. Threaded down from
   * `useSpellcheckEnabled` by the parent, same shape as
   * `emojiCompletionEnabled`.
   */
  spellcheckEnabled?: boolean;
  /** Override the textarea placeholder (defaults to the chat-composer copy). */
  placeholder?: string;
  /**
   * Prefix for the component's `data-testid`s (default "prompt", yielding
   * "prompt-input", "prompt-send", …). Override when more than one composer is
   * mounted at once (e.g. the goal input) so each instance is addressable.
   */
  testIdPrefix?: string;
  /**
   * Number of messages currently queued for the next turn (drives a footer
   * nudge while `pending` so the user is reminded the visible queue panel is
   * editable — Claudius's parity to the TUI's "Press up to edit queued
   * messages" hint, pointed at the queue panel instead of a keybinding).
   */
  queuedCount?: number;
  /**
   * Flush the first queued message immediately instead of waiting for the
   * current turn to finish. When provided and at least one message is queued,
   * the queue hint exposes a "send now" affordance. Optional — the goal-banner
   * reuse of PromptInput leaves it off.
   */
  onSendQueuedNow?: () => void;
  /**
   * Ctrl+Enter send-now key (Claude Code parity, 2.1.275 / 2.1.281): flush
   * every queued message at once into the in-flight turn, regardless of
   * how many are staged. Bound in `onKeyDown` below. Optional — the
   * goal-banner reuse of PromptInput leaves it off, same as `onSendQueuedNow`.
   */
  onSendAllQueuedNow?: () => void;
  /**
   * When true, drag-and-drop is captured across the entire ancestor
   * `[data-pane-name="chat-area"]` container (not just the composer's input
   * row), and a portal'd overlay highlights the whole chat as a drop target
   * while a file drag is in progress. Opt-in because PromptInput is also
   * reused inside the goal banner — only the main chat composer wants the
   * wider drop zone; otherwise both instances would race for the same drop.
   */
  wideDropTarget?: boolean;
  /**
   * Fired with a short human-readable message when the composer intercepts
   * something worth a passive notice — currently only the invisible-Unicode
   * prompt-injection guard (Claude Code 2.1.277 parity). Optional: the
   * goal-banner reuse of PromptInput leaves it off and the guard still
   * holds the send, it just has no surface to announce why.
   */
  onNotice?: (message: string) => void;
  /**
   * CC 2.1.335 — the session's current model, so the `/effort` argument menu
   * offers the levels that model supports. Optional: without it the menu
   * offers the standard tiers.
   */
  currentModel?: string | null;
  /**
   * CC 2.1.335 — the session's current effort pick, advisor model and prompt
   * colour, checked in the `/effort`, `/advisor` and `/color` argument menus.
   * Omitted (undefined) → nothing is checked; null → the "none" row
   * (`off` advisor, `default` colour).
   */
  currentEffort?: string | null;
  currentAdvisor?: string | null;
  currentColor?: string | null;
  /**
   * U22l3 — whether a prompt card (permission, ask, plan, elicitation) is
   * pending in front of this composer. When the last one closes and the
   * focus is left on `body`, the box takes it back (see
   * `useRefocusAfterPromptCards`). Omitted (the goal banner's composer):
   * never true, so it never moves the focus.
   */
  promptCardOpen?: boolean;
};

const MAX_IMAGE_BYTES = 20 * 1024 * 1024; // 20MB

const TOKEN_RE = /\[Image #(\d+)\]/g;

/** Pull every ordinal currently referenced in the text. */
function extractOrdinals(text: string): Set<number> {
  const out = new Set<number>();
  for (const m of text.matchAll(TOKEN_RE)) out.add(Number(m[1]));
  return out;
}

/** Remove `[Image #N]` and one neighbouring space (trailing preferred). */
function stripImageToken(text: string, ordinal: number): string {
  const re = new RegExp(`\\[Image #${ordinal}\\]\\s?`, "g");
  const stripped = text.replace(re, "");
  return stripped === text ? text.replace(new RegExp(`\\s?\\[Image #${ordinal}\\]`, "g"), "") : stripped;
}

// Markdown list helpers — see `lib/shared/markdown-list.ts`. Kept in shared
// so the vitest suite under `tests/unit/` can exercise them in a node-only
// environment without instantiating React.

/**
 * Composer keyword hints — Claudius's take on Claude Code's "Dynamic workflow
 * requested for this turn · meta+w to ignore". When the draft contains a
 * trigger word, we surface a dismissible hint in the composer footer pointing
 * at the related feature. Dismissal is by click (a browser can't intercept
 * ⌘W — it closes the tab) and resets once the draft is cleared/sent. Add a
 * row here to teach the composer a new keyword.
 *
 * `ignoredLabel` opts a hint into the TUI's two-state pill: after `· ignore`
 * the row stays put with this label and a `· undo` affordance, matching
 * Claude Code's `workflow-keyword-ignored` → "Workflow keyword ignored for
 * this prompt" restore flow. Hints without it just vanish on dismiss.
 */
const KEYWORD_HINTS: { id: string; pattern: RegExp; label: string; ignoredLabel?: string }[] = [
  {
    id: "workflow",
    pattern: /\bworkflows?\b/i,
    label: "Dynamic workflow requested for this turn",
    ignoredLabel: "Workflow keyword ignored for this prompt",
  },
  {
    id: "goal",
    pattern: /\bgoals?\b/i,
    label: "Goal mentioned — set it as the session objective with /goal",
  },
  // The `ultraplan` prose hint was dropped when Claude Code removed the
  // ultraplan feature upstream (2.1.222): the bundled SDK no longer registers
  // the skill, so pointing users at `/ultraplan` would launch nothing.
];

export function PromptInput({
  pending,
  ready,
  slashCommands,
  skills,
  cwd,
  sessionId,
  promptColor = null,
  onSend,
  onInterrupt,
  draftInjection,
  promptHistory,
  sendDisabled = false,
  disableSlash = false,
  emojiCompletionEnabled = true,
  spellcheckEnabled = true,
  placeholder,
  testIdPrefix = "prompt",
  queuedCount = 0,
  onSendQueuedNow,
  onSendAllQueuedNow,
  wideDropTarget = false,
  onNotice,
  currentModel = null,
  currentEffort,
  currentAdvisor,
  currentColor,
  promptCardOpen = false,
}: Props) {
  const [value, setValue] = useState("");
  // Keyword hints (see KEYWORD_HINTS) the user has dismissed for the current
  // draft. Reset on send (below) so the next draft starts fresh.
  const [dismissedHints, setDismissedHints] = useState<Set<string>>(() => new Set());
  // Rich SDK command metadata (descriptions + arg hints) for the slash picker.
  // Falls back to the curated registry + init names when unavailable, so the
  // picker works even before/without this fetch.
  const sdkRichCommands = useSdkCommands(sessionId);
  // Picker visibility + active @-mention token live alongside `value`.
  // Updated imperatively from event handlers via `refreshPickerState`
  // below; we used to derive them in a `useEffect([value])` but that
  // tripped react-hooks/set-state-in-effect, and pure-render derivation
  // would have to read `taRef.current?.selectionStart` during render
  // (allowed but flagged by react-hooks/refs). The "update at the same
  // site that changes value" model is unambiguous and stays in sync with
  // the DOM caret on every write path.
  const [pickerOpen, setPickerOpen] = useState(false);
  /**
   * CC 2.1.265 — the active slash token (leading `/` stripped) when a command
   * is typed mid-prompt, not just when the whole input is one `/word`. Same
   * caret-token model as {@link atQuery}; null when no slash token is under the
   * caret. The picker filters on this, and selecting splices it in place.
   */
  const [slashQuery, setSlashQuery] = useState<string | null>(null);
  /**
   * CC 2.1.265 — true when the slash token is at the start of the input (the
   * composer is "in command mode"), vs a `/word` typed mid-prompt. Gates
   * Enter-to-select: leading → Enter runs the command; mid-prompt → Enter
   * submits the message and the picker is just an advisory list (Tab/click).
   */
  const [slashAtStart, setSlashAtStart] = useState(false);
  const [atQuery, setAtQuery] = useState<string | null>(null);
  /**
   * CC 2.1.347 — where the `@` / `/` token the open menu was opened for
   * starts (its sigil's index), so a caret move only carries the menu along
   * within that token. See `followCaretToken`.
   */
  const atTokenStartRef = useRef<number | null>(null);
  const slashTokenStartRef = useRef<number | null>(null);
  /**
   * CC 2.1.331 — the `@` token the file menu last reported as having no rows
   * (null: it has rows, or is still searching). See `atTokenBlocksEnter`.
   */
  const [atNoRowsFor, setAtNoRowsFor] = useState<string | null>(null);
  /** Active `:shortcode` token (leading `:` stripped), or null. Same update-site model as atQuery above. */
  const [emojiQuery, setEmojiQuery] = useState<string | null>(null);
  /**
   * CC 2.1.335 — the argument of `/model`, `/effort`, `/advisor` or `/color`
   * under the caret (the argument menu's token), or null. Same update-site
   * model as the queries above; Escape and a pick set it null until the next
   * edit recomputes it.
   */
  const [slashArg, setSlashArg] = useState<SlashArgToken | null>(null);
  const modelCatalog = useSessionModelCatalog(
    sessionId,
    slashArg != null && slashArgNeedsModels(slashArg.command),
  );
  // CC 2.1.267 — `/effort` hides tiers above the `maxEffortLevel` cap, like
  // the ModelPicker's effort row.
  const maxEffortLevel = useMaxEffortLevel(cwd);
  const slashArgOpts = slashArg
    ? slashArgOptions(slashArg.command, slashArg.partial, {
        models: modelCatalog,
        currentModel,
        maxEffortLevel,
        currentEffort,
        currentAdvisor,
        currentColor,
      })
    : [];
  // Hydration marker — `mounted` reads true on the client, false during SSR
  // (or the very first paint). Sourced from `useSyncExternalStore` rather
  // than a `useEffect(setMounted(true))` so we don't trip the
  // react-hooks/set-state-in-effect rule. The subscribe is a no-op because
  // the value never changes after hydration; `getServerSnapshot` returns
  // false so the SSR markup matches the pre-hydration client paint.
  const mounted = useSyncExternalStore(
    () => () => {},
    () => true,
    () => false,
  );
  const [images, setImages] = useState<AttachedImage[]>([]);
  const [dragOver, setDragOver] = useState(false);
  /** When set, opens the lightbox over the composer for click-to-zoom. */
  const [lightbox, setLightbox] = useState<AttachedImage | null>(null);
  // `!`-mode bash (Claude Code parity). When the textarea starts with `!`,
  // Enter routes to /api/sessions/:id/bash instead of the model. The sudo
  // prompt opens a one-shot password modal when the command starts with
  // `sudo` — the password is never persisted (no draft save, no log) and
  // is dropped from memory the moment the request resolves. `bashRunning`
  // disables the textarea while a `!` request is in flight so a second
  // Enter doesn't fire a stale command.
  const [sudoPrompt, setSudoPrompt] = useState<{ command: string } | null>(null);
  const [bashRunning, setBashRunning] = useState(false);
  /**
   * Transient footer notice (Claude Code 2.1.280 [VSCode] parity): shown for
   * a few seconds after invisible Unicode formatting/tag characters were
   * stripped from a paste, or from the text right before it's sent. `null`
   * when there's nothing to report — the footer falls back to the existing
   * hint/queue row (see the render ternary below).
   */
  const [invisibleNotice, setInvisibleNotice] = useState<string | null>(null);
  /**
   * CC 2.1.299 parity — footer hint shown after an undelivered message was
   * put back in the box (see `restoreUndelivered`). Sticky until the next
   * edit or send, so it can't vanish before the user notices why their
   * message is still there. Pinned to the session it was raised in and only
   * rendered there — PromptInput stays mounted across tab switches, and the
   * hint must not claim another session's draft is "your message".
   */
  const [sendFailed, setSendFailed] = useState<{ sessionId: string | null; text: string } | null>(null);
  const sendFailedNotice = sendFailed && sendFailed.sessionId === sessionId ? sendFailed.text : null;
  const invisibleNoticeTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const taRef = useRef<HTMLTextAreaElement>(null);
  // Split view: whether this composer's pane is the one the user is working
  // in. Read live by the auto-focus effects below so only that pane grabs
  // the caret.
  const paneActiveRef = useChatPaneActiveRef();
  /** Per-prompt monotonic counter — increments on each insert, never decrements. */
  const ordinalCounterRef = useRef(0);
  /** True while IME composition is active — diff-based deletion is suppressed. */
  const composingRef = useRef(false);

  // ── Shell-style prompt history recall (Cmd/Ctrl + ↑/↓) ───────────────────
  // `histRef` is the cursor into `promptHistory` (`idx` null = editing the
  // live draft, not browsing), the draft stashed when browsing began (so
  // Cmd/Ctrl+↓ past the newest entry restores it) and the user's edits to
  // recalled entries — see `stepPromptHistory`. Kept in a ref rather than
  // state because every move already drives a `setValue`, so the cursor never
  // needs to trigger its own render — and a ref sidesteps the
  // set-state-in-effect rule when we reset on session change below.
  const histRef = useRef<HistoryCursor>(IDLE_HISTORY_CURSOR);
  // CC 2.1.348 — the draft's images, stashed alongside `histRef.current.stash`
  // when browsing begins: a recalled entry now brings its own images, so the
  // draft's have to wait somewhere for Cmd/Ctrl+↓ to put them back.
  const histImagesStashRef = useRef<AttachedImage[]>([]);
  // The history entry text last put in the box by Cmd/Ctrl+↑/↓, or null. While
  // the box still shows exactly that (unedited), the draft save persists the
  // stashed draft instead; once the user edits the recalled prompt, the edit
  // is what they're working on and is saved as-is (CC 2.1.348).
  const histShownRef = useRef<string | null>(null);
  // CC 2.1.288 — the draft (text + pasted images) that Ctrl+C / double-Esc last
  // wiped, so a plain ↑ on the empty composer can restore it. Null when nothing
  // is stashed (a fresh session, or already restored). CC 2.1.326 — paste
  // ranges ride along so ↑ keeps a restored paste marked as pasted.
  const clearedDraftRef = useRef<ClearedDraft<AttachedImage> | null>(null);
  // CC 2.1.299 — an undelivered message parked for ↑ because the user had
  // already started a new one (see `restoreUndelivered`). Its own slot, not
  // `clearedDraftRef`: following the hint ("press ↑ in an empty box") often
  // means Ctrl+C / double-Esc first, and that clear would overwrite the
  // cleared-draft slot with the new text, losing the failed message. Pinned
  // to its session and kept across tab switches, like the hint itself.
  const failedSendRef = useRef<{
    sessionId: string | null;
    text: string;
    images: AttachedImage[];
    pasteRanges: PasteRange[];
  } | null>(null);
  // CC 2.1.280 — where each large paste sits in the composer, sent as the
  // SDK's `inline_pastes` so the model can tell pasted spans from typed text.
  // Ranges, not strings (CC 2.1.292): a paste dropped inside an earlier one
  // splits it, and string matching then sent the earlier paste as typed
  // text. Kept current by the layout effect below; reset on send and clear.
  const pasteRangesRef = useRef<PasteRange[]>([]);
  // The large paste onPaste just saw (and the selection it replaces), placed
  // once the text change lands.
  const pendingPasteRef = useRef<{ text: string; start: number; end: number } | null>(null);
  const prevValueRef = useRef(value);
  useLayoutEffect(() => {
    const prev = prevValueRef.current;
    prevValueRef.current = value;
    if (prev === value) return;
    const pending = pendingPasteRef.current;
    pendingPasteRef.current = null;
    // The paste's own edit is known exactly. Anything else is diffed, with
    // the caret settling which repeat a typed or deleted character was.
    const exact =
      pending != null &&
      value === prev.slice(0, pending.start) + pending.text + prev.slice(pending.end);
    const edit = exact
      ? { at: pending.start, removed: pending.end - pending.start, inserted: pending.text.length }
      : diffEdit(prev, value, taRef.current?.selectionStart ?? undefined);
    const ranges = applyEditToRanges(pasteRangesRef.current, edit);
    const start = exact ? pending.start : pending ? value.indexOf(pending.text) : -1;
    if (pending && start !== -1) ranges.push({ start, end: start + pending.text.length });
    pasteRangesRef.current = ranges;
  }, [value]);
  // Tracks the timestamp of the last Escape keydown for double-press detection.
  const lastEscapeRef = useRef<number>(0);

  // ── User-resizable composer ─────────────────────────────────────────
  // Default cap (px) when the user hasn't dragged the handle. Matches the
  // historical autosize bound — prompts longer than this scroll inside
  // the textarea.
  const DEFAULT_MAX_PX = 320;
  // Floor matches the autosize-empty height of the textarea (~one line
  // + a sliver of padding). Lower than this and the resize feels fenced
  // in; this also lets a drag-all-the-way-down land on the original
  // single-line size.
  const MIN_MAX_PX = 28;
  // Dragging below this threshold on release clears the override and
  // returns the composer to content-driven autosize. Gives the user a
  // discoverable "drag to reset" gesture in addition to double-click.
  const RESET_THRESHOLD_PX = 36;
  // Max-of-max — keep some chat visible above the composer.
  const HARD_CAP_VH = 0.7;
  const STORAGE_KEY = "claudius.prompt.maxHeight";
  // Lazy init from localStorage — one-shot read on first render. The
  // preference doesn't change cross-tab in this UI (each tab owns its
  // composer height), so we don't need useSyncExternalStore. SSR returns
  // null and the post-mount re-pin effect below applies the value once
  // the textarea ref attaches.
  const [userMaxPx, setUserMaxPx] = useState<number | null>(() => {
    if (typeof window === "undefined") return null;
    try {
      const raw = window.localStorage.getItem(STORAGE_KEY);
      if (raw == null) return null;
      const n = Number(raw);
      if (Number.isFinite(n) && n >= MIN_MAX_PX) return n;
    } catch {
      // ignore — quota / privacy mode
    }
    return null;
  });
  // Mirror to a ref so autosize's plain function can read the latest value
  // without re-binding through deps.
  const userMaxPxRef = useRef<number | null>(null);
  userMaxPxRef.current = userMaxPx;

  // Re-pin the textarea height whenever the user-set override changes —
  // covers both hydration (mount → localStorage value applied) and the
  // double-click reset (override cleared → fall back to autosize).
  useEffect(() => {
    const ta = taRef.current;
    if (!ta) return;
    if (userMaxPx != null) {
      ta.style.height = userMaxPx + "px";
    } else {
      // Reset to content-driven sizing.
      ta.style.height = "auto";
      ta.style.height = Math.min(ta.scrollHeight, DEFAULT_MAX_PX) + "px";
    }
  }, [userMaxPx]);

  const inputDisabled = mounted && !ready;

  // ── Auto-focus on session switch / become-ready ─────────────────────────
  // The composer should be hot the moment the user opens a new session or
  // jumps to another tab — no need to click into the textarea before typing.
  // We refuse to steal focus when the user is already in another text field
  // (search palette, title rename, modal, etc.) so a background SSE-driven
  // session change can't yank the caret mid-edit.
  useEffect(() => {
    if (!ready) return;
    if (!sessionId) return;
    // Split view: only the pane the user is working in may take the caret —
    // the other pane's session binding / becoming ready must not yank it.
    if (!paneActiveRef.current) return;
    const inOtherEditor = () => {
      const ae = document.activeElement as HTMLElement | null;
      return Boolean(
        ae &&
          ae !== document.body &&
          ae !== taRef.current &&
          (ae.tagName === "INPUT" || ae.tagName === "TEXTAREA" || ae.isContentEditable),
      );
    };
    if (inOtherEditor()) return;
    const handle = requestAnimationFrame(() => {
      // A permission prompt may have mounted (and claimed its own explicit
      // focus — SDK 0.3.268 `defaultToNo` autofocuses its decline button)
      // in the frame between scheduling this rAF and it firing. `activeElement`
      // is a plain `<button>`, not INPUT/TEXTAREA/contentEditable, so the
      // `inOtherEditor` check above wouldn't have caught it — recheck for the
      // modal itself right before actually moving focus.
      // Scoped to this chat pane in split view: the other pane's prompt is
      // that pane's business.
      const modalScope = taRef.current?.closest("[data-chat-pane]") ?? document;
      if (modalScope.querySelector("[data-permission-modal]")) return;
      if (!paneActiveRef.current) return;
      // Likewise an editor (e.g. the session-title rename input, which
      // commits and closes on blur) may have opened during that frame —
      // stealing focus from it would close it straight away.
      if (inOtherEditor()) return;
      taRef.current?.focus();
    });
    return () => cancelAnimationFrame(handle);
  }, [sessionId, ready, paneActiveRef]);

  // ── U22l3: back to the box when the last prompt card closes ─────────────
  // A card answered with the mouse leaves the focus on `body` (its pressed
  // button unmounted with it), so the next prompt would need a click in the
  // box. Only from nowhere: a focus that went to another control stays.
  useRefocusAfterPromptCards(promptCardOpen, taRef, paneActiveRef);

  // ── Electron: re-focus the composer when the window regains focus ───────
  // After the user Cmd-Tabs back into Claudius we want the caret already
  // sitting in the chat input so they can start typing — no extra click.
  // The web build doesn't do this (a browser tab regaining focus shouldn't
  // yank focus into a textarea unprompted), so the listener is gated on the
  // Electron preload bridge.
  //
  // Race note: Chromium restores focus to the previously-focused element
  // around the same time `window.focus` fires, and the ordering between
  // those two isn't guaranteed. We defer the "are we in another editor"
  // check into the rAF so it reads the *settled* activeElement — otherwise
  // a transient body-focused snapshot at handler time would let us steal
  // focus from e.g. an open search palette or the goal composer.
  useEffect(() => {
    if (typeof window === "undefined") return;
    if (!readBridgeOnClient()) return;
    let handle: number | null = null;
    const onWindowFocus = () => {
      if (handle != null) cancelAnimationFrame(handle);
      handle = requestAnimationFrame(() => {
        handle = null;
        if (!taRef.current) return;
        // Split view: the window regaining focus returns the caret to the
        // pane the user was in, not to whichever composer registered last.
        if (!paneActiveRef.current) return;
        const ae = document.activeElement as HTMLElement | null;
        const inOtherEditor =
          ae &&
          ae !== document.body &&
          ae !== taRef.current &&
          (ae.tagName === "INPUT" ||
            ae.tagName === "TEXTAREA" ||
            ae.isContentEditable);
        if (inOtherEditor) return;
        taRef.current.focus();
      });
    };
    window.addEventListener("focus", onWindowFocus);
    return () => {
      window.removeEventListener("focus", onWindowFocus);
      if (handle != null) cancelAnimationFrame(handle);
    };
  }, [paneActiveRef]);

  // Apply each fresh injection token exactly once. Uses the React 19
  // "store previous prop" pattern: when the incoming token differs from
  // the one we last applied, we update state during render (before the
  // commit) — keeping these `setValue`/`setImages` calls out of a
  // useEffect body to satisfy react-hooks/set-state-in-effect. Focus +
  // autosize are DOM side-effects that need the commit to finish first,
  // so they stay in an effect keyed by the same token.
  // https://react.dev/reference/react/useState#storing-information-from-previous-renders
  const [appliedInjectionToken, setAppliedInjectionToken] = useState<number>(-1);
  if (draftInjection && draftInjection.token !== appliedInjectionToken) {
    setAppliedInjectionToken(draftInjection.token);
    // Append mode joins onto the existing textarea (with a separator newline
    // when both sides are non-empty) instead of replacing. Used by the
    // Electron right-click "Append Selection to Current Chat" path so a
    // chain of right-clicks accumulates context into one prompt. The
    // existing image-attachment fields stay replace-only — appending images
    // would require ordinal reconciliation we don't need yet.
    //
    // CC 2.1.334 parity — "[VSCode] Fixed 'Edit prompt and retry' on a paused
    // response replacing the text in the message box." A `keepDraft` replace
    // (Edit & retry) that lands on a non-empty draft takes this same append
    // path, so the draft stays put — nothing is overwritten, so nothing is
    // stashed for ↑. When the draft already is the recalled text it's left
    // as-is ("keep") rather than duplicated.
    const merge = resolveInjectionMerge(draftInjection, value, images.length);
    if (merge === "keep") {
      if (draftInjection.recalled) closePickers();
    } else if (merge === "append") {
      const next = appendToDraft(value, draftInjection.text);
      setValue(next);
      // A recalled prompt opens no menu over it (CC 2.1.300) — even when it
      // was appended after a draft.
      if (draftInjection.recalled) closePickers();
      else refreshPickerState(next, next.length);
      // Append doesn't touch images/ordinals — the existing attachments
      // belong to the user's in-progress prompt and stay as-is. The
      // per-session draft GET that fires on sessionId change can't
      // clobber this because append is only triggered while the user is
      // ON the same session — sessionId hasn't changed, so that effect
      // doesn't refire.
    } else {
      // CC 2.1.295 parity — a replace-mode injection (e.g. lifting a queued
      // message via QueueIndicator Edit) would otherwise silently discard the
      // draft it overwrites. Stash it in the cleared-draft slot so a plain ↑
      // on the emptied composer brings it back, text + images.
      // CC 2.1.348 — mid Cmd/Ctrl+↑ browse, the user's own draft is the
      // history stash (the box shows an old prompt): stash that, and end the
      // browse so the injected text isn't treated as a recalled entry.
      const browsing = histRef.current.idx !== null && histShownRef.current === value;
      const ownText = browsing ? histRef.current.stash : value;
      const ownImages = browsing ? histImagesStashRef.current : images;
      if (
        shouldStashClearedDraft(ownText, ownImages.length) &&
        ownText !== draftInjection.text
      ) {
        clearedDraftRef.current = stashClearedDraft(ownText, ownImages, browsing ? [] : pasteRangesRef.current);
      }
      histRef.current = IDLE_HISTORY_CURSOR;
      histImagesStashRef.current = [];
      histShownRef.current = null;
      setValue(draftInjection.text);
      if (draftInjection.recalled) closePickers();
      else refreshPickerState(draftInjection.text, draftInjection.text.length);
      if (draftInjection.images && draftInjection.images.length > 0) {
        setImages(draftInjection.images);
        // Bump the ordinal counter past anything the prior queue used so a new
        // attach starts a fresh `#N` rather than colliding with a restored one.
        const maxOrd = draftInjection.images.reduce(
          (m, im) => Math.max(m, im.ordinal),
          0,
        );
        ordinalCounterRef.current = Math.max(ordinalCounterRef.current, maxOrd);
      } else {
        setImages([]);
      }
    }
  }
  useEffect(() => {
    if (appliedInjectionToken < 0) return;
    const handle = requestAnimationFrame(() => {
      taRef.current?.focus();
      autosize();
    });
    return () => cancelAnimationFrame(handle);
  }, [appliedInjectionToken]);

  // ── Per-session draft persistence ──────────────────────────────────────
  // Each session has its own composer draft — switching tabs should NOT
  // carry the textarea over. We seed on sessionId-change from the server
  // and debounce-save on every edit. Submit clears the row.
  //
  // Race notes (these will bite if removed):
  //   1. If the user types into the new session before the GET resolves,
  //      the seed must NOT clobber their input. `userTypedRef` guards this.
  //   2. A debounced save still pending when the user switches sessions (or
  //      the composer unmounts) must land on the *previous* sessionId —
  //      `pendingDraftRef` carries the session id it was recorded for, and
  //      the session-change cleanup flushes it immediately rather than
  //      letting the cancelled timer drop it (CC 2.1.299 parity).
  //   3. `draftInjection` (lifted queued message) wins over the stored
  //      draft if both fire on the same render — the injection effect
  //      runs after this one in render order and overwrites.
  const userTypedRef = useRef(false);
  const seededForSessionRef = useRef<string | null>(null);
  // CC 2.1.348 parity — "[VSCode] Fixed an unsent prompt … sometimes being
  // lost when VS Code is closed and reopened". Text typed before the seed GET
  // resolved was never saved: the save effect bailed on the seed guard, and
  // the seed's typed-guard return changed no state, so nothing re-ran it until
  // the next keystroke — closing the tab lost a quickly typed prompt. Bumped
  // when the seed lands after the user typed, to re-arm the save.
  const [seedTick, setSeedTick] = useState(0);
  // The newest edit the debounced save hasn't written yet (see race note 2).
  const pendingDraftRef = useRef<PendingDraft | null>(null);
  // Live composer state for async continuations (a failed send resolves
  // after the closure that started it has gone stale). Synced post-commit.
  const liveRef = useRef<{ sessionId: string | null; value: string; imageCount: number }>({
    sessionId,
    value,
    imageCount: images.length,
  });
  useEffect(() => {
    liveRef.current = { sessionId, value, imageCount: images.length };
  });
  // Tracks the last sessionId this render-time block has already reacted
  // to. This is DELIBERATELY separate from `seededForSessionRef` (which
  // marks *seed-fetch completion* and can legitimately stay behind
  // `sessionId` for a while — the GET can take well over a second under
  // load). Reusing `seededForSessionRef` for both "did the session change"
  // and "has this session's seed landed" meant the reset below re-ran on
  // *every* render while the seed fetch was still in flight (not just the
  // one render where sessionId actually changed), repeatedly stomping
  // `userTypedRef` back to false. When the slow seed fetch finally
  // resolved, it read that just-reset `false` and clobbered whatever the
  // user had already typed — see prompt-color.spec.ts, which typed
  // "/color red" and observed only the tail of it (e.g. "or red") land in
  // the sent message once the draft seed raced ahead of a real re-render.
  const lastSeenSessionIdRef = useRef<string | null>(null);
  // Reset the "typed" flag whenever the session id changes so the next seed
  // can land. We do this in render (cheap, idempotent) rather than in an
  // effect to avoid a frame of "stale typed=true" against the new session.
  if (lastSeenSessionIdRef.current !== sessionId) {
    lastSeenSessionIdRef.current = sessionId;
    userTypedRef.current = false;
    // Switching sessions means a different history — abandon any in-progress
    // recall so the next Cmd/Ctrl+↑ starts fresh from the new session's tail.
    histRef.current = IDLE_HISTORY_CURSOR;
    histImagesStashRef.current = [];
    histShownRef.current = null;
    // A cleared/replaced draft stashed for ↑-restore belongs to the old
    // session's composer — don't let it surface in this session's tab.
    clearedDraftRef.current = null;
  }
  // Guard: if a draft injection was applied but the first seed fetch hasn't
  // resolved yet (seededForSessionRef is null), treat the composer as
  // "user-typed" so the async seed doesn't clear the injected text. This
  // fixes the ?prefill=1 flow where the injection fires (T3, sessionId=null),
  // the session is then created and bound (T5), the session-reset above runs
  // and resets userTypedRef to false, and the empty-draft seed fetch (T6)
  // would otherwise clobber the injection. Only triggers for the first session
  // per page mount (seededForSessionRef turns non-null once any session seeds).
  if (seededForSessionRef.current === null && appliedInjectionToken >= 0) {
    userTypedRef.current = true;
  }

  useEffect(() => {
    if (!sessionId) return;
    // Capture the id this load is *for* so a late response that arrives
    // after the user has switched away gets dropped on the floor.
    const seedingFor = sessionId;
    let cancelled = false;
    fetch(`/api/sessions/${seedingFor}/prompt-draft`)
      .then((r) => (r.ok ? r.json() : null))
      .then((data: { text?: string; images?: AttachedImage[] } | null) => {
        if (cancelled) return;
        if (seedingFor !== sessionId) return;
        // Mark this session as "seeded" BEFORE the typed-guard returns —
        // otherwise typing-before-load permanently disables saves: the
        // save-effect's seededForSessionRef guard never opens, and every
        // subsequent keystroke aborts. Order matters here.
        seededForSessionRef.current = seedingFor;
        if (userTypedRef.current) {
          // User beat the fetch — don't clobber, but do save what they typed.
          setSeedTick((t) => t + 1);
          return;
        }
        const text = data?.text ?? "";
        const imgs = Array.isArray(data?.images) ? data!.images! : [];
        setValue(text);
        // Restored drafts can legally start with `/` (slash command) or end
        // with `@token` (in-progress mention) — keep the picker state in
        // sync so the user sees the same UI they had when they left.
        refreshPickerState(text, text.length);
        setImages(imgs);
        if (imgs.length > 0) {
          const maxOrd = imgs.reduce((m, im) => Math.max(m, im.ordinal), 0);
          ordinalCounterRef.current = Math.max(ordinalCounterRef.current, maxOrd);
        }
        requestAnimationFrame(() => autosize());
      })
      .catch(() => {
        // Mark the session as "seeded" even on failure so subsequent edits
        // start saving — falling back to an empty composer is fine, and
        // missing the seed shouldn't disable persistence for the session.
        if (!cancelled) {
          seededForSessionRef.current = seedingFor;
          if (userTypedRef.current) setSeedTick((t) => t + 1);
        }
      });
    return () => {
      cancelled = true;
    };
    // Deliberately keyed only to sessionId: this is a one-shot seed fetch
    // per session. `refreshPickerState` is recreated on every render — adding
    // it to deps would re-fire the seed (and clobber any in-flight typing)
    // on every keystroke, which is exactly the bug the seededForSessionRef
    // guard exists to prevent. The function reads only setState setters
    // (stable) and `disableSlash` (a prop that doesn't change mid-session in
    // practice), so the stale-closure risk is nil.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionId]);

  // Debounced save. Pinned to the sessionId in scope at fire-time so a
  // mid-flight save can't cross over after the user switches tabs.
  useEffect(() => {
    if (!sessionId) return;
    // Don't echo the just-seeded state back to the server — wait until the
    // user actually edits something.
    if (seededForSessionRef.current !== sessionId) return;
    if (!userTypedRef.current && value === "" && images.length === 0) return;
    const id = sessionId;
    // CC 2.1.348 parity — "Fixed a half-written prompt being lost when you
    // pressed ↑ and then opened a dialog". While Cmd/Ctrl+↑ is browsing, the
    // box shows an old prompt and the half-written draft lives only in the
    // history stash; saving `value` here overwrote the stored draft with the
    // recalled prompt, and a tab switch (which resets the cursor) or reload
    // lost the draft for good. Persist the stashed draft instead — but only
    // while the recalled prompt is untouched: once the user edits it (and
    // browsing survives edits since CC 2.1.332), the edit is their work.
    const browsing = histRef.current.idx !== null && histShownRef.current === value;
    const draft = browsing
      ? { text: histRef.current.stash, images: histImagesStashRef.current }
      : { text: value, images };
    // CC 2.1.299 parity — remember what this timer would have written, so a
    // session switch / unmount inside the 500ms window can flush it instead
    // of losing it. Recorded only past the guards above: on the switch
    // render `value` still holds the OLD session's text while `sessionId` is
    // already the new one, and the seed guard is what keeps the two apart.
    pendingDraftRef.current = { sessionId: id, ...draft };
    const t = setTimeout(() => {
      pendingDraftRef.current = null;
      fetch(`/api/sessions/${id}/prompt-draft`, {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(draft),
      }).catch(() => {
        // Persistence is best-effort — if the network is down the user
        // still has the in-memory textarea; we'll save again on the next
        // keystroke.
      });
    }, 500);
    return () => clearTimeout(t);
    // `seedTick` re-runs the save once a late seed lands (see above).
  }, [sessionId, value, images, seedTick]);

  // CC 2.1.299 parity — "[VSCode] Fixed an unsent prompt and its attachments
  // being lost when switching to another session and back". The debounce
  // cleanup above cancels the pending timer when `sessionId` changes, and the
  // next run bails on the seed guard, so the last <500ms of edits (typically
  // a just-pasted screenshot) never reached the server and the round-trip
  // GET restored a stale draft. Flush whatever is still pending to the
  // session it was recorded for — on switch, and on unmount. PromptInput
  // stays mounted across tab switches (ChatSurface swaps the `sessionId`
  // prop, it doesn't key the composer), so this cleanup is the switch hook.
  useEffect(() => {
    return () => {
      flushPendingDraft(pendingDraftRef, { unloading: false });
    };
  }, [sessionId]);
  // A tab close / reload inside the debounce window would drop the edit the
  // same way; pagehide is the last reliable moment, so the flush asks for
  // `keepalive` (when the body fits its 64KiB quota — see pending-draft.ts).
  useEffect(() => {
    const onPageHide = () => flushPendingDraft(pendingDraftRef, { unloading: true });
    window.addEventListener("pagehide", onPageHide);
    return () => window.removeEventListener("pagehide", onPageHide);
  }, []);

  const interimRef = useRef<string>("");
  const baseRef = useRef<string>("");
  const voice = useVoice((text, isFinal) => {
    // Dictation bypasses the textarea's onChange, so flag activity here too.
    userTypedRef.current = true;
    if (isFinal) {
      const next = (baseRef.current + " " + text).trimStart();
      baseRef.current = next;
      interimRef.current = "";
      setValue(next);
    } else {
      interimRef.current = text;
      setValue((baseRef.current ? baseRef.current + " " : "") + text);
    }
    requestAnimationFrame(() => autosize());
  });

  function toggleVoice() {
    // CC 2.1.347 — a click while the mic is still starting cancels outright
    // (nothing was captured yet, so no transcript to wait for).
    const action = micToggleAction(voice);
    if (action === "stop") return voice.stop();
    if (action === "cancel") return voice.stop({ discardTranscript: true });
    baseRef.current = value;
    interimRef.current = "";
    voice.start();
  }

  /**
   * CC 2.1.335 parity — "[VSCode] Fixed voice dictation dropping the last
   * words spoken just before you … pressed Send". A Send while dictating is
   * held here instead of leaving with a half-transcribed box: dictation is
   * stopped the keeping way (`stop()` flushes the tail audio and waits for
   * the upstream's final transcript), and the effect below sends once
   * `voice.listening` turns false — the final transcript is in `value` by that
   * render. If the upstream stalls, the timeout drops the tail
   * (`discardTranscript`), which ends dictation and sends what's in the box,
   * so Send never hangs. The held send is pinned to its session.
   */
  const heldVoiceSendRef = useRef<PendingVoiceSend | null>(null);
  const heldVoiceSendTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [voiceSendHeld, setVoiceSendHeld] = useState(false);
  const submitRef = useRef<() => void>(() => {});
  const { listening: voiceListening, stop: stopVoice } = voice;
  // Declared before the dispatch effect so it has this commit's `submit`.
  useEffect(() => {
    submitRef.current = () => submit();
  });

  function holdSendForDictation() {
    heldVoiceSendRef.current = { sessionId };
    setVoiceSendHeld(true);
    stopVoice();
    if (heldVoiceSendTimerRef.current != null) clearTimeout(heldVoiceSendTimerRef.current);
    heldVoiceSendTimerRef.current = setTimeout(() => {
      heldVoiceSendTimerRef.current = null;
      if (heldVoiceSendRef.current) stopVoice({ discardTranscript: true });
    }, VOICE_SEND_TAIL_TIMEOUT_MS);
  }

  useEffect(() => {
    const step = heldVoiceSendStep({
      pending: heldVoiceSendRef.current,
      listening: voiceListening,
      sessionId,
    });
    if (step === "wait") return;
    // Clear the hold before sending, so the double-send guard in `submit`
    // doesn't swallow the real dispatch.
    heldVoiceSendRef.current = null;
    if (heldVoiceSendTimerRef.current != null) {
      clearTimeout(heldVoiceSendTimerRef.current);
      heldVoiceSendTimerRef.current = null;
    }
    // Switched sessions mid-hold: the held message stays the other session's
    // draft, and the rest of the dictation must not land in this box.
    if (step === "drop" && voiceListening) stopVoice({ discardTranscript: true });
    // This commit's `submit` — it closes over the `value` that already holds
    // the final transcript.
    const dispatch = submitRef.current;
    queueMicrotask(() => {
      setVoiceSendHeld(false);
      if (step === "dispatch") dispatch();
    });
  }, [voiceListening, stopVoice, sessionId, voiceSendHeld]);

  useEffect(() => {
    return () => {
      if (heldVoiceSendTimerRef.current != null) clearTimeout(heldVoiceSendTimerRef.current);
    };
  }, []);

  /**
   * Abandon a held Send (an edit, Ctrl+C or double-Esc while dictation is
   * finishing): the message must not go out. Clears the hold before the
   * caller stops dictation, so `listening` turning false can't dispatch it.
   */
  function cancelHeldVoiceSend() {
    heldVoiceSendRef.current = null;
    if (heldVoiceSendTimerRef.current != null) {
      clearTimeout(heldVoiceSendTimerRef.current);
      heldVoiceSendTimerRef.current = null;
    }
    setVoiceSendHeld(false);
  }

  /**
   * CC 2.1.311 parity ([VSCode] "Fixed voice dictation continuing to record
   * after a message was sent with the Send button; sending now stops
   * dictation first, as pressing Enter already did"). In Claudius neither
   * Send nor Enter stopped it: the mic stayed live, and because `stop()`
   * waits for the upstream's final transcript, that transcript was written
   * back as `baseRef + text` into the composer the send had just cleared.
   * Called from the post-dispatch reset of every send path (prompt and
   * `!`-mode), not at the top of `submit()`, so a send that bounces (disabled,
   * hidden characters to review) keeps dictating. The rest of the transcript
   * is dropped — it belongs to the message that already left.
   */
  function stopDictationForSend() {
    baseRef.current = "";
    interimRef.current = "";
    if (voice.listening) voice.stop({ discardTranscript: true });
  }

  function autosize() {
    const el = taRef.current;
    if (!el) return;
    if (userMaxPxRef.current != null) {
      // User dragged the handle to an explicit size — pin to that height
      // regardless of content so the composer doesn't shrink back down
      // when empty. Double-click the handle to clear the override.
      el.style.height = userMaxPxRef.current + "px";
      return;
    }
    el.style.height = "auto";
    el.style.height = Math.min(el.scrollHeight, DEFAULT_MAX_PX) + "px";
  }

  /**
   * Drag handle on the top edge of the composer. Pull up to grow, down to
   * shrink. Bounds:
   *   - min 80px so two lines of text always fit
   *   - max 70% of viewport so the chat above stays usable
   * The chosen value persists in localStorage so it survives reload.
   */
  function onResizeHandleDown(e: React.MouseEvent<HTMLDivElement>) {
    e.preventDefault();
    const ta = taRef.current;
    const startHeight = ta ? ta.getBoundingClientRect().height : (userMaxPx ?? DEFAULT_MAX_PX);
    const startY = e.clientY;
    const hardCap = Math.max(MIN_MAX_PX + 1, Math.floor(window.innerHeight * HARD_CAP_VH));
    const onMove = (ev: MouseEvent) => {
      // Drag UP (smaller clientY) → bigger composer.
      const next = Math.max(MIN_MAX_PX, Math.min(hardCap, startHeight + (startY - ev.clientY)));
      setUserMaxPx(next);
      // Apply immediately without waiting for React commit — feels native.
      if (ta) ta.style.height = next + "px";
    };
    const onUp = (ev: MouseEvent) => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      const final = Math.max(MIN_MAX_PX, Math.min(hardCap, startHeight + (startY - ev.clientY)));
      // Pulled (almost) all the way down → treat as a reset gesture so
      // the composer returns to content-driven autosize. The user can
      // then drag up again from the natural one-line baseline.
      if (final <= RESET_THRESHOLD_PX) {
        setUserMaxPx(null);
        try {
          window.localStorage.removeItem(STORAGE_KEY);
        } catch {
          // ignore
        }
        requestAnimationFrame(() => autosize());
        return;
      }
      setUserMaxPx(final);
      try {
        window.localStorage.setItem(STORAGE_KEY, String(final));
      } catch {
        // ignore — quota / privacy mode
      }
      requestAnimationFrame(() => autosize());
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }

  /** Double-click the handle to clear the override and snap back to default. */
  function onResizeHandleDoubleClick() {
    setUserMaxPx(null);
    try {
      window.localStorage.removeItem(STORAGE_KEY);
    } catch {
      // ignore
    }
    requestAnimationFrame(() => autosize());
  }

  /**
   * `!`-mode bash submission. Strips the leading `!`, opens the sudo modal
   * when needed, otherwise calls `sendBash` directly. Clears the textarea
   * on dispatch (same UX as a normal send); the result lands in the chat
   * via the server-side broadcast so we don't need to thread it through
   * the parent's `onSend` callback. Best-effort: a network failure leaves
   * the value drained and the user can re-type — the bash route is local.
   */
  function submitBash() {
    if (!sessionId) return;
    const stripped = value.replace(/^!/, "");
    // Claude Code 2.1.280 [VSCode] parity, applied here too: a bidi-control
    // override hidden in a pasted/typed shell command is exactly the
    // "Trojan Source" attack this strip exists to catch, and `!`-mode is
    // where the string is actually executed — this must not be skipped.
    const { cleaned, removedCount } = stripInvisibleUnicode(stripped);
    if (removedCount > 0) noteInvisibleStrip(removedCount);
    const cmd = cleaned.trim();
    if (!cmd) return;
    if (commandNeedsSudo(cmd)) {
      // The command is committed to the password modal; dictation must not
      // keep appending to it behind the modal.
      stopDictationForSend();
      setSudoPrompt({ command: cmd });
      return;
    }
    void runBashCommand(cmd);
  }

  async function runBashCommand(command: string, sudoPassword?: string) {
    if (!sessionId) return;
    setBashRunning(true);
    // Clear the textarea AND the draft right away so a fast follow-up `!`
    // doesn't accidentally include the just-sent command. Mirrors the
    // `submit()` reset block but without the model-bound side effects
    // (suggested/queue/history) — bash-mode doesn't participate in those.
    stopDictationForSend();
    setValue("");
    setDismissedHints(new Set());
    setImages([]);
    setPickerOpen(false);
    setSlashQuery(null);
    setSlashAtStart(false);
    setSlashArg(null);
    setAtQuery(null);
    setEmojiQuery(null);
    ordinalCounterRef.current = 0;
    histRef.current = IDLE_HISTORY_CURSOR;
    histImagesStashRef.current = [];
    histShownRef.current = null;
    userTypedRef.current = false;
    // The command is consumed — a session switch must not flush it back.
    pendingDraftRef.current = null;
    if (sessionId) {
      fetch(`/api/sessions/${sessionId}/prompt-draft`, { method: "DELETE" }).catch(() => {
        // best-effort
      });
    }
    requestAnimationFrame(() => {
      if (taRef.current) {
        taRef.current.style.height = "auto";
        taRef.current.focus();
      }
    });
    try {
      await sendBash(sessionId, { command, sudoPassword });
    } finally {
      setBashRunning(false);
      // Drop the password from memory the moment the call resolves. The
      // setSudoPrompt(null) in the modal's handler already cleared the
      // modal state; this resetSudoPrompt() guards against a race where
      // the modal re-opened mid-call (it shouldn't, the textarea is
      // disabled during bashRunning).
      setSudoPrompt(null);
    }
  }

  /** The parked undelivered message, if it belongs to this session's composer. */
  function failedSendForThisSession() {
    const f = failedSendRef.current;
    return f && f.sessionId === sessionId ? f : null;
  }

  /** Wipe the composer: text, attached images, picker state. */
  function clearInput() {
    // CC 2.1.335 — a clear abandons a Send held for dictation, and ends the
    // dictation with its transcript dropped: otherwise the final transcript
    // refilled the box (`baseRef + text`) and the held Send went out anyway.
    cancelHeldVoiceSend();
    baseRef.current = "";
    interimRef.current = "";
    if (voice.listening) voice.stop({ discardTranscript: true });
    // CC 2.1.288 — stash a non-empty draft so plain ↑ can bring it back.
    if (shouldStashClearedDraft(value, images.length)) {
      clearedDraftRef.current = stashClearedDraft(value, images, pasteRangesRef.current);
      // CC 2.1.312 — "Fixed agent view restoring input text on the next
      // launch after it was cleared with Ctrl+C just before exiting". A draft
      // restored from the server after a reload isn't "typed"
      // (`userTypedRef` is false), so the debounced save skips the now-empty
      // composer and the server keeps the old draft, which the next launch
      // brings back. Clearing is a deliberate edit: drop the server copy
      // right away, the way a send does, instead of relying on the debounce
      // or the pagehide flush. Only when there was something to clear, so a
      // Ctrl+C on an empty composer can't throw away a draft still being
      // seeded.
      pendingDraftRef.current = null;
      if (sessionId) {
        fetch(`/api/sessions/${sessionId}/prompt-draft`, { method: "DELETE" }).catch(() => {
          // Best-effort — the next edit saves over it anyway.
        });
      }
      // And count the clear as typed, so the debounced save also writes the
      // empty draft. That later PUT wins over an echo PUT of the old text that
      // was already in flight when the DELETE went out.
      userTypedRef.current = true;
    }
    pasteRangesRef.current = [];
    pendingPasteRef.current = null;
    setValue("");
    setImages([]);
    setPickerOpen(false);
    setSlashQuery(null);
    setSlashAtStart(false);
    setSlashArg(null);
    setAtQuery(null);
    setEmojiQuery(null);
    ordinalCounterRef.current = 0;
    histRef.current = IDLE_HISTORY_CURSOR;
    histImagesStashRef.current = [];
    histShownRef.current = null;
  }

  /**
   * What Enter does once no picker claims it, at caret `caret`. Returns true
   * when it handled the key (the caller prevents the default newline).
   * Shared by the textarea's own Enter and an Enter the @ menu hands back
   * (CC 2.1.331, `onUnmatchedEnter`), so both continue a list or send alike.
   */
  function applyEnter(caret: number, key: { shiftKey: boolean; repeat: boolean }): boolean {
    const lineStart = value.lastIndexOf("\n", caret - 1) + 1;
    const nlIdx = value.indexOf("\n", caret);
    const lineEnd = nlIdx === -1 ? value.length : nlIdx;
    const line = value.slice(lineStart, lineEnd);

    const cont = computeListContinuation(line);
    // List-aware Enter runs for *both* Enter and Shift+Enter: plain Enter
    // submits, so Shift+Enter is the user's only way to add a newline, and
    // it must continue the list just like Enter would in any other editor.
    if (cont) {
      if (cont.kind === "empty") {
        // Empty list item → exit the list by clearing this line's marker.
        // Caret lands at the (now-blank) line start so the next Enter
        // produces a normal newline. Mirrors VS Code / Slack behaviour.
        applyEdit(lineStart, lineEnd, "", 0);
      } else {
        // Non-empty list item → split at caret and seed the new line
        // with the continuation marker.
        applyEdit(caret, caret, "\n" + cont.next, 1 + cont.next.length);
      }
      return true;
    }

    // Outside a list, fall back to original semantics: Enter submits,
    // Shift+Enter inserts a plain newline (browser default).
    if (key.shiftKey) return false;
    // CC 2.1.330 — "Fixed a held-down Enter key sending a half-written
    // message or running a typed slash command". The first keydown of a
    // held Enter picks the `@` file or `/` command; its auto-repeats land
    // here with the picker closed and used to send the half-written message
    // (or run the just-completed `/compact`). Only a fresh press sends.
    if (key.repeat) return true;
    // If the input is empty and there's a queued message, pressing Enter
    // sends the first queued message immediately (before the current turn
    // finishes) instead of submitting a no-op.
    if (!value.trim() && images.length === 0 && onSendQueuedNow) {
      onSendQueuedNow();
      return true;
    }
    submit();
    return true;
  }

  /**
   * `override` sends that text instead of `value` — the argument menu's
   * arrowed Enter (CC 2.1.335), which inserts a row and runs it on the same
   * keystroke, before `value` has re-rendered.
   */
  function submit(override?: string) {
    if (sendDisabled) return;
    const current = override ?? value;
    // CC 2.1.335 — a Send while dictating is held until dictation ends (see
    // `holdSendForDictation`); a second Send while held does nothing.
    const voiceAction = voiceSendAction({ listening: voice.listening, pending: heldVoiceSendRef.current });
    if (voiceAction === "ignore") return;
    // The dictation self-stop notice is about the draft being sent now —
    // once it's gone, so is the notice's point.
    voice.dismissNotice();
    // `!`-mode takes precedence over the normal send. Detected at submit
    // time (rather than during onKeyDown) so any code path that calls
    // submit() — Enter, Send button click, IME flush — routes to bash
    // when appropriate.
    if (current.startsWith("!")) {
      if (voiceAction === "defer") holdSendForDictation();
      else submitBash();
      return;
    }
    // Strip invisible Unicode formatting/tag characters before anything is
    // sent (Claude Code 2.1.280 [VSCode] parity) — catches characters that
    // arrived via typing, IME, drag-drop, or a paste that bypassed the
    // onPaste interceptor above. Runs before `trim()`: `trim()` doesn't
    // remove zero-width space, word joiner or bidi controls, so a draft of
    // *only* invisible characters would otherwise read as non-empty.
    //
    // Claude Code 2.1.277 parity: a prompt that needed cleaning was put back
    // in the composer for review and the user pressed Send again to confirm.
    //
    // CC 2.1.316 parity — "Fixed prompts containing invisible characters
    // needing a second Enter to send; plain prompts now send cleaned on the
    // first Enter, and commands still wait for review". Only a prompt that is
    // empty once cleaned with nothing attached, had a bidi control removed
    // (it may have reordered what the user saw), or is a `/…` command is
    // still held; any other prompt (or an image with only invisible text)
    // goes out cleaned right away with a footer notice saying how many
    // characters were removed.
    //
    // `!` input never reaches this check: it was routed to `submitBash()`
    // above, which keeps its 2.1.280 strip-and-run. The helper's `!` rule
    // only catches a `!` command that got here because it didn't start the
    // raw value — after leading whitespace (` !ls`) or a leading invisible
    // character (`​!ls`, which cleans to `!ls`, so the next Send routes
    // it to bash) — holding it lets the user see what it really is first.
    const { cleaned: strippedValue, removedCount, bidiCount } = stripInvisibleUnicode(current);
    if (
      removedCount > 0 &&
      invisibleStripNeedsReview(strippedValue, bidiCount, { hasAttachments: images.length > 0 })
    ) {
      setValue(strippedValue);
      onNotice?.(
        `Removed ${removedCount} hidden character${removedCount === 1 ? "" : "s"} from your prompt — review and press Send again.`,
      );
      requestAnimationFrame(() => {
        taRef.current?.focus();
      });
      return;
    }
    if (!strippedValue.trim() && images.length === 0) return;
    // CC 2.1.347 — "[VSCode] Fixed code pasted at the start of a line losing
    // its first line's indentation when you send it". Only the blank lines
    // before the text and the whitespace after it are dropped; a `/` or `!`
    // head is still fully trimmed (see `outgoingPromptText`).
    const text = outgoingPromptText(strippedValue);
    // Checked after the bounces above, so a send that bounces keeps dictating.
    // The held send re-runs every check on the box as it is at dispatch time.
    if (voiceAction === "defer") {
      if (override !== undefined) {
        setValue(override);
        // The final transcript is appended to `baseRef`, not to `value` — an
        // arrowed argument pick has to be the base, or it would be overwritten.
        baseRef.current = override;
        interimRef.current = "";
      }
      holdSendForDictation();
      return;
    }
    // The composer renders bullets as `•` so the textarea has something
    // nicer to look at than `*`, but the wire format / Claude rendering
    // expect standard markdown — convert back here so what Claude sees is
    // what the user would have typed in any other markdown editor.
    const wire = bulletsToMarkdown(text);
    // CC 2.1.280 — forward the large pastes still in the outgoing text, as
    // merged spans (CC 2.1.292: overlapping pastes stay one pasted block).
    // Spans get the same bullet conversion as the wire text when that's how
    // they appear in it.
    // CC 2.1.316 — when characters were stripped, the paste ranges (recorded
    // against the raw `value`) are carried over to the cleaned text that is
    // actually sent, so spans and a failed-send restore line up with it.
    const rawRanges = [...pasteRangesRef.current];
    const sentRanges = removedCount > 0 ? rebaseRangesThroughStrip(rawRanges, current) : rawRanges;
    const inlinePastes = inlinePastesInText(
      pastedSpans(sentRanges, strippedValue).map((span) => {
        const md = bulletsToMarkdown(span);
        return wire.includes(md.trim()) ? md : span;
      }),
      wire,
    );
    // Snapshot what's leaving, in the composer's own representation (`•`
    // bullets, `[Image #N]` tokens, paste ranges), so an undelivered send can
    // be put back exactly as typed — `inline_pastes` metadata included.
    const sent = { sessionId, text: strippedValue, images, pasteRanges: sentRanges };
    pasteRangesRef.current = [];
    pendingPasteRef.current = null;
    setSendFailed(null);
    const outcome = sendOutcome(
      onSend(wire, images.length ? images : undefined, inlinePastes.length ? inlinePastes : undefined),
    );
    if (outcome instanceof Promise) {
      void outcome.then((r) => {
        if (!r.ok) restoreUndelivered(sent, r.error);
      });
    } else if (!outcome.ok) {
      // Synchronous refusal — nothing was cleared yet; put the paste ranges
      // back and just say why. The composer still holds the raw text, so the
      // raw (un-rebased) ranges go back.
      pasteRangesRef.current = rawRanges;
      setSendFailed({ sessionId, text: sendFailedCopy(outcome.error, "restore") });
      return;
    }
    // CC 2.1.316 — the prompt left cleaned; say so. Same "hidden" wording as
    // the paste notice in this footer slot and the hold-for-review toast.
    if (removedCount > 0) {
      noteInvisibleStrip(
        removedCount,
        `Removed ${removedCount} hidden character${removedCount === 1 ? "" : "s"} from your prompt`,
      );
    }
    // Clear right away rather than after the outcome: a fast follow-up
    // keystroke must not land in the message that just left.
    stopDictationForSend();
    setValue("");
    setDismissedHints(new Set());
    setImages([]);
    setPickerOpen(false);
    setSlashQuery(null);
    setSlashAtStart(false);
    setSlashArg(null);
    setAtQuery(null);
    setEmojiQuery(null);
    // Each prompt is its own ordinal namespace.
    ordinalCounterRef.current = 0;
    // Sending ends any history browse; the just-sent prompt becomes the new tail.
    histRef.current = IDLE_HISTORY_CURSOR;
    histImagesStashRef.current = [];
    histShownRef.current = null;
    // Submitting consumes the draft. Reset the "typed" flag so subsequent
    // session-switches still seed cleanly, and tell the server to clear.
    userTypedRef.current = false;
    // Drop any not-yet-saved edit too, or a switch inside the debounce
    // window would flush the just-sent text back as this session's draft.
    pendingDraftRef.current = null;
    if (sessionId) {
      fetch(`/api/sessions/${sessionId}/prompt-draft`, { method: "DELETE" }).catch(() => {
        // Best-effort — the next debounced save will overwrite anyway.
      });
    }
    requestAnimationFrame(() => {
      if (taRef.current) {
        taRef.current.style.height = "auto";
        taRef.current.focus();
      }
    });
  }

  /**
   * CC 2.1.299 parity — "your text now stays in the box". Called when the
   * parent reports a submitted message never reached the server. By then the
   * composer was already cleared (and the server draft DELETEd), so put the
   * message back where the user can retry it — see `placeFailedSend` for why
   * it sometimes goes to the failed-send ↑ slot or the original session's
   * draft instead. Restoring re-arms the debounced draft save
   * (`userTypedRef`), so the server copy comes back too. `error` is the
   * parent's reason (`"network"`, `"http 404"`, …) and picks the hint copy.
   */
  function restoreUndelivered(
    sent: { sessionId: string | null; text: string; images: AttachedImage[]; pasteRanges: PasteRange[] },
    error: string,
  ) {
    const live = liveRef.current;
    const placement = placeFailedSend({
      originSessionId: sent.sessionId,
      currentSessionId: live.sessionId,
      currentText: live.value,
      currentImageCount: live.imageCount,
    });
    if (placement === "save-to-origin") {
      // Append to (don't blindly overwrite) whatever draft the origin
      // session already holds — the user may have typed there before
      // switching away. A failed read falls back to writing the message
      // alone rather than dropping it.
      const origin = sent.sessionId!;
      void fetch(`/api/sessions/${origin}/prompt-draft`)
        .then((r) => (r.ok ? r.json() : null))
        .catch(() => null)
        .then((data: { text?: string; images?: AttachedImage[] } | null) => {
          const merged = mergeIntoDraft(
            {
              text: typeof data?.text === "string" ? data.text : "",
              images: Array.isArray(data?.images) ? data.images : [],
            },
            { text: sent.text, images: sent.images },
          );
          flushPendingDraft({ current: { sessionId: origin, ...merged } }, { unloading: false });
        });
      return;
    }
    if (placement === "stash") {
      failedSendRef.current = {
        sessionId: sent.sessionId,
        text: sent.text,
        images: sent.images,
        pasteRanges: sent.pasteRanges,
      };
      setSendFailed({ sessionId: live.sessionId, text: sendFailedCopy(error, "stash") });
      return;
    }
    userTypedRef.current = true;
    // Bring the paste ranges back with the text. Syncing `prevValueRef` first
    // makes the layout effect see no edit, so it keeps these ranges instead
    // of diffing "" → text into one big typed insertion.
    pendingPasteRef.current = null;
    pasteRangesRef.current = sent.pasteRanges;
    prevValueRef.current = sent.text;
    // A dictation started after the send seeded `baseRef` from the emptied
    // composer; re-seed it so the next transcript appends to the restored
    // message instead of overwriting it.
    baseRef.current = sent.text;
    interimRef.current = "";
    setValue(sent.text);
    // CC 2.1.300 — the restored message goes back as written: no menu opens
    // over it until the user edits, so Enter re-sends it verbatim.
    closePickers();
    setImages(sent.images);
    if (sent.images.length > 0) {
      const maxOrd = sent.images.reduce((m, im) => Math.max(m, im.ordinal), 0);
      ordinalCounterRef.current = Math.max(ordinalCounterRef.current, maxOrd);
    }
    setSendFailed({ sessionId: live.sessionId, text: sendFailedCopy(error, "restore") });
    requestAnimationFrame(() => {
      autosize();
      const el = taRef.current;
      if (el) {
        el.focus();
        el.setSelectionRange(sent.text.length, sent.text.length);
      }
    });
  }

  // Recompute picker visibility + the active @-mention token from a
  // (value, caret) pair. Called from every place that sets `value`:
  // textarea onChange, draft-injection apply, voice-dictation callback,
  // and the at-mention insert helper. Replaces a former
  // `useEffect([value])` that tripped react-hooks/set-state-in-effect.
  function refreshPickerState(nextValue: string, caret: number) {
    const before = nextValue.slice(0, caret);
    // Slash picker: a `/token` under the caret, preceded by start-or-whitespace
    // — so it opens mid-prompt (CC 2.1.265), not only when the whole input is
    // one `/word`. The boundary requirement means `https://x` and `a/b` don't
    // trigger it. Skipped when slash is disabled.
    const slashTok = disableSlash ? null : slashTokenBeforeCaret(before);
    slashTokenStartRef.current = slashTok == null ? null : caret - slashTok.length - 1;
    setSlashQuery(slashTok);
    setPickerOpen(slashTok != null);
    // Leading slash = the whole input is a single `/word` (what used to be the
    // only trigger). Only then does Enter run the command; mid-prompt Enter
    // submits the message.
    setSlashAtStart(slashTok != null && /^\s*\/\S*$/.test(nextValue));
    // CC 2.1.335 — once the command name is followed by a space, the argument
    // menu takes over for `/model`, `/effort`, `/advisor` and `/color`.
    setSlashArg(disableSlash ? null : slashArgTokenBeforeCaret(nextValue, caret));
    // @-mention: capture the active token if it starts with @
    const atTok = caretToken(nextValue, caret, "@");
    atTokenStartRef.current = atTok?.start ?? null;
    setAtQuery(atTok?.query ?? null);
    // :shortcode: emoji autocomplete — same trailing-token shape as @-mention,
    // gated by the emojiCompletionEnabled setting.
    setEmojiQuery(emojiCompletionEnabled ? parseEmojiTrigger(before) : null);
  }

  /**
   * CC 2.1.300 parity — close the slash / @-file / :emoji menus without
   * touching the text. Used when a prompt the user already wrote comes back
   * into the box (history recall, a failed-send restore, Edit & retry, a
   * lifted queued message): Claude Code no longer opens the command and file
   * menus over a recalled prompt until you edit it, so Enter sends it as
   * written instead of picking the highlighted item: a different file swapped
   * in for a recalled `… @lib/foo.ts`, or a restored bare `/comp` completed
   * to `/compact ` (slash commands never enter history, but they do come back
   * through the failed-send restore and the queue lift). The textarea's
   * onChange runs `refreshPickerState` again, so the first real edit brings
   * the menus back.
   */
  function closePickers() {
    setSlashQuery(null);
    setPickerOpen(false);
    setSlashAtStart(false);
    setSlashArg(null);
    setAtQuery(null);
    setEmojiQuery(null);
  }

  /**
   * Replace the current textarea selection with `insert` and place the caret
   * at `caretOffset` characters into the inserted text. Used by Enter-to-
   * continue-list and Tab indent/outdent so they all share the same
   * setValue + setSelectionRange dance.
   */
  /**
   * Surface the transient "removed N hidden character(s)" footer notice
   * (Claude Code 2.1.280 [VSCode] parity) and auto-dismiss it after a few
   * seconds. No-op when nothing was actually stripped. `text` overrides the
   * default copy (CC 2.1.316: the sent-cleaned prompt's "from your prompt").
   */
  function noteInvisibleStrip(removedCount: number, text?: string) {
    if (removedCount <= 0) return;
    if (invisibleNoticeTimerRef.current != null) clearTimeout(invisibleNoticeTimerRef.current);
    setInvisibleNotice(text ?? `Removed ${removedCount} hidden character${removedCount === 1 ? "" : "s"}`);
    invisibleNoticeTimerRef.current = setTimeout(() => setInvisibleNotice(null), 4000);
  }

  useEffect(() => {
    return () => {
      if (invisibleNoticeTimerRef.current != null) clearTimeout(invisibleNoticeTimerRef.current);
    };
  }, []);

  function applyEdit(start: number, end: number, insert: string, caretOffset: number) {
    const el = taRef.current;
    if (!el) return;
    const next = value.slice(0, start) + insert + value.slice(end);
    setValue(next);
    userTypedRef.current = true;
    refreshPickerState(next, start + caretOffset);
    requestAnimationFrame(() => {
      el.focus();
      const pos = start + caretOffset;
      el.setSelectionRange(pos, pos);
      autosize();
    });
  }

  /**
   * Drop a recalled (or restored) prompt into the composer: replace the value
   * and park the caret at the end so the user can keep editing or fire it
   * off. A history entry (`recalled`) keeps the menus closed until the user
   * edits (CC 2.1.300 — see `closePickers`); the stashed in-progress draft
   * that Cmd/Ctrl+↓ walks back to is live typing, so its menus resync. We
   * deliberately leave `userTypedRef` untouched — a non-empty value already
   * passes the draft-save gate, and not flipping the flag keeps the "hasn't
   * typed yet" seed semantics intact.
   */
  function applyRecalledText(text: string, recalled = true) {
    setValue(text);
    if (recalled) closePickers();
    else refreshPickerState(text, text.length);
    requestAnimationFrame(() => {
      const el = taRef.current;
      if (!el) return;
      el.focus();
      el.setSelectionRange(text.length, text.length);
      autosize();
    });
  }

  /**
   * Step through prompt history like a shell. `dir === -1` walks toward older
   * prompts (Cmd/Ctrl+↑), `dir === 1` walks back toward newer ones and finally
   * restores the draft that was in the box when browsing started (Cmd/Ctrl+↓).
   * Returns true when it handled the keystroke so the caller can `preventDefault`
   * (and let the caret fall through to its default home/end jump otherwise).
   */
  function recallHistory(dir: -1 | 1): boolean {
    // CC 2.1.332 — edits to a recalled prompt no longer end the browse (see
    // `stepPromptHistory`): ↓ still walks back to the stashed draft, and an
    // edited entry keeps its edit.
    const entries = promptHistory ?? [];
    const wasBrowsing = histRef.current.idx !== null;
    const step = stepPromptHistory(
      entries.map((e) => e.text),
      histRef.current,
      value,
      dir,
    );
    // Not browsing (or nothing to recall) — let the caret move.
    if (step.kind === "pass") return false;
    // Entering history: the draft's images wait with its text.
    if (!wasBrowsing) histImagesStashRef.current = images;
    histRef.current = step.cursor;
    // At the oldest entry — swallow so the caret doesn't jump.
    if (step.kind === "stay") return true;
    // CC 2.1.348 parity — "Fixed `↑` bringing back a stopped prompt without
    // its image". A recalled entry re-attaches the images it was sent with
    // (only those whose token the shown text still carries — an edit may
    // have removed one); ↓ back to the draft restores the draft's images.
    const shown = step.draft
      ? histImagesStashRef.current
      : (entries[step.cursor.idx ?? -1]?.images ?? []).filter((im) =>
          step.text.includes(`[Image #${im.ordinal}]`),
        );
    if (step.draft) histImagesStashRef.current = [];
    // Only an unedited entry counts as "just browsing" (see the draft save);
    // walking back onto an entry the user edited shows their edit, which is
    // their work and gets saved as such.
    histShownRef.current =
      !step.draft && step.text === entries[step.cursor.idx ?? -1]?.text ? step.text : null;
    ordinalCounterRef.current = ordinalFloorAfterRestore(ordinalCounterRef.current, shown);
    setImages(shown);
    // A history entry keeps the menus closed; the restored draft resyncs them.
    applyRecalledText(step.text, !step.draft);
    return true;
  }

  function onKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    // IME composition + open pickers each own their own keyboard semantics —
    // bail out of markdown shortcuts so we don't fight them. The Enter-submit
    // fallback still respects `!pickerOpen && atQuery == null` below.
    if (composingRef.current) return;

    // ── Ctrl+C — Claude Code parity ────────────────────────────────────────
    // Only intercept when there is no active text selection (otherwise the
    // user is copying text and we should leave the browser default alone).
    // `isLetterKey`: CC 2.1.314 — also fires under non-Latin layouts.
    if (e.ctrlKey && isLetterKey(e, "c")) {
      const sel = e.currentTarget.selectionStart !== e.currentTarget.selectionEnd;
      if (!sel) {
        e.preventDefault();
        if (pending) {
          // Turn is running → interrupt (stop execution).
          onInterrupt();
        } else {
          // Idle → clear the composer.
          clearInput();
        }
        return;
      }
    }

    // ── Ctrl+Enter — send-now key, Claude Code parity (2.1.275 / 2.1.281) ──
    // Flushes every queued message at once into the running turn; the CLI
    // moves running tools to the background instead of cancelling the turn.
    // Distinct from the empty-composer "plain Enter → send first queued"
    // shortcut below: this one fires regardless of composer contents or
    // queue length, and works even mid-turn.
    if (e.ctrlKey && e.key === "Enter" && onSendAllQueuedNow) {
      e.preventDefault();
      // CC 2.1.330 — a held key's auto-repeats never send (see below).
      if (!isHeldRepeat(e)) onSendAllQueuedNow();
      return;
    }

    // ── Double Escape — clear composer ─────────────────────────────────────
    // Single Escape is left to the browser (closes pickers, blurs, etc.).
    // Two Escape presses within 500 ms wipe the input, matching the feel of
    // hitting Ctrl+C twice in a terminal to abandon the current line.
    if (e.key === "Escape") {
      const now = performance.now();
      const gap = now - lastEscapeRef.current;
      lastEscapeRef.current = now;
      if (gap < 500) {
        e.preventDefault();
        clearInput();
        lastEscapeRef.current = 0; // reset so a third press needs another pair
      }
      return;
    }

    // Shell-style history recall. Intentionally NOT gated on the pickers: the
    // walk can start from a draft with a menu open (the recalled entry then
    // closes it — CC 2.1.300), and ↓ back to that draft reopens it. The
    // pickers ignore Arrow keys while meta/ctrl is held (see
    // SlashCommandPicker / AtMentionPicker), so there's no conflict.
    if ((e.metaKey || e.ctrlKey) && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
      // CC 2.1.331 — "Fixed the arrow keys replacing typed text with an old
      // prompt while selecting": ⌘⇧↑/↓ (Ctrl+Shift elsewhere) selects to the
      // top or bottom, and a selection in progress keeps its keys. Only a
      // plain Cmd/Ctrl+↑/↓ walks history.
      const ta = e.currentTarget;
      const selecting = ta.selectionStart !== ta.selectionEnd;
      if (isHistoryRecallKey(e, selecting) && recallHistory(e.key === "ArrowUp" ? -1 : 1)) e.preventDefault();
      return;
    }

    // ── Plain ↑ on an empty composer restores a cleared draft (CC 2.1.288) ──
    // Text + pasted images that Ctrl+C / double-Esc wiped come back. Gated so
    // ↑ stays ordinary caret movement whenever the composer isn't empty.
    if (
      e.key === "ArrowUp" &&
      !e.metaKey &&
      !e.ctrlKey &&
      !e.altKey &&
      !e.shiftKey &&
      canRestoreClearedDraft({
        value,
        imageCount: images.length,
        pickerOpen,
        atActive: atQuery != null,
        emojiActive: emojiQuery != null,
        browsingHistory: histRef.current.idx !== null,
        hasStash: failedSendForThisSession() != null || clearedDraftRef.current != null,
      })
    ) {
      e.preventDefault();
      // CC 2.1.299 — an undelivered message parked by `restoreUndelivered`
      // wins over a Ctrl+C-cleared draft: it's what the hint points at.
      const failed = failedSendForThisSession();
      let d: ClearedDraft<AttachedImage>;
      if (failed) {
        failedSendRef.current = null;
        d = failed;
        // Like `restoreUndelivered`: the restored message is the user's draft
        // again — a late seed must not clobber it, and it gets re-saved.
        userTypedRef.current = true;
        if (sendFailed) setSendFailed(null);
      } else {
        d = clearedDraftRef.current!;
        clearedDraftRef.current = null;
      }
      // Restore the paste ranges too (see `restoreUndelivered`) — CC 2.1.326:
      // a cleared draft's paste used to come back as typed text. Syncing
      // `prevValueRef` makes the layout effect see no edit and keep them.
      pendingPasteRef.current = null;
      pasteRangesRef.current = d.pasteRanges;
      prevValueRef.current = d.text;
      // The clear zeroed the ordinal counter; lift it past the restored images
      // so the next attach doesn't reuse their `#N` (CC 2.1.326).
      ordinalCounterRef.current = ordinalFloorAfterRestore(ordinalCounterRef.current, d.images);
      setValue(d.text);
      setImages(d.images);
      requestAnimationFrame(() => {
        const el = taRef.current;
        el?.focus();
        const pos = d.text.length;
        el?.setSelectionRange(pos, pos);
        autosize();
      });
      return;
    }

    // Mid-prompt slash picker (CC 2.1.265): the picker is open but Enter still
    // submits — only a leading slash (`slashAtStart`) captures Enter to run the
    // command, handled in SlashCommandPicker.
    // CC 2.1.331 — "Enter not sending a prompt that ends in an @word with no
    // matching file": an open `@token` (or `:token`) only holds Enter back
    // while its menu has something to pick.
    // CC 2.1.336 — a leading `/mcp__server__prompt` the picker has no
    // confident row for submits too (the picker leaves Enter alone for it):
    // its server may still be connecting, and the engine waits for it.
    if (
      e.key === "Enter" &&
      (!pickerOpen || !slashAtStart || isMcpPromptHead(slashQuery ?? "")) &&
      !atTokenBlocksEnter(atQuery, atNoRowsFor) &&
      (emojiQuery == null || filterEmojiShortcodes(emojiQuery).length === 0)
    ) {
      const handled = applyEnter(e.currentTarget.selectionStart ?? 0, {
        shiftKey: e.shiftKey,
        repeat: isHeldRepeat(e),
      });
      if (handled) e.preventDefault();
      return;
    }

    if (e.key === "Tab" && !pickerOpen && atQuery == null && emojiQuery == null) {
      const caret = e.currentTarget.selectionStart ?? 0;
      const lineStart = value.lastIndexOf("\n", caret - 1) + 1;
      const nlIdx = value.indexOf("\n", caret);
      const lineEnd = nlIdx === -1 ? value.length : nlIdx;
      const line = value.slice(lineStart, lineEnd);

      // Only hijack Tab inside list items — outside a list we leave the
      // browser's default focus-traversal alone so keyboard nav still works.
      if (!isListLine(line)) return;

      e.preventDefault();
      if (e.shiftKey) {
        const m = /^( {1,2})/.exec(line);
        if (!m) return;
        const removed = m[1].length;
        applyEdit(lineStart, lineEnd, line.slice(removed), Math.max(0, caret - lineStart - removed));
      } else {
        applyEdit(lineStart, lineStart, "  ", 2 + (caret - lineStart));
      }
      return;
    }
  }

  /**
   * `rel` is the picker's token body (`itemToken`): a file path already quoted
   * when it needs it (CC 2.1.346 — `@"my file.ts" `), or `agent-<name>`.
   */
  function insertAtMention(rel: string) {
    const el = taRef.current;
    const caret = el?.selectionStart ?? value.length;
    // CC 2.1.347 — only the token the menu is showing is replaced, all of it
    // (including any part after the caret). If the caret has moved onto
    // another word since, close the menu and leave the text alone.
    const spliced = atQuery == null ? null : spliceCaretToken(value, caret, "@", atQuery, rel);
    setAtQuery(null);
    if (!spliced) return;
    setValue(spliced.next);
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(spliced.caret, spliced.caret);
      autosize();
    });
  }

  /**
   * Picker-select path for a slash command (Tab/Enter/click). Splices the
   * selected command in place of the `/token` under the caret — mirrors
   * insertAtMention — so a command chosen mid-prompt (CC 2.1.265) doesn't wipe
   * the rest of the composer. For a first-line `/foo` this still yields
   * `/<cmd> `, exactly as the old whole-input replace did.
   */
  function insertSlashCommand(cmd: string) {
    const el = taRef.current;
    const caret = el?.selectionStart ?? value.length;
    // CC 2.1.347 — same guard as insertAtMention: only the `/token` the menu
    // is showing is replaced (all of it), never a word the caret moved to.
    const spliced = slashQuery == null ? null : spliceCaretToken(value, caret, "/", slashQuery, cmd);
    setSlashQuery(null);
    setSlashAtStart(false);
    setPickerOpen(false);
    if (!spliced) return;
    const { next, caret: pos } = spliced;
    setValue(next);
    // CC 2.1.335 — completing `/mo` to `/model ` opens its argument menu.
    setSlashArg(disableSlash ? null : slashArgTokenBeforeCaret(next, pos));
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(pos, pos);
      autosize();
    });
  }

  /**
   * CC 2.1.335 — argument-menu pick: replace the typed argument with `arg`.
   * Tab/click only insert; an arrowed Enter (`submit`) runs the command with
   * that row on the same keystroke.
   */
  function insertSlashArg(arg: string, opts: { submit: boolean }) {
    if (!slashArg) return;
    const next = applySlashArg(value, slashArg, arg);
    setValue(next);
    setSlashArg(null);
    userTypedRef.current = true;
    if (opts.submit) {
      submit(next);
      return;
    }
    const el = taRef.current;
    requestAnimationFrame(() => {
      el?.focus();
      el?.setSelectionRange(next.length, next.length);
      autosize();
    });
  }

  /** Picker-select path for the emoji shortcode (Tab/Enter/click) — mirrors insertAtMention. */
  function insertEmojiShortcode(name: string) {
    const emoji = lookupEmojiShortcode(name);
    if (!emoji) return;
    const el = taRef.current;
    const caret = el?.selectionStart ?? value.length;
    const before = value.slice(0, caret);
    const after = value.slice(caret);
    const replaced = before.replace(/(^|\s):([a-zA-Z0-9_+-]*)$/, (_m, pre) => `${pre}${emoji} `);
    const next = replaced + after;
    setValue(next);
    setEmojiQuery(null);
    requestAnimationFrame(() => {
      el?.focus();
      const pos = replaced.length;
      el?.setSelectionRange(pos, pos);
      autosize();
    });
  }

  async function readFileAsBase64(file: File): Promise<{ data: string; mediaType: string } | null> {
    if (file.size > MAX_IMAGE_BYTES) return null;
    return await new Promise((resolve) => {
      const reader = new FileReader();
      reader.onload = () => {
        const r = String(reader.result ?? "");
        const m = /^data:([^;]+);base64,(.+)$/.exec(r);
        if (!m) return resolve(null);
        resolve({ mediaType: m[1], data: m[2] });
      };
      reader.onerror = () => resolve(null);
      reader.readAsDataURL(file);
    });
  }

  async function ingestFiles(files: File[]) {
    // Drag-drop / paste / file-picker all flow through here — count it as
    // user activity so a late-arriving seed can't clobber attachments.
    userTypedRef.current = true;
    // In Electron, `webUtils.getPathForFile` recovers the absolute OS path
    // for each dropped File so non-image drops can resolve to a project-
    // relative path (when inside `cwd`) or an absolute path (when outside).
    // In a regular browser tab the bridge is `null` and we fall back to the
    // basename, which is the most we can recover from the HTML5 File API.
    const bridge = readBridgeOnClient();
    // CC 2.1.328 — "Fixed an image path pasted into a `!` command becoming an
    // attachment". In `!` mode every file, image or not, goes into the command
    // as its shell-quoted path at the caret: no attachment (the bash route
    // never sends one, so the image was dropped and `[Image #N]` ran as text)
    // and no `@` (the shell would see it).
    if (value.startsWith("!")) {
      const insert = bashModeFileInsert(
        files.map((f) => resolveDroppedPath(bridge?.files?.getPath(f) || null, f.name, cwd)),
      );
      if (!insert) return;
      const el = taRef.current;
      const caret = el?.selectionStart ?? value.length;
      const before = value.slice(0, caret);
      const after = value.slice(caret);
      const lead = before && !/\s$/.test(before) ? " " : "";
      const trail = after && /^\s/.test(after) ? "" : " ";
      const next = before + lead + insert + trail + after;
      const pos = before.length + lead.length + insert.length + trail.length;
      setValue(next);
      requestAnimationFrame(() => {
        el?.focus();
        el?.setSelectionRange(pos, pos);
        autosize();
      });
      return;
    }
    const droppedPaths: string[] = [];
    type Pending = { data: string; mediaType: string };
    const newImageBlobs: Pending[] = [];
    // CC 2.1.265 — collect images rejected for being over the size limit so we
    // can name the cause instead of silently dropping them.
    const oversizedImages: string[] = [];
    for (const f of files) {
      if (f.type.startsWith("image/")) {
        if (f.size > MAX_IMAGE_BYTES) {
          oversizedImages.push(f.name);
          continue;
        }
        const b = await readFileAsBase64(f);
        if (b) newImageBlobs.push(b);
      } else {
        const absPath = bridge?.files?.getPath(f) ?? null;
        droppedPaths.push(resolveDroppedPath(absPath, f.name, cwd));
      }
    }
    const oversizedNotice = describeOversizedImages(oversizedImages, MAX_IMAGE_BYTES);
    if (oversizedNotice) onNotice?.(oversizedNotice);

    if (newImageBlobs.length) {
      // Assign ordinals + ids in arrival order.
      const created: AttachedImage[] = newImageBlobs.map((b) => {
        ordinalCounterRef.current += 1;
        return {
          id: crypto.randomUUID(),
          ordinal: ordinalCounterRef.current,
          data: b.data,
          mediaType: b.mediaType,
        };
      });
      setImages((prev) => [...prev, ...created]);
      // Insert `[Image #N] ` tokens at the textarea caret in order.
      // CC 2.1.340 parity — "Fixed pasted text being lost when you paste
      // twice in quick succession". Reading the images is async, so this
      // runs after text pasted or typed meanwhile, or after a second quick
      // image paste already added its token. Building the draft from the
      // render-time `value` overwrote all of that. Insert into the latest
      // draft (functional update) at the live caret instead.
      const el = taRef.current;
      const live = el?.value ?? value;
      const caret = Math.min(el?.selectionStart ?? live.length, live.length);
      const tokens = created.map((img) => `[Image #${img.ordinal}] `).join("");
      setValue((prev) => {
        const at = Math.min(caret, prev.length);
        return prev.slice(0, at) + tokens + prev.slice(at);
      });
      // Dictation rewrites the box as `baseRef + transcript`; without this
      // the next transcript wiped the token while the image chip stayed.
      if (voice.listening) {
        baseRef.current = (baseRef.current ? baseRef.current + " " : "") + tokens.trimEnd();
      }
      requestAnimationFrame(() => {
        el?.focus();
        const pos = caret + tokens.length;
        el?.setSelectionRange(pos, pos);
        autosize();
      });
    }

    if (droppedPaths.length) {
      setValue((prev) => {
        // CC 2.1.346 — quote names with spaces / non-ASCII (`@"my file.ts"`).
        const tokens = droppedPaths.map(atMentionToken).join(" ");
        const sep = prev && !prev.endsWith(" ") ? " " : "";
        return prev + sep + tokens + " ";
      });
      requestAnimationFrame(() => autosize());
    }
  }

  function onDrop(e: DragEvent<HTMLDivElement>) {
    e.preventDefault();
    setDragOver(false);
    const files = Array.from(e.dataTransfer?.files ?? []);
    if (files.length) void ingestFiles(files);
  }

  // Stable reference to the latest `ingestFiles` so the chat-area-wide
  // listener below doesn't need to re-attach on every render. The listener
  // attaches once (per chat-area mount) and dispatches through this ref.
  const ingestFilesRef = useRef(ingestFiles);
  ingestFilesRef.current = ingestFiles;

  // Capture the ancestor chat-area on first paint via a ref (not state) so
  // the attach effect is one-shot and we don't trip `react-hooks/set-state-
  // in-effect`. The portal target is read in render once `dragOver` flips.
  const chatAreaRef = useRef<HTMLElement | null>(null);

  // Whole-chat drop zone. Listens on the closest `[data-pane-name="chat-area"]`
  // ancestor when `wideDropTarget` is on, so dropping a file anywhere on the
  // chat screen (message list, banners, tabs, gutters) routes to the same
  // ingest pipeline as dropping on the composer. Gated by an explicit prop
  // because PromptInput is also reused inside the goal banner; without the
  // gate, both instances would attach to the same chat-area node and a single
  // drop would populate both inputs.
  useEffect(() => {
    if (!wideDropTarget) return;
    // Walk up from a known textarea ref to find the chat-area; fall back to
    // a document query (e.g. before the textarea ref is populated).
    const root =
      taRef.current?.closest<HTMLElement>('[data-pane-name="chat-area"]') ??
      document.querySelector<HTMLElement>('[data-pane-name="chat-area"]');
    if (!root) return;
    chatAreaRef.current = root;

    // `dragenter` fires on every child boundary cross, so a naive
    // setDragOver(false) on `dragleave` would flicker the overlay as the
    // pointer moves between children. Counting enter/leave pairs is the
    // standard fix.
    let depth = 0;
    // Gate listeners to drags that actually carry files — the chat is full of
    // selectable text, and a plain text-selection drag would otherwise flash
    // the overlay every time the user highlights a message.
    function isFilesDrag(e: globalThis.DragEvent): boolean {
      const types = e.dataTransfer?.types;
      if (!types) return false;
      for (let i = 0; i < types.length; i++) {
        if (types[i] === "Files") return true;
      }
      return false;
    }
    function onEnter(e: globalThis.DragEvent) {
      if (!isFilesDrag(e)) return;
      e.preventDefault();
      depth += 1;
      if (depth === 1) setDragOver(true);
    }
    function onOver(e: globalThis.DragEvent) {
      if (!isFilesDrag(e)) return;
      // Required for `drop` to fire AND to prevent Electron from navigating
      // the renderer to `file://<dropped>` when the drop lands outside any
      // inner handler.
      e.preventDefault();
    }
    function onLeave(e: globalThis.DragEvent) {
      if (!isFilesDrag(e)) return;
      depth = Math.max(0, depth - 1);
      if (depth === 0) setDragOver(false);
    }
    function onDropEvt(e: globalThis.DragEvent) {
      if (!isFilesDrag(e)) return;
      e.preventDefault();
      depth = 0;
      setDragOver(false);
      const files = Array.from(e.dataTransfer?.files ?? []);
      if (files.length) void ingestFilesRef.current(files);
    }
    root.addEventListener("dragenter", onEnter);
    root.addEventListener("dragover", onOver);
    root.addEventListener("dragleave", onLeave);
    root.addEventListener("drop", onDropEvt);
    return () => {
      root.removeEventListener("dragenter", onEnter);
      root.removeEventListener("dragover", onOver);
      root.removeEventListener("dragleave", onLeave);
      root.removeEventListener("drop", onDropEvt);
    };
  }, [wideDropTarget]);

  async function onPaste(e: ClipboardEvent<HTMLTextAreaElement>) {
    const items = e.clipboardData?.items;
    if (!items) return;
    const files: File[] = [];
    for (const item of Array.from(items)) {
      if (item.kind === "file") {
        const f = item.getAsFile();
        if (f) files.push(f);
      }
    }
    if (files.length) {
      e.preventDefault();
      await ingestFiles(files);
      return;
    }
    // Claude Code 2.1.280 [VSCode] parity: strip invisible Unicode
    // formatting/tag characters from pasted plain text. Only intercept the
    // paste (and hand-insert the cleaned text at the caret) when there's
    // actually something to strip — otherwise fall through to the browser's
    // default paste so undo/redo and IME behavior stay untouched.
    const pasted = e.clipboardData?.getData("text/plain") ?? "";
    if (pasted) {
      const { cleaned, removedCount } = stripInvisibleUnicode(pasted);
      // CC 2.1.280 — record a large paste (the cleaned text that actually
      // lands) so send() can mark it as `inline_pastes` for the model. The
      // range is placed by the layout effect once the text change lands; a
      // textarea stores CRLF as LF, so measure the normalized text.
      if (isLargePaste(cleaned)) {
        const start = e.currentTarget.selectionStart ?? value.length;
        pendingPasteRef.current = {
          text: cleaned.replace(/\r\n?/g, "\n"),
          start,
          end: e.currentTarget.selectionEnd ?? start,
        };
      }
      if (removedCount > 0) {
        e.preventDefault();
        const el = taRef.current;
        // Prefer `execCommand("insertText", …)`: it goes through the real
        // native text-insertion path (dispatching a genuine `input` event
        // our `onChange` already handles), which — unlike `applyEdit`'s
        // `setValue` — keeps the browser's undo/redo stack intact. Fall
        // back to `applyEdit` in case `execCommand` is unavailable/refused
        // (deprecated API; still universally supported in the Chromium
        // Claudius targets, but the fallback keeps this from being a hard
        // dependency).
        el?.focus();
        const inserted =
          typeof document.execCommand === "function" && document.execCommand("insertText", false, cleaned);
        if (!inserted) {
          const start = el?.selectionStart ?? value.length;
          const end = el?.selectionEnd ?? value.length;
          applyEdit(start, end, cleaned, cleaned.length);
        }
        noteInvisibleStrip(removedCount);
      }
    }
  }

  function removeImageById(id: string) {
    setImages((prev) => {
      const target = prev.find((p) => p.id === id);
      if (!target) return prev;
      // Strip `[Image #N]` and a single neighboring space (prefer the trailing
      // one Claude Code inserts after the token).
      setValue((cur) => stripImageToken(cur, target.ordinal));
      return prev.filter((p) => p.id !== id);
    });
  }

  // `!`-mode visual / behavioural flag — drives the chip, monospace font,
  // placeholder swap, and the keyword-hint suppression below. Hoisted up
  // here so the keyword-hint derivation can consult it; the JSX render
  // path re-reads the same identifier further down.
  const isBashMode = value.startsWith("!");

  // First trigger word present in the draft — drives the dismissible footer
  // hint. We surface it in two states: `active` (still nudging) and `ignored`
  // (user clicked away, but the row stays put with an undo affordance for
  // hints that opt into the restore flow via `ignoredLabel`). `dismissedHints`
  // resets on send (below), so the "for this prompt" scope is automatic.
  // Skipped entirely in `!`-mode — the hints are model-prompt nudges and have
  // no meaning when the input is a shell command.
  const detectedHint = isBashMode
    ? null
    : KEYWORD_HINTS.find((h) => h.pattern.test(value)) ?? null;
  const hintState: "active" | "ignored" | null = detectedHint
    ? dismissedHints.has(detectedHint.id)
      ? detectedHint.ignoredLabel
        ? "ignored"
        : null
      : "active"
    : null;

  // While the turn is running, point users at how their next message is
  // handled. Once at least one message is actually queued, switch the copy to
  // remind them the visible QueueIndicator above is editable — parity with the
  // TUI's "Press up to edit queued messages" nudge, retargeted at our richer
  // panel (Claudius doesn't bind plain ArrowUp to queue-edit).
  const queueHint = pending
    ? queuedCount > 0
      ? `${queuedCount} queued · edit above`
      : "Send queues until current response finishes"
    : "";

  return (
    <div className="border-t border-[var(--border)] bg-[var(--panel)] px-4 py-3">
      {sudoPrompt ? (
        <SudoPasswordModal
          command={sudoPrompt.command}
          running={bashRunning}
          onCancel={() => setSudoPrompt(null)}
          onSubmit={(password) => {
            // Defer the run so the modal can unmount synchronously — keeps
            // focus return cleaner. The password is dropped from React
            // state immediately; only the in-flight closure holds it.
            setSudoPrompt(null);
            void runBashCommand(sudoPrompt.command, password);
          }}
        />
      ) : null}
      {/* Whole-chat drop overlay. Portal'd into the chat-area container so it
          sits above tabs, banners, the message list, and the composer in one
          shot. Pointer-events: none — the underlying chat-area listener is
          what actually receives the drop. Requires the chat-area element to
          be `position: relative` (set in app/[workspaceId]/page.tsx). */}
      {wideDropTarget && dragOver && chatAreaRef.current
        ? createPortal(
            <div
              data-testid="prompt-wide-drop-overlay"
              className="pointer-events-none absolute inset-0 z-50 flex items-center justify-center bg-[var(--accent)]/8"
            >
              <div className="m-4 flex h-full w-full items-center justify-center rounded-2xl border-2 border-dashed border-[var(--accent)]">
                <div className="rounded-lg bg-[var(--panel)]/95 px-4 py-2 text-sm font-medium text-[var(--accent)] shadow-lg backdrop-blur-sm">
                  Drop files to attach
                </div>
              </div>
            </div>,
            chatAreaRef.current,
          )
        : null}
      <div className="relative mx-auto max-w-[var(--chat-col)]">
        {images.length > 0 && (
          <div
            data-testid={`${testIdPrefix}-attachments`}
            className="mb-2 flex flex-wrap gap-2 rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 p-2"
          >
            {images.map((img, i) => (
              <div key={i} className="relative">
                <button
                  type="button"
                  onClick={() => setLightbox(img)}
                  title={`Click to zoom · [Image #${img.ordinal}]`}
                  className="block overflow-hidden rounded-md border border-[var(--border)] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)]"
                >
                  {/* eslint-disable-next-line @next/next/no-img-element */}
                  <img
                    src={`data:${img.mediaType};base64,${img.data}`}
                    alt=""
                    className="h-14 w-14 object-cover transition hover:brightness-110"
                  />
                </button>
                <button
                  onClick={() => removeImageById(img.id)}
                  className="absolute -right-1.5 -top-1.5 rounded-full border border-[var(--border)] bg-[var(--panel)] p-0.5 text-[var(--muted)] hover:text-red-400"
                  title={`Remove [Image #${img.ordinal}]`}
                >
                  <X className="h-3 w-3" />
                </button>
                <span className="pointer-events-none absolute -bottom-1 left-1/2 -translate-x-1/2 rounded bg-[var(--panel)] px-1 text-[9px] font-mono text-[var(--muted)]">
                  #{img.ordinal}
                </span>
              </div>
            ))}
            <span className="self-center text-[10px] text-[var(--muted)]">
              {images.length} image{images.length === 1 ? "" : "s"} attached
            </span>
          </div>
        )}
        {lightbox && (
          <ImageLightbox
            src={`data:${lightbox.mediaType};base64,${lightbox.data}`}
            label={`Image #${lightbox.ordinal}`}
            onClose={() => setLightbox(null)}
          />
        )}

        {/*
          Drag-up resize handle. Sits flush above the composer's rounded
          frame, full-width, ns-resize cursor, with a subtle dashed
          indicator on hover. Pull up to grow the textarea, down to
          shrink. Double-click to reset to the default height. Persists
          to localStorage.
         */}
        <div
          role="separator"
          aria-orientation="horizontal"
          aria-label="Resize composer"
          aria-valuemin={MIN_MAX_PX}
          aria-valuemax={Math.floor((typeof window !== "undefined" ? window.innerHeight : 800) * HARD_CAP_VH)}
          aria-valuenow={userMaxPx ?? DEFAULT_MAX_PX}
          tabIndex={0}
          onMouseDown={onResizeHandleDown}
          onDoubleClick={onResizeHandleDoubleClick}
          onKeyDown={(e) => {
            // Keyboard a11y: arrow keys nudge by 24px, double-press to reset.
            if (e.key === "ArrowUp" || e.key === "ArrowDown") {
              e.preventDefault();
              const ta = taRef.current;
              const cur = userMaxPx ?? (ta ? ta.getBoundingClientRect().height : DEFAULT_MAX_PX);
              const cap = Math.max(MIN_MAX_PX + 1, Math.floor(window.innerHeight * HARD_CAP_VH));
              const delta = e.key === "ArrowUp" ? 24 : -24;
              const next = Math.max(MIN_MAX_PX, Math.min(cap, cur + delta));
              setUserMaxPx(next);
              try {
                window.localStorage.setItem(STORAGE_KEY, String(next));
              } catch {
                // ignore
              }
              requestAnimationFrame(() => autosize());
            }
          }}
          data-testid={`${testIdPrefix}-resize-handle`}
          title="Drag to resize · double-click to reset"
          className="group mx-auto h-2 w-full cursor-ns-resize select-none"
        >
          <div className="mx-auto h-[2px] w-12 rounded-full bg-[var(--border)] transition group-hover:bg-[var(--accent)]/60 group-focus-visible:bg-[var(--accent)]/60" />
        </div>
        <div
          // When the chat-area-wide drop zone is active, inner drag handlers
          // would double-fire (drop event bubbles up to the chat-area listener
          // too) and populate the same attachments twice. Skip them in that
          // mode and rely entirely on the wide listener + portal overlay.
          onDragOver={wideDropTarget ? undefined : (e) => {
            e.preventDefault();
            setDragOver(true);
          }}
          onDragLeave={wideDropTarget ? undefined : () => setDragOver(false)}
          onDrop={wideDropTarget ? undefined : onDrop}
          // `/color` sets a per-session border accent. Applied inline (not via a
          // Tailwind arbitrary class) so the color reliably wins over the
          // border-color utility in both idle and focus states. Border-only, so
          // it never touches text/caret legibility. Drag-over and bash mode keep
          // their own border treatment, so defer to them.
          style={
            promptColor && !(!wideDropTarget && dragOver) && !isBashMode
              ? ({ borderColor: promptColor } as CSSProperties)
              : undefined
          }
          className={cn(
            "flex items-end gap-2 rounded-2xl border bg-[var(--panel-2)] px-3 py-2 transition",
            !wideDropTarget && dragOver
              ? "border-[var(--accent)] bg-[var(--accent)]/5"
              : isBashMode
                ? "border-amber-500/60 focus-within:border-amber-500"
                : "border-[var(--border)] focus-within:border-[var(--accent)]/60",
          )}
        >
          {isBashMode ? (
            <span
              data-testid={`${testIdPrefix}-bash-chip`}
              title="Bash mode — Enter runs locally, not as a prompt"
              className="flex h-7 shrink-0 items-center gap-1 rounded-md border border-amber-500/40 bg-amber-500/10 px-2 font-mono text-[11px] font-semibold uppercase tracking-wide text-amber-400"
            >
              {bashRunning ? <Hourglass className="h-3 w-3 animate-spin" /> : null}
              bash
            </span>
          ) : null}
          <button
            type="button"
            title="Attach file — images embed inline, other files are inserted as @path mentions"
            onClick={() => {
              const inp = document.createElement("input");
              inp.type = "file";
              // No `accept` filter — the picker mirrors the drag-drop contract:
              // images travel inline as base64, any other file is inserted as
              // an `@path` mention (cropped to cwd-relative when inside the
              // workspace; absolute otherwise). Locking the picker to
              // `image/*` greyed out everything else, even though the drop
              // path supports them.
              inp.multiple = true;
              inp.onchange = () => {
                if (inp.files) void ingestFiles(Array.from(inp.files));
              };
              inp.click();
            }}
            className="flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-[var(--muted)] hover:bg-[var(--panel)]"
          >
            <Paperclip className="h-4 w-4" />
          </button>
          <textarea
            ref={taRef}
            data-testid={`${testIdPrefix}-input`}
            // CC 2.1.216 (F2) — let the composer flip to RTL when the user
            // types Arabic/Hebrew/Persian, while staying LTR for English/code.
            dir="auto"
            spellCheck={spellcheckEnabled}
            value={value}
            onCompositionStart={() => {
              composingRef.current = true;
            }}
            onCompositionEnd={() => {
              composingRef.current = false;
            }}
            onChange={(e) => {
              const next = e.target.value;
              // A real keystroke — block the seed-from-server effect from
              // overwriting the user's input if the GET resolves late.
              userTypedRef.current = true;
              // The user is acting on the restored message — the hint did its job.
              if (sendFailed) setSendFailed(null);
              // CC 2.1.332 — "stop and say why when you edit it". Each
              // transcript rewrote the box as `baseRef + text`, so a word typed
              // or deleted while dictating was lost on the next one. An edit
              // now stops dictation, drops the transcript still in flight, and
              // keeps the text as it is (the footer notice says so).
              // CC 2.1.335 — an edit while a Send is held for dictation to
              // finish cancels that Send: the hold is cleared first (so
              // dictation ending can't dispatch the half-edited text), and the
              // box stays as a draft.
              if (heldVoiceSendRef.current) cancelHeldVoiceSend();
              if (voice.listening) voice.stop({ discardTranscript: true, notice: { kind: "edited" } });
              // CC 2.1.332 — editing a recalled prompt no longer exits history
              // browsing: re-stashing the edit on the next Cmd/Ctrl+↑ lost the
              // unsent draft, and Cmd/Ctrl+↓ couldn't bring it back. The next
              // step picks the edit up from `value` (`stepPromptHistory`).
              // Atomic-token cleanup: any token present in the prior value but
              // gone (or partially mangled) in the new value drops its image.
              if (!composingRef.current) {
                const before = extractOrdinals(value);
                const after = extractOrdinals(next);
                const dropped: number[] = [];
                for (const ord of before) if (!after.has(ord)) dropped.push(ord);
                if (dropped.length > 0) {
                  setImages((prev) => prev.filter((img) => !dropped.includes(img.ordinal)));
                  // Auto-complete partial deletions: anything left of a dropped
                  // token's bracket fragments gets cleaned up too.
                  let cleaned = next;
                  for (const ord of dropped) {
                    cleaned = cleaned.replace(new RegExp(`\\[Image #${ord}[^\\]]*$`), "");
                    cleaned = cleaned.replace(new RegExp(`^[^\\[]*Image #${ord}\\]`), "");
                  }
                  setValue(cleaned);
                  refreshPickerState(cleaned, cleaned.length);
                  autosize();
                  return;
                }

                // Markdown bullet auto-insert: a freshly-typed space following
                // a lone `* ` at the start of a (possibly indented) line gets
                // swapped for the bullet glyph. Guarded by a single-char
                // insertion check so pastes and programmatic edits don't
                // surprise the user.
                const caret = e.target.selectionStart ?? next.length;
                if (next.length === value.length + 1 && next[caret - 1] === " ") {
                  const lineStart = next.lastIndexOf("\n", caret - 1) + 1;
                  const beforeCaret = next.slice(lineStart, caret);
                  const m = /^(\s*)\* $/.exec(beforeCaret);
                  if (m) {
                    const indent = m[1];
                    const replaced =
                      next.slice(0, lineStart) + indent + `${BULLET_GLYPH} ` + next.slice(caret);
                    setValue(replaced);
                    refreshPickerState(replaced, caret);
                    // No length change → caret stays at `caret` natively; we
                    // still re-pin to defend against browsers that reset the
                    // selection when the controlled value swaps.
                    requestAnimationFrame(() => {
                      taRef.current?.setSelectionRange(caret, caret);
                      autosize();
                    });
                    return;
                  }
                }

                // Emoji shortcode auto-complete (Claude Code 2.1.217 parity):
                // typing the closing `:` of a known shortcode (e.g. finishing
                // ":heart:") immediately swaps the whole `:name:` token for the
                // emoji glyph. Same single-char-insertion guard as the bullet
                // auto-insert above, so pastes/programmatic edits are inert;
                // gated by emojiCompletionEnabled so the setting fully covers
                // both this and the suggestion picker below.
                if (emojiCompletionEnabled && next.length === value.length + 1 && next[caret - 1] === ":") {
                  const beforeColon = next.slice(0, caret - 1);
                  const shortcodeMatch = /(^|\s):([a-zA-Z0-9_+-]+)$/.exec(beforeColon);
                  const emoji = shortcodeMatch ? lookupEmojiShortcode(shortcodeMatch[2]) : undefined;
                  if (shortcodeMatch && emoji) {
                    const tokenStart = shortcodeMatch.index + shortcodeMatch[1].length;
                    const replaced = next.slice(0, tokenStart) + emoji + next.slice(caret);
                    const pos = tokenStart + emoji.length;
                    setValue(replaced);
                    refreshPickerState(replaced, pos);
                    requestAnimationFrame(() => {
                      taRef.current?.setSelectionRange(pos, pos);
                      autosize();
                    });
                    return;
                  }
                }
              }
              setValue(next);
              refreshPickerState(next, e.target.selectionStart ?? next.length);
              autosize();
            }}
            onKeyDown={onKeyDown}
            // CC 2.1.347 — the open @ and / menus follow the caret only
            // within the token being typed (re-searching with the part before
            // the caret). Moving onto any other token, a completed mention
            // included, or off every token closes them, so their rows never
            // belong to a word the caret left and Enter/Tab can't rewrite it.
            // Only an open menu follows; a closed one (e.g. over a recalled
            // prompt, CC 2.1.300) stays closed until the next edit.
            onSelect={(e) => {
              if (composingRef.current) return;
              const el = e.currentTarget;
              const collapsed = el.selectionStart === el.selectionEnd;
              const caret = el.selectionStart ?? el.value.length;
              const atTok = collapsed ? followCaretToken(el.value, caret, "@", atTokenStartRef.current) : null;
              setAtQuery((prev) => (prev == null ? prev : atTok));
              const slashTok = collapsed ? followCaretToken(el.value, caret, "/", slashTokenStartRef.current) : null;
              if (slashTok == null) {
                setPickerOpen(false);
                setSlashQuery(null);
                setSlashAtStart(false);
              } else {
                setSlashQuery((prev) => (prev == null ? prev : slashTok));
              }
            }}
            onPaste={onPaste}
            rows={1}
            disabled={inputDisabled || bashRunning}
            placeholder={
              placeholder ??
              (!mounted || ready
                ? pending
                  ? "Queue a follow-up — Shift+Enter for newline"
                  : "Message Claudius — / for commands, @ for files/agents, drop or paste images, ! for shell"
                : "Starting session…")
            }
            // In bash mode we drop to a monospace font so a long pipeline
            // reads like terminal input. The leading `!` itself is included
            // in the textarea value (no leading-character trick) so the
            // user can backspace it to leave bash mode naturally.
            // Font size tracks `--chat-text` (Settings > Chat size, plus the
            // viewport clamp above 1536px) so the text you type is the same
            // size as the text you read -- a fixed `text-sm` here left the
            // composer illegibly small next to a scaled-up transcript.
            // `leading` is a unitless ratio for the same reason: `leading-6`
            // would clip descenders once the font passed 24px. 1.7 reproduces
            // the previous 14px/24px line box at the default size.
            className={cn(
              "flex-1 resize-none bg-transparent leading-[1.7] text-[var(--foreground)] placeholder:text-[var(--muted)]/70 focus:outline-none disabled:cursor-not-allowed",
              isBashMode
                ? "font-mono text-[length:calc(var(--chat-text)*0.93)]"
                : "text-[length:var(--chat-text)]",
            )}
          />
          {voice.supported && (
            <button
              type="button"
              data-testid={`${testIdPrefix}-mic`}
              // CC 2.1.347 — "[VSCode] Fixed the microphone button looking
              // ready before it was recording, so that your first words were
              // lost". `listening` turns true on click, but audio only flows
              // once the mic is granted and wired to the recorder
              // (`recording`). Until then the button shows a neutral
              // "starting" spinner instead of the red recording look.
              data-state={voice.recording ? "recording" : voice.listening ? "starting" : "idle"}
              onClick={toggleVoice}
              // CC 2.1.347 — busy while the mic is still being acquired.
              aria-busy={voice.listening && !voice.recording}
              // Hover title surfaces the last voice error so silent
              // failures (denied permission, no Claude.ai account,
              // upstream drop) don't look like a broken button. The
              // error stays visible until the next successful start().
              title={
                voice.error
                  ? `Voice: ${voice.error}`
                  : voice.recording
                    ? "Stop dictation"
                    : voice.listening
                      ? "Starting microphone… Click to cancel."
                      : voice.notice
                      ? `${voice.notice} Click to dictate again.`
                      : "Voice dictation"
              }
              aria-describedby={
                voice.notice && !voice.listening && !sendFailedNotice && !invisibleNotice
                  ? `${testIdPrefix}-voice-stop-notice`
                  : undefined
              }
              className={cn(
                "flex h-7 w-7 shrink-0 items-center justify-center rounded-md",
                voice.recording
                  ? "bg-red-500/90 text-white animate-pulse"
                  : voice.listening
                    ? "text-[var(--foreground)] bg-[var(--panel)]"
                    : voice.error || voice.notice
                      ? "text-amber-500 hover:bg-[var(--panel)]"
                      : "text-[var(--muted)] hover:bg-[var(--panel)]",
              )}
            >
              {voice.recording ? (
                <MicOff className="h-3.5 w-3.5" />
              ) : voice.listening ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <Mic className="h-3.5 w-3.5" />
              )}
            </button>
          )}
          {pending && (
            <button
              type="button"
              onClick={() => submit()}
              disabled={!ready || sendDisabled || voiceSendHeld || (!value.trim() && images.length === 0)}
              className={cn(
                "flex h-8 shrink-0 items-center gap-1 rounded-full border border-[var(--accent)]/40 bg-[var(--accent)]/15 px-3 text-xs text-[var(--accent)]",
                "hover:bg-[var(--accent)]/25 active:scale-95 transition",
                "disabled:opacity-40 disabled:cursor-not-allowed",
              )}
              title="Queue — sends after current response"
            >
              <Hourglass className="h-3.5 w-3.5" />
              Queue
            </button>
          )}
          {pending ? (
            <button
              data-testid={`${testIdPrefix}-interrupt`}
              onClick={onInterrupt}
              className={cn(
                "flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-red-500/90 text-white",
                "hover:bg-red-500 active:scale-95 transition",
              )}
              title="Interrupt"
            >
              <Square className="h-3.5 w-3.5" fill="currentColor" />
            </button>
          ) : (
            <button
              data-testid={`${testIdPrefix}-send`}
              onClick={() => submit()}
              disabled={!ready || sendDisabled || voiceSendHeld || (!value.trim() && images.length === 0)}
              className={cn(
                "flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-[var(--accent)] text-white",
                "hover:opacity-90 active:scale-95 transition",
                "disabled:opacity-40 disabled:cursor-not-allowed",
              )}
              title={voiceSendHeld ? "Sending once dictation finishes…" : "Send"}
            >
              <ArrowUp className="h-4 w-4" />
            </button>
          )}
        </div>

        {!disableSlash && pickerOpen && atQuery == null && emojiQuery == null && (
          <SlashCommandPicker
            value={`/${slashQuery ?? ""}`}
            sdkSlashCommands={slashCommands}
            sdkSkills={skills}
            sdkRichCommands={sdkRichCommands}
            onSelect={(cmd) => insertSlashCommand(cmd)}
            captureEnter={slashAtStart}
            onClose={() => {
              setPickerOpen(false);
              setSlashQuery(null);
              setSlashAtStart(false);
            }}
          />
        )}

        {!disableSlash && slashArg != null && !pickerOpen && atQuery == null && emojiQuery == null && (
          <SlashArgPicker
            command={slashArg.command}
            partial={slashArg.partial}
            options={slashArgOpts}
            onPick={insertSlashArg}
            onClose={() => setSlashArg(null)}
          />
        )}

        {atQuery != null && (
          <AtMentionPicker
            query={atQuery}
            cwd={cwd}
            sessionId={sessionId}
            onSelect={(rel) => insertAtMention(rel)}
            onClose={() => setAtQuery(null)}
            onNoRows={setAtNoRowsFor}
            onUnmatchedEnter={() =>
              applyEnter(taRef.current?.selectionStart ?? value.length, { shiftKey: false, repeat: false })
            }
          />
        )}

        {atQuery == null && emojiQuery != null && (
          <EmojiShortcodePicker
            query={emojiQuery}
            onSelect={(name) => insertEmojiShortcode(name)}
            onClose={() => setEmojiQuery(null)}
          />
        )}

        {/* Footer chrome (status notices / keyword hint / queue nudge / char
            count) rides `--chat-text` like the textarea above it, at the
            11/14 ratio it used to sit at against the old fixed `text-sm`
            composer. Scaling the input but not this row left the hint
            unreadable under a scaled-up composer. Its icons are sized in `em`
            for the same reason. */}
        <div
          className="mt-1.5 flex items-center justify-between px-1 text-[var(--muted)]/70"
          style={{ fontSize: "calc(var(--chat-text) * 0.79)" }}
        >
          {voiceSendHeld ? (
            // CC 2.1.335 — a Send held until dictation's final transcript
            // lands (see `holdSendForDictation`); says why nothing left yet.
            <span
              role="status"
              data-testid={`${testIdPrefix}-voice-send-held`}
              className="flex items-center gap-1.5 text-[var(--accent)]"
            >
              <Mic className="h-[1.1em] w-[1.1em] shrink-0" aria-hidden />
              <span>Finishing dictation…</span>
            </span>
          ) : sendFailedNotice ? (
            <span
              role="status"
              data-testid={`${testIdPrefix}-send-failed-notice`}
              className="flex items-center gap-1.5 text-amber-400"
            >
              <span>{sendFailedNotice}</span>
            </span>
          ) : invisibleNotice ? (
            <span data-testid={`${testIdPrefix}-invisible-unicode-notice`} className="flex items-center gap-1.5">
              <span>{invisibleNotice}</span>
            </span>
          ) : voice.notice && !voice.listening ? (
            // CC 2.1.307 parity — "[VSCode] notice on the microphone button
            // when voice dictation stops by itself, saying why and that the
            // text so far is kept". Footer status slot, same idiom as the
            // send-failed notice. Ranked after the short-lived invisible-
            // Unicode warning so a paste warning is never masked. The mic
            // turns amber and carries the same text in its title
            // (aria-describedby points here). CC 2.1.309 — the same slot
            // carries the certificate-failure hint when dictation couldn't
            // connect (e.g. behind a TLS-inspecting proxy).
            <span
              role="status"
              id={`${testIdPrefix}-voice-stop-notice`}
              data-testid={`${testIdPrefix}-voice-stop-notice`}
              className="flex min-w-0 items-center gap-1.5 text-amber-400"
            >
              <MicOff className="h-[1.1em] w-[1.1em] shrink-0" aria-hidden />
              <span className="truncate" title={voice.notice}>{voice.notice}</span>
              <button
                type="button"
                data-testid={`${testIdPrefix}-voice-stop-notice-dismiss`}
                onClick={voice.dismissNotice}
                title="Dismiss"
                className="shrink-0 text-[var(--muted)]/70 hover:text-[var(--foreground)]"
              >
                · dismiss
              </button>
            </span>
          ) : hintState === "active" && detectedHint ? (
            <button
              type="button"
              data-testid={`${testIdPrefix}-keyword-hint-active`}
              onClick={() => setDismissedHints((d) => new Set(d).add(detectedHint.id))}
              title="Dismiss this hint"
              className="flex items-center gap-1 rounded text-[var(--accent)] hover:text-[var(--foreground)]"
            >
              {/* CC 2.1.282 — plain keyword hint, no Sparkles glimmer. */}
              <span>{detectedHint.label}</span>
              <span className="text-[var(--muted)]/70">· ignore</span>
            </button>
          ) : hintState === "ignored" && detectedHint?.ignoredLabel ? (
            <button
              type="button"
              data-testid={`${testIdPrefix}-keyword-hint-ignored`}
              onClick={() =>
                setDismissedHints((d) => {
                  const next = new Set(d);
                  next.delete(detectedHint.id);
                  return next;
                })
              }
              title="Restore this hint"
              className="flex items-center gap-1 rounded text-[var(--muted)] hover:text-[var(--foreground)]"
            >
              <span>{detectedHint.ignoredLabel}</span>
              <span className="text-[var(--muted)]/70">· undo</span>
            </button>
          ) : (
            <span className="flex items-center gap-1.5">
              <span>{queueHint}</span>
              {/* CC 2.1.312 — "Added click to send: clicking the 'to send
                  now' hint under a queued message sends it right away, as
                  its key does". The hint names the send-now key and a click
                  runs that key's action (Ctrl+Enter flushes every queued
                  message into the running turn). The per-row "Send now" in
                  the queue strip still sends just one. Falls back to the
                  first-only send when a host wires no send-all handler. */}
              {pending && queuedCount > 0 && (onSendAllQueuedNow || onSendQueuedNow) ? (
                <button
                  type="button"
                  data-testid={`${testIdPrefix}-queue-send-now-hint`}
                  onClick={onSendAllQueuedNow ?? onSendQueuedNow}
                  title={
                    onSendAllQueuedNow
                      ? "Send all queued messages now (Ctrl+Enter) — running tools move to the background"
                      : "Send the first queued message now instead of waiting"
                  }
                  className="text-[var(--muted)] underline decoration-dotted underline-offset-2 hover:text-[var(--foreground)]"
                >
                  {onSendAllQueuedNow ? "· Ctrl+Enter to send now" : "· send now"}
                </button>
              ) : null}
            </span>
          )}
          <span className="flex items-center gap-2">
            {images.length > 0 && (
              <span className="flex items-center gap-1">
                <ImageIcon className="h-[1.1em] w-[1.1em]" /> {images.length}
              </span>
            )}
            <span className="font-mono">{value.length} chars</span>
          </span>
        </div>
      </div>
    </div>
  );
}

/**
 * One-shot sudo password modal. Opens when the user types `!sudo …` (or
 * clicks Execute on a ```bash code fence whose first token is sudo). The
 * password lives only in the input ref + the in-flight closure passed to
 * `onSubmit`; we deliberately don't store it in React state OR localStorage
 * — closing the modal drops it from memory immediately.
 *
 * Render shape: a centred overlay using the existing Tailwind theme tokens.
 * Esc cancels, Enter submits, the input takes focus on mount. While the
 * command is in flight (`running`), Run is disabled and the input is
 * read-only so a stray double-Enter can't re-send.
 */
function SudoPasswordModal({
  command,
  running,
  onSubmit,
  onCancel,
}: {
  command: string;
  running: boolean;
  onSubmit: (password: string) => void;
  onCancel: () => void;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    inputRef.current?.focus();
  }, []);
  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Enter sudo password"
      data-testid="prompt-sudo-modal"
      className="fixed inset-0 z-[60] flex items-center justify-center bg-black/40 backdrop-blur-sm"
      onClick={(e) => {
        // Click-outside cancels — matches the rest of the app's modal feel.
        if (e.target === e.currentTarget) onCancel();
      }}
    >
      <div className="mx-4 w-full max-w-md rounded-2xl border border-[var(--border)] bg-[var(--panel)] p-4 shadow-xl">
        <div className="mb-2 text-sm font-semibold">Run with sudo</div>
        <div
          className="mb-3 max-h-24 overflow-auto rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-[12px] text-[var(--foreground)]"
          title="Command to run with sudo"
        >
          {command}
        </div>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            const v = inputRef.current?.value ?? "";
            if (!v) return;
            onSubmit(v);
            // Best-effort: zero out the field so the password isn't sitting
            // in the DOM after the modal unmounts. The form-state path also
            // hands the value off; this is purely a defense-in-depth.
            if (inputRef.current) inputRef.current.value = "";
          }}
        >
          <input
            ref={inputRef}
            type="password"
            autoComplete="off"
            data-testid="prompt-sudo-password"
            disabled={running}
            placeholder="Password"
            // 1Password / Keychain autofill on a password field that lives
            // outside a real login form is more annoying than helpful here —
            // hint to skip via the standard attribute.
            data-1p-ignore="true"
            data-lpignore="true"
            className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-sm text-[var(--foreground)] focus:border-[var(--accent)] focus:outline-none disabled:cursor-not-allowed disabled:opacity-60"
            onKeyDown={(e) => {
              if (e.key === "Escape") onCancel();
            }}
          />
          <div className="mt-3 flex items-center justify-end gap-2">
            <button
              type="button"
              onClick={onCancel}
              className="rounded-md px-3 py-1 text-sm text-[var(--muted)] hover:text-[var(--foreground)]"
            >
              Cancel
            </button>
            <button
              type="submit"
              disabled={running}
              data-testid="prompt-sudo-run"
              className="rounded-md border border-amber-500/40 bg-amber-500/15 px-3 py-1 text-sm font-medium text-amber-300 hover:bg-amber-500/25 disabled:opacity-50"
            >
              {running ? "Running…" : "Run"}
            </button>
          </div>
        </form>
        <div className="mt-2 text-[11px] text-[var(--muted)]">
          The password is sent once over a local request and never persisted.
        </div>
      </div>
    </div>
  );
}
