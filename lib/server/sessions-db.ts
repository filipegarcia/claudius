import { readFile } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";
import { openDb } from "./db";
import { listWorkspaces } from "./workspaces-store";

/**
 * Per-project sessions index. The SDK owns the message JSONLs on disk; we
 * own this metadata layer for fast listing, persistent titles, and a place
 * to attach future session-level data (tags, archive flag, etc.) without
 * touching the JSONL format.
 *
 * Session ids match the SDK's ids on disk — `lib/server/session.ts` passes
 * `sessionId: this.id` to `query()` for new sessions, so the JSONL file in
 * `~/.claude/projects/<encoded-cwd>/<id>.jsonl` uses the same id we surface
 * on the URL. That means the TUI's `claude --resume <id>` resolves the same
 * conversation a Claudius web tab is bound to.
 */

type SessionRow = {
  id: string;
  cwd: string;
  title: string | null;
  model: string | null;
  created_at: number;
  updated_at: number;
  last_seen_at: number;
};

/**
 * How a goal ended (CC 2.1.354). `"achieved"` — the objective was met;
 * `"limit"` — only a stop condition the user wrote into the goal ("… or stop
 * after 20 turns") ended it, without success. `null` while the goal is active.
 */
export type GoalEndedBy = "achieved" | "limit";

/**
 * Resolved per-session goal state. `goal === null` means no goal is set;
 * `achieved` is only meaningful when a goal exists and is sticky until the
 * goal is cleared or replaced. It means the goal has ENDED (the agent called
 * `report_goal_achieved`); `endedBy` says how — a goal ended by its
 * user-written limit is `achieved: true, endedBy: "limit"`, and must not be
 * celebrated as a success. `achievedAt` is the end time either way.
 */
export type SessionGoal = {
  goal: string | null;
  achieved: boolean;
  summary: string | null;
  setAt: number | null;
  achievedAt: number | null;
  endedBy: GoalEndedBy | null;
};

const EMPTY_GOAL: SessionGoal = {
  goal: null,
  achieved: false,
  summary: null,
  setAt: null,
  achievedAt: null,
  endedBy: null,
};

/**
 * Write-or-update — call from Session.start() so every active session is indexed.
 *
 * CC 2.1.337 parity ("Fixed sessions jumping to the top of the session list
 * when you click them"): an existing row keeps its `last_seen_at`. That column
 * is the recency the history list sorts a not-yet-written session by
 * (`app/api/sessions/all`), and opening a session (resume → `start()`) or
 * switching its model is not activity. A finished turn still bumps it via
 * `touchSession`, the same moment the engine's JSONL mtime moves for sessions
 * that have one.
 */
export async function upsertSession(opts: {
  id: string;
  cwd: string;
  model?: string;
  title?: string;
}): Promise<void> {
  const db = await openDb(opts.cwd);
  const now = Date.now();
  db.prepare(
    `INSERT INTO sessions(id, cwd, title, model, created_at, updated_at, last_seen_at)
     VALUES (?, ?, ?, ?, ?, ?, ?)
     ON CONFLICT(id) DO UPDATE SET
       cwd          = excluded.cwd,
       model        = COALESCE(excluded.model, sessions.model)`,
  ).run(
    opts.id,
    opts.cwd,
    opts.title ?? null,
    opts.model ?? null,
    now,
    now,
    now,
  );
}

export async function touchSession(cwd: string, id: string): Promise<void> {
  const db = await openDb(cwd);
  const now = Date.now();
  db.prepare("UPDATE sessions SET updated_at = ?, last_seen_at = ? WHERE id = ?").run(
    now,
    now,
    id,
  );
}

export async function getSessionTitle(cwd: string, id: string): Promise<string | null> {
  const db = await openDb(cwd, "readwrite");
  const row = db
    .prepare<[string], { title: string | null } | undefined>(
      "SELECT title FROM sessions WHERE id = ?",
    )
    .get(id);
  if (row?.title) return row.title;
  // Fallback: read from the legacy JSON store and migrate on the fly so
  // existing renames aren't lost across the cut-over.
  const legacy = await readLegacyTitle(id);
  if (legacy) {
    try {
      db.prepare(
        `INSERT INTO sessions(id, cwd, title, created_at, updated_at, last_seen_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET title = excluded.title`,
      ).run(id, cwd, legacy, Date.now(), Date.now(), Date.now());
    } catch {
      // not fatal — if the row insert fails, we just won't auto-migrate
    }
    return legacy;
  }
  return null;
}

