import { NextResponse } from "next/server";
import { fork } from "@/lib/server/sessions-store";
import { createForkWorktree, inheritForkWorktree } from "@/lib/server/fork-worktrees";
import { resolveTrustedCwd } from "@/lib/server/trusted-cwd";
import { sessionManager } from "@/lib/server/session-manager";
import { mergeSessionState } from "@/lib/server/sessions-db";
import {
  carryForkGoal,
  carryRewindPermissionMode,
  forkAgentStateCwd,
  persistedForkAgent,
} from "@/lib/server/session-resume";
import { forkAgentRecord } from "@/lib/shared/fork-agent";

export const runtime = "nodejs";

type Body = {
  sessionId: string;
  upToMessageId?: string;
  title?: string;
  dir?: string;
  /**
   * CC 2.1.221 (DEC3) — when true (the `/fork` slash path), give the fork its
   * own git worktree off `cwd`'s repo. The rewind-fork path omits it and stays
   * on the shared checkout.
   */
  worktree?: boolean;
  /** Source session's working directory (needed to locate the repo). */
  cwd?: string;
};

export async function POST(req: Request) {
  const body = (await req.json()) as Body;
  if (!body?.sessionId) return NextResponse.json({ error: "sessionId required" }, { status: 400 });
  try {
    const result = await fork(body.sessionId, {
      upToMessageId: body.upToMessageId,
      title: body.title,
      dir: body.dir,
    });
    // DEC3: optionally carve off a worktree for the new fork. Best-effort —
    // a failure (non-git source, untrusted cwd, git error) leaves the fork on
    // the shared checkout rather than failing the fork.
    // CC 2.1.299 parity — a repo whose worktree couldn't be made (no commits
    // yet, bare-repository root, git error) reports why as `worktreeError`.
    let worktree = null;
    let worktreeError: string | undefined;
    if (body.worktree && typeof body.cwd === "string") {
      const sourceCwd = await resolveTrustedCwd(body.cwd).catch(() => null);
      if (sourceCwd) {
        const created = await createForkWorktree(sourceCwd, result.sessionId).catch(() => null);
        if (created?.ok) worktree = created.worktree;
        else if (created?.reason) worktreeError = created.reason;
      }
    } else if (!body.worktree) {
      // CC 2.1.341 parity — a rewind (or any fork without its own worktree)
      // of a session that runs in a `/fork` worktree stays in that worktree,
      // instead of resuming on the main checkout its transcript starts in.
      await inheritForkWorktree(body.sessionId, result.sessionId);
    }
    // CC 2.1.334 parity — "Fixed a branch made with /branch under --agent
    // losing the agent when resumed". `forkSession` records nothing about
    // the main-thread agent, so carry the source's (live, or recorded when
    // the source is itself a reaped fork) into the fork's state bag, where
    // every resume path reads it back. Written after the worktree exists so
    // `forkAgentStateCwd` resolves the SOURCE repo's DB, as the reads do.
    // Best-effort — a failure leaves the fork on the workspace default.
    // A loaded source is authoritative — its `agent` is undefined after the
    // user cleared it, and that must not fall through to a stale record.
    const live = sessionManager.get(body.sessionId);
    const sourceAgent = live
      ? live.agent
      : await persistedForkAgent(body.sessionId).catch(() => undefined);
    if (sourceAgent) {
      const stateCwd = await forkAgentStateCwd(result.sessionId).catch(() => null);
      if (stateCwd) {
        await mergeSessionState(stateCwd, result.sessionId, forkAgentRecord(sourceAgent)).catch(
          () => {},
        );
      }
    }
    // CC 2.1.354 — a rewind or `/fork` keeps the source's current permission
    // mode (plan, or a Manual the user picked); a plan-stamped chosen prompt
    // still turns plan on. And a still-active `/goal` comes along. After
    // `inheritForkWorktree`, so both land under the worktree cwd the resume
    // reads. Best-effort.
    await carryRewindPermissionMode(body.sessionId, result.sessionId, { rewind: !!body.upToMessageId });
    await carryForkGoal(body.sessionId, result.sessionId);
    return NextResponse.json({ ...result, worktree, ...(worktreeError ? { worktreeError } : {}) });
  } catch (err) {
    return NextResponse.json(
      { error: err instanceof Error ? err.message : String(err) },
      { status: 500 },
    );
  }
}
