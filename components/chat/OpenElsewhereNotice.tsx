"use client";

import { MonitorSmartphone, X } from "lucide-react";
import { openElsewhereNotice, type OpenElsewhereInfo } from "@/lib/shared/open-elsewhere";

type Props = {
  /** The other process holding the conversation, or null to render nothing. */
  info: OpenElsewhereInfo | null;
  onDismiss: () => void;
};

/**
 * CC 2.1.354 — "Added a notice when you resume a conversation in a terminal
 * while it's still open in the desktop app or another terminal, because the
 * two can't see each other's work". Shown above the chat after Claudius
 * resumes a session that the Claude Code session registry says another live
 * process has open. Informational, like the CLI's: the resume still happens.
 */
export function OpenElsewhereNotice({ info, onDismiss }: Props) {
  if (!info) return null;
  return (
    <div
      data-testid="open-elsewhere-notice"
      role="status"
      className="flex items-center gap-2 border-b border-amber-500/30 bg-amber-500/10 px-4 py-1.5 text-[11px] text-amber-200"
    >
      <MonitorSmartphone className="h-3.5 w-3.5 shrink-0" />
      <span className="min-w-0">
        {openElsewhereNotice(info)}
        {info.name ? (
          <>
            {" "}
            <span className="text-amber-300/80">({info.name})</span>
          </>
        ) : null}
      </span>
      <button
        type="button"
        data-testid="open-elsewhere-dismiss"
        onClick={onDismiss}
        className="ml-auto flex shrink-0 items-center rounded-md p-0.5 text-amber-400 hover:bg-amber-500/20"
        title="Dismiss"
        aria-label="Dismiss notice"
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}