export async function setSessionTitle(cwd: string, id: string, title: string): Promise<void> {
  const trimmed = title.trim();
  const db = await openDb(cwd);
  const now = Date.now();
  if (!trimmed) {
    db.prepare("UPDATE sessions SET title = NULL, updated_at = ? WHERE id = ?").run(now, id);
    return;
  }
  db.prepare(
    `INSERT INTO sessions(id, cwd, title, created_at, updated_at, last_seen_at)
     VALUES (?, ?, ?, ?, ?, ?)
     ON CONFLICT(id) DO UPDATE SET
       title      = excluded.title,
       updated_at = excluded.updated_at`,
  ).run(id, cwd, trimmed, now, now, now);
}

// ── Session goal ─────────────────────────────────────────────────────────
// A goal is a single user-stated objective, persisted so it survives reloads
// and session resume. Writes use the same INSERT … ON CONFLICT idiom as
// `setSessionTitle` so a goal set before the session's first turn (no JSONL
// yet) still lands a row.

type GoalRow = {
  goal: string | null;
  goal_achieved: number | null;
  goal_summary: string | null;
  goal_set_at: number | null;
  goal_achieved_at: number | null;
  goal_ended_by: string | null;
};

const GOAL_COLUMNS = "goal, goal_achieved, goal_summary, goal_set_at, goal_achieved_at, goal_ended_by";

/**
 * Resolve the stored end reason. Only meaningful for an ended goal; a legacy
 * ended row (written before migration 027) has a NULL column and reads as
 * `"achieved"` — the only way a goal could end back then.
 */
function endedByFor(achieved: boolean, raw: string | null): GoalEndedBy | null {
  if (!achieved) return null;
  return raw === "limit" ? "limit" : "achieved";
}

function rowToGoal(row: GoalRow | undefined): SessionGoal {
  if (!row || !row.goal) return { ...EMPTY_GOAL };
  return {
    goal: row.goal,
    achieved: row.goal_achieved === 1,
    summary: row.goal_summary ?? null,
    setAt: row.goal_set_at ?? null,
    achievedAt: row.goal_achieved_at ?? null,
    endedBy: endedByFor(row.goal_achieved === 1, row.goal_ended_by ?? null),
  };
}

/** Read the current goal state for a session. Returns the empty goal when unset. */
export async function getSessionGoal(cwd: string, id: string): Promise<SessionGoal> {
  const db = await openDb(cwd, "readonly").catch(() => null);
  if (!db) return { ...EMPTY_GOAL };
  const row = db
    .prepare<[string], GoalRow | undefined>(
      `SELECT ${GOAL_COLUMNS}
         FROM sessions WHERE id = ?`,
    )
    .get(id);
  return rowToGoal(row);
}

/**
 * Set (or replace) the session goal. Replacing a goal resets achievement —
 * the new objective hasn't been met yet — so `goal_achieved`, `goal_summary`,
 * and `goal_achieved_at` are cleared. Returns the resolved goal state.
 */
export async function setSessionGoal(
  cwd: string,
  id: string,
  goal: string,
): Promise<SessionGoal> {
  const trimmed = goal.trim();
  if (!trimmed) return clearSessionGoal(cwd, id);
  const db = await openDb(cwd);
  const now = Date.now();
  db.prepare(
    `INSERT INTO sessions(id, cwd, goal, goal_achieved, goal_summary, goal_set_at, goal_achieved_at, created_at, updated_at, last_seen_at)
     VALUES (?, ?, ?, 0, NULL, ?, NULL, ?, ?, ?)
     ON CONFLICT(id) DO UPDATE SET
       goal             = excluded.goal,
       goal_achieved    = 0,
       goal_summary     = NULL,
       goal_set_at      = excluded.goal_set_at,
       goal_achieved_at = NULL,
       goal_ended_by    = NULL,
       updated_at       = excluded.updated_at`,
  ).run(id, cwd, trimmed, now, now, now, now);
  return { goal: trimmed, achieved: false, summary: null, setAt: now, achievedAt: null, endedBy: null };
}

