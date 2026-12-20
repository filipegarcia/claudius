"use client";

import { useState } from "react";
import { Loader2, MoveDownRight } from "lucide-react";
import { cn } from "@/lib/utils/cn";

/**
 * CC 2.1.337 parity — "Added 'Run in background' for a running skill in
 * Desktop, cloud and Remote Control sessions, except on third-party
 * providers; `background: false` in its frontmatter keeps it in the
 * conversation".
 *
 * Sits on a running Skill row's header, next to the elapsed timer. A click
 * asks the engine to background that one tool call (the SDK's
 * `backgroundTasks(toolUseId)` via `POST /api/sessions/:id/background-task`);
 * the skill keeps running, its tool call returns at once, and the turn goes
 * on. Whether a skill *may* go to the background (third-party providers,
 * `background: false`) is the engine's rule — Claudius just reports a refusal
 * on the row instead of guessing.
 */
export function RunInBackgroundButton({
  sessionId,
  toolUseId,
  onMoved,
}: {
  sessionId: string;
  toolUseId: string;
  /** The engine took it; the row keeps a "Continuing in background" badge. */
  onMoved?: () => void;
}) {
  const [state, setState] = useState<"idle" | "moving" | "moved" | "refused" | "failed">("idle");

  async function run(e: React.MouseEvent) {
    e.stopPropagation();
    if (state === "moving" || state === "moved") return;
    setState("moving");
    try {
      const res = await fetch(`/api/sessions/${encodeURIComponent(sessionId)}/background-task`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ toolUseId }),
      });
      const body = (await res.json().catch(() => ({}))) as { backgrounded?: boolean };
      if (!res.ok) setState("failed");
      else if (body.backgrounded) {
        setState("moved");
        onMoved?.();
      } else setState("refused");
    } catch {
      setState("failed");
    }
  }

  if (state === "moved") {
    return (
      <span data-testid="tool-call-run-in-background-moved" className="text-[10px] text-sky-300" role="status">
        Moving to background…
      </span>
    );
  }
  if (state === "refused") {
    return (
      <span
        data-testid="tool-call-run-in-background-refused"
        role="status"
        className="text-[10px] text-amber-400"
        title="Claude Code kept this skill in the conversation. Skills stay put on third-party providers or with `background: false` in their frontmatter, and one that already finished has nothing to move."
      >
        This skill can&apos;t move to the background
      </span>
    );
  }
  return (
    <>
      {state === "failed" && (
        <span data-testid="tool-call-run-in-background-failed" role="status" className="text-[10px] text-amber-400">
          Couldn&apos;t reach the session
        </span>
      )}
    <button
      type="button"
      data-testid="tool-call-run-in-background"
      onClick={run}
      disabled={state === "moving"}
      className={cn(
        "inline-flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 text-[10px] font-medium text-[var(--muted)]",
        "hover:bg-[var(--panel)] hover:text-[var(--foreground)] disabled:opacity-60",
      )}
      title="Let this skill keep running in the background while Claude carries on"
    >
      {state === "moving" ? <Loader2 className="h-3 w-3 animate-spin" /> : <MoveDownRight className="h-3 w-3" />}
      {state === "failed" ? "Try again" : "Run in background"}
    </button>
    </>
  );
}
