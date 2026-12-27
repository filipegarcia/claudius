import { NextResponse } from "next/server";
import { sep } from "node:path";
import { sessionManager } from "@/lib/server/session-manager";
import { resolveTrustedCwd } from "@/lib/server/trusted-cwd";
import { resolveActiveWorkspace } from "@/lib/server/active-workspace";
import { resolveActiveCustomization } from "@/lib/server/active-customization";
import {
  customizationSrcDir,
  customizationsRoot,
} from "@/lib/server/customizations-store";
import { getWorkspace, listWorkspaces, type Workspace } from "@/lib/server/workspaces-store";
import { info as sessionFileInfo } from "@/lib/server/sessions-store";
import { resumeAgent, resumePermissionMode } from "@/lib/server/session-resume";
import { findSessionOpenElsewhere } from "@/lib/server/peer-source";
import { forkWorktreeCwd } from "@/lib/server/fork-worktrees";
import { SessionOwnedError } from "@/lib/server/session-locks";
import { setPromptDraft } from "@/lib/server/prompt-drafts-db";
import type { CreateSessionRequest } from "@/lib/shared/events";
import { mergeSessionDefaults } from "@/lib/shared/session-defaults";

/**
 * True when `cwd` points at a customization's editable mirror
 * (`<customizationsRoot>/<id>/src`). Customizations have no Workspace record,
 * so their per-session defaults (notably bypassPermissions) can't come from a
 * workspace — they're re-injected here. Matches both the active-customization
 * cookie path and an explicit `body.cwd`.
 */
function isCustomizationCwd(cwd: string): boolean {
  const root = customizationsRoot();
  return (cwd === root || cwd.startsWith(root + sep)) && cwd.endsWith(sep + "src");
}

/**
 * Defensive ceiling on the seed-draft size — matches the prompt-draft PUT
 * route. Right-click selections in Electron can be unbounded (whole page),
 * so we trim rather than reject.
 */
const MAX_INITIAL_DRAFT_TEXT = 200_000;

export const runtime = "nodejs";

/**
 * Session ids are always `crypto.randomUUID()` (see `lib/server/session.ts`
 * `requestedId = opts.id ?? opts.resume ?? randomUUID()`) and the client only
 * ever sends one back verbatim (`lib/client/use-session.ts`). `body.resume`
 * flows straight through `sessionManager.create()` into the SDK's `resume`
 * option — which becomes a literal CLI argument to the spawned Claude Code
 * binary. Pre-0.3.208 SDKs parsed a dash-leading value (e.g. `--version`) as
 * its own flag instead of an argument; the 0.3.208 SDK fix closes that in the
 * CLI's argv construction, but this route is a cross-origin-reachable POST
 * body field (Next.js route handlers aren't CSRF-gated), so we validate the
 * shape here too rather than relying solely on the dependency.
 */