/** Clear the session goal entirely (also clears any achievement). */
export async function clearSessionGoal(cwd: string, id: string): Promise<SessionGoal> {
  const db = await openDb(cwd);
  db.prepare(
    `UPDATE sessions
        SET goal = NULL, goal_achieved = 0, goal_summary = NULL,
            goal_set_at = NULL, goal_achieved_at = NULL, goal_ended_by = NULL,
            updated_at = ?
      WHERE id = ?`,
  ).run(Date.now(), id);
  return { ...EMPTY_GOAL };
}

/**
 * Mark the current goal ended with a short summary — achieved, or (CC
 * 2.1.354) ended by the user-written limit only (`endedBy: "limit"`). No-op
 * (returns the current state) when there's no goal to end. Returns the
 * resolved state.
 */
export async function setGoalAchieved(
  cwd: string,
  id: string,
  summary: string,
  endedBy: GoalEndedBy = "achieved",
): Promise<SessionGoal> {
  const db = await openDb(cwd);
  const now = Date.now();
  const cleanSummary = summary.trim() || null;
  db.prepare(
    `UPDATE sessions
        SET goal_achieved = 1, goal_summary = ?, goal_achieved_at = ?, goal_ended_by = ?, updated_at = ?
      WHERE id = ? AND goal IS NOT NULL`,
  ).run(cleanSummary, now, endedBy === "limit" ? "limit" : "achieved", now, id);
  // Read back through the same (write) connection so the returned state
  // reflects the row we just touched — including the no-op case where the
  // goal was cleared concurrently and the UPDATE matched nothing.
  const row = db
    .prepare<[string], GoalRow | undefined>(
      `SELECT ${GOAL_COLUMNS}
         FROM sessions WHERE id = ?`,
    )
    .get(id);
  return rowToGoal(row);
}

// ── Session state JSON ──────────────────────────────────────────────────
// Opaque per-session JSON bag (migration 013). Features that need to track
// mutable per-session flags (last-seen-date, turn counters, …) merge in
// their own keys here so they don't each schema-migrate a column.

/**
 * Read the session's JSON state bag. Returns an empty object when the
 * row doesn't exist or the column is malformed — callers should treat
 * "key missing" the same as "no value", so the wrapper never throws.
 */
export async function getSessionState(
  cwd: string,
  id: string,
): Promise<Record<string, unknown>> {
  const db = await openDb(cwd, "readonly").catch(() => null);
  if (!db) return {};
  const row = db
    .prepare<[string], { state: string | null } | undefined>(
      "SELECT state FROM sessions WHERE id = ?",
    )
    .get(id);
  if (!row?.state) return {};
  try {
    const parsed = JSON.parse(row.state) as unknown;
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      return parsed as Record<string, unknown>;
    }
    return {};
  } catch {
    return {};
  }
}

/**
 * Shallow-merge `patch` into the session's JSON state bag. Uses the same
 * INSERT … ON CONFLICT idiom as `setSessionTitle` so a feature that
 * writes state before the session's first turn (no SDK JSONL yet) still
 * lands a row.
 *
 * The read and the write run synchronously on the same handle, with no
 * await between them, so two merges started together can't both read the
 * old bag and drop each other's keys (CC 2.1.317: mode switches merge here
 * fire-and-forget alongside todo overrides).
 */
