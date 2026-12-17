import { createReadStream, promises as fs, realpath } from "node:fs";
import { homedir } from "node:os";
import { resolve, sep } from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";
import { encodeProjectDir } from "./auto-memory";
import { closeDb, openDb, type DB } from "./db";
import { PathInjectionError } from "./safe-path";
import { isHistoryWorthyDbRow } from "@/lib/shared/session-history";

/**
 * Moving a workspace's root folder (Workspace settings → Root folder).
 *
 * Everything Claudius knows about a workspace's sessions is keyed by the
 * root path, encoded into `~/.claude/projects/<encoded-root>/`:
 *
 *   - `<sessionId>.jsonl`  — the SDK transcript (source of truth)
 *   - `<sessionId>/`       — per-session sidecars (subagent transcripts,
 *                            spilled tool results)
 *   - `assets/`            — content-addressed chat images (asset-store.ts)
 *   - `.claudius.db`       — our per-workspace SQLite (titles, tasks, usage,
 *                            goals, queued messages, open tabs, …)
 *
 * Re-pointing the workspace at a new root therefore makes every session
 * "disappear" — the list is read from a different, empty directory. This
 * module carries them across.
 *
 * Transcript relocation mirrors what the Claude Code CLI itself does when a
 * session `cd`s into another project (`relocateSessionTranscript`): move the
 * JSONL and its sidecar dir into the new project dir, then append a
 * `{"type":"relocated","sessionId","relocatedCwd"}` entry. The SDK reads that
 * entry from the transcript tail in `getSessionInfo` / `listSessions` (it
 * wins over the `cwd` recorded on the original lines), so a later resume
 * spawns the agent in the NEW root instead of the old one, and the CLI
 * carries the stamp forward in its re-appended session metadata.
 *
 * The DB is merged rather than renamed so moving into a folder that already
 * has Claudius history keeps both sides (rows already present in the
 * destination win on key conflicts).
 *
 * CC 2.1.352 parity — the encoding is lossy (`/x/my-app` and `/x/my_app`
 * share one project dir), so a transcript in the dir isn't necessarily ours.
 * Each one's recorded cwd is checked first; a similar-path sibling's
 * transcripts, DB rows and assets are left where they are.
 */

