"use client";

import { useEffect, useMemo, useRef, useState } from "react";
import { ArrowRight, Check, CheckSquare, Minus, Pencil, Wrench, X } from "lucide-react";
import { cn } from "@/lib/utils/cn";
import { isTypingInField } from "@/lib/client/typing-focus";
import { useChatPaneActiveRef } from "@/lib/client/chat-pane";
import { readBridgeOnClient } from "@/lib/client/useElectron";
import { resolveDroppedPath } from "@/lib/client/file-paths";
import { stripInvisibleUnicode } from "@/lib/shared/invisible-unicode";
import type { AskAnswer, AskUserQuestionEvent } from "@/lib/shared/events";
import { isImeComposing } from "@/lib/client/key-match";
import { useBackdropDismiss } from "@/lib/client/backdrop-dismiss";
import { answerDigitIndex, arrowOutOfOther, enterPickLabel } from "@/lib/client/question-keys";

type Props = {
  request: AskUserQuestionEvent;
  onSubmit: (answers: AskAnswer[]) => void | Promise<void>;
  /**
   * Explicit cancel — sends empty answers and the SDK treats it as decline.
   * The X button in the header is the only path that calls this.
   */
  onCancel: () => void | Promise<void>;
  /**
   * Hide the modal locally without sending a reply, leaving the request
   * pending so the user can return to it. When provided, Esc and the
   * click-outside gesture call this instead of `onCancel` so the user can
   * never lose the question by mistake. Falls back to `onCancel` if not
   * provided (backwards-compatible).
   */
  onMinimize?: () => void;
  /**
   * Resolved label of the session this question belongs to (matches the
   * SessionTabs strip). Surfaced in the header so the user can tell which
   * tab fired the question while the overlay is covering the tab strip.
   * Optional — the dev preview pages pass nothing and the chip simply hides.
   */
  sessionLabel?: string | null;
  /**
   * Render as an in-flow transcript card instead of a fixed modal overlay.
   * Inline mode drops the backdrop, click-outside dismissal, and the global
   * keyboard listener (the composer stays focusable alongside it, so grabbing
   * window keydown — Escape especially — would hijack the user's typing).
   * The option buttons are native <button>s, so Enter/Space still activate a
   * focused option; only the arrow/digit list-nav shortcuts are dropped.
   */
  inline?: boolean;
};

/**
 * Per-question working state. We hold either:
 *   - `selectedLabels`: the picked option label(s) — for single-select this
 *     is at most one entry; for multi-select it can be many.
 *   - `custom`: free-text "Other" — set when the user picks the Other row,
 *     and pushed in addition to selectedLabels.
 */
type Working = {
  selectedLabels: string[];
  custom: string;
  showOther: boolean;
};

function emptyWorking(): Working {
  return { selectedLabels: [], custom: "", showOther: false };
}