export async function mergeSessionState(
  cwd: string,
  id: string,
  patch: Record<string, unknown>,
): Promise<void> {
  const db = await openDb(cwd);
  const now = Date.now();
  const row = db
    .prepare<[string], { state: string | null } | undefined>(
      "SELECT state FROM sessions WHERE id = ?",
    )
    .get(id);
  let current: Record<string, unknown> = {};
  if (row?.state) {
    try {
      const parsed = JSON.parse(row.state) as unknown;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        current = parsed as Record<string, unknown>;
      }
    } catch {
      // Malformed bag — start over, as `getSessionState` reads it as empty.
    }
  }
  const next = JSON.stringify({ ...current, ...patch });
  db.prepare(
    `INSERT INTO sessions(id, cwd, state, created_at, updated_at, last_seen_at)
     VALUES (?, ?, ?, ?, ?, ?)
     ON CONFLICT(id) DO UPDATE SET
       state      = excluded.state,
       updated_at = excluded.updated_at`,
  ).run(id, cwd, next, now, now, now);
}

/**
 * CC 2.1.309 parity — re-title an already-indexed session from a path that
 * has no live `Session` to call `setSessionTitle` on (the non-live branch of
 * `/api/sessions/rename`, e.g. renaming a reaped session from its detail
 * page).
 *
 * Every title reader prefers this DB title over the SDK's JSONL
 * `customTitle`, so a rename that only reached the JSONL left the old — often
 * engine-generated — DB title shadowing it after a reload or resume. This
 * updates the row wherever it exists.
 *
 * It only touches the `.claudius.db` of workspaces Claudius already knows
 * about (never a caller-supplied path) and never creates a DB or a row: a
 * session with no index row has no shadowing title, so the JSONL rename
 * alone is enough. Returns how many rows were updated.
 */
export async function retitleIndexedSession(id: string, title: string): Promise<number> {
  const trimmed = title.trim();
  if (!id || !trimmed) return 0;
  const workspaces = await listWorkspaces().catch(() => []);
  let updated = 0;
  const seen = new Set<string>();
  for (const ws of workspaces) {
    const root = ws.rootPath;
    if (!root || seen.has(root)) continue;
    seen.add(root);
    // Probe read-only first so a workspace without a DB file isn't given one
    // (no DB file created, no migrations run).
    const ro = await openDb(root, "readonly").catch(() => null);
    if (!ro) continue;
    const hit = ro.prepare("SELECT 1 FROM sessions WHERE id = ?").get(id);
    if (!hit) continue;
    try {
      const db = await openDb(root);
      const res = db
        .prepare("UPDATE sessions SET title = ?, updated_at = ? WHERE id = ?")
        .run(trimmed, Date.now(), id);
      updated += res.changes;
    } catch {
      // One workspace's DB failing must not hide updates already made.
    }
  }
  return updated;
}

/**
 * CC 2.1.314 — "Fixed a rare case where a deleted session could reappear in
 * the resume list as an almost empty entry". Deleting a session only
 * unlinked the SDK transcript; its `.claudius.db` row stayed, and
 * `/api/sessions/all` synthesizes a list entry for every titled DB row the
 * SDK doesn't return — so a renamed session came back as a title-only stub.
 *
 * Same fan-out and safety shape as `retitleIndexedSession`: only the DBs of
 * workspaces Claudius already knows about (never a caller-supplied path), a
 * read-only probe first so no DB file is created. Returns rows deleted.
 */
export async function deleteIndexedSession(id: string): Promise<number> {
  if (!id) return 0;
  const workspaces = await listWorkspaces().catch(() => []);
  let deleted = 0;
  const seen = new Set<string>();
  for (const ws of workspaces) {
    const root = ws.rootPath;
    if (!root || seen.has(root)) continue;
    seen.add(root);
    const ro = await openDb(root, "readonly").catch(() => null);
    if (!ro) continue;
    const hit = ro.prepare("SELECT 1 FROM sessions WHERE id = ?").get(id);
    if (!hit) continue;
    try {
      const db = await openDb(root);
      deleted += db.prepare("DELETE FROM sessions WHERE id = ?").run(id).changes;
    } catch {
      // One workspace's DB failing must not undo deletes already made.
    }
  }
  return deleted;
}

