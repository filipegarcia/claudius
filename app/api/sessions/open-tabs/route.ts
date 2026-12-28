import { NextResponse } from "next/server";
import { resolveActiveCwd } from "@/lib/server/active-customization";
import { customizationSrcDir, getCustomization } from "@/lib/server/customizations-store";
import { getWorkspace, listWorkspaces } from "@/lib/server/workspaces-store";
import {
  getActiveTab,
  getOpenTabs,
  getPinnedTabs,
  getTabLabelMaxWidth,
  setActiveTab,
  setOpenTabs,
  setPinnedTabs,
  setTabLabelMaxWidth,
  TAB_LABEL_DEFAULT,
} from "@/lib/server/open-tabs-db";
import { getSessionTitlesByCwd, listIndexedSessions } from "@/lib/server/sessions-db";
import { info as getTranscriptInfo } from "@/lib/server/sessions-store";

export const runtime = "nodejs";

/**
 * Persistent tab strip — stores the user's open session-tab list in the
 * per-cwd `.claudius.db` so closing the browser and coming back later
 * restores the same tabs.
 *
 * Which cwd: the chat names its own context in the query string
 * (`?workspaceId=` or `?customizationId=`, resolved against the stores —
 * never a caller-supplied path). Without one we fall back to the active
 * context cookie, for older callers.
 *
 * The cookie used to be the only source, and it is shared by every window
 * and tab of the browser / Electron session. Anything that moved it away
 * from the page's workspace — another window, a workspace switch racing an
 * in-flight save, a prefetched `<Link>` into another workspace (the proxy
 * syncs the cookie on prefetches too) — made this window read another
 * workspace's strip and write its own strip over that workspace's saved
 * tabs. The user saw their tabs vanish and sessions from other workspaces
 * appear, repeatedly. Scoping by the page's own id makes the strip immune
 * to wherever the cookie happens to point.
 *
 * v1: last-write-wins. If two browser windows are open against the same
 * workspace, whichever closes/opens a tab last clobbers the other's view.
 * Acceptable for now — we already coordinate per-session writes via
 * useTabClaim (BroadcastChannel), but tab-strip state isn't worth the
 * extra plumbing.
 */

type Scope = { ok: true; cwd: string } | { ok: false; status: number; error: string };

async function resolveScope(req: Request): Promise<Scope> {
  const url = new URL(req.url);
  const customizationId = url.searchParams.get("customizationId");
  const workspaceId = url.searchParams.get("workspaceId");
  if (customizationId) {
    const cust = await getCustomization(customizationId).catch(() => null);
    if (!cust) return { ok: false, status: 404, error: "unknown customization" };
    return { ok: true, cwd: customizationSrcDir(cust.id) };
  }
  if (workspaceId) {
    const ws = await getWorkspace(workspaceId).catch(() => null);
    if (!ws) return { ok: false, status: 404, error: "unknown workspace" };
    return { ok: true, cwd: ws.rootPath };
  }
  return { ok: true, cwd: (await resolveActiveCwd()).cwd };
}

/**
 * Saved tab ids that are sessions of a *different* registered workspace.
 *
 * Heals strips an older build contaminated: while the strip followed the
 * cookie, one workspace's tabs were saved over another's, so a workspace's
 * saved strip (and its last-active tab, which the boot resumes) can hold
 * another workspace's sessions. Only ids positively indexed under another
 * workspace's root are dropped. Ids we can't place stay: a brand-new
 * session has no index row yet, and dropping those is what made the old
 * strict `id ∈ listIndexedSessions(cwd)` filter lose real tabs.
 */
async function foreignTabIds(cwd: string, ids: string[]): Promise<Set<string>> {
  const foreign = new Set<string>();
  if (ids.length === 0) return foreign;
  const want = new Set(ids);
  const workspaces = await listWorkspaces().catch(() => []);
  const seen = new Set<string>([cwd]);
  for (const ws of workspaces) {
    const root = ws.rootPath;
    if (!root || seen.has(root)) continue;
    seen.add(root);
    const rows = await listIndexedSessions(root).catch(() => []);
    for (const r of rows) if (want.has(r.id) && r.cwd === root) foreign.add(r.id);
  }
  return foreign;
}

/**
 * The title in a session's transcript: the SDK's `customTitle`, which is a
 * rename (TUI or Claudius) or else the CLI's AI title. Never `summary` /
 * `firstPrompt`, which fall back to prompt text (same rule as
 * `resolveSessionTitle`). Reads only the file's head and tail.
 */
async function transcriptTitle(cwd: string, id: string): Promise<string | null> {
  const info = await getTranscriptInfo(id, cwd).catch(() => null);
  return info?.customTitle?.trim() || null;
}

