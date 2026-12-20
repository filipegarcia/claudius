"use client";

import { useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { Check, ListChecks, Maximize2, MessageSquare, Pencil, X, Zap } from "lucide-react";
import { Overlay } from "./Overlay";
import { Markdown } from "@/components/chat/Markdown";
import { isImeComposing } from "@/lib/client/key-match";
import type { PendingPlan } from "@/lib/client/types";

type Props = {
  plan: PendingPlan;
  /**
   * Called when the user accepts the plan. If `editedPlan` is set, it
   * replaces the original plan text in the SDK's ExitPlanMode tool input —
   * see `PermissionResult.updatedInput` handling in session.ts. Pass
   * undefined to leave the original plan untouched. `mode: "auto"` is the
   * "Accept & use auto mode" button.
   */
  onAccept: (editedPlan?: string, mode?: "auto") => void;
  /**
   * Reject and keep planning. `feedback` (CC 2.1.341) is what the user typed
   * in the "Tell Claude what to change" field; it goes back to Claude as the
   * ExitPlanMode deny message, so the next plan can address it.
   */
  onReject: (feedback?: string) => void;
  /**
   * The card was closed without a decision (soft reject). `feedback` is the
   * text typed in the feedback field, if any, so closing doesn't lose it.
   */
  onClose: (feedback?: string) => void;
  /**
   * CC 2.1.328 — offer "Accept & use auto mode" (false when the user's
   * `disableAutoMode` is set). The server still falls back to `acceptEdits`
   * on a model that can't run auto.
   */
  autoModeAvailable?: boolean;
};

export function PlanOverlay({ plan, onAccept, onReject, onClose, autoModeAvailable }: Props) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(plan.plan);
  const [minimized, setMinimized] = useState(false);
  const [feedback, setFeedback] = useState("");
  const feedbackRef = useRef<HTMLTextAreaElement>(null);

  const isDirty = editing && draft.trim() !== plan.plan.trim();
  const trimmedFeedback = feedback.trim();
  const sendFeedback = () => onReject(trimmedFeedback || undefined);

  /**
   * CC 2.1.341 parity — "Improved plan approval: if you start typing while
   * Yes is selected, your words now go to Claude as feedback". A printable
   * key pressed while one of the card's buttons has focus starts the
   * feedback instead of being lost. It never accepts or rejects by itself:
   * the user still sends it. Space and Enter keep activating the button.
   */
  const routeTypingToFeedback = (e: KeyboardEvent<HTMLDivElement>) => {
    if (editing || !(e.target instanceof HTMLButtonElement)) return;
    if (e.key.length !== 1 || e.key === " ") return;
    if (e.metaKey || e.ctrlKey || e.altKey || isImeComposing(e.nativeEvent)) return;
    e.preventDefault();
    setFeedback((prev) => prev + e.key);
    const el = feedbackRef.current;
    if (el) {
      el.focus();
      requestAnimationFrame(() => {
        const end = el.value.length;
        el.setSelectionRange(end, end);
      });
    }
  };

  // Minimized: collapse to a restorable pill so the user can read the agent's
  // reasoning behind the overlay without losing the pending plan (and without
  // an accidental backdrop click dismissing it).
  //
  // Rendered through a portal to <body> so it escapes the deep chat DOM: an
  // inline `fixed` pill lands on top of the composer bar, where the composer's
  // stacking context swallows the click. The portal + `z-[70]` (above the
  // composer's z-[60] and the overlay's z-50) guarantees it's clickable, and
  // `bottom-24` lifts it clear of the input bar.
  if (minimized) {
    if (typeof document === "undefined") return null;
    return createPortal(
      <button
        onClick={() => setMinimized(false)}
        className="fixed bottom-24 right-6 z-[70] flex items-center gap-2 rounded-full border border-violet-500/40 bg-[var(--panel)] px-4 py-2 text-sm shadow-2xl hover:bg-[var(--panel-2)]"
        title="Restore the plan for review"
      >
        <ListChecks className="h-4 w-4 text-violet-300" />
        <span className="font-medium">Plan ready for review</span>
        <Maximize2 className="h-3.5 w-3.5 text-[var(--muted)]" />
      </button>,
      document.body,
    );
  }

  return (
    <Overlay
      title="Plan ready for review"
      subtitle="ExitPlanMode"
      onClose={() => onClose(trimmedFeedback || undefined)}
      width={1024}
      maxHeightVh={88}
      dismissOnBackdrop={false}
      onMinimize={() => setMinimized(true)}
    >
      <div className="border-b border-violet-500/30 bg-violet-500/10 px-4 py-2 text-[11px] text-violet-200">
        <ListChecks className="mr-1 inline h-3.5 w-3.5 align-middle" />
        Claude has produced a plan. Accepting will switch this session to <code className="font-mono">acceptEdits</code>
        {autoModeAvailable && (
          <>
            {" "}
            (or <code className="font-mono">auto</code>, with Accept &amp; use auto mode)
          </>
        )}{" "}
        so the agent can execute it.
        {editing && (
          <span className="ml-2 text-violet-100/80">
            · Editing — your changes ship to the SDK as the tool&apos;s effective input.
          </span>
        )}
      </div>

      {editing ? (
        <textarea
          autoFocus
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              setDraft(plan.plan);
              setEditing(false);
            } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
              e.preventDefault();
              onAccept(isDirty ? draft : undefined);
            }
          }}
          spellCheck={false}
          className="block max-h-[70vh] min-h-[55vh] w-full resize-y bg-[var(--panel)] px-4 py-4 font-mono text-xs leading-relaxed text-[var(--foreground)] outline-none focus:bg-[var(--panel-2)]"
        />
      ) : (
        // CC 2.1.300 — the plan preview follows Settings → Chat size
        // (`--chat-text`) instead of a fixed text-sm.
        <div
          data-testid="plan-overlay-preview"
          className="max-h-[70vh] overflow-y-auto scroll-thin px-4 py-4 text-[length:var(--chat-text)] leading-7 2xl:leading-8"
        >
          <Markdown math>{draft}</Markdown>
        </div>
      )}

      {/* Hidden while editing the plan: there, Cmd/Ctrl+Enter accepts, and
          sending feedback would throw the edits away. */}
      {!editing && (
      <div className="border-t border-[var(--border)] bg-[var(--panel)]/60 px-4 pt-3" data-testid="plan-feedback-row">
        <label
          htmlFor={`plan-feedback-${plan.toolUseId}`}
          className="mb-1 block text-[10px] uppercase tracking-wide text-[var(--muted)]"
        >
          Tell Claude what to change (optional)
        </label>
        <textarea
          id={`plan-feedback-${plan.toolUseId}`}
          ref={feedbackRef}
          data-testid="plan-feedback"
          value={feedback}
          onChange={(e) => setFeedback(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && trimmedFeedback) {
              e.preventDefault();
              sendFeedback();
            }
          }}
          placeholder="e.g. Keep the old API as a deprecated alias — sent to Claude, which keeps planning"
          rows={2}
          className="w-full resize-none rounded-md border border-[var(--border)] bg-[var(--panel-2)] p-2 text-xs focus:border-[var(--accent)]/60 focus:outline-none"
        />
        {trimmedFeedback && (
          <p className="pb-1 text-[10px] text-amber-300/90" data-testid="plan-feedback-accept-hint">
            Accepting runs the plan as is and doesn&apos;t send this — use Send feedback &amp; keep planning.
          </p>
        )}
      </div>
      )}

      <div
        className="flex flex-wrap items-center gap-2 border-t border-[var(--border)] bg-[var(--panel-2)]/50 px-4 py-3"
        onKeyDown={routeTypingToFeedback}
      >
        {/* CC 2.1.328 — "Changed plan mode … to use and offer auto mode";
            the CLI's "Yes, and use auto mode" comes first when available. */}
        {autoModeAvailable && (
          <button
            data-testid="plan-accept-auto"
            onClick={() => onAccept(isDirty ? draft : undefined, "auto")}
            className="flex items-center gap-1 rounded-md bg-[var(--accent)] px-3 py-1.5 text-sm text-white hover:opacity-90"
            title="Accept the plan and let Claude execute it in auto mode"
          >
            <Zap className="h-3.5 w-3.5" /> {isDirty ? "Accept edited plan & use auto mode" : "Accept & use auto mode"}
          </button>
        )}
        <button
          data-testid="plan-accept"
          onClick={() => onAccept(isDirty ? draft : undefined)}
          className={
            autoModeAvailable
              ? "flex items-center gap-1 rounded-md border border-[var(--accent)]/50 bg-[var(--panel)] px-3 py-1.5 text-sm text-[var(--accent)] hover:bg-[var(--panel-2)]"
              : "flex items-center gap-1 rounded-md bg-[var(--accent)] px-3 py-1.5 text-sm text-white hover:opacity-90"
          }
        >
          <Check className="h-3.5 w-3.5" /> {isDirty ? "Accept edited plan" : "Accept & execute"}
        </button>
        {!editing ? (
          <button
            onClick={() => setEditing(true)}
            className="flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel)] px-3 py-1.5 text-sm hover:bg-[var(--panel-2)]"
            title="Edit the plan before accepting — your edits are sent to the SDK as the tool's input"
          >
            <Pencil className="h-3.5 w-3.5" /> Edit
          </button>
        ) : (
          <button
            onClick={() => {
              setDraft(plan.plan);
              setEditing(false);
            }}
            className="flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel)] px-3 py-1.5 text-sm hover:bg-[var(--panel-2)]"
            title="Discard edits and return to the original markdown preview"
          >
            <X className="h-3.5 w-3.5" /> Discard edits
          </button>
        )}
        <button
          data-testid="plan-reject"
          onClick={sendFeedback}
          className={
            trimmedFeedback
              ? "flex items-center gap-1 rounded-md border border-violet-500/50 bg-violet-500/15 px-3 py-1.5 text-sm text-violet-100 hover:bg-violet-500/25"
              : "flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel)] px-3 py-1.5 text-sm hover:bg-[var(--panel-2)]"
          }
          title={trimmedFeedback ? "Send your feedback to Claude and keep planning (⌘/Ctrl+Enter)" : undefined}
        >
          {trimmedFeedback ? (
            <>
              <MessageSquare className="h-3.5 w-3.5" /> Send feedback &amp; keep planning
            </>
          ) : (
            <>
              <X className="h-3.5 w-3.5" /> Reject &amp; iterate
            </>
          )}
        </button>
        <span className="ml-auto font-mono text-[10px] text-[var(--muted)]">tool_use_id={plan.toolUseId}</span>
      </div>
    </Overlay>
  );
}