/** List every indexed session for this cwd, newest activity first. */
export async function listIndexedSessions(cwd: string): Promise<SessionRow[]> {
  const db = await openDb(cwd, "readonly").catch(() => null);
  if (!db) return [];
  const rows = db
    .prepare(
      `SELECT id, cwd, title, model, created_at, updated_at, last_seen_at
       FROM sessions WHERE cwd = ? ORDER BY updated_at DESC`,
    )
    .all(cwd) as SessionRow[];
  return rows;
}

/**
 * Cross-workspace fan-out: list every indexed session row from every
 * known workspace's `.claudius.db`. Pass a `dir` to scope to a single
 * workspace; omit it for "everywhere" (used by `/api/sessions/all`).
 *
 * Why this exists: the SDK's `listSessions` only returns sessions that
 * have an on-disk JSONL. A freshly-created session that the user renamed
 * before its first turn flushed has a DB row (from `setSessionTitle`)
 * but no JSONL, so the SDK call leaves it invisible. The reaper then
 * evicts the in-memory copy and the user is left with a tab whose label
 * has fallen back to the id prefix. Surfacing DB-only rows here lets
 * `/api/sessions/all` synthesize entries for those sessions so the
 * client's tab strip can still find them.
 *
 * Workspaces with no `.claudius.db` yet (the `openDb` inside
 * `listIndexedSessions` returns empty) are silently skipped.
 */
export async function listAllIndexedSessions(dir?: string): Promise<SessionRow[]> {
  if (dir) return listIndexedSessions(dir);
  const workspaces = await listWorkspaces().catch(() => []);
  const all: SessionRow[] = [];
  for (const ws of workspaces) {
    if (!ws.rootPath) continue;
    const rows = await listIndexedSessions(ws.rootPath).catch(() => [] as SessionRow[]);
    all.push(...rows);
  }
  return all;
}

/**
 * Batch lookup: for every (cwd, sessionId) pair, return whatever title we
 * have persisted for that session. Used by `/api/sessions/all` to enrich
 * the SDK's cross-workspace listing with the names we've persisted
 * ourselves.
 *
 * Why we need this: `setSessionTitle` writes to our DB unconditionally,
 * but `renameSession` (SDK) only succeeds once the JSONL exists on disk
 * — which can be never for a session that was renamed before its first
 * turn landed. The SDK's `customTitle` field is therefore empty for a
 * lot of legitimately-renamed sessions; without this enrichment the
 * session list / tab strip would lose those names.
 *
 * Sources, in precedence:
 *   1. The cwd's `.claudius.db` `sessions.title` column (where every new
 *      rename writes).
 *   2. The legacy cross-cwd JSON store at
 *      `~/.claude/.claudius/session-titles.json` (where older renames
 *      live before the per-project DB migration sees them). Read once
 *      per call; cheap because it's a tiny JSON file.
 *
 * Returns a `cwd:id → title` map. Misses (cwd not indexed, no DB row,
 * legacy file missing) just don't appear in the map; callers treat
 * "not in map" as "no Claudius title."
 *
 * Groups by cwd so we open each `.claudius.db` exactly once. DB opens
 * that fail are skipped silently — better to surface partial titles
 * than to 500 the whole listing.
 */