export async function GET(req: Request) {
  const scope = await resolveScope(req);
  if (!scope.ok) return NextResponse.json({ error: scope.error }, { status: scope.status });
  const { cwd } = scope;
  const [savedTabs, savedActiveId, labelWidth, savedPinned] = await Promise.all([
    getOpenTabs(cwd),
    getActiveTab(cwd),
    getTabLabelMaxWidth(cwd),
    getPinnedTabs(cwd),
  ]);
  // Drop another workspace's sessions from the strip (see `foreignTabIds`).
  // Read-time only: the chat saves the cleaned strip back on its next save.
  const foreign = await foreignTabIds(cwd, savedTabs).catch(() => new Set<string>());
  const tabs = foreign.size ? savedTabs.filter((id) => !foreign.has(id)) : savedTabs;
  const pinned = foreign.size ? savedPinned.filter((id) => !foreign.has(id)) : savedPinned;
  const activeId = savedActiveId && foreign.has(savedActiveId) ? null : savedActiveId;
  // Resolve persisted titles for every tab id, so the strip can render
  // proper names from the first paint — without waiting for the client's
  // `refreshSessions` to come back. `refreshSessions` already enriches
  // titles, but it sorts by recency and locally slices to the top 20
  // (use-session.ts: `sorted.slice(0, 20)`), then only re-adds *live*
  // sessions; a disk-only open tab older than the 20 most-recent
  // sessions in the workspace falls out of that merge and ends up
  // labelled with its id prefix until the user clicks it. Returning
  // titles inline here also closes the mount-race window where
  // `session.sessions` is `[]` before the first refresh resolves.
  //
  // A tab without a DB title falls back to its transcript's title (see
  // `transcriptTitle`): most sessions are named by the CLI's AI title,
  // which only reaches our DB once Claudius has opened the session since.
  //
  // Title lookup never throws the GET — a title miss should leave the tab
  // as a UUID, not 500 the whole strip.
  const titles: Record<string, string> = {};
  if (tabs.length > 0) {
    // `getSessionTitlesByCwd` keys are `${cwd}:${id}` for cwd-scoped
    // hits and `*:${id}` for cwd-less fan-out hits. The persisted strip
    // is per-cwd, so the cwd-keyed lookup is the primary; the `*:id`
    // fallback covers legitimately-renamed sessions whose JSONL header
    // dropped the cwd. Mirrors the same shape /api/sessions/all uses
    // when it enriches `claudiusTitle`.
    const titleMap = await getSessionTitlesByCwd(tabs.map((id) => ({ cwd, id }))).catch(
      () => new Map<string, string>(),
    );
    const resolved = await Promise.all(
      tabs.map(async (id) => {
        const stored = (titleMap.get(`${cwd}:${id}`) ?? titleMap.get(`*:${id}`))?.trim();
        return stored || (await transcriptTitle(cwd, id));
      }),
    );
    tabs.forEach((id, i) => {
      const t = resolved[i];
      if (t) titles[id] = t;
    });
  }
  // Apart from the targeted heal above, the strip passes through as saved.
  // Foreign-session-leak protection used to live here as an
  // `id ∈ listIndexedSessions(cwd)` strict filter, but that turned out to
  // drop legitimate ids the client hadn't indexed yet (brand-new sessions
  // whose `init` row was still in-flight; synthetic ids the e2e suite seeds
  // for backgrounded-tab tests). The main protection lives client-side in
  // the chat page's persist effect, which filters tabs whose live
  // `session.cwd` doesn't match the workspace `rootPath` *before* PUT. The
  // heal only drops ids indexed under ANOTHER workspace, so unknown and
  // synthetic ids are never collateral damage.
  return NextResponse.json({
    tabs,
    activeId,
    labelMaxWidth: labelWidth ?? TAB_LABEL_DEFAULT,
    titles,
    // The pinned subset is passed through verbatim; the client intersects it
    // with the rendered strip, so a stale id here is harmless.
    pinned,
  });
}

export async function PUT(req: Request) {
  let body: {
    tabs?: unknown;
    activeId?: unknown;
    labelMaxWidth?: unknown;
    pinned?: unknown;
  } = {};
  try {
    body = (await req.json()) as {
      tabs?: unknown;
      activeId?: unknown;
      labelMaxWidth?: unknown;
      pinned?: unknown;
    };
  } catch {
    return NextResponse.json({ error: "invalid JSON" }, { status: 400 });
  }
  const scope = await resolveScope(req);
  if (!scope.ok) return NextResponse.json({ error: scope.error }, { status: scope.status });
  const { cwd } = scope;
  // Each field is independently optional so the client can update either
  // the strip or the active marker without re-sending the other.
  if (body.tabs !== undefined) {
    if (!Array.isArray(body.tabs)) {
      return NextResponse.json({ error: "tabs must be an array of strings" }, { status: 400 });
    }
    const ids = body.tabs.filter((x): x is string => typeof x === "string");
    await setOpenTabs(cwd, ids);
  }
  if (body.activeId !== undefined) {
    if (body.activeId !== null && typeof body.activeId !== "string") {
      return NextResponse.json({ error: "activeId must be a string or null" }, { status: 400 });
    }
    await setActiveTab(cwd, body.activeId);
  }
  if (body.pinned !== undefined) {
    if (!Array.isArray(body.pinned)) {
      return NextResponse.json({ error: "pinned must be an array of strings" }, { status: 400 });
    }
    const ids = body.pinned.filter((x): x is string => typeof x === "string");
    await setPinnedTabs(cwd, ids);
  }
  if (body.labelMaxWidth !== undefined) {
    if (typeof body.labelMaxWidth !== "number" || !Number.isFinite(body.labelMaxWidth)) {
      return NextResponse.json({ error: "labelMaxWidth must be a number" }, { status: 400 });
    }
    await setTabLabelMaxWidth(cwd, body.labelMaxWidth);
  }
  return NextResponse.json({ ok: true });
}
