"use client";

import { useEffect } from "react";
import { Zap, X } from "lucide-react";
import { OPUS48_FAST_MIGRATE_HINT, fastModeDisabledReasonLabel } from "@/lib/shared/fast-mode";

/**
 * Transient toast-style banner that marks the *transition moment* when fast
 * mode flips off (cooldown) or back on (recovered). Mirrors the Claude Code
 * TUI toasts "Fast mode … is temporarily unavailable" and "Fast limit reset /
 * now using fast mode".
 *
 * Scope note (PARTIAL feature):
 *   SDK 0.3.219 added `fast_mode_disabled_reason` to the `result` / init
 *   messages, so the cooldown toast below now shows *why* (see
 *   `lib/shared/fast-mode.ts` for the reason → copy mapping) whenever the
 *   SDK reported one. The CLI also ticks a live "resets in <time>"
 *   countdown, which the SDK still doesn't expose a timestamp for — that
 *   part stays out. Borrowing SDKRateLimitInfo.resetsAt here would fake a
 *   signal: that timestamp is the overall subscription limit, not the
 *   fast-mode capacity cooldown.
 *
 * The notice auto-fades; transitions are derived in `use-session.ts` from a
 * prior-state ref so we mark only the edges, not every result event that
 * happens to re-assert the same state.
 *
 * A third kind, "model-switch" (CC 2.1.218 parity — "an announcement when
 * fast mode changes as a result of switching models"), fires from the
 * `model_changed` handler instead of the `fast_mode_state` edge-detector:
 * the SDK has no field correlating a state change back to a model switch, so
 * Claudius derives it itself by comparing `supportsFastMode` for the old and
 * new model (see `Session.setModel`'s `fastModeNowSupported`).
 */
/*
 * A fourth kind, "deprecation" (CC 2.1.316 parity — "Deprecated fast mode for
 * Opus 4.8 as of October 30, 2026; it will be removed on November 30,
 * 2026…Migrate to Opus 5.5 to keep the speedup"), fires when the user turns
 * fast mode on from the picker on Opus 4.8. The engine only emits its
 * `opus48-fast-mode-deprecation` notice from its own `/fast` command, never
 * for the `applyFlagSettings` path Claudius uses, so `use-session.ts` raises
 * the engine's text here instead (amber — a warning, not an error).
 */
export type FastModeNoticeKind = "cooldown" | "recovered" | "model-switch" | "deprecation";

export type FastModeNotice =
  | {
      /** Stable across re-renders of the same notice; bumped per transition. */
      uuid: string;
      kind: "cooldown" | "recovered";
      /**
       * SDK 0.3.219 `fast_mode_disabled_reason`, captured at the moment fast
       * mode entered cooldown. Absent when the SDK didn't report one (older
       * CLI, or a reason genuinely wasn't attached to that transition).
       */
      reason?: string;
    }
  | { uuid: string; kind: "model-switch"; model: string; nowSupported: boolean }
  /** CC 2.1.316 — `text` is the engine's verbatim deprecation notice. */
  | { uuid: string; kind: "deprecation"; text: string };

const AUTO_DISMISS_MS = 8_000;

export function FastModeNoticePanel({
  notice,
  onDismiss,
}: {
  notice: FastModeNotice | null;
  onDismiss: () => void;
}) {
  // Auto-fade — keyed on the notice uuid so a back-to-back transition (rare
  // but possible: cooldown → on → cooldown inside one render) resets the
  // timer rather than inheriting the prior one.
  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(onDismiss, AUTO_DISMISS_MS);
    return () => clearTimeout(t);
  }, [notice, onDismiss]);

  if (!notice) return null;

  const isModelSwitch = notice.kind === "model-switch";
  // For "model-switch", tone/headline hinge on whether fast mode just
  // became available (positive, like "recovered") or unavailable (negative,
  // like "cooldown") on the newly-picked model. "deprecation" is amber.
  const isPositive = isModelSwitch ? notice.nowSupported : notice.kind === "recovered";
  const tone = isPositive
    ? "border-emerald-500/40 bg-emerald-500/10 text-emerald-100 light-theme:text-emerald-800"
    : "border-amber-500/40 bg-amber-500/10 text-amber-100 light-theme:text-amber-800";
  const iconTone = isPositive ? "text-emerald-400" : "text-amber-400";
  const headline =
    notice.kind === "deprecation"
      ? notice.text
      : isModelSwitch
        ? notice.nowSupported
          ? `Fast mode is now available on ${notice.model}`
          : `Fast mode is no longer available on ${notice.model}`
        : notice.kind === "cooldown"
          ? "Fast mode temporarily unavailable"
          : "Fast mode reset — back to fast";
  const detail =
    notice.kind === "deprecation"
      ? OPUS48_FAST_MIGRATE_HINT
      : isModelSwitch
        ? notice.nowSupported
          ? "You can turn it on for this session."
          : "Running in normal mode on this model."
        : notice.kind === "cooldown"
          ? fastModeDisabledReasonLabel(notice.reason)
          : "Now using fast mode again.";

  return (
    <div
      data-pane-name="fast-mode-notice"
      data-fast-mode-notice={notice.kind}
      className={`border-y ${tone} px-4 py-1.5 text-xs`}
    >
      <div className="mx-auto flex max-w-[var(--chat-col)] items-center gap-2">
        <Zap className={`h-3.5 w-3.5 shrink-0 ${iconTone}`} />
        <span className="font-medium">{headline}</span>
        <span className="hidden text-[var(--muted)] sm:inline">{detail}</span>
        <button
          type="button"
          onClick={onDismiss}
          aria-label="Dismiss"
          className="ml-auto shrink-0 rounded p-0.5 text-[var(--muted)] hover:bg-[var(--panel)] hover:text-[var(--foreground)]"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  );
}
