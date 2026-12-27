import { NextResponse } from "next/server";
import { getWorkspace, listWorkspaces } from "@/lib/server/workspaces-store";
import { configFileChecks, listConfigFileProblems, telemetryEnv } from "@/lib/server/config-file-problems";

export const runtime = "nodejs";

/**
 * CC 2.1.327 parity — the broken agent/skill file and keybindings.json part
 * of `GET /api/doctor`, on its own so the /status overlay can show a problem
 * count without paying for the full doctor run (which also runs a prompt
 * audit over every workspace and shells out to `git`).
 *
 * /status calls it without arguments so its count covers the same set of
 * workspaces /doctor lists. `?workspaceId=` narrows the project scope to
 * that workspace (plus the user scope). The id is only a lookup key into the workspace store — the
 * directory read is the store's `rootPath`, never a path from the request.
 * Without it, every workspace is checked, exactly like /doctor.
 *
 * CC 2.1.354 — `?kind=memory` returns only the over-limit MEMORY.md problem
 * (the chat's start-up notice asks for it per workspace, so it skips the
 * agent/skill/keybindings parse).
 */
export async function GET(req: Request) {
  const params = new URL(req.url).searchParams;
  const workspaceId = params.get("workspaceId");
  const only = params.get("kind") === "memory" ? "memory" : undefined;
  let workspaces: Awaited<ReturnType<typeof listWorkspaces>> = [];
  try {
    if (workspaceId) {
      const ws = await getWorkspace(workspaceId);
      workspaces = ws ? [ws] : [];
    } else {
      workspaces = await listWorkspaces();
    }
  } catch {
    // best-effort — still report the user scope and keybindings.json.
  }
  // CC 2.1.328 — plus the OpenTelemetry no-endpoint notice.
  const problems = await listConfigFileProblems(workspaces, { env: await telemetryEnv(), only });
  return NextResponse.json({ problems, checks: configFileChecks(problems) });
}
