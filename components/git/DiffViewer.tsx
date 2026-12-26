"use client";

import { useMemo, useRef, useState } from "react";
import { cn } from "@/lib/utils/cn";
import { parseUnifiedDiff, type DiffRow } from "@/lib/shared/unified-diff";

type Props = {
  /** Unified-diff text from `git diff`. */
  diff: string;
  /** True when git reported `Binary files differ`. */
  binary: boolean;
  loading?: boolean;
  error?: string | null;
};

/**
 * Rows come from the shared hunk-aware parser (`lib/shared/unified-diff.ts`).
 * We intentionally keep the @@ hunk header as its own row (collapsed gutter,
 * neutral colour) so users can see file structure jumps. CC 2.1.335 parity —
 * the parser honours the hunk counts, so blank context lines printed as `""`
 * (git's `diff.suppressBlankEmpty`) keep their row and line numbers, and
 * `--`/`++` content lines are no longer mistaken for `---`/`+++` headers.
 */
type Line = DiffRow;

/**
 * CC 2.1.341 parity — "Fixed freezes when you expand a very large diff".
 * Every row is a 4-cell table row with no virtualisation, so a lockfile or
 * generated-file diff of 100k lines (git allows 16 MB) froze the tab: about
 * 1.3 s of render plus layout. Render the first `DIFF_ROW_PAGE` rows and let
 * the user page in more, or everything, from the footer.
 */
export const DIFF_ROW_PAGE = 2000;

export function DiffViewer({ diff, binary, loading, error }: Props) {
  const lines = useMemo(() => parseUnifiedDiff(diff), [diff]);
  // Callers key this component per file, so another file starts from the
  // first page while a refresh of the same file (Claude editing it) keeps
  // whatever the user paged in.
  const [limit, setLimit] = useState(DIFF_ROW_PAGE);
  const showAllRef = useRef<HTMLButtonElement>(null);
  const shown = lines.length > limit ? lines.slice(0, limit) : lines;
  const hidden = lines.length - shown.length;

  if (loading) {
    return <div className="flex flex-1 items-center justify-center text-xs text-[var(--muted)]">Loading diff…</div>;
  }
  if (error) {
    return (
      <div className="m-3 rounded-md border border-red-500/30 bg-red-500/10 px-3 py-2 text-xs text-red-300">
        {error}
      </div>
    );
  }
  if (binary) {
    return (
      <div className="flex flex-1 items-center justify-center text-xs text-[var(--muted)]">
        Binary file — diff not shown.
      </div>
    );
  }
  if (!diff || lines.length === 0) {
    return (
      <div className="flex flex-1 items-center justify-center text-xs text-[var(--muted)]">
        No textual changes.
      </div>
    );
  }

  return (
    <div className="flex-1 overflow-auto bg-[var(--background)] font-mono text-[12px] leading-5 scroll-thin">
      <table className="min-w-full border-collapse">
        <tbody>
          {shown.map((l, i) => (
            <tr
              key={i}
              className={rowClass(l)}
              data-testid="diff-row"
              data-kind={l.kind}
              data-old-line={gutterLeft(l) || undefined}
              data-new-line={gutterRight(l) || undefined}
            >
              <td className="select-none border-r border-[var(--border)]/40 px-2 text-right text-[10px] text-[var(--muted)]">
                {gutterLeft(l)}
              </td>
              <td className="select-none border-r border-[var(--border)]/40 px-2 text-right text-[10px] text-[var(--muted)]">
                {gutterRight(l)}
              </td>
              <td className="select-none px-2 text-[var(--muted)]">{prefix(l)}</td>
              <td className="whitespace-pre px-2">{l.text}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {hidden > 0 && (
        <div
          className="sticky left-0 flex items-center gap-3 border-t border-[var(--border)] bg-[var(--panel)] px-3 py-2 font-sans text-[11px] text-[var(--muted)]"
          data-testid="diff-truncated"
        >
          <span>
            Showing {shown.length.toLocaleString()} of {lines.length.toLocaleString()} rows.
            {hidden > 20000 && " Showing all of them can take a few seconds."}
          </span>
          {hidden > DIFF_ROW_PAGE && (
            <button
              type="button"
              className="rounded border border-[var(--border)] px-2 py-0.5 text-[var(--foreground)] hover:bg-[var(--panel-2)]"
              data-testid="diff-show-more"
              onClick={() => {
                setLimit((n) => n + DIFF_ROW_PAGE);
                // This button goes away once a page or less is left; keep
                // keyboard focus in the footer.
                if (hidden - DIFF_ROW_PAGE <= DIFF_ROW_PAGE) showAllRef.current?.focus();
              }}
            >
              Show {DIFF_ROW_PAGE.toLocaleString()} more
            </button>
          )}
          <button
            type="button"
            className="rounded border border-[var(--border)] px-2 py-0.5 text-[var(--foreground)] hover:bg-[var(--panel-2)]"
            ref={showAllRef}
            data-testid="diff-show-all"
            onClick={() => setLimit(lines.length)}
          >
            Show all {lines.length.toLocaleString()} rows
          </button>
        </div>
      )}
    </div>
  );
}

function rowClass(l: Line): string {
  switch (l.kind) {
    case "add":
      return cn("bg-emerald-500/10 text-emerald-100 light-theme:text-emerald-800");
    case "del":
      return cn("bg-red-500/10 text-red-100 light-theme:text-red-800");
    case "hunk":
      return "bg-[var(--panel-2)]/60 text-[var(--muted)]";
    case "meta":
      return "text-[var(--muted)]";
    default:
      return "";
  }
}

function gutterLeft(l: Line): string {
  if (l.kind === "del") return String(l.oldLine);
  if (l.kind === "context") return String(l.oldLine);
  return "";
}

function gutterRight(l: Line): string {
  if (l.kind === "add") return String(l.newLine);
  if (l.kind === "context") return String(l.newLine);
  return "";
}

function prefix(l: Line): string {
  if (l.kind === "add") return "+";
  if (l.kind === "del") return "−";
  if (l.kind === "hunk") return "@";
  return " ";
}
