"use client";

import { AppWindow, PanelLeftClose, X } from "lucide-react";
import { cn } from "@/lib/utils/cn";

/**
 * Slim title bar shown above a chat when more than one chat is on screen.
 *
 *  - split view, left pane  → title + "Open in new window"
 *  - split view, right pane → title + "Open in new window" + close split
 *  - detached chat window   → title + "Move back to main window"
 *
 * In split view the active pane (the one keyboard shortcuts and composer
 * focus go to) carries the accent edge, so it's always clear which chat a
 * chord will hit.
 */
export function ChatPaneHeader({
  pane,
  title,
  active,
  onPopOut,
  onClose,
  onDock,
}: {
  pane: "primary" | "split" | "window";
  title: string;
  active: boolean;
  onPopOut?: () => void;
  onClose?: () => void;
  onDock?: () => void;
}) {
  const iconBtn =
    "flex h-5 w-5 shrink-0 items-center justify-center rounded text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]";
  return (
    <div
      data-testid="chat-pane-header"
      data-pane={pane}
      data-pane-active={active ? "true" : "false"}
      className={cn(
        "relative flex h-7 shrink-0 items-center gap-2 border-b border-[var(--border)] bg-[var(--panel)] px-3 text-[11px]",
        // Accent edge on the active pane. The window variant is always the
        // only chat in its window, so it doesn't need one.
        pane !== "window" && active
          ? "before:absolute before:inset-x-0 before:top-0 before:h-[2px] before:bg-[var(--accent)] before:content-['']"
          : null,
      )}
    >
      <span
        data-testid="chat-pane-title"
        className={cn(
          "min-w-0 flex-1 truncate font-mono",
          active || pane === "window" ? "text-[var(--foreground)]" : "text-[var(--muted)]",
        )}
        title={title}
      >
        {title}
      </span>
      {onDock && (
        <button
          type="button"
          data-testid="chat-pane-dock"
          onClick={onDock}
          title="Move this chat back into the main window"
          className="flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]"
        >
          <PanelLeftClose className="h-3.5 w-3.5" />
          <span>Move to main window</span>
        </button>
      )}
      {onPopOut && (
        <button
          type="button"
          data-testid="chat-pane-popout"
          onClick={onPopOut}
          title="Open in new window"
          aria-label="Open in new window"
          className={iconBtn}
        >
          <AppWindow className="h-3.5 w-3.5" />
        </button>
      )}
      {onClose && (
        <button
          type="button"
          data-testid="chat-pane-close"
          onClick={onClose}
          title="Close split view (the tab stays open)"
          aria-label="Close split view"
          className={iconBtn}
        >
          <X className="h-3.5 w-3.5" />
        </button>
      )}
    </div>
  );
}