export async function getSessionTitlesByCwd(
  pairs: ReadonlyArray<{ cwd: string | undefined; id: string }>,
): Promise<Map<string, string>> {
  // Group only the pairs we have a cwd for — these get the direct DB
  // probe at that cwd's `.claudius.db`. Pairs WITHOUT a cwd (the SDK
  // didn't write one into the JSONL header) get the fan-out path below.
  const byCwd = new Map<string, string[]>();
  const noCwdIds: string[] = [];
  for (const { cwd, id } of pairs) {
    if (!id) continue;
    if (!cwd) {
      noCwdIds.push(id);
      continue;
    }
    const list = byCwd.get(cwd) ?? [];
    list.push(id);
    byCwd.set(cwd, list);
  }
  // `out` is keyed `${cwd}:${id}` when we know the cwd, otherwise
  // `*:${id}` so the caller's "any title for this id?" probe still
  // finds it. The route handler tries both keys per session.
  const out = new Map<string, string>();
  for (const [cwd, ids] of byCwd) {
    await probeCwd(cwd, ids, out);
  }
  // Cwd-less sessions: fan out across every known workspace's DB.
  // Cheap because openDb keeps handles cached, and most users have a
  // handful of workspaces at most. If a session id appears in multiple
  // DBs (shouldn't happen — ids are UUIDs — but defensive), the first
  // hit wins.
  if (noCwdIds.length > 0) {
    const workspaces = await listWorkspaces().catch(() => []);
    for (const ws of workspaces) {
      if (!ws.rootPath) continue;
      const stillMissing = noCwdIds.filter((id) => !out.has(`*:${id}`));
      if (stillMissing.length === 0) break;
      await probeCwd(ws.rootPath, stillMissing, out, { unkeyed: true });
    }
  }
  // Legacy JSON fallback — older renames (pre per-project DB) live in
  // a single cross-cwd file keyed by session id. Patch any pairs we
  // still don't have a title for. `getSessionTitle` migrates these on
  // its first DB read; here we just shadow-read so the listing surface
  // sees them without forcing a write.
  const legacy = await readLegacyTitlesMap();
  if (legacy && Object.keys(legacy).length > 0) {
    for (const { cwd, id } of pairs) {
      if (!id) continue;
      const key = cwd ? `${cwd}:${id}` : `*:${id}`;
      if (out.has(key)) continue;
      const t = legacy[id];
      if (t && t.trim()) out.set(key, t);
    }
  }
  return out;
}

/**
 * Open the cwd's `.claudius.db` (readonly) and look up titles for the
 * given session ids. Writes into `out` keyed `${cwd}:${id}` by default,
 * or `*:${id}` when `unkeyed: true` (the fan-out path for sessions
 * whose JSONL doesn't carry a cwd — we just need ANY title for that id).
 */
async function probeCwd(
  cwd: string,
  ids: string[],
  out: Map<string, string>,
  opts: { unkeyed?: boolean } = {},
): Promise<void> {
  const db = await openDb(cwd, "readonly").catch(() => null);
  if (!db) return;
  // SQLite caps the IN clause at 999 by default; chunk just in case.
  for (let i = 0; i < ids.length; i += 500) {
    const chunk = ids.slice(i, i + 500);
    const placeholders = chunk.map(() => "?").join(",");
    const rows = db
      .prepare(
        `SELECT id, title FROM sessions WHERE title IS NOT NULL AND id IN (${placeholders})`,
      )
      .all(...chunk) as Array<{ id: string; title: string }>;
    for (const r of rows) {
      if (!r.title || !r.title.trim()) continue;
      const key = opts.unkeyed ? `*:${r.id}` : `${cwd}:${r.id}`;
      if (!out.has(key)) out.set(key, r.title);
    }
  }
}

async function readLegacyTitlesMap(): Promise<Record<string, string> | null> {
  const path = join(homedir(), ".claude", ".claudius", "session-titles.json");
  try {
    const raw = await readFile(path, "utf8");
    const parsed = JSON.parse(raw) as { titles?: Record<string, string> };
    return parsed?.titles && typeof parsed.titles === "object" ? parsed.titles : null;
  } catch {
    return null;
  }
}

// ── Legacy migration helpers ────────────────────────────────────────────
// The session-titles.json file was the previous (cross-cwd) home for
// custom titles. We migrate entries on first read; nothing writes to it
// any more. Once the migration has been seen for a given id, the DB row
// supersedes it.

async function readLegacyTitle(id: string): Promise<string | null> {
  const path = join(homedir(), ".claude", ".claudius", "session-titles.json");
  try {
    const raw = await readFile(path, "utf8");
    const parsed = JSON.parse(raw) as { titles?: Record<string, string> };
    const t = parsed?.titles?.[id];
    return typeof t === "string" && t.trim() ? t : null;
  } catch {
    return null;
  }
}

