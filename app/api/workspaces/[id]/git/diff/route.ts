import { NextResponse } from "next/server";
import { getWorkspace } from "@/lib/server/workspaces-store";
import { resolveWorkspaceRepo } from "@/lib/server/workspace-roots";
import { getDiff, isGitError, type DiffMode } from "@/lib/server/git";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

const MODES: DiffMode[] = ["worktree", "staged", "untracked"];

/**
 * GET — unified diff for one file. Optional `?repo=<id>` (CC 2.1.352) picks
 * the repo the same way `git/status` does: an opaque id resolved server-side
 * by `resolveWorkspaceRepo` (unknown → 404); missing → the primary root, as
 * before.
 */
export async function GET(req: Request, ctx: { params: Promise<{ id: string }> }) {
  const { id } = await ctx.params;
  const url = new URL(req.url);
  const path = url.searchParams.get("path");
  const mode = url.searchParams.get("mode") as DiffMode | null;
  const repoParam = url.searchParams.get("repo");
  if (!path) return NextResponse.json({ error: "path required" }, { status: 400 });
  if (!mode || !MODES.includes(mode)) {
    return NextResponse.json(
      { error: `mode must be one of ${MODES.join(", ")}` },
      { status: 400 },
    );
  }

  let result: Awaited<ReturnType<typeof getDiff>>;
  if (repoParam) {
    const resolved = await resolveWorkspaceRepo(id, repoParam);
    if (!resolved?.repo) {
      return NextResponse.json({ error: "repository not found" }, { status: 404 });
    }
    result = await getDiff(resolved.repo.absPath, path, mode);
  } else {
    const ws = await getWorkspace(id);
    if (!ws) return NextResponse.json({ error: "workspace not found" }, { status: 404 });
    result = await getDiff(ws.rootPath, path, mode);
  }
  if (isGitError(result)) {
    return NextResponse.json({ error: result.message, code: result.code }, { status: 500 });
  }
  return NextResponse.json(result);
}