export function AskUserQuestionPrompt({
  request,
  onSubmit,
  onCancel,
  onMinimize,
  sessionLabel,
  inline = false,
}: Props) {
  // Soft dismissal — Esc / click-outside / minimize button. Falls back to
  // `onCancel` for older call sites that don't pass `onMinimize`.
  const dismiss = onMinimize ?? onCancel;
  // Click outside hides the modal. We prefer minimize (recoverable) over
  // cancel (sends empty answers) so an accidental click can't throw away the
  // question while the agent is still waiting. CC 2.1.330 — a selection
  // dragged out of the Other field onto the backdrop isn't a click outside.
  const backdropDismiss = useBackdropDismiss(() => void dismiss());
  const [active, setActive] = useState(0);
  const [working, setWorking] = useState<Working[]>(() =>
    request.questions.map(() => emptyWorking()),
  );
  const [focusedOption, setFocusedOption] = useState(0);
  const otherInputRef = useRef<HTMLTextAreaElement>(null);
  const otherInlineInputRef = useRef<HTMLTextAreaElement>(null);
  // Bumped by a paste that lands outside the Other textarea, to move focus
  // into it even when Other was already open (CC 2.1.314, see `onPaste`).
  const [focusOtherNonce, setFocusOtherNonce] = useState(0);

  const total = request.questions.length;
  const q = request.questions[active];
  const w = working[active] ?? emptyWorking();
  const focusedOptionPreview =
    q.options[focusedOption]?.preview ?? q.options[0]?.preview ?? "";

  // Right pane mode decides what fills the column next to the options list.
  // - "preview": one of the question's options has preview HTML — render it.
  // - "other": no previews, but the user picked "Other" — give them a roomy
  //   textarea on the right instead of a cramped input under the Other row.
  // - "empty": nothing to show; the options list expands to full width so we
  //   don't leave the right half visibly blank.
  const hasPreview = q.options.some((o) => !!o.preview);
  const rightMode: "preview" | "other" | "empty" = hasPreview
    ? "preview"
    : w.showOther
    ? "other"
    : "empty";

  // Reset focus into the option list when the active question changes.
  // "Store previous props" pattern — the React 19 way to reset state on
  // prop/state change without a setState-in-effect cascade.
  // https://react.dev/reference/react/useState#storing-information-from-previous-renders
  // CC 2.1.330 — "answered questions reopen on your pick": going back to a
  // question highlights its picked option rather than option 0.
  const [lastActive, setLastActive] = useState(active);
  if (lastActive !== active) {
    setLastActive(active);
    const picked = working[active]?.selectedLabels ?? [];
    setFocusedOption(Math.max(0, q.options.findIndex((o) => picked.includes(o.label))));
  }

  // Focus the Other input when revealed (or after a paste was routed into
  // it). Whichever textarea is actually laid out: the right pane's on md+,
  // the inline one under the Other row on narrow screens.
  useEffect(() => {
    if (!w.showOther) return;
    const visible = [otherInputRef.current, otherInlineInputRef.current].find(
      (el) => el && el.offsetParent !== null,
    );
    const el = visible ?? otherInputRef.current;
    el?.focus();
    // Caret at the end, so text routed in from an option row (a paste, or
    // the first typed key, CC 2.1.339) is followed by what comes next.
    el?.setSelectionRange(el.value.length, el.value.length);
  }, [w.showOther, focusOtherNonce]);

  /**
   * CC 2.1.314 parity — "Fixed pasted text … being lost in Claude's question
   * dialog unless the 'Other' row had focus". With focus on an option row (a
   * button), a paste had nowhere to go. Route it into "Other": open it (as
   * picking Other does — single-select drops the other pick) and append the
   * text. Pastes inside a text field are left to that field.
   */
  function onPaste(e: React.ClipboardEvent<HTMLDivElement>) {
    const t = e.target as HTMLElement | null;
    if (t && (t.tagName === "TEXTAREA" || t.tagName === "INPUT" || t.isContentEditable)) return;
    // Same clean-up as the composer's paste: LF line ends (a textarea stores
    // CRLF as LF, so raw CRLF state would fight the controlled value) and no
    // invisible Unicode in text that goes to the model.
    const text = stripInvisibleUnicode(e.clipboardData.getData("text/plain").replace(/\r\n?/g, "\n")).cleaned;
    if (!text) return;
    e.preventDefault();
    appendToOther(text);
  }

  /**
   * CC 2.1.339 parity — "Improved Claude's multiple-choice questions: type on
   * any option to answer in your own words". A printable key pressed while
   * an option row (or the Other row) has focus opens Other with that
   * character, and the rest of the typing follows in the field, as a paste
   * on a row already does (CC 2.1.314). Space and Enter keep picking the
   * row. Digits never start an answer: they are the rows' pick shortcuts
   * (the number badges). Only a row reached with the keyboard counts: a
   * row focused by a mouse click (`pointerRowRef`), followed by typing meant
   * for the composer next to the inline card, must not replace the pick.
   */
  function onTypeOnOption(e: React.KeyboardEvent<HTMLDivElement>) {
    const t = e.target;
    if (!(t instanceof HTMLButtonElement)) return;
    // Moving with the keyboard makes the focused row a keyboard one again.
    if (e.key === "Tab" || e.key.startsWith("Arrow")) {
      pointerRowRef.current = null;
      return;
    }
    if (!optionRefs.current.includes(t) && t !== otherButtonRef.current) return;
    if (e.key.length !== 1 || e.key === " " || /^[0-9]$/.test(e.key)) return;
    if (e.metaKey || e.ctrlKey || e.altKey || isImeComposing(e.nativeEvent)) return;
    if (pointerRowRef.current === t) return;
    e.preventDefault();
    // Focusing the Other field also clears `resumeOtherRef` (its onFocus).
    // An existing draft gets a space before the new word, as a paste does.
    appendToOther(e.key);
  }

  /** The row a pointer last pressed (see `onTypeOnOption`). */
  const pointerRowRef = useRef<HTMLElement | null>(null);

  function appendToOther(text: string) {
    update(active, (cur) => ({
      ...cur,
      showOther: true,
      selectedLabels: cur.showOther || q.multiSelect ? cur.selectedLabels : [],
      custom: cur.custom ? `${cur.custom}${/\s$/.test(cur.custom) ? "" : " "}${text}` : text,
    }));
    setFocusOtherNonce((n) => n + 1);
  }

  /**
   * The "dragged-in files" half of the same CC 2.1.314 entry, modal variant
   * only. The modal (a reopened question) renders outside the chat area, so
   * no drop target caught a file dropped on it, and the browser navigated
   * away to the file, throwing the question away. Non-image files land in
   * Other as `@path` (the composer's form); images have no answer slot. The
   * inline card sits inside the chat area, whose drop target already puts
   * files in the composer, so it is left alone.
   */
  function isFilesDrag(e: React.DragEvent): boolean {
    return Array.from(e.dataTransfer?.types ?? []).includes("Files");
  }
  function onDrop(e: React.DragEvent<HTMLDivElement>) {
    if (inline || !isFilesDrag(e)) return;
    e.preventDefault();
    const bridge = readBridgeOnClient();
    const paths = Array.from(e.dataTransfer.files)
      .filter((f) => !f.type.startsWith("image/"))
      .map((f) => `@${resolveDroppedPath(bridge?.files?.getPath(f) ?? null, f.name, null)}`);
    if (paths.length) appendToOther(paths.join(" "));
  }

  // Modal variant: put focus on the highlighted option once per question, so
  // the keyboard shortcuts and a paste have an anchor inside the card (focus
  // otherwise stays on the transcript row that reopened it). Like
  // PermissionPrompt, never steal focus from a field the user is typing in.
  // One ref per option row so the arrow keys can move real focus along with
  // the highlight (CC 2.1.330, see the keyboard handler). On a question
  // returned to, the highlighted row is its pick (see `lastActive` above).
  const optionRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const otherButtonRef = useRef<HTMLButtonElement>(null);
  // CC 2.1.337 parity — "[VSCode] Fixed Escape doing nothing in a question's
  // 'Other' field". Inline (the live question under the transcript) has no
  // window key listener — a global Escape would decline the question
  // mid-sentence — so Escape in the Other field did nothing at all. It now
  // leaves the field for the Other row, keeping what was typed. The modal
  // keeps its own Escape (dismiss), so this only acts inline.
  // The key stops here: window listeners (the find bar's Escape, a permission
  // card's) must not act on an Escape that only left the field.
  // Enter/Space on the focused Other row would normally toggle Other off and
  // wipe the draft, so the first activation after an Escape goes back into
  // the field instead (`resumeOtherRef`).
  const resumeOtherRef = useRef(false);
  const escapeOtherField = (e: React.KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (!inline || e.key !== "Escape" || isImeComposing(e.nativeEvent)) return false;
    e.preventDefault();
    e.stopPropagation();
    resumeOtherRef.current = true;
    otherButtonRef.current?.focus();
    return true;
  };
  useEffect(() => {
    if (inline || isTypingInField(document.activeElement)) return;
    optionRefs.current[focusedOption]?.focus();
    // Once per request (`requestId` is a stable per-question identity) and
    // per question within it — not on every highlight move.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [request.requestId, active]);

  function update(qIdx: number, fn: (cur: Working) => Working) {
    setWorking((prev) => prev.map((w, i) => (i === qIdx ? fn(w) : w)));
  }

  function pick(label: string) {
    update(active, (cur) => {
      if (q.multiSelect) {
        const has = cur.selectedLabels.includes(label);
        return {
          ...cur,
          selectedLabels: has
            ? cur.selectedLabels.filter((l) => l !== label)
            : [...cur.selectedLabels, label],
        };
      }
      return { ...cur, selectedLabels: [label], showOther: false };
    });
  }

  function pickOther() {
    // CC 2.1.337 — back into the field after an Escape, not a toggle-off that
    // would throw the typed answer away.
    if (resumeOtherRef.current) {
      resumeOtherRef.current = false;
      if (working[active]?.showOther) {
        const wide = otherInputRef.current;
        const field = wide && wide.offsetParent !== null ? wide : otherInlineInputRef.current;
        field?.focus();
        return;
      }
    }
    update(active, (cur) => {
      // Re-click on the Other row toggles it off — and we wipe the custom
      // draft at the same time so an unchecked Other doesn't leak into the
      // submitted answer (`submit()` only reads `custom` when showOther is
      // true, but clearing is the safer signal and keeps the textarea
      // empty on next toggle-on).
      if (cur.showOther) return { ...cur, showOther: false, custom: "" };
      return {
        ...cur,
        showOther: true,
        // Single-select: picking Other clears the other selection so it
        // behaves like switching to a different radio choice. Multi-select:
        // leave existing picks intact — Other is just an additional answer.
        selectedLabels: q.multiSelect ? cur.selectedLabels : [],
      };
    });
  }

  function setCustom(text: string) {
    update(active, (cur) => ({ ...cur, custom: text }));
  }

  // `from` lets the Enter key check and submit the answers it has just
  // picked, before React re-renders with them (CC 2.1.330).
  function isReady(idx: number, from: Working[] = working): boolean {
    const cur = from[idx];
    if (!cur) return false;
    if (cur.showOther && cur.custom.trim()) return true;
    return cur.selectedLabels.length > 0;
  }

  const allReady = working.every((_, i) => isReady(i));
  const isLast = active === total - 1;

  async function submit(from: Working[] = working) {
    if (!from.every((_, i) => isReady(i, from))) return;
    const answers: AskAnswer[] = from.map((cur, i) => {
      const question = request.questions[i];
      const out: AskAnswer = {};
      if (question.multiSelect) {
        out.selected = [...cur.selectedLabels];
      } else if (cur.selectedLabels[0]) {
        out.label = cur.selectedLabels[0];
      } else {
        out.label = null;
      }
      if (cur.showOther && cur.custom.trim()) out.custom = cur.custom.trim();
      return out;
    });
    await onSubmit(answers);
  }

  // Keyboard shortcuts. Modal-only: inline mode shares the window with a live
  // composer, and a global keydown listener would hijack the user's typing —
  // most dangerously Escape, which isn't focus-gated and would decline the
  // question mid-sentence. Native <button> Enter/Space still works inline.
  // Split view: keys answer the question in the pane the user is working in only.
  const paneActiveRef = useChatPaneActiveRef();
  useEffect(() => {
    if (inline) return;
    function onKey(e: KeyboardEvent) {
      if (isImeComposing(e)) return; // CC 2.1.329: the IME owns a composing key
      if (!paneActiveRef.current) return;
      // Don't intercept while the user is typing into an input.
      const target = e.target as HTMLElement | null;
      const tag = target?.tagName;
      const inField = tag === "INPUT" || tag === "TEXTAREA" || target?.isContentEditable;

      if (e.key === "Escape") {
        e.preventDefault();
        void dismiss();
        return;
      }
      // The highlight follows real focus, so Space/Enter and the arrows all
      // act on the row the user sees highlighted.
      const moveHighlight = (idx: number) => {
        setFocusedOption(idx);
        optionRefs.current[idx]?.focus();
      };
      if (inField) {
        // CC 2.1.330 — "… arrow keys not working after an 'Other' answer":
        // from the edge of Other's text, the arrows go back to the options.
        const otherField =
          target === otherInputRef.current || target === otherInlineInputRef.current
            ? (target as HTMLTextAreaElement)
            : null;
        const out = otherField ? arrowOutOfOther(e, otherField) : null;
        if (!out) return;
        e.preventDefault();
        moveHighlight(out === "up" ? q.options.length - 1 : 0);
        return;
      }
      // CC 2.1.331 — "Fixed shortcuts such as Ctrl+1, Alt+1 … answering an
      // open dialog": only a bare digit picks; a chord is left to the app.
      const digitIdx = answerDigitIndex(e, q.options.length);
      if (digitIdx !== null) {
        e.preventDefault();
        pick(q.options[digitIdx].label);
        moveHighlight(digitIdx);
        return;
      }
      const optionIdx = optionRefs.current.indexOf(target as HTMLButtonElement);
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        // Step from the highlighted row; from the Other row (just past the
        // last option), Up goes to the last option.
        const from = target === otherButtonRef.current ? q.options.length : focusedOption;
        moveHighlight(
          e.key === "ArrowDown" ? Math.min(q.options.length - 1, from + 1) : Math.max(0, from - 1),
        );
        return;
      }
      if (e.key === "Enter") {
        e.preventDefault();
        // CC 2.1.330 — "Fixed Enter on a question card sending your earlier
        // answer instead of picking the focused one". Pick the highlighted
        // option first (single-select), then advance or submit from the
        // updated answers — `working` in this closure is still the old pick.
        // Enter on one of the card's other buttons keeps its old meaning.
        const onOtherControl = target instanceof HTMLButtonElement && optionIdx < 0;
        const label = onOtherControl
          ? null
          : enterPickLabel({
              multiSelect: !!q.multiSelect,
              options: q.options,
              highlighted: focusedOption,
              selectedLabels: w.selectedLabels,
              showOther: w.showOther,
            });
        let next = working;
        if (label) {
          next = working.map((cur, i) => (i === active ? { ...cur, selectedLabels: [label], showOther: false } : cur));
          setWorking(next);
        }
        if (isLast) {
          void submit(next);
        } else if (isReady(active, next)) {
          setActive((a) => Math.min(total - 1, a + 1));
        }
        return;
      }
      if (e.key === "Tab" && !e.shiftKey) {
        // Lighten the lock — let Tab cycle questions when the active one is ready.
        if (isReady(active)) {
          e.preventDefault();
          setActive((a) => (a + 1) % total);
        }
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, q, allReady, isLast, total, working, inline, focusedOption]);

  return (
    <div
      data-testid="ask-user-question"
      data-inline={inline ? "true" : "false"}
      onPaste={onPaste}
      onKeyDown={onTypeOnOption}
      onPointerDownCapture={(e) => {
        pointerRowRef.current = (e.target as HTMLElement).closest("button");
      }}
      onDragOver={(e) => {
        if (!inline && isFilesDrag(e)) e.preventDefault();
      }}
      onDrop={onDrop}
      className={cn(
        inline
          ? // In-flow transcript card: no backdrop, no fixed positioning, no
            // click-outside dismissal. Sits as the last item in the message
            // list right under the model's preceding text.
            "w-full"
          : "fixed inset-0 z-40 flex items-center justify-center bg-black/60 p-4",
      )}
      {...(inline ? {} : backdropDismiss)}
    >
      <div
        className={cn(
          "flex w-full flex-col overflow-hidden rounded-2xl bg-[var(--panel)]",
          inline
            ? // Accent-tinted border + ring substitutes for the modal's
              // backdrop as the attention cue now that nothing dims the page.
              "max-h-[70vh] border border-[var(--accent)]/50 ring-1 ring-[var(--accent)]/20 shadow-lg"
            : "max-h-[85vh] max-w-4xl border border-[var(--border)] shadow-2xl",
        )}
      >
        {/* Tool-call identity — inline only. Folds the "AskUserQuestion"
            tool-call chrome into the same card as the form so the live ask is
            ONE component, not a collapsed tool row stacked above a separate
            form. AssistantMessage suppresses the standalone row while this is
            live; once answered, that row returns as the historic record. */}
        {inline && (
          <div className="flex items-center gap-2 border-b border-[var(--border)] bg-[var(--panel-2)]/40 px-4 py-1.5 text-xs">
            <Wrench className="h-3.5 w-3.5 text-[var(--accent)]" />
            <span className="font-mono">AskUserQuestion</span>
            <span className="ml-auto inline-flex items-center gap-1.5 text-[10px] text-[var(--accent)]">
              <span className="inline-block h-2 w-2 animate-pulse rounded-full bg-[var(--accent)]" />
              Waiting for your answer
            </span>
          </div>
        )}
        {/* Header */}
        <div className="flex items-center gap-3 border-b border-[var(--border)] px-4 py-3 text-xs">
          <span className="rounded-md bg-[var(--accent)]/15 px-2 py-0.5 font-medium uppercase tracking-wide text-[var(--accent)]">
            Question
          </span>
          {sessionLabel && sessionLabel.trim() && (
            <span
              data-testid="ask-session-label"
              className="max-w-[16rem] truncate rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 text-[var(--foreground)]"
              title={`From session: ${sessionLabel}`}
            >
              {sessionLabel}
            </span>
          )}
          <span className="text-[var(--muted)]">
            {active + 1} of {total}
          </span>
          {q.multiSelect && (
            <span
              data-testid="ask-multiselect-badge"
              className="flex items-center gap-1 rounded-md border border-emerald-400/40 bg-emerald-400/10 px-2 py-0.5 text-[10px] font-medium uppercase tracking-wide text-emerald-300"
              title="This question accepts multiple answers"
            >
              <CheckSquare className="h-3 w-3" />
              Multiple choice
            </span>
          )}
          {/* Per-question header chips for navigation between questions. */}
          {total > 1 && (
            <div className="ml-2 flex flex-1 items-center gap-1 overflow-x-auto scroll-thin">
              {request.questions.map((qq, i) => (
                <button
                  key={i}
                  onClick={() => setActive(i)}
                  className={cn(
                    "shrink-0 rounded-md border px-2 py-0.5 text-[10px]",
                    i === active
                      ? "border-[var(--accent)] bg-[var(--accent)]/15 text-[var(--foreground)]"
                      : isReady(i)
                      ? "border-emerald-400/40 bg-emerald-400/10 text-emerald-200"
                      : "border-[var(--border)] bg-[var(--panel-2)] text-[var(--muted)] hover:bg-[var(--panel)]",
                  )}
                  data-testid={`ask-tab-${i}`}
                >
                  {isReady(i) && <Check className="mr-1 inline h-3 w-3" />}
                  {qq.header || `Q${i + 1}`}
                </button>
              ))}
            </div>
          )}
          {onMinimize && (
            <button
              onClick={() => onMinimize()}
              className="ml-auto rounded p-1 text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]"
              title="Hide for now (Esc) — the question stays pending"
              aria-label="Minimize"
              data-testid="ask-minimize"
            >
              <Minus className="h-4 w-4" />
            </button>
          )}
          <button
            onClick={() => void onCancel()}
            className={cn(
              "rounded p-1 text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]",
              !onMinimize && "ml-auto",
            )}
            title="Cancel — declines the question"
            aria-label="Cancel"
            data-testid="ask-cancel"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Body — split layout: options on the left, preview/Other-textarea on the right
            when there's something to show. Otherwise the options list takes the full width
            so the right half isn't left visibly empty. */}
        <div className="flex min-h-0 flex-1">
          {/* Options column */}
          <div
            className={cn(
              "flex w-full min-w-0 shrink-0 flex-col overflow-y-auto scroll-thin",
              rightMode === "empty"
                ? "border-r-0"
                : "border-r border-[var(--border)] md:w-1/2 lg:w-2/5",
            )}
          >
            <div className="px-5 pb-3 pt-4">
              {/* CC 2.1.332 — "Fixed … Hebrew and Arabic questions reading out
                  of order": the model's text takes its direction from its own
                  first strong character (`dir="auto"`), as Markdown does. */}
              {q.header && (
                <p
                  data-testid="ask-question-header"
                  dir="auto"
                  className="mb-1 text-[10px] font-medium uppercase tracking-wide text-[var(--muted)]"
                >
                  {q.header}
                </p>
              )}
              <p data-testid="ask-question-text" dir="auto" className="text-sm font-medium leading-snug">
                {q.question}
              </p>
              {q.multiSelect && (
                <p
                  className="mt-1 flex items-center gap-1.5 text-[11px] font-medium text-emerald-300"
                  data-testid="ask-multiselect-hint"
                >
                  <CheckSquare className="h-3 w-3" />
                  Select one or more
                  {w.selectedLabels.length > 0 && (
                    <span className="text-[var(--muted)]">
                      · {w.selectedLabels.length} selected
                    </span>
                  )}
                </p>
              )}
            </div>
            <ul className="flex-1 px-2 pb-2">
              {q.options.map((opt, i) => {
                const selected = w.selectedLabels.includes(opt.label);
                const focused = i === focusedOption;
                return (
                  <li key={opt.label}>
                    <button
                      ref={(el) => {
                        optionRefs.current[i] = el;
                      }}
                      onClick={() => {
                        pick(opt.label);
                        setFocusedOption(i);
                      }}
                      onMouseEnter={() => setFocusedOption(i)}
                      onFocus={() => setFocusedOption(i)}
                      className={cn(
                        "mb-1 flex w-full items-start gap-3 rounded-lg border px-3 py-2 text-left transition",
                        selected
                          ? "border-[var(--accent)] bg-[var(--accent)]/10"
                          : focused
                          ? "border-[var(--border)] bg-[var(--panel-2)]"
                          : "border-transparent hover:bg-[var(--panel-2)]/60",
                      )}
                      data-testid={`ask-option-${i}`}
                      data-selected={selected ? "true" : "false"}
                    >
                      <span
                        className={cn(
                          "mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center border",
                          // Square = checkbox (multi), circle = radio (single).
                          // Choose one shape — don't ship both rounded-sm and
                          // rounded-full and rely on CSS source order.
                          q.multiSelect ? "rounded" : "rounded-full",
                          selected
                            ? "border-[var(--accent)] bg-[var(--accent)] text-white"
                            : "border-[var(--border)]",
                        )}
                      >
                        {selected && <Check className="h-3 w-3" />}
                      </span>
                      <span className="min-w-0 flex-1">
                        <span dir="auto" className="block truncate text-start text-sm">
                          {opt.label}
                        </span>
                        {opt.description && (
                          <span dir="auto" className="mt-0.5 block text-start text-[11px] leading-snug text-[var(--muted)]">
                            {opt.description}
                          </span>
                        )}
                      </span>
                      <kbd className="ml-2 mt-0.5 hidden shrink-0 rounded border border-[var(--border)] bg-[var(--panel-2)] px-1 font-mono text-[10px] text-[var(--muted)] sm:inline-block">
                        {i + 1}
                      </kbd>
                    </button>
                  </li>
                );
              })}
              {/* "Other" row — always available (the SDK prompt explicitly tells the
                  model NOT to include an Other option, leaving the form to provide it). */}
              <li>
                <button
                  ref={otherButtonRef}
                  onClick={pickOther}
                  className={cn(
                    "mb-1 flex w-full items-start gap-3 rounded-lg border px-3 py-2 text-left transition",
                    w.showOther
                      ? "border-[var(--accent)] bg-[var(--accent)]/10"
                      : "border-transparent hover:bg-[var(--panel-2)]/60",
                  )}
                  data-testid="ask-option-other"
                >
                  <span
                    className={cn(
                      "mt-0.5 flex h-4 w-4 shrink-0 items-center justify-center border",
                      q.multiSelect ? "rounded" : "rounded-full",
                      w.showOther
                        ? "border-[var(--accent)] bg-[var(--accent)] text-white"
                        : "border-[var(--border)]",
                    )}
                  >
                    {w.showOther && <Check className="h-3 w-3" />}
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="block text-sm">Other</span>
                    <span className="mt-0.5 block text-[11px] leading-snug text-[var(--muted)]">
                      Provide your own answer
                    </span>
                  </span>
                </button>
                {/* Inline (left-column) Other input is only used when the right pane is
                    occupied by a preview. Otherwise the textarea lives in the right pane,
                    which gives the user real room to write. On small screens (no md:) the
                    right pane is hidden, so we still need an inline fallback there. */}
                {w.showOther && (
                  <div
                    className={cn(
                      "mb-2 px-3",
                      // Hide on md+ when right pane will host the textarea instead.
                      rightMode === "other" && "md:hidden",
                    )}
                  >
                    <textarea
                      ref={otherInlineInputRef}
                      data-testid="ask-other-input-inline"
                      aria-label="Your answer"
                      dir="auto"
                      value={w.custom}
                      onChange={(e) => setCustom(e.target.value)}
                      onFocus={() => (resumeOtherRef.current = false)}
                      onKeyDown={(e) => {
                        if (escapeOtherField(e)) return;
                        // Cmd/Ctrl+Enter advances or submits; plain Enter is a newline.
                        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
                          e.preventDefault();
                          if (isLast) {
                            if (allReady) void submit();
                          } else if (isReady(active)) {
                            setActive((a) => Math.min(total - 1, a + 1));
                          }
                        }
                      }}
                      placeholder="Type your answer…"
                      rows={2}
                      className="w-full resize-y rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-sm outline-none focus:border-[var(--accent)]"
                    />
                  </div>
                )}
              </li>
            </ul>
          </div>

          {/* Right pane — preview when the model supplied one, otherwise the roomy
              textarea for "Other". Hidden entirely when neither applies (the options
              column has already expanded to fill the space). */}
          {rightMode === "preview" && (
            <PreviewPane html={focusedOptionPreview} label={q.options[focusedOption]?.label ?? ""} />
          )}
          {rightMode === "other" && (
            <OtherPane
              value={w.custom}
              onChange={setCustom}
              textareaRef={otherInputRef}
              onEscape={escapeOtherField}
              onFocus={() => (resumeOtherRef.current = false)}
              onSubmitShortcut={() => {
                if (isLast) {
                  if (allReady) void submit();
                } else if (isReady(active)) {
                  setActive((a) => Math.min(total - 1, a + 1));
                }
              }}
            />
          )}
        </div>

        {/* Footer */}
        <div className="flex items-center gap-2 border-t border-[var(--border)] bg-[var(--panel-2)]/40 px-4 py-2 text-xs">
          <span className="text-[var(--muted)]">
            {inline ? (
              // No global keyboard listener in inline mode — advertise only
              // what actually works (clicking, and the split-Other shortcut),
              // and reflect readiness so the hint doesn't say "pick an option"
              // once one is already selected.
              w.showOther ? (
                isLast ? (
                  "⌘/Ctrl+Enter submit"
                ) : (
                  "⌘/Ctrl+Enter next"
                )
              ) : allReady ? (
                isLast ? (
                  "Ready — press Submit"
                ) : (
                  "Ready — press Next"
                )
              ) : isReady(active) ? (
                "Pick the remaining answers"
              ) : (
                "Pick an option, or type your own answer"
              )
            ) : (
              <>
                {q.multiSelect ? "↑/↓ navigate · 1–4 toggle" : "↑/↓ navigate · 1–4 select"} ·{" "}
                {w.showOther
                  ? isLast
                    ? "⌘/Ctrl+Enter submit"
                    : "⌘/Ctrl+Enter next"
                  : isLast
                  ? "Enter submit"
                  : "Enter next"}{" "}
                · Esc {onMinimize ? "hide" : "cancel"}
              </>
            )}
          </span>
          <div className="ml-auto flex items-center gap-2">
            {active > 0 && (
              <button
                onClick={() => setActive((a) => Math.max(0, a - 1))}
                className="rounded-md border border-[var(--border)] bg-[var(--panel)] px-2 py-1 hover:bg-[var(--panel-2)]"
                data-testid="ask-prev"
              >
                Back
              </button>
            )}
            {!isLast ? (
              <button
                disabled={!isReady(active)}
                onClick={() => setActive((a) => Math.min(total - 1, a + 1))}
                className="flex items-center gap-1 rounded-md bg-[var(--accent)] px-3 py-1 text-white hover:opacity-90 disabled:opacity-40"
                data-testid="ask-next"
              >
                Next <ArrowRight className="h-3 w-3" />
              </button>
            ) : (
              <button
                disabled={!allReady}
                onClick={() => void submit()}
                className="flex items-center gap-1 rounded-md bg-[var(--accent)] px-3 py-1 text-white hover:opacity-90 disabled:opacity-40"
                data-testid="ask-submit"
              >
                Submit
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

function OtherPane({
  value,
  onChange,
  textareaRef,
  onEscape,
  onFocus,
  onSubmitShortcut,
}: {
  value: string;
  onChange: (v: string) => void;
  textareaRef: React.RefObject<HTMLTextAreaElement | null>;
  /** Returns true when it handled the key (CC 2.1.337 — Escape leaves the field). */
  onEscape: (e: React.KeyboardEvent<HTMLTextAreaElement>) => boolean;
  onFocus: () => void;
  onSubmitShortcut: () => void;
}) {
  return (
    <div className="hidden min-w-0 flex-1 flex-col p-4 md:flex">
      <div className="mb-2 flex items-center gap-2 text-[10px] uppercase tracking-wide text-[var(--muted)]">
        <Pencil className="h-3 w-3" />
        Your answer
      </div>
      <textarea
        ref={textareaRef}
        data-testid="ask-other-input"
        aria-label="Your answer"
        dir="auto"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        onFocus={onFocus}
        onKeyDown={(e) => {
          if (onEscape(e)) return;
          // Cmd/Ctrl+Enter is the submit/advance shortcut. Plain Enter inserts
          // a newline so the user can write paragraphs without surprises.
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
            e.preventDefault();
            onSubmitShortcut();
          }
        }}
        placeholder="Type your answer… (⌘/Ctrl+Enter to continue)"
        className="min-h-0 w-full flex-1 resize-none rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-3 py-2 text-sm leading-relaxed outline-none focus:border-[var(--accent)]"
      />
    </div>
  );
}

/**
 * Cheap sniff: HTML if there's a `<` followed by a tag-name character or
 * a closing slash. Anything else (ASCII boxes, plain prose, markdown the
 * CLI emitted because it didn't get our previewFormat='html' override) is
 * treated as text and rendered in a <pre> so newlines and leading spaces
 * survive — otherwise the browser collapses them and ASCII mockups
 * become unreadable.
 */
function looksLikeHtml(s: string): boolean {
  return /<\s*\/?[a-zA-Z][^>]*>/.test(s);
}

function PreviewPane({ html, label }: { html: string; label: string }) {
  // Memoize so React doesn't re-set innerHTML on every parent render.
  const content = useMemo(() => html ?? "", [html]);
  const isHtml = useMemo(() => looksLikeHtml(content), [content]);
  return (
    <div className="hidden min-w-0 flex-1 flex-col overflow-y-auto p-4 scroll-thin md:flex">
      {label && (
        <div className="mb-2 text-[10px] uppercase tracking-wide text-[var(--muted)]">
          Preview · {label}
        </div>
      )}
      {!content ? (
        <div className="text-[11px] italic text-[var(--muted)]">No preview for this option.</div>
      ) : isHtml ? (
        // Model-authored HTML mockups (cards, tables, code, comment threads)
        // assume a light "document" background with dark/secondary text — the
        // browser default. On Claudius's dark theme that makes any
        // unbackgrounded dark or muted text unreadable (e.g. a comments column
        // rendering author+date in grey). Give the preview its own fixed light
        // canvas so foreign HTML stays legible regardless of the active theme
        // or whatever inline colors the model picked — short of `!important`,
        // CSS can't override the model's inline `color`, so the only reliable
        // fix is the background it sits on. The visual break from the
        // surrounding chrome is intentional: it reads as "a render of
        // something the model authored," the same convention email/markdown
        // previews use. (The old `prose prose-invert` classes were dead — no
        // typography plugin — and would invert wrongly here anyway.)
        <div
          className="rounded-md border border-[var(--border)] bg-[#ffffff] p-3 text-sm text-[#1a1a1a] [color-scheme:light]"
          // The model itself emits this HTML — same trust level as anything
          // else in the assistant message stream. Be deliberate about that.
          dangerouslySetInnerHTML={{ __html: content }}
        />
      ) : (
        // Plain text / CLI-emitted markdown — preserve whitespace and use a
        // monospace face so ASCII art and box-drawing chars render the same
        // way the TUI shows them.
        <pre className="whitespace-pre overflow-x-auto rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 p-3 font-mono text-[12px] leading-relaxed text-[var(--foreground)]">
          {content}
        </pre>
      )}
    </div>
  );
}
