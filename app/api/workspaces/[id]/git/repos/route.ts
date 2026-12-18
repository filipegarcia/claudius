import { NextResponse } from "next/server";
import { getWorkspace } from "@/lib/server/workspaces-store";
import { listWorkspaceRepos, toPublicRepo } from "@/lib/server/workspace-roots";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

/**
 * GET — CC 2.1.352 parity. The git repositories `/diff` can show for this
 * workspace: the primary repo, the repos of its additional directories
 * (`/add-dir`), or — when the workspace folder isn't a repo itself — each
 * repo directly inside it. See `listWorkspaceRepos`.
 *
 * Only `{ id, label, source }` leaves the server. The client passes `id` back
 * as `?repo=` on `git/status` / `git/diff`, which resolve that one id against
 * server-built candidates (`resolveWorkspaceRepo`), so no request value ever
 * becomes a git cwd.
 */
export async function GET(_req: Request, ctx: { params: Promise<{ id: string }> }) {
  const { id } = await ctx.params;
  // Customizations are single-root mirrors with no add-dirs; the overlay
  // falls back to the plain status call for them.
  if (id.startsWith("cust_")) return NextResponse.json({ repos: [] });
  const ws = await getWorkspace(id);
  if (!ws) return NextResponse.json({ error: "workspace not found" }, { status: 404 });
  const repos = await listWorkspaceRepos(ws);
  return NextResponse.json({ repos: repos.map(toPublicRepo) });
}