/**
 * Batch lookup: for every (cwd, sessionId) pair, return the id of the
 * account profile that session is pinned to.
 *
 * WHY THIS EXISTS — the account pin is real but invisible. `Session.
 * resolveAccountProfile()` persists `accountProfileId` into the session's
 * JSON state bag (migration 013) so a resumed conversation keeps billing the
 * identity it started on, even after the user switches the global default.
 * That pin drives the StatusLine badge, but the StatusLine only exists for a
 * LIVE session — `/api/sessions/[id]/account` 404s once the session has been
 * reaped. So every *listing* surface (the sessions page, the picker, the
 * /cost table) had no way to answer "which account was this thread on?".
 * This is the read side of that pin for sessions that are no longer resident.
 *
 * Reads through `json_extract` rather than parsing every row in JS: the
 * listing surfaces ask about up to a few hundred sessions at once and we
 * only want one scalar out of the bag.
 *
 * Mirrors `getSessionTitlesByCwd`'s key scheme exactly — `${cwd}:${id}`
 * when the caller knows the cwd, `*:${id}` for the cross-workspace fan-out
 * used by sessions whose JSONL header dropped the cwd — so callers can
 * reuse the same two-key probe they already do for titles. There is no
 * legacy-file fallback here: the pin postdates the per-project DB, so a
 * miss genuinely means "never pinned" (a pre-account-switcher session, or
 * one that ran with no profile configured). Callers must treat a miss as
 * "unknown", never as "the active account".
 */
export async function getSessionAccountsByCwd(
  pairs: ReadonlyArray<{ cwd: string | undefined; id: string }>,
): Promise<Map<string, string>> {
  const byCwd = new Map<string, string[]>();
  const noCwdIds: string[] = [];
  for (const { cwd, id } of pairs) {
    if (!id) continue;
    if (!cwd) {
      noCwdIds.push(id);
      continue;
    }
    const list = byCwd.get(cwd) ?? [];
    list.push(id);
    byCwd.set(cwd, list);
  }
  const out = new Map<string, string>();
  for (const [cwd, ids] of byCwd) {
    await probeCwdAccounts(cwd, ids, out);
  }
  if (noCwdIds.length > 0) {
    const workspaces = await listWorkspaces().catch(() => []);
    for (const ws of workspaces) {
      if (!ws.rootPath) continue;
      const stillMissing = noCwdIds.filter((id) => !out.has(`*:${id}`));
      if (stillMissing.length === 0) break;
      await probeCwdAccounts(ws.rootPath, stillMissing, out, { unkeyed: true });
    }
  }
  return out;
}

/**
 * Open the cwd's `.claudius.db` (readonly) and pull `state.accountProfileId`
 * for the given ids. Same chunking / `unkeyed` contract as `probeCwd`.
 *
 * `json_extract` returns SQL NULL both when `state` itself is NULL and when
 * the key is absent, so the `IS NOT NULL` filter covers "session predates
 * pinning" and "row has other state but no account" in one predicate. A
 * malformed `state` blob would make json_extract throw at the SQLite level,
 * which is why the whole probe is best-effort at the call sites.
 */
async function probeCwdAccounts(
  cwd: string,
  ids: string[],
  out: Map<string, string>,
  opts: { unkeyed?: boolean } = {},
): Promise<void> {
  const db = await openDb(cwd, "readonly").catch(() => null);
  if (!db) return;
  for (let i = 0; i < ids.length; i += 500) {
    const chunk = ids.slice(i, i + 500);
    const placeholders = chunk.map(() => "?").join(",");
    let rows: Array<{ id: string; account: string | null }> = [];
    try {
      rows = db
        .prepare(
          `SELECT id, json_extract(state, '$.accountProfileId') AS account
             FROM sessions
            WHERE json_extract(state, '$.accountProfileId') IS NOT NULL
              AND id IN (${placeholders})`,
        )
        .all(...chunk) as Array<{ id: string; account: string | null }>;
    } catch {
      // Malformed JSON in `state` (hand-edited DB, truncated write) makes
      // json_extract raise. Skip this chunk rather than failing the listing.
      continue;
    }
    for (const r of rows) {
      if (typeof r.account !== "string" || !r.account) continue;
      const key = opts.unkeyed ? `*:${r.id}` : `${cwd}:${r.id}`;
      if (!out.has(key)) out.set(key, r.account);
    }
  }
}