const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export async function POST(req: Request) {
  let body: CreateSessionRequest = {};
  try {
    body = (await req.json()) as CreateSessionRequest;
  } catch {
    body = {};
  }
  if (typeof body.resume === "string" && !UUID_RE.test(body.resume)) {
    return NextResponse.json({ error: "invalid resume id" }, { status: 400 });
  }
  // Default cwd resolution order:
  //   1. explicit body.cwd
  //   2. when resuming: the session's *original* cwd from its JSONL on disk
  //      (must come before the workspace fallback — otherwise the SDK looks
  //      in the wrong project dir, can't find the session, and silently
  //      starts a fresh conversation under a new id)
  //   3. active workspace from cookie / hint
  //   4. process.cwd() (legacy fallback, kept so headless callers still work)
  // An explicit cwd decides where the agent subprocess is spawned, so it has
  // to be a directory the user actually registered rather than one the caller
  // named — see lib/server/trusted-cwd.ts. Every other branch below derives
  // the cwd server-side (resume JSONL, active-workspace cookie, customization
  // mirror) and needs no check.
  let cwd: string | undefined;
  if (body.cwd) {
    const trusted = await resolveTrustedCwd(body.cwd);
    if (!trusted) return NextResponse.json({ error: "unknown cwd" }, { status: 400 });
    cwd = trusted;
  }
  let originWs: Workspace | null = null;
  // DEC3 (CC 2.1.221) — a resumed `/fork` with a registered worktree opens in
  // that worktree instead of the source cwd it inherited in its transcript.
  // The worktree path is server-derived (never from the request), so it's
  // trusted directly, exactly like the JSONL cwd below. Its workspace defaults
  // come from the source repo's workspace, since a worktree path matches no
  // `rootPath`.
  if (!cwd && body.resume) {
    const wt = await forkWorktreeCwd(body.resume).catch(() => null);
    if (wt) {
      cwd = wt.cwd;
      const all = await listWorkspaces().catch(() => [] as Workspace[]);
      originWs = all.find((w) => w.rootPath === wt.sourceCwd) ?? null;
    }
  }
  if (!cwd && body.resume) {
    try {
      const info = await sessionFileInfo(body.resume);
      if (info?.cwd) cwd = info.cwd;
    } catch {
      // fall through to workspace resolution
    }
  }
  if (!cwd && typeof body.workspaceId === "string" && body.workspaceId) {
    // The chat names the workspace it's showing. Prefer that to the cookie:
    // the cookie is shared by every window and can point at another
    // workspace (see app/api/sessions/open-tabs/route.ts), which put a new
    // tab's session in the wrong project, and the strip then dropped it as
    // foreign on the next save. Store lookup only; an unknown id falls
    // through to the cookie as before.
    const ws = await getWorkspace(body.workspaceId).catch(() => null);
    if (ws) {
      cwd = ws.rootPath;
      originWs = ws;
    }
  }
  if (!cwd) {
    // Active-customization cookie wins over the workspace cookie — a chat
    // opened inside a customization must run against its mirror.
    const cust = await resolveActiveCustomization().catch(() => null);
    if (cust) {
      cwd = customizationSrcDir(cust.id);
    } else {
      const ws = await resolveActiveWorkspace().catch(() => null);
      if (ws) {
        cwd = ws.rootPath;
        originWs = ws;
      }
    }
  } else if (!isCustomizationCwd(cwd)) {
    // Explicit workspace cwd — find the workspace whose rootPath matches so
    // its defaults still apply. (Customization cwds have no workspace.)
    const all = await listWorkspaces().catch(() => [] as Workspace[]);
    originWs = all.find((w) => w.rootPath === cwd) ?? null;
  }

  // Merge: context defaults *under* explicit body fields. Spec rule:
  //   effective = { ...defaults, ...request }
  // Customization cwds carry no workspace, so re-inject the bypassPermissions
  // default the customization workspace used to provide — otherwise every
  // Write in a customization chat would prompt.
  const defaults =
    cwd && isCustomizationCwd(cwd)
      ? { permissionMode: "bypassPermissions" as const }
      : originWs?.defaults ?? {};
  const {
    model,
    permissionMode,
    agent,
    maxBudgetUsd,
    taskBudgetTokens,
    maxTurns,
    fallbackModel,
    sandboxEnabled,
    sandboxFilesystemDisabled,
    sandboxNetworkAllowedDomains,
    sandboxNetworkStrictAllowlist,
    sandboxAllowSavedLogins,
    sandboxAllowNewRepositories,
    enable1mContext,
    persistSession,
    additionalDirectories,
    systemPromptAppend,
    planModeInstructions,
    restrictedMode,
  } = mergeSessionDefaults(body, defaults);
  // CC 2.1.292 — a resume keeps plan mode (live, or recorded in the
  // transcript) unless the request names a mode itself. Without this the
  // workspace default — or "default" — replaced it on every resume,
  // including a tab switch's wake POST on a live session. CC 2.1.352 — and
  // a Manual mode the user picked (see `resumePermissionMode`).
  const effectivePermissionMode =
    typeof body.resume === "string" && body.permissionMode === undefined && cwd
      ? await resumePermissionMode(body.resume, cwd, permissionMode)
      : permissionMode;
  // CC 2.1.334 parity — "Fixed a branch made with /branch under --agent
  // losing the agent when resumed". A resumed `/fork` runs as the agent the
  // fork route recorded for it unless the request names one; the workspace
  // default only applies when neither does.
  const effectiveAgent =
    typeof body.resume === "string"
      ? await resumeAgent(body.resume, body.agent, agent)
      : agent;

  // CC 2.1.354 — notice when the conversation is still open in another
  // process (a terminal `claude`, the desktop app, another Claudius). Asked
  // before spawning, and only when this server isn't already hosting it, or
  // our own SDK child would be the registry record found.
  const openElsewhere =
    typeof body.resume === "string" && !sessionManager.get(body.resume)
      ? await findSessionOpenElsewhere(body.resume).catch(() => null)
      : null;

  // Surface the underlying error to the renderer. Without this, an
  // unhandled throw in Session construction / start (DB, SDK spawn,
  // account-profile provisioning, …) bubbles to Next as a bare 500 with
  // no body — the toast shows "create session failed: 500" and the
  // packaged build's child-process stderr goes to /dev/null when launched
  // from Finder. Returning `{ error, name }` makes the cause visible
  // in-app and to anyone curling the endpoint directly.
  let session;
  try {
    session = await sessionManager.create({
      cwd,
      model,
      agent: effectiveAgent,
      maxBudgetUsd,
      taskBudgetTokens,
      maxTurns,
      fallbackModel,
      sandboxEnabled,
      sandboxFilesystemDisabled,
      sandboxNetworkAllowedDomains,
      sandboxNetworkStrictAllowlist,
      sandboxAllowSavedLogins,
      sandboxAllowNewRepositories,
      enable1mContext,
      persistSession,
      additionalDirectories,
      systemPromptAppend,
      planModeInstructions,
      permissionMode: effectivePermissionMode,
      restrictedMode,
      resume: body.resume,
      resumeSessionAt: body.resumeSessionAt,
      // U23a — "Take over" a session another Claudius process owns.
      takeover: body.takeover === true,
    });
  } catch (err) {
    // U23a — another Claudius process owns this session (its lock under
    // ~/.claude/.claudius/session-locks): say who, so the tab can show it
    // read-only and offer "Take over" (the same POST with `takeover: true`).
    if (err instanceof SessionOwnedError) {
      return NextResponse.json({ error: err.message, owner: err.owner }, { status: 409 });
    }
    const message = err instanceof Error ? err.message : String(err);
    const name = err instanceof Error ? err.name : "Error";
    console.error("[api/sessions] sessionManager.create failed:", err);
    return NextResponse.json({ error: message, name }, { status: 500 });
  }

  // If sessionManager returned an existing in-memory session via resume
  // idempotency, its mode is whatever it was last set to — possibly stale
  // relative to a freshly-changed workspace default. Reconcile so the
  // session honours the current effective `permissionMode` regardless of
  // when the underlying SDK process was originally spawned.
  if (effectivePermissionMode && session.getPermissionMode() !== effectivePermissionMode) {
    await session.setPermissionMode(effectivePermissionMode);
  }

  // Seed the composer draft, if requested. Written here (BEFORE the
  // response is returned) so the renderer's per-session draft GET reads
  // our text back — there's no in-memory race because by the time the
  // renderer learns about this session, the row already exists. Used by
  // the Electron right-click "Start New Chat With Selection" path.
  if (typeof body.initialDraftText === "string" && body.initialDraftText.length > 0) {
    const trimmed =
      body.initialDraftText.length > MAX_INITIAL_DRAFT_TEXT
        ? body.initialDraftText.slice(0, MAX_INITIAL_DRAFT_TEXT)
        : body.initialDraftText;
    try {
      await setPromptDraft(session.cwd, session.id, trimmed, []);
    } catch (err) {
      // Best-effort — log so a misconfigured DB is debuggable, but don't
      // fail the session-create. Composer will come up empty if this
      // fails, same fail-safe as a normal draft-write error.
      console.error("[api/sessions] initialDraftText write failed:", err);
    }
  }

  return NextResponse.json({
    id: session.id,
    cwd: session.cwd,
    model: session.model,
    ...(openElsewhere ? { openElsewhere } : {}),
  });
}

