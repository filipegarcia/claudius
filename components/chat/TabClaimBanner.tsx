"use client";

import { Eye } from "lucide-react";
import type { SessionOwner } from "@/lib/shared/events";

type Props = {
  /**
   * U23a — the Claudius process that owns the session, when it's another
   * process rather than another tab of this one (`useSession().ownedElsewhere`).
   */
  owner?: SessionOwner | null;
  onTakeOver: () => void;
  onOpenNew: () => void;
};

/** The banner's copy: another tab's hold, or another Claudius process's (U23a). */
export function tabClaimCopy(owner: SessionOwner | null | undefined): {
  message: string;
  detail: string | undefined;
  takeOverTitle: string;
} {
  if (owner) {
    return {
      message: "Open in another Claudius window — this view is read-only.",
      detail: `Claudius process ${owner.pid} on ${owner.host}`,
      takeOverTitle: "Close the session in the other window and resume it here",
    };
  }
  return {
    message: "Active in another tab — this view is read-only.",
    detail: undefined,
    takeOverTitle: "Disable input in the other tab and resume here",
  };
}

export function TabClaimBanner({ owner, onTakeOver, onOpenNew }: Props) {
  const copy = tabClaimCopy(owner);
  return (
    <div
      data-testid="tab-claim-banner"
      data-owner={owner ? "process" : "tab"}
      className="border-y border-amber-500/30 bg-amber-500/10 px-4 py-2 text-xs text-amber-200"
    >
      <div className="mx-auto flex max-w-[var(--chat-col)] items-center gap-2">
        <Eye className="h-3.5 w-3.5 shrink-0" />
        <span className="min-w-0 flex-1" title={copy.detail}>
          {copy.message}
        </span>
        <button
          type="button"
          onClick={onTakeOver}
          className="shrink-0 rounded-md border border-amber-500/40 bg-amber-500/20 px-2 py-0.5 text-[11px] font-medium hover:bg-amber-500/30"
          title={copy.takeOverTitle}
        >
          Take over
        </button>
        <button
          type="button"
          onClick={onOpenNew}
          className="shrink-0 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 text-[11px] font-medium hover:bg-[var(--panel)]"
          title="Start a fresh session in this tab"
        >
          Open as new session
        </button>
      </div>
    </div>
  );
}
