import { createReadStream, promises as fs } from "node:fs";
import { homedir } from "node:os";
import { resolve, sep } from "node:path";
import { createInterface } from "node:readline";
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

/**
 * CC 2.1.352 parity — the root a transcript belongs to, as the SDK sees it:
 * the last `{"type":"relocated"}` stamp's `relocatedCwd` wins, otherwise the
 * first line that records a `cwd`. Null when nothing is recorded.
 *
 * Streams the file line by line (a huge pasted-image line ahead of the first
 * `cwd` mustn't truncate the read) and only parses lines that can matter.
 */
async function recordedTranscriptCwd(file: string): Promise<string | null> {
  const base = projectsBase();
  if (!file.startsWith(base + sep)) throw new PathInjectionError("transcript escapes base");
  let firstCwd: string | null = null;
  let relocatedCwd: string | null = null;
  const rl = createInterface({
    input: createReadStream(file, { encoding: "utf8" }),
    crlfDelay: Infinity,
  });
  try {
    for await (const line of rl) {
      const maybeStamp = line.includes('"relocated"');
      if (!maybeStamp && (firstCwd !== null || !line.includes('"cwd"'))) continue;
      let entry: unknown;
      try {
        entry = JSON.parse(line);
      } catch {
        continue; // torn / partial line
      }
      if (!entry || typeof entry !== "object") continue;
      const e = entry as { type?: unknown; cwd?: unknown; relocatedCwd?: unknown };
      if (e.type === "relocated" && typeof e.relocatedCwd === "string") {
        relocatedCwd = e.relocatedCwd;
      } else if (firstCwd === null && typeof e.cwd === "string") {
        firstCwd = e.cwd;
      }
    }
  } finally {
    rl.close();
  }
  return relocatedCwd ?? firstCwd;
}

/**
 * CC 2.1.352 parity — whether the transcript at `file` belongs to `root`
 * rather than to another project whose path encodes to the same dir. One
 * that records no cwd at all counts as ours (the pre-fix behaviour).
 */