export async function GET(req: Request) {
  const url = new URL(req.url);
  const workspaceId = url.searchParams.get("workspaceId");
  const customizationId = url.searchParams.get("customizationId");
  let filter: ((cwd: string) => boolean) | null = null;
  if (customizationId) {
    // Scope the picker to a customization's mirror. No workspace lookup —
    // the src dir is derived directly from the id.
    const srcDir = customizationSrcDir(customizationId);
    filter = (cwd) => cwd === srcDir;
  } else if (workspaceId) {
    const ws = await getWorkspace(workspaceId).catch(() => null);
    if (ws) filter = (cwd) => cwd === ws.rootPath;
  }
  const list = sessionManager
    .list()
    .map((s) => ({
      id: s.id,
      cwd: s.cwd,
      model: s.model,
      title: s.title ?? null,
      // Epoch ms when this session was constructed; used by the client to
      // derive a readable fallback tab label ("Jun 30 at 2:15 PM") for
      // sessions that have no user-set title yet.
      createdAt: s.createdAt,
      // Coarse "is the agent doing something right now?" signal so the
      // SessionTabs strip can paint the dot for non-active tabs whose SSE
      // isn't bound to this client. See Session.getStatus().
      status: s.getStatus(),
      // Account this live session is pinned to. Resolved in memory at
      // `Session.start()`, so it's correct even before the pin has been
      // flushed to the DB — which is what `/api/sessions/all` reads. The
      // client merges live over disk, so a just-spawned session still gets
      // a correct badge. `undefined` (no profile configured) is spread away
      // rather than clobbering the disk value.
      ...(s.accountProfileId ? { accountId: s.accountProfileId } : {}),
      ...(s.accountProfileLabel ? { accountLabel: s.accountProfileLabel } : {}),
    }))
    .filter((s) => (filter ? filter(s.cwd) : true));
  return NextResponse.json(list);
}
