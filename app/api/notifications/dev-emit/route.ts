import { NextResponse } from "next/server";
import { notificationBus } from "@/lib/server/notification-bus";
import { resolveTrustedCwd } from "@/lib/server/trusted-cwd";
import type { ServerEvent } from "@/lib/shared/events";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

/**
 * Dev-only: synchronously call `notificationBus.recordSessionEvent` for a
 * synthesized event. Used by the e2e to assert the bus → DB → SSE → UI chain
 * end-to-end without depending on a live SDK turn.
 *
 * Body: { cwd: string; sessionId: string; event: ServerEvent }, or a
 * scheduler run's row: { cwd, runId, jobId, event } (`run_finished`, or an
 * `error` → "Scheduled run errored"), through `recordSchedulerEvent`, as
 * the scheduler records it. `runId` and `jobId` together take the place of
 * `sessionId`, which is then ignored; each is `String()`'d.
 *
 * Gated by NODE_ENV !== 'production' so production builds 404 the route.
 */
type Body = {
  cwd?: string;
  sessionId?: string;
  /** With `jobId`: a scheduler run's row (`recordSchedulerEvent`). */
  runId?: string;
  jobId?: string;
  event?: ServerEvent;
  /**
   * Forwarded to the bus as `hasSubscribers`. Lets the e2e test simulate a
   * backgrounded session (the user has switched to another in-app tab, so
   * the previous session's SSE has 0 subscribers). When omitted, the bus
   * sees `undefined` and treats it as "caller didn't tell us" → notify.
   */
  hasSubscribers?: boolean;
};

export async function POST(req: Request) {
  if (process.env.NODE_ENV === "production") {
    return NextResponse.json({ error: "dev-only endpoint" }, { status: 404 });
  }
  const body = (await req.json().catch(() => ({}))) as Body;
  if (!body.cwd || (!body.sessionId && !(body.runId && body.jobId)) || !body.event) {
    return NextResponse.json(
      { error: "cwd, sessionId, event required" },
      { status: 400 },
    );
  }
  const scheduler = !!body.runId && !!body.jobId;
  // recordSessionEvent opens `<cwd>/.claudius.db`, so this is a real write
  // sink even though the route is dev-gated.
  const cwd = await resolveTrustedCwd(body.cwd);
  if (!cwd) return NextResponse.json({ error: "unknown cwd" }, { status: 400 });
  if (scheduler) {
    await notificationBus.recordSchedulerEvent(
      cwd,
      String(body.runId),
      String(body.jobId),
      body.event,
    );
  } else {
    // The guard above let a session row through only with a `sessionId`.
    await notificationBus.recordSessionEvent(cwd, body.sessionId as string, body.event, {
      ...(typeof body.hasSubscribers === "boolean"
        ? { hasSubscribers: body.hasSubscribers }
        : {}),
    });
  }
  // Return the workspace totals so the e2e can sanity-check synchronously.
  // We strip down to just `{[workspaceId]: totalUnread}` so the test surface
  // matches the prior return shape — internal state-shape changes don't
  // ripple into the fixture.
  const states = await notificationBus.getAllWorkspaceStates();
  const counts: Record<string, number> = {};
  for (const [id, s] of Object.entries(states)) counts[id] = s.totalUnread;
  return NextResponse.json({ ok: true, counts });
}
