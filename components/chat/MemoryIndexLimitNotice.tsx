"use client";

import { useEffect, useState } from "react";
import Link from "next/link";
import { BookOpen, X } from "lucide-react";

type Props = {
  /** The chat's workspace; null (e.g. a customization chat) renders nothing. */
  workspaceId: string | null;
  /** The bound session; the check re-runs when it changes (a new start). */
  sessionId: string | null;
};

type Fetched = { key: string; reason: string | null };

/**
 * `workspaceId:reason` keys dismissed in this page load. Module-level so a
 * dismissal survives the chat unmounting (e.g. "Open Memory" and back).
 */
const dismissedThisLoad = new Set<string>();

/**
 * CC 2.1.354 — "Added a start-up warning … when auto memory's MEMORY.md is
 * over its 200-line or 25KB load limit". Asks `GET /api/doctor/files` for this
 * workspace's `memory` problem once per workspace/session bind and shows its
 * text above the chat, with a link to the workspace Memory page. The server
 * leaves the problem out when auto memory is off there.
 *
 * Dismissing hides it for that workspace and wording until the page reloads;
 * a MEMORY.md that grows further (new wording) shows again.
 */
export function MemoryIndexLimitNotice({ workspaceId, sessionId }: Props) {
  const key = workspaceId && sessionId ? `${workspaceId}:${sessionId}` : null;
  const [fetched, setFetched] = useState<Fetched | null>(null);
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(() => new Set(dismissedThisLoad));

  useEffect(() => {
    if (!key || !workspaceId) return;
    const controller = new AbortController();
    const qs = new URLSearchParams({ workspaceId, kind: "memory" });
    fetch(`/api/doctor/files?${qs.toString()}`, { signal: controller.signal })
      .then(async (res) => {
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const data = (await res.json()) as { problems?: Array<{ kind?: unknown; reason?: unknown }> };
        const problems = Array.isArray(data.problems) ? data.problems : [];
        const hit = problems.find((p) => p && p.kind === "memory" && typeof p.reason === "string");
        setFetched({ key, reason: hit ? (hit.reason as string) : null });
      })
      .catch(() => {
        // Best-effort — /status and /doctor still list it.
      });
    return () => controller.abort();
  }, [key, workspaceId]);

  if (!key || !workspaceId || fetched?.key !== key || !fetched.reason) return null;
  const dismissKey = `${workspaceId}:${fetched.reason}`;
  if (dismissed.has(dismissKey)) return null;

  return (
    <div
      data-testid="memory-index-limit-notice"
      role="status"
      className="flex items-center gap-2 border-b border-amber-500/30 bg-amber-500/10 px-4 py-1.5 text-[11px] text-amber-200"
    >
      <BookOpen className="h-3.5 w-3.5 shrink-0" />
      <span className="min-w-0">
        <strong>Auto memory:</strong> {fetched.reason}
      </span>
      <Link
        href={`/${workspaceId}/memory`}
        data-testid="memory-index-limit-open"
        className="ml-auto shrink-0 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-0.5 text-[10px] hover:bg-amber-500/20"
        title="Open this workspace's memory"
      >
        Open Memory
      </Link>
      <button
        type="button"
        data-testid="memory-index-limit-dismiss"
        onClick={() => {
          dismissedThisLoad.add(dismissKey);
          setDismissed((prev) => new Set(prev).add(dismissKey));
        }}
        className="flex shrink-0 items-center rounded-md p-0.5 text-amber-400 hover:bg-amber-500/20"
        title="Dismiss"
        aria-label="Dismiss notice"
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}