const SESSION_JSONL_RE =
  /^([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\.jsonl$/i;

const DB_FILE = ".claudius.db";

export type RelocateResult = {
  /** Session transcripts moved into the new project dir. */
  moved: number;
  /**
   * CC 2.1.352 parity — transcripts in the old project dir that belong to a
   * similar-path sibling project (`my_app` when moving `my-app`), left there.
   */
  skipped: number;
  /** Per-session failures — those transcripts stay in the old folder. */
  failed: { sessionId: string; error: string }[];
  /** Set when moving chat assets or merging the Claudius DB failed (transcripts may still have moved). */
  dataError?: string;
};

function projectsBase(): string {
  return resolve(homedir(), ".claude", "projects");
}

function errMessage(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function isNotFound(err: unknown): boolean {
  return (err as NodeJS.ErrnoException)?.code === "ENOENT";
}

async function pathExists(p: string): Promise<boolean> {
  try {
    await fs.lstat(p);
    return true;
  } catch (err) {
    if (isNotFound(err)) return false;
    throw err;
  }
}

/** The SDK reads the `relocated` stamp from this much of the transcript tail. */
const TAIL_BYTES = 64 * 1024;

/**
 * CC 2.1.352 parity — the root a transcript belongs to, as the SDK sees it:
 * the last `{"type":"relocated"}` stamp in the tail wins, otherwise the first
 * line that records a `cwd`. Null when nothing is recorded.
 *
 * Only reads what can matter: the last {@link TAIL_BYTES} (where the SDK
 * looks for the stamp) and, when there's no stamp, the head up to the first
 * `cwd` line (streamed, so a huge pasted-image line ahead of it doesn't
 * truncate the read).
 */
async function recordedTranscriptCwd(file: string): Promise<string | null> {
  const base = projectsBase();
  if (!file.startsWith(base + sep)) throw new PathInjectionError("transcript escapes base");
  const stamped = await tailRelocatedCwd(file);
  if (stamped !== null) return stamped;
  return headCwd(file);
}

async function tailRelocatedCwd(file: string): Promise<string | null> {
  const base = projectsBase();
  if (!file.startsWith(base + sep)) throw new PathInjectionError("transcript escapes base");
  const fh = await fs.open(file, "r");
  let buf: Buffer;
  let offset: number;
  try {
    const { size } = await fh.stat();
    offset = Math.max(0, size - TAIL_BYTES);
    buf = Buffer.alloc(size - offset);
    const { bytesRead } = await fh.read(buf, 0, buf.length, offset);
    buf = buf.subarray(0, bytesRead);
  } finally {
    await fh.close();
  }
  // Mid-file start: drop the partial first line (also avoids decoding a
  // split multibyte character).
  if (offset > 0) {
    const nl = buf.indexOf(0x0a);
    buf = nl === -1 ? Buffer.alloc(0) : buf.subarray(nl + 1);
  }
  const lines = buf.toString("utf8").split("\n");
  for (let i = lines.length - 1; i >= 0; i--) {
    const line = lines[i];
    if (!line.includes('"relocated"')) continue;
    try {
      const e = JSON.parse(line) as { type?: unknown; relocatedCwd?: unknown } | null;
      if (e && e.type === "relocated" && typeof e.relocatedCwd === "string") return e.relocatedCwd;
    } catch {
      // torn / partial line
    }
  }
  return null;
}

async function headCwd(file: string): Promise<string | null> {
  const base = projectsBase();
  if (!file.startsWith(base + sep)) throw new PathInjectionError("transcript escapes base");
  const stream = createReadStream(file, { encoding: "utf8" });
  const rl = createInterface({ input: stream, crlfDelay: Infinity });
  try {
    for await (const line of rl) {
      if (!line.includes('"cwd"')) continue;
      try {
        const e = JSON.parse(line) as { cwd?: unknown } | null;
        if (e && typeof e === "object" && typeof e.cwd === "string") return e.cwd;
      } catch {
        // torn / partial line
      }
    }
  } finally {
    rl.close();
    stream.destroy();
  }
  return null;
}

/** Overridable in tests — case-insensitive path matching is per platform. */
let platformOverride: NodeJS.Platform | null = null;
export function __setRelocatePlatformForTest(p: NodeJS.Platform | null): void {
  platformOverride = p;
}
function caseInsensitivePaths(): boolean {
  const p = platformOverride ?? process.platform;
  return p === "darwin" || p === "win32";
}

const realpathNative = promisify(realpath.native);

async function canonicalPath(p: string): Promise<string> {
  const abs = resolve(p);
  return realpathNative(abs).catch(() => abs);
}

/**
 * Whether two recorded roots name the same folder. Resolved through
 * symlinks when they exist; on macOS / Windows (case-insensitive by default,
 * and the SDK matches transcripts case-insensitively there too) a case-only
 * difference is the same folder — a root typed `/x/code/myapp` owns
 * transcripts recorded under `/x/Code/MyApp`.
 */
async function sameRoot(a: string, b: string): Promise<boolean> {
  if (resolve(a) === resolve(b)) return true;
  const [ca, cb] = await Promise.all([canonicalPath(a), canonicalPath(b)]);
  if (ca === cb) return true;
  return caseInsensitivePaths() && ca.toLowerCase() === cb.toLowerCase();
}

/**
 * CC 2.1.352 parity — whether the transcript at `file` belongs to `root`
 * rather than to another project whose path encodes to the same dir. When
 * the transcript records no cwd, `fallbackCwd` (the session's `sessions.cwd`
 * row, if any) decides; with neither it counts as ours (the pre-fix
 * behaviour).
 */
async function transcriptBelongsTo(
  file: string,
  root: string,
  fallbackCwd?: string | null,
): Promise<boolean> {
  const cwd = (await recordedTranscriptCwd(file)) ?? fallbackCwd ?? null;
  return cwd === null || (await sameRoot(cwd, root));
}

/** `sessions.id → cwd` from a workspace DB (empty for a pre-v2 DB). */
function sessionCwds(db: DB): Map<string, string> {
  const out = new Map<string, string>();
  try {
    const rows = db.prepare("SELECT id, cwd FROM sessions").all() as { id: string; cwd: unknown }[];
    for (const r of rows) if (typeof r.cwd === "string") out.set(r.id, r.cwd);
  } catch {
    // no sessions table
  }
  return out;
}

/**
 * Session ids recorded for `root`: every transcript on disk plus DB-only rows
 * (a session renamed before its first turn flushed has a DB row but no JSONL).
 *
 * CC 2.1.309 — `/api/sessions/all` no longer lists untitled DB-only rows
 * (abandoned new tabs) unless they're still open. Pass `isLive` to count the
 * same way, so the "move N sessions?" prompt matches what history shows.
 * Without it every row counts (the move itself carries the whole DB anyway).
 */
export async function listWorkspaceSessionIds(
  root: string,
  opts: { isLive?: (id: string) => boolean } = {},
): Promise<string[]> {
  const base = projectsBase();
  const dir = resolve(base, encodeProjectDir(root));
  if (!dir.startsWith(base + sep)) throw new PathInjectionError("project dir escapes base");
  const ids = new Set<string>();
  let names: string[];
  try {
    names = await fs.readdir(dir);
  } catch (err) {
    if (isNotFound(err)) return [];
    throw err;
  }
  // The DB supplies a fallback cwd for transcripts that record none, plus
  // DB-only sessions (CC 2.1.352 parity: only those recorded for `root`).
  let db: DB | null = null;
  if (names.includes(DB_FILE)) db = await openDb(root, "readonly").catch(() => null);
  const dbCwds = db ? sessionCwds(db) : new Map<string, string>();
  for (const name of names) {
    const m = SESSION_JSONL_RE.exec(name);
    if (!m) continue;
    // CC 2.1.352 parity — skip a similar-path sibling's transcripts
    // (`my_app` when counting `my-app`); unreadable ones count as ours.
    const file = resolve(dir, name);
    if (!file.startsWith(base + sep)) continue;
    if (!(await transcriptBelongsTo(file, root, dbCwds.get(m[1])).catch(() => true))) continue;
    ids.add(m[1]);
  }
  if (db) {
    try {
      const { aliases } = await classifyDbCwds(db, root);
      const owned = [root, ...aliases];
      const rows = db
        .prepare(`SELECT id, title FROM sessions WHERE cwd IN (${owned.map(() => "?").join(", ")})`)
        .all(...owned) as { id: string; title: string | null }[];
      for (const r of rows) {
        if (ids.has(r.id)) continue;
        if (opts.isLive && !isHistoryWorthyDbRow(r, opts.isLive)) continue;
        ids.add(r.id);
      }
    } catch {
      // pre-v2 DB without a sessions table — transcripts are the full set
    }
  }
  return [...ids];
}

/**
 * Move a directory, merging into the destination when it already exists
 * (existing destination files win — sidecars and assets are keyed by session
 * id / content hash, so a same-named file is the same data).
 */
async function moveDirMerging(src: string, dst: string): Promise<void> {
  const base = projectsBase();
  if (!dst.startsWith(base + sep)) throw new PathInjectionError("destination escapes base");
  if (!(await pathExists(dst))) {
    await fs.rename(src, dst);
    return;
  }
  await fs.cp(src, dst, { recursive: true, force: false, errorOnExist: false });
  await fs.rm(src, { recursive: true, force: true });
}

/**
 * CC 2.1.352 parity — copy a directory into the destination, leaving the
 * source intact. Used for the content-addressed `assets/` store when another
 * project's transcripts share the source dir and may still reference it.
 */
async function copyDirMerging(src: string, dst: string): Promise<void> {
  const base = projectsBase();
  if (!dst.startsWith(base + sep)) throw new PathInjectionError("destination escapes base");
  await fs.cp(src, dst, { recursive: true, force: false, errorOnExist: false });
}

/** Append the SDK's `relocated` stamp, making sure it starts on its own line. */
async function appendRelocatedStamp(file: string, sessionId: string, toRoot: string): Promise<void> {
  const base = projectsBase();
  if (!file.startsWith(base + sep)) throw new PathInjectionError("transcript escapes base");
  let prefix = "";
  const fh = await fs.open(file, "r");
  try {
    const { size } = await fh.stat();
    if (size > 0) {
      const last = Buffer.alloc(1);
      await fh.read(last, 0, 1, size - 1);
      if (last[0] !== 0x0a) prefix = "\n";
    }
  } finally {
    await fh.close();
  }
  const line = JSON.stringify({ type: "relocated", sessionId, relocatedCwd: toRoot });
  await fs.appendFile(file, `${prefix}${line}\n`, "utf8");
}

function quoteIdent(name: string): string {
  return `"${name.replace(/"/g, '""')}"`;
}

/**
 * Re-key every `cwd` column (sessions, commit_drafts, feedback, and any
 * future table that grows one) from the old root to the new one. `OR IGNORE`
 * + the follow-up DELETE resolve key conflicts (commit_drafts is keyed by
 * cwd) in favour of the row already recorded for the destination.
 *
 * `fromRoots` is the old root plus, when the DB is shared with a sibling,
 * other spellings of it (see {@link classifyDbCwds}).
 */
function rekeyCwdColumns(db: DB, fromRoots: string[], toRoot: string): void {
  const tables = db
    .prepare(
      `SELECT name FROM sqlite_master
        WHERE type = 'table' AND name NOT LIKE 'sqlite_%'`,
    )
    .all() as { name: string }[];
  for (const { name } of tables) {
    const hasCwd = db
      .prepare("SELECT 1 FROM pragma_table_info(?, 'main') WHERE name = 'cwd'")
      .get(name);
    if (!hasCwd) continue;
    const t = quoteIdent(name);
    for (const fromRoot of fromRoots) {
      db.prepare(`UPDATE OR IGNORE ${t} SET cwd = ? WHERE cwd = ?`).run(toRoot, fromRoot);
      db.prepare(`DELETE FROM ${t} WHERE cwd = ?`).run(fromRoot);
    }
  }
}

type ColumnInfo = { name: string; type: string; pk: number };

/**
 * CC 2.1.352 parity — classify every distinct `cwd` recorded in the DB
 * against `root`:
 *   - `aliases`: other spellings of `root` itself (a case-only difference on
 *     macOS / Windows, a symlink) — their rows are ours
 *   - `similar`: a sibling root that encodes to the same project dir but is
 *     a different folder (`my_app` next to `my-app`). Catches siblings that
 *     only have DB state (a DB-only session, a commit draft) and no
 *     transcript on disk.
 */
async function classifyDbCwds(db: DB, root: string): Promise<{ aliases: string[]; similar: boolean }> {
  const encoded = encodeProjectDir(root);
  const ci = caseInsensitivePaths();
  const sameEncoding = (cwd: string) => {
    const e = encodeProjectDir(cwd);
    return ci ? e.toLowerCase() === encoded.toLowerCase() : e === encoded;
  };
  const tables = db
    .prepare(
      `SELECT name FROM sqlite_master
        WHERE type = 'table' AND name NOT LIKE 'sqlite_%'`,
    )
    .all() as { name: string }[];
  const cwds = new Set<string>();
  for (const { name } of tables) {
    const hasCwd = db
      .prepare("SELECT 1 FROM pragma_table_info(?, 'main') WHERE name = 'cwd'")
      .get(name);
    if (!hasCwd) continue;
    const rows = db
      .prepare(`SELECT DISTINCT cwd FROM ${quoteIdent(name)} WHERE cwd IS NOT NULL AND cwd <> ?`)
      .all(root) as { cwd: unknown }[];
    for (const { cwd } of rows) if (typeof cwd === "string") cwds.add(cwd);
  }
  const aliases: string[] = [];
  let similar = false;
  for (const cwd of cwds) {
    if (!sameEncoding(cwd)) continue;
    if (await sameRoot(cwd, root)) aliases.push(cwd);
    else similar = true;
  }
  return { aliases, similar };
}

/**
 * CC 2.1.352 parity — what a shared-DB merge needs to carry only fromRoot's
 * rows. Null = the DB is ours alone: blind merge + unlink (pre-fix path).
 */
type SharedMerge = {
  /** Session ids whose transcript landed in the new project dir. */
  movedIds: string[];
  /** Session ids whose transcript stayed behind (move failed) — never carried. */
  excludedIds: string[];
  /** Other spellings of fromRoot recorded in the DB (case-only, symlink). */
  aliases: string[];
};

/**
 * Copy every row of the old workspace DB into the new one, then delete the
 * old file. Both sides are migrated to the current schema first so their
 * column sets line up; the column intersection is still used so a DB written
 * by a newer build doesn't break the copy.
 *
 * CC 2.1.352 parity — when the source DB is shared with a similar-path
 * sibling project (`my_app` next to `my-app`), `shared` is set and only
 * fromRoot's rows are carried over:
 *   - rows owned by fromRoot — `session_id` in our sessions (moved
 *     transcripts plus DB-only `sessions` rows recorded for fromRoot) or
 *     `cwd` = fromRoot — are copied, then removed from the source
 *   - rows owned by nobody (a session-less notification) and tables with
 *     neither column (ui_state, db_agents, mcp_*) are workspace-wide state:
 *     copied, and kept in the source for the sibling
 *   - `assets` → the hashes the copied `asset_uses` rows reference (copied,
 *     not removed — the sibling may reference the same content)
 * The copy commits first; the source deletes run as a second transaction
 * touching only the source file (a crash in between leaves duplicates,
 * never a loss). The source file is never unlinked.
 */
async function mergeDb(
  fromRoot: string,
  toRoot: string,
  fromDbFile: string,
  shared: SharedMerge | null,
): Promise<void> {
  // Bring the source schema up to date, then release it — the cached
  // handles must not outlive the file we're about to delete.
  closeDb(fromRoot);
  await openDb(fromRoot);
  closeDb(fromRoot);

  const dst = await openDb(toRoot);
  dst.prepare("ATTACH DATABASE ? AS reloc_src").run(fromDbFile);
  try {
    const sourceDeletes: { sql: string; params: string[] }[] = [];
    dst.transaction(() => {
      // asset_uses → assets is a real FK; defer checks to COMMIT so table
      // order doesn't matter.
      dst.pragma("defer_foreign_keys = ON");
      const ownedCwds = [fromRoot, ...(shared?.aliases ?? [])];
      const cwdIn = `cwd IN (${ownedCwds.map(() => "?").join(", ")})`;
      if (shared) {
        // Moved transcripts plus DB-only sessions recorded for fromRoot,
        // minus any whose transcript failed to move.
        dst.exec("CREATE TEMP TABLE IF NOT EXISTS reloc_ids (id TEXT PRIMARY KEY)");
        dst.exec("DELETE FROM temp.reloc_ids");
        const insId = dst.prepare("INSERT OR IGNORE INTO temp.reloc_ids (id) VALUES (?)");
        for (const id of shared.movedIds) insId.run(id);
        const hasSessions = dst
          .prepare("SELECT 1 FROM reloc_src.sqlite_master WHERE type = 'table' AND name = 'sessions'")
          .get();
        if (hasSessions) {
          dst
            .prepare(`INSERT OR IGNORE INTO temp.reloc_ids (id) SELECT id FROM reloc_src.sessions WHERE ${cwdIn}`)
            .run(...ownedCwds);
        }
        // A failed transcript stays behind, so its rows do too — even ones
        // that would match by cwd (its own `sessions` row).
        dst.exec("CREATE TEMP TABLE IF NOT EXISTS reloc_excluded (id TEXT PRIMARY KEY)");
        dst.exec("DELETE FROM temp.reloc_excluded");
        const insEx = dst.prepare("INSERT OR IGNORE INTO temp.reloc_excluded (id) VALUES (?)");
        for (const id of shared.excludedIds) insEx.run(id);
        dst.exec("DELETE FROM temp.reloc_ids WHERE id IN (SELECT id FROM temp.reloc_excluded)");
      }
      const tables = dst
        .prepare(
          `SELECT name FROM reloc_src.sqlite_master
            WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> 'schema_meta'`,
        )
        .all() as { name: string }[];
      const srcTableNames = new Set(tables.map((t) => t.name));
      for (const { name } of tables) {
        const dstCols = dst
          .prepare("SELECT name, type, pk FROM pragma_table_info(?, 'main')")
          .all(name) as ColumnInfo[];
        if (dstCols.length === 0) continue; // unknown to this build's schema
        const srcCols = new Set(
          (
            dst.prepare("SELECT name FROM pragma_table_info(?, 'reloc_src')").all(name) as {
              name: string;
            }[]
          ).map((c) => c.name),
        );
        // A lone INTEGER PRIMARY KEY is a rowid alias (loop_ticks.id) — let
        // the destination assign fresh ids instead of colliding with its own.
        const pk = dstCols.filter((c) => c.pk > 0);
        const rowidAlias =
          pk.length === 1 && pk[0].type.toUpperCase() === "INTEGER" ? pk[0].name : null;
        const cols = dstCols
          .filter((c) => c.name !== rowidAlias && srcCols.has(c.name))
          .map((c) => quoteIdent(c.name));
        if (cols.length === 0) continue;
        const list = cols.join(", ");
        const t = quoteIdent(name);
        const copy = (where: string, params: string[]) =>
          dst
            .prepare(`INSERT OR IGNORE INTO main.${t} (${list}) SELECT ${list} FROM reloc_src.${t} WHERE ${where}`)
            .run(...params);
        if (!shared) {
          dst.exec(`INSERT OR IGNORE INTO main.${t} (${list}) SELECT ${list} FROM reloc_src.${t}`);
          continue;
        }
        // CC 2.1.352 parity — row-level copy.
        const hasSession = srcCols.has("session_id");
        const hasCwd = srcCols.has("cwd");
        if (hasSession || hasCwd) {
          const owned: string[] = [];
          const ownerless: string[] = [];
          const params: string[] = [];
          if (hasSession) {
            owned.push("session_id IN (SELECT id FROM temp.reloc_ids)");
            ownerless.push("session_id IS NULL");
          }
          if (hasCwd) {
            owned.push(cwdIn);
            params.push(...ownedCwds);
            ownerless.push("cwd IS NULL");
          }
          // The row's session: `session_id`, or the `sessions` row's own id.
          const sessionKey = hasSession ? "session_id" : name === "sessions" && srcCols.has("id") ? "id" : null;
          const where = sessionKey
            ? `(${owned.join(" OR ")}) AND (${sessionKey} IS NULL OR ${sessionKey} NOT IN (SELECT id FROM temp.reloc_excluded))`
            : owned.join(" OR ");
          copy(where, params);
          sourceDeletes.push({ sql: `DELETE FROM reloc_src.${t} WHERE ${where}`, params });
          // Workspace-wide rows (a session-less notification): copy, keep.
          copy(ownerless.join(" AND "), []);
          continue;
        }
        // Assets are content-addressed and may be shared with the sibling:
        // copy the ones our sessions use, never remove them from the source.
        if (name === "assets" && srcTableNames.has("asset_uses")) {
          copy(
            "hash IN (SELECT asset_hash FROM reloc_src.asset_uses WHERE session_id IN (SELECT id FROM temp.reloc_ids))",
            [],
          );
          continue;
        }
        // Workspace-wide state (ui_state, db_agents, mcp_*): copy, keep.
        dst.exec(`INSERT OR IGNORE INTO main.${t} (${list}) SELECT ${list} FROM reloc_src.${t}`);
      }
      rekeyCwdColumns(dst, ownedCwds, toRoot);
    })();
    // Second transaction, source file only. Runs after the copy committed —
    // the assets filter above read reloc_src.asset_uses.
    if (sourceDeletes.length > 0) {
      dst.transaction(() => {
        dst.pragma("defer_foreign_keys = ON");
        for (const d of sourceDeletes) dst.prepare(d.sql).run(...d.params);
      })();
    }
  } finally {
    if (shared) {
      dst.exec("DROP TABLE IF EXISTS temp.reloc_ids");
      dst.exec("DROP TABLE IF EXISTS temp.reloc_excluded");
    }
    dst.exec("DETACH DATABASE reloc_src");
  }

  // CC 2.1.352 parity — a shared DB still holds the sibling's rows.
  if (shared) return;
  for (const suffix of ["", "-wal", "-shm"]) {
    await fs.unlink(fromDbFile + suffix).catch((err: unknown) => {
      if (!isNotFound(err)) throw err;
    });
  }
}

/**
 * Move every session recorded under `fromRoot` so it belongs to `toRoot`.
 *
 * Callers must stop live sessions bound to `fromRoot` first — a running
 * Claude Code process appends to its transcript by path and would recreate
 * the old file mid-move.
 *
 * Per-session and DB failures are collected into the result rather than
 * thrown, so a partial move still reports exactly what landed where.
 */
export async function relocateWorkspaceSessions(
  fromRoot: string,
  toRoot: string,
): Promise<RelocateResult> {
  const result: RelocateResult = { moved: 0, skipped: 0, failed: [] };
  if (fromRoot === toRoot) return result;

  const base = projectsBase();
  const fromDir = resolve(base, encodeProjectDir(fromRoot));
  const toDir = resolve(base, encodeProjectDir(toRoot));
  if (!fromDir.startsWith(base + sep) || !toDir.startsWith(base + sep)) {
    throw new PathInjectionError("project dir escapes base");
  }
  // Two roots can encode to the same dir (`/a/b-c` vs `/a/b/c`). Nothing to
  // move on disk then — only the relocated stamps and the DB re-key apply.
  const sameDir = fromDir === toDir;

  let names: string[];
  try {
    names = await fs.readdir(fromDir);
  } catch (err) {
    if (isNotFound(err)) return result;
    throw err;
  }
  if (!sameDir) await fs.mkdir(toDir, { recursive: true });

  // CC 2.1.352 parity — read the source DB up front: `sessions.cwd` is the
  // fallback owner for a transcript that records no cwd, and rows recorded
  // for a similar-path sibling make the DB (and assets) shared. A DB we
  // can't read here surfaces as a dataError from the merge below.
  let dbCwds = new Map<string, string>();
  let dbAliases: string[] = [];
  let similarRows = false;
  if (names.includes(DB_FILE)) {
    try {
      closeDb(fromRoot);
      const srcDb = await openDb(fromRoot);
      dbCwds = sessionCwds(srcDb);
      ({ aliases: dbAliases, similar: similarRows } = await classifyDbCwds(srcDb, fromRoot));
    } catch {
      // fall through — treated as unshared, as before
    } finally {
      closeDb(fromRoot);
    }
  }

  // CC 2.1.352 parity — transcripts of a similar-path sibling project that
  // share this encoded dir (`my_app` when moving `my-app`) are left alone:
  // not moved, not stamped, and they keep the shared DB/assets in place.
  const owned: { sessionId: string; src: string; dst: string }[] = [];
  for (const name of names) {
    const m = SESSION_JSONL_RE.exec(name);
    if (!m) continue;
    const sessionId = m[1];
    const src = resolve(fromDir, name);
    const dst = resolve(toDir, name);
    if (!src.startsWith(base + sep) || !dst.startsWith(base + sep)) continue;
    // Unreadable → treat as ours (the pre-fix behaviour).
    if (!(await transcriptBelongsTo(src, fromRoot, dbCwds.get(sessionId)).catch(() => true))) {
      result.skipped++;
      continue;
    }
    owned.push({ sessionId, src, dst });
  }
  const shared = result.skipped > 0 || similarRows;

  const movedIds: string[] = [];
  const excludedIds: string[] = [];
  for (const { sessionId, src, dst } of owned) {
    if (!src.startsWith(base + sep) || !dst.startsWith(base + sep)) continue;
    // Whether the transcript now lives in the new folder — its DB rows
    // follow it there even if stamping then fails.
    let landed = sameDir;
    try {
      if (!sameDir) {
        if (await pathExists(dst)) {
          throw new Error("a transcript with this id already exists in the new folder");
        }
        await fs.rename(src, dst);
        landed = true;
        const srcSidecar = resolve(fromDir, sessionId);
        if (await pathExists(srcSidecar)) {
          await moveDirMerging(srcSidecar, resolve(toDir, sessionId));
        }
      }
      await appendRelocatedStamp(dst, sessionId, toRoot);
      result.moved++;
    } catch (err) {
      result.failed.push({ sessionId, error: errMessage(err) });
    }
    (landed ? movedIds : excludedIds).push(sessionId);
  }

  if (!sameDir && names.includes("assets")) {
    try {
      // CC 2.1.352 parity — the sibling's sessions may reference the same
      // content-addressed files; copy rather than move when they share.
      if (shared) await copyDirMerging(resolve(fromDir, "assets"), resolve(toDir, "assets"));
      else await moveDirMerging(resolve(fromDir, "assets"), resolve(toDir, "assets"));
    } catch (err) {
      // Chat images referenced by moved sessions stay behind; the sessions
      // themselves are fine. Surface it alongside any DB error.
      result.dataError = `assets: ${errMessage(err)}`;
    }
  }

  if (names.includes(DB_FILE)) {
    try {
      if (sameDir) {
        const db = await openDb(toRoot);
        db.transaction(() => rekeyCwdColumns(db, [fromRoot], toRoot))();
      } else {
        // CC 2.1.352 parity — a DB shared with a sibling is copied row by
        // row (only fromRoot's rows) and never unlinked.
        await mergeDb(
          fromRoot,
          toRoot,
          resolve(fromDir, DB_FILE),
          shared ? { movedIds, excludedIds, aliases: dbAliases } : null,
        );
      }
    } catch (err) {
      result.dataError = result.dataError
        ? `${result.dataError}; database: ${errMessage(err)}`
        : `database: ${errMessage(err)}`;
    }
  }

  // Tidy up an emptied project dir. Anything left (auto-memory, failed
  // transcripts) keeps it alive — rmdir refuses non-empty dirs.
  // CC 2.1.352 parity — and never when a sibling's transcripts remain.
  if (!sameDir && !shared) await fs.rmdir(fromDir).catch(() => {});

  return result;
}
