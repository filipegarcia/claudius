"use client";

import { Hourglass, ShieldAlert } from "lucide-react";
import type { PermissionRequestEvent } from "@/lib/shared/events";

type Props = {
  request: PermissionRequestEvent | null;
};

export function PermissionPending({ request }: Props) {
  if (!request) return null;
  // CC 2.1.347 — a non-blocking ask (an action auto mode blocked, offered
  // after Claude finished) docks above the composer; Claude isn't waiting on
  // it, so don't say it is. "Review" brings the docked card into view and
  // focuses the card itself, not Allow once, so an Enter can't approve it.
  if (request.nonBlocking) {
    return (
      <div
        data-testid="permission-pending-nonblocking"
        className="mb-3 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1.5 text-amber-200"
      >
        <button
          type="button"
          onClick={() => {
            const el = document.querySelector<HTMLElement>("[data-permission-docked]");
            el?.focus();
            el?.scrollIntoView({ behavior: "smooth", block: "nearest" });
          }}
          className="flex w-full items-center gap-1.5 text-left text-[11px]"
        >
          <ShieldAlert className="h-3 w-3 shrink-0" />
          <span className="truncate">Auto mode blocked an action — review</span>
        </button>
        <div className="mt-0.5 truncate font-mono text-[10px] opacity-80">
          {request.toolName}
        </div>
      </div>
    );
  }
  return (
    <div className="mb-3 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1.5 text-amber-200">
      <button
        type="button"
        onClick={() => {
          // Re-focus the modal: it owns the page when mounted, so just bring
          // the document focus to it via a known data attribute.
          const el = document.querySelector<HTMLElement>("[data-permission-modal] button");
          el?.focus();
          el?.scrollIntoView({ behavior: "smooth", block: "center" });
        }}
        className="flex w-full items-center gap-1.5 text-left text-[11px]"
      >
        <Hourglass className="h-3 w-3 shrink-0 animate-pulse" />
        <span className="truncate">Waiting on your approval — open prompt</span>
      </button>
      <div className="mt-0.5 truncate font-mono text-[10px] opacity-80">
        {request.toolName}
      </div>
    </div>
  );
}