async function transcriptBelongsTo(file: string, root: string): Promise<boolean> {
  const cwd = await recordedTranscriptCwd(file);
  return cwd === null || resolve(cwd) === resolve(root);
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
  for (const name of names) {
    const m = SESSION_JSONL_RE.exec(name);
    if (!m) continue;
    // CC 2.1.352 parity — skip a similar-path sibling's transcripts
    // (`my_app` when counting `my-app`); unreadable ones count as ours.
    const file = resolve(dir, name);
    if (!file.startsWith(base + sep)) continue;
    if (!(await transcriptBelongsTo(file, root).catch(() => true))) continue;
    ids.add(m[1]);
  }
  if (names.includes(DB_FILE)) {
    const db = await openDb(root, "readonly").catch(() => null);
    if (db) {
      try {
        const rows = db
          .prepare("SELECT id, title FROM sessions WHERE cwd = ?")
          .all(root) as { id: string; title: string | null }[];
        for (const r of rows) {
          if (ids.has(r.id)) continue;
          if (opts.isLive && !isHistoryWorthyDbRow(r, opts.isLive)) continue;
          ids.add(r.id);
        }
      } catch {
        // pre-v2 DB without a sessions table — transcripts are the full set
      }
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
 */
function rekeyCwdColumns(db: DB, fromRoot: string, toRoot: string): void {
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
    db.prepare(`UPDATE OR IGNORE ${t} SET cwd = ? WHERE cwd = ?`).run(toRoot, fromRoot);
    db.prepare(`DELETE FROM ${t} WHERE cwd = ?`).run(fromRoot);
  }
}

type ColumnInfo = { name: string; type: string; pk: number };

/**
 * CC 2.1.352 parity — whether the DB holds rows for a similar-path sibling
 * root (one that encodes to the same project dir as `root` but isn't it).
 * Catches siblings that only have DB state (a DB-only session, a commit
 * draft) and no transcript on disk.
 */
function hasSimilarPathRows(db: DB, root: string): boolean {
  const encoded = encodeProjectDir(root);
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
    const rows = db
      .prepare(`SELECT DISTINCT cwd FROM ${quoteIdent(name)} WHERE cwd IS NOT NULL AND cwd <> ?`)
      .all(root) as { cwd: unknown }[];
    for (const { cwd } of rows) {
      if (typeof cwd !== "string") continue;
      if (encodeProjectDir(cwd) === encoded && resolve(cwd) !== resolve(root)) return true;
    }
  }
  return false;
}

/**
 * Copy every row of the old workspace DB into the new one, then delete the
 * old file. Both sides are migrated to the current schema first so their
 * column sets line up; the column intersection is still used so a DB written
 * by a newer build doesn't break the copy.
 *
 * CC 2.1.352 parity — when the source DB is shared with a similar-path
 * sibling project (`my_app` next to `my-app`: `siblingTranscripts`, or rows
 * recorded for such a root), only rows
 * belonging to `fromRoot` are carried over (and removed from the source):
 *   - tables with a `session_id` column → rows for our sessions (owned
 *     transcripts plus DB-only `sessions` rows recorded for fromRoot)
 *   - other tables with a `cwd` column (sessions, commit_drafts) → `cwd = fromRoot`
 *   - `assets` → the hashes the copied `asset_uses` rows reference (copied,
 *     not removed — the sibling may reference the same content)
 *   - anything else (ui_state, db_agents, mcp_*) is shared state and stays
 * and the source file is never unlinked.
 */
async function mergeDb(
  fromRoot: string,
  toRoot: string,
  fromDbFile: string,
  ownedTranscriptIds: string[],
  siblingTranscripts: boolean,
): Promise<void> {
  // Bring the source schema up to date, then release it — the cached
  // handles must not outlive the file we're about to delete.
  closeDb(fromRoot);
  const srcDb = await openDb(fromRoot);
  const shared = siblingTranscripts || hasSimilarPathRows(srcDb, fromRoot);
  closeDb(fromRoot);
  const ownedIds = shared ? ownedTranscriptIds : null;

  const dst = await openDb(toRoot);
  dst.prepare("ATTACH DATABASE ? AS reloc_src").run(fromDbFile);
  try {
    dst.transaction(() => {
      // asset_uses → assets is a real FK; defer checks to COMMIT so table
      // order doesn't matter.
      dst.pragma("defer_foreign_keys = ON");
      if (ownedIds) {
        // Moved transcripts plus DB-only sessions recorded for fromRoot.
        dst.exec("CREATE TEMP TABLE IF NOT EXISTS reloc_ids (id TEXT PRIMARY KEY)");
        dst.exec("DELETE FROM temp.reloc_ids");
        const insId = dst.prepare("INSERT OR IGNORE INTO temp.reloc_ids (id) VALUES (?)");
        for (const id of ownedIds) insId.run(id);
        const hasSessions = dst
          .prepare("SELECT 1 FROM reloc_src.sqlite_master WHERE type = 'table' AND name = 'sessions'")
          .get();
        if (hasSessions) {
          dst
            .prepare("INSERT OR IGNORE INTO temp.reloc_ids (id) SELECT id FROM reloc_src.sessions WHERE cwd = ?")
            .run(fromRoot);
        }
      }
      const tables = dst
        .prepare(
          `SELECT name FROM reloc_src.sqlite_master
            WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> 'schema_meta'`,
        )
        .all() as { name: string }[];
      const srcTableNames = new Set(tables.map((t) => t.name));
      const sourceDeletes: { sql: string; params: string[] }[] = [];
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
        if (!ownedIds) {
          dst.exec(`INSERT OR IGNORE INTO main.${t} (${list}) SELECT ${list} FROM reloc_src.${t}`);
          continue;
        }
        // CC 2.1.352 parity — row-level copy of fromRoot's rows only.
        const conds: string[] = [];
        const params: string[] = [];
        if (srcCols.has("session_id")) conds.push("session_id IN (SELECT id FROM temp.reloc_ids)");
        if (srcCols.has("cwd")) {
          conds.push("cwd = ?");
          params.push(fromRoot);
        }
        // Assets are content-addressed and may be shared with the sibling:
        // copy the ones our sessions use, never remove them from the source.
        let removeFromSource = conds.length > 0;
        if (conds.length === 0 && name === "assets" && srcTableNames.has("asset_uses")) {
          conds.push(
            "hash IN (SELECT asset_hash FROM reloc_src.asset_uses WHERE session_id IN (SELECT id FROM temp.reloc_ids))",
          );
          removeFromSource = false;
        }
        if (conds.length === 0) continue; // shared state (ui_state, db_agents, mcp_*)
        const where = conds.join(" OR ");
        dst
          .prepare(`INSERT OR IGNORE INTO main.${t} (${list}) SELECT ${list} FROM reloc_src.${t} WHERE ${where}`)
          .run(...params);
        if (removeFromSource) sourceDeletes.push({ sql: `DELETE FROM reloc_src.${t} WHERE ${where}`, params });
      }
      // Only after every copy — the assets filter reads reloc_src.asset_uses.
      for (const d of sourceDeletes) dst.prepare(d.sql).run(...d.params);
      rekeyCwdColumns(dst, fromRoot, toRoot);
    })();
  } finally {
    if (ownedIds) dst.exec("DROP TABLE IF EXISTS temp.reloc_ids");
    dst.exec("DETACH DATABASE reloc_src");
  }

  // CC 2.1.352 parity — a shared DB still holds the sibling's rows.
  if (ownedIds) return;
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
  const result: RelocateResult = { moved: 0, failed: [] };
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

  // CC 2.1.352 parity — transcripts of a similar-path sibling project that
  // share this encoded dir (`my_app` when moving `my-app`) are left alone:
  // not moved, not stamped, and they keep the shared DB/assets in place.
  let foreignLeft = false;
  const ownedIds: string[] = [];

  for (const name of names) {
    const m = SESSION_JSONL_RE.exec(name);
    if (!m) continue;
    const sessionId = m[1];
    const src = resolve(fromDir, name);
    const dst = resolve(toDir, name);
    if (!src.startsWith(base + sep) || !dst.startsWith(base + sep)) continue;
    // Unreadable → treat as ours (the pre-fix behaviour).
    if (!(await transcriptBelongsTo(src, fromRoot).catch(() => true))) {
      foreignLeft = true;
      continue;
    }
    ownedIds.push(sessionId);
    try {
      if (!sameDir) {
        if (await pathExists(dst)) {
          throw new Error("a transcript with this id already exists in the new folder");
        }
        await fs.rename(src, dst);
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
  }

  if (!sameDir && names.includes("assets")) {
    try {
      // CC 2.1.352 parity — the sibling's sessions may reference the same
      // content-addressed files; copy rather than move when they stay behind.
      if (foreignLeft) await copyDirMerging(resolve(fromDir, "assets"), resolve(toDir, "assets"));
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
        db.transaction(() => rekeyCwdColumns(db, fromRoot, toRoot))();
      } else {
        // CC 2.1.352 parity — a DB shared with a sibling is copied row by
        // row (only fromRoot's rows) and never unlinked.
        await mergeDb(fromRoot, toRoot, resolve(fromDir, DB_FILE), ownedIds, foreignLeft);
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
  if (!sameDir && !foreignLeft) await fs.rmdir(fromDir).catch(() => {});

  return result;
}
