import { NextResponse } from "next/server";
import { getWorkspace } from "@/lib/server/workspaces-store";
import { customizationSrcDir, getCustomization } from "@/lib/server/customizations-store";
import { resolveWorkspaceRepo } from "@/lib/server/workspace-roots";
import { getStatus, isGitError } from "@/lib/server/git";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

/**
 * GET — `git status` for the workspace.
 *
 * CC 2.1.352 parity: optional `?repo=<id>` picks one of the repos from
 * `GET git/repos` (an opaque id looked up server-side; unknown → 404). With
 * no `repo`, the primary root is used as before — and when that isn't a git
 * repository, the workspace's first repo (e.g. the first repo inside a
 * multi-repo parent folder) so `/diff` works there with no selector.
 */
export async function GET(req: Request, ctx: { params: Promise<{ id: string }> }) {
  const { id } = await ctx.params;
  const repoParam = new URL(req.url).searchParams.get("repo");

  let result: Awaited<ReturnType<typeof getStatus>>;
  if (repoParam) {
    const resolved = await resolveWorkspaceRepo(id, repoParam);
    if (!resolved?.repo) {
      return NextResponse.json({ error: "repository not found" }, { status: 404 });
    }
    result = await getStatus(resolved.repo.absPath);
  } else {
    // Customizations aren't workspaces; the Git pane passes the `cust_<id>` id.
    // Resolve its mirror dir directly and run the same git status.
    let rootPath: string;
    if (id.startsWith("cust_")) {
      const cust = await getCustomization(id).catch(() => null);
      if (!cust) return NextResponse.json({ error: "customization not found" }, { status: 404 });
      rootPath = customizationSrcDir(id);
    } else {
      const ws = await getWorkspace(id);
      if (!ws) return NextResponse.json({ error: "workspace not found" }, { status: 404 });
      rootPath = ws.rootPath;
    }
    result = await getStatus(rootPath);
    // Not a repo itself — fall back to the workspace's first repo (only listed
    // on this path, so the common single-repo poll costs no extra git calls).
    if (isGitError(result) && result.code === "not-a-repo" && !id.startsWith("cust_")) {
      const resolved = await resolveWorkspaceRepo(id, null);
      if (resolved?.repo) result = await getStatus(resolved.repo.absPath);
    }
  }
  if (isGitError(result)) {
    if (result.code === "not-a-repo") {
      return NextResponse.json({ isRepo: false, files: [] });
    }
    return NextResponse.json({ error: result.message, code: result.code }, { status: 500 });
  }
  return NextResponse.json(result);
}
