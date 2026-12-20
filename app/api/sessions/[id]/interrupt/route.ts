import { NextResponse } from "next/server";
import { sessionManager } from "@/lib/server/session-manager";

export const runtime = "nodejs";

export async function POST(_req: Request, ctx: { params: Promise<{ id: string }> }) {
  const { id } = await ctx.params;
  const session = sessionManager.get(id);
  if (!session) return NextResponse.json({ error: "session not found" }, { status: 404 });
  // CC 2.1.346 — this is the Stop button: a user Stop also ends a self-paced
  // `/loop` (its pending wake-up), so it doesn't re-arm after the Stop.
  const { stillQueued, cancelledLoopWakeups } = await session.interrupt({ userStop: true });
  return NextResponse.json({ ok: true, stillQueued, cancelledLoopWakeups });
}
