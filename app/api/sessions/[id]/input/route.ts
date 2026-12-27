import { randomUUID } from "node:crypto";
import { NextResponse } from "next/server";
import { recordSendUses } from "@/lib/server/asset-ingest";
import { deadSessionResponse, sessionManager } from "@/lib/server/session-manager";
import { SESSION_OWNED_ERROR } from "@/lib/server/session-locks";
import { recordSuggestedMessage } from "@/lib/server/suggested-messages-db";
import { recordGoalMessage } from "@/lib/server/goal-messages-db";
import type { SendInputRequest, SendInputResponse } from "@/lib/shared/events";

export const runtime = "nodejs";

export async function POST(req: Request, ctx: { params: Promise<{ id: string }> }) {
  const { id } = await ctx.params;
  // Validate before any restart below, so an empty (or cross-origin) POST
  // can't spawn an SDK child just to be told 400.
  const body = (await req.json().catch(() => null)) as SendInputRequest | null;
  const hasText = typeof body?.text === "string" && body.text.length > 0;
  const hasImages = Array.isArray(body?.images) && body.images.length > 0;
  if (!body || (!hasText && !hasImages)) {
    return NextResponse.json({ error: "text or images required" }, { status: 400 });
  }
  // CC 2.1.311 — the SDK process ended on its own (crash, non-zero exit):
  // `sendInput` would silently drop this message while we answered `ok`.
  // `restartIfDead` hands back the live session unchanged, rebuilds a dead
  // one from its transcript, or joins a rebuild another send started; if it
  // can't, say so instead of pretending the message went through.
  const live = await sessionManager.restartIfDead(id);
  if (!live.ok) {
    const { error, status } = deadSessionResponse(live);
    return NextResponse.json({ error }, { status });
  }
  const session = live.session;
  // U23a — another Claudius process took this session over: the message
  // would go nowhere (the session is closing), so say who owns it instead.
  const owner = session.claimLostTo();
  if (owner) {
    return NextResponse.json({ error: SESSION_OWNED_ERROR, owner }, { status: 409 });
  }

  // Stable uuid for this message — used by both branches (immediate dispatch
  // and queue enqueue) so provenance bookkeeping below is consistent whether
  // the message runs now or later. Falls back to a server-minted id when the
  // client didn't supply one.
  const uuid = body.uuid ?? randomUUID();
  const text = body.text ?? "";

  // Provenance bookkeeping fires REGARDLESS of immediate-vs-queued. The
  // suggested/goal/asset records are keyed by `uuid`, which is the same id
  // the eventual `sendInput()` broadcast will carry — so the badge re-renders
  // correctly whether the message dispatches now or after sitting in the
  // queue for several turns. Best-effort: a bookkeeping failure must never
  // fail the send.
  if (body.fromSuggestion) {
    void recordSuggestedMessage(session.cwd, {
      sessionId: session.id,
      messageUuid: uuid,
      text,
    }).catch((err) => console.warn("[input] recordSuggestedMessage:", err));
  }
  if (body.fromGoal) {
    void recordGoalMessage(session.cwd, {
      sessionId: session.id,
      messageUuid: uuid,
      text,
    }).catch((err) => console.warn("[input] recordGoalMessage:", err));
  }
  if (hasImages) {
    void recordSendUses({
      cwd: session.cwd,
      sessionId: session.id,
      messageUuid: uuid,
      occurredMs: Date.now(),
      images: body.images!,
    }).catch((err) => console.warn("[input] recordSendUses:", err));
  }

  // Decide: dispatch immediately vs. enqueue. The server is the authority on
  // this — the previous client-side decision (check `pending` in React state)
  // was racy across tabs and broken for backgrounded tabs whose SSE stream
  // had stalled. Server-side state is the only source of truth.
  //
  //   - `forceQueue: true`     → always enqueue, regardless of mode.
  //                              Matches the old explicit `enqueue()` API:
  //                              "stage a message to send after the current
  //                              train of thought, never interrupt".
  //   - mode "asap"            → never enqueue. Push straight to the SDK
  //                              input pipe even when a turn is in flight;
  //                              the SDK runs it as the very next turn.
  //                              Mirrors the Claude Code TUI's fast-pipe.
  //   - mode "wait" + busy OR
  //     queue non-empty        → enqueue. "Queue non-empty" preserves FIFO
  //                              order so a fresh message can't jump the
  //                              line ahead of staged items.
  //   - mode "wait" + idle +
  //     empty queue            → dispatch immediately. Normal fast path.
  const forceQueue = !!body.forceQueue;
  const dispatchMode = session.effectiveQueueDispatchMode;
  // CC 2.1.347 — `isIdleForDispatch`, not `getStatus() === "idle"`: while a
  // docked "auto mode blocked this" card is up (an ask Claude isn't waiting
  // on) the session reads "needs_input", but the message is sent, not queued.
  const isIdle = session.isIdleForDispatch();
  // CC 2.1.352 — rows held by a Stop don't count: a message sent after Stop
  // starts the next turn, and its success sends the held rows after it.
  const queueLen = await session.unheldQueueLength();
  const shouldEnqueue =
    forceQueue ||
    (dispatchMode === "wait" && (!isIdle || queueLen > 0));

  if (shouldEnqueue) {
    await session.enqueueMessage({
      text,
      images: body.images,
      uuid,
      slash: body.slash,
      fromSuggestion: body.fromSuggestion,
      fromGoal: body.fromGoal,
    });
    const res: SendInputResponse = { ok: true, queued: true, uuid };
    return NextResponse.json(res);
  }

  // Forward the uuid (client-minted or server-fallback) so the user message
  // lands in the session's SSE buffer with the same id the optimistic local
  // add used, and so the SDK writes that same uuid to the on-disk JSONL.
  // `slash` opts in to the no-echo dispatch for SDK-handled slash commands
  // (/compact, /init, etc.).
  // CC 2.1.280 — forward large-paste provenance on the immediate path. (The
  // queued path persists to the queued_messages table and doesn't carry it, so
  // a paste that's queued-then-drained loses only the marker, not the text.)
  const sendOpts: { uuid: string; slash?: boolean; inlinePastes?: string[] } = { uuid };
  if (body.slash) sendOpts.slash = true;
  // The body is untyped JSON: keep only real, non-empty strings.
  const inlinePastes = Array.isArray(body.inlinePastes)
    ? (body.inlinePastes as unknown[]).filter((p): p is string => typeof p === "string" && p.length > 0)
    : [];
  if (inlinePastes.length > 0) sendOpts.inlinePastes = inlinePastes;
  session.sendInput(text, body.images, sendOpts);

  const res: SendInputResponse = { ok: true, queued: false, uuid };
  return NextResponse.json(res);
}
