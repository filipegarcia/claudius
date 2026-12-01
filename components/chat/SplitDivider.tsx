"use client";

import { useRef, type RefObject } from "react";
import { clampSplitRatio, ratioFromPointer, SPLIT_RATIO_DEFAULT } from "@/lib/client/split-view";

/**
 * Draggable vertical divider between the two split-view panes.
 *
 * Drags report the live ratio through `onDrag` (the parent re-lays out the
 * panes without touching storage on every pointer move) and the final value
 * through `onCommit`. Double-click resets to 50/50. Keyboard: the divider is a
 * focusable `separator`; ←/→ nudge it by 5%.
 */
export function SplitDivider({
  areaRef,
  ratio,
  onDrag,
  onCommit,
}: {
  /** The element spanning both panes — pointer X is measured against it. */
  areaRef: RefObject<HTMLElement | null>;
  ratio: number;
  onDrag: (ratio: number) => void;
  onCommit: (ratio: number) => void;
}) {
  const dragging = useRef(false);
  const last = useRef(ratio);

  const measure = (clientX: number): number => {
    const rect = areaRef.current?.getBoundingClientRect();
    return rect ? ratioFromPointer(clientX, rect.left, rect.width) : ratio;
  };

  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize split view"
      aria-valuemin={20}
      aria-valuemax={80}
      aria-valuenow={Math.round(ratio * 100)}
      tabIndex={0}
      data-testid="split-divider"
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        // No text selection while dragging across the transcripts.
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        dragging.current = true;
        last.current = ratio;
      }}
      onPointerMove={(e) => {
        if (!dragging.current) return;
        last.current = measure(e.clientX);
        onDrag(last.current);
      }}
      onPointerUp={(e) => {
        if (!dragging.current) return;
        dragging.current = false;
        e.currentTarget.releasePointerCapture(e.pointerId);
        onCommit(last.current);
      }}
      onPointerCancel={() => {
        if (!dragging.current) return;
        dragging.current = false;
        onCommit(last.current);
      }}
      onDoubleClick={() => onCommit(SPLIT_RATIO_DEFAULT)}
      onKeyDown={(e) => {
        if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
        e.preventDefault();
        onCommit(clampSplitRatio(ratio + (e.key === "ArrowLeft" ? -0.05 : 0.05)));
      }}
      title="Drag to resize · double-click to reset"
      // A 1px rule with a wider invisible grab area on either side.
      className="group relative z-10 w-px shrink-0 cursor-col-resize bg-[var(--border)] outline-none before:absolute before:inset-y-0 before:-left-1.5 before:-right-1.5 before:content-[''] hover:bg-[var(--accent)]/60 focus-visible:bg-[var(--accent)]"
    />
  );
}
