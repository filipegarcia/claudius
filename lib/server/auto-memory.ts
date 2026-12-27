import { promises as fs } from "node:fs";
import { homedir } from "node:os";
import { join, resolve, sep } from "node:path";
import { assertWithin } from "./safe-path";
import { writeFileReplacing } from "./write-file-replacing";
import {
  decodePreview,
  decodeText,
  detectTextEncoding,
  encodeText,
  type EditableTextEncoding,
} from "@/lib/shared/text-encoding";

/**
 * CC 2.1.335 parity — "Fixed `/import` destroying an existing `CLAUDE.md`
 * that isn't saved as UTF-8". MEMORY.md and the memory files are rewritten
 * whole on every edit, so reading them as UTF-8 turned a UTF-16LE file into
 * U+FFFD soup and a Windows-1252 `é` into `ef bf bd` on the next save.
 * Read with the sniffed encoding and write back in it (BOM included); an
 * encoding that can't be round-tripped comes back `unsupported` and the
 * caller refuses the write (409) before touching anything.
 */
type ReadEncoded =
  | { ok: true; text: string; encoding: EditableTextEncoding }
  | { ok: false; reason: string };

async function readEncoded(path: string): Promise<ReadEncoded> {
  const bytes = await fs.readFile(path);
  const detected = detectTextEncoding(bytes);
  if (!detected.editable) return { ok: false, reason: detected.reason };
  return { ok: true, text: decodeText(bytes, detected.encoding), encoding: detected.encoding };
}

/**
 * Why MEMORY.md can't be written back (its text-encoding `reason`), or `null`
 * when it can — including when it doesn't exist yet (it'd be created as
 * UTF-8). Every op that would edit the index checks this *before* touching the
 * memory file, so an index it can't update fails the whole op with 409 instead
 * of leaving a memory file the index doesn't list (invisible to Claude) or an
 * index line pointing at stale / deleted content.
 */
async function memoryIndexUnwritableReason(projectCwd: string): Promise<string | null> {
  try {
    const read = await readEncoded(join(autoMemoryDir(projectCwd), "MEMORY.md"));
    return read.ok ? null : read.reason;
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw err;
  }
}

/**
 * Mirrors Claude Code's encoding of project paths into the
 * ~/.claude/projects/<encoded>/ directory: every non-alphanumeric character
 * becomes "-" (with no consolidation of runs).
 */
export function encodeProjectDir(absPath: string): string {
  return absPath.replace(/[^A-Za-z0-9]/g, "-");
}

export function autoMemoryDir(projectCwd: string): string {
  return join(homedir(), ".claude", "projects", encodeProjectDir(projectCwd), "memory");
}

export type MemoryFile = {
  name: string;
  path: string;
  size: number;
  modifiedMs: number;
};

export async function listAutoMemory(projectCwd: string): Promise<MemoryFile[]> {
  const dir = autoMemoryDir(projectCwd);
  let entries: string[];
  try {
    entries = await fs.readdir(dir);
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return [];
    throw err;
  }
  const out: MemoryFile[] = [];
  for (const name of entries) {
    if (!name.endsWith(".md")) continue;
    const p = join(dir, name);
    try {
      const s = await fs.stat(p);
      out.push({ name, path: p, size: s.size, modifiedMs: s.mtimeMs });
    } catch {
      // skip
    }
  }
  out.sort((a, b) => b.modifiedMs - a.modifiedMs);
  return out;
}

export async function readMemoryFile(projectCwd: string, name: string): Promise<string | null> {
  return (await readMemoryFileWithStat(projectCwd, name))?.content ?? null;
}

/**
 * CC 2.1.347 parity — "Fixed Claude overwriting saved memories that it hadn't
 * read". The memory editor round-trips `modifiedMs` (the file's mtime) as an
 * optimistic-concurrency token: it's sent back as `expectedModifiedMs` on save
 * and `patchMemoryFile` refuses with 409 when the file has changed since.
 *
 * The stat runs *before* the read: if the file changes in between, the client
 * holds newer content paired with an older mtime, so its next save gets a
 * spurious 409 (safe). Stat-after-read would pair old content with the new
 * mtime and let that save clobber the change silently.
 */
export async function readMemoryFileWithStat(
  projectCwd: string,
  name: string,
): Promise<{ content: string; modifiedMs: number } | null> {
  // Strict whitelist on `name` — must be a *.md filename, no path components.
  if (!/^[\w.\-]+\.md$/.test(name)) return null;
  const dir = resolve(autoMemoryDir(projectCwd));
  const p = resolve(dir, name);
  if (!p.startsWith(dir + sep)) return null;
  try {
    const st = await fs.stat(p);
    const bytes = await fs.readFile(p);
    const detected = detectTextEncoding(bytes);
    const content = detected.editable
      ? decodeText(bytes, detected.encoding)
      : decodePreview(bytes, detected.guess);
    return { content, modifiedMs: st.mtimeMs };
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return null;
    throw err;
  }
}

const FILENAME_RE = /^[\w.\-]+\.md$/;

export function isValidMemoryFilename(name: string): boolean {
  return FILENAME_RE.test(name);
}

export type MemoryType = "user" | "feedback" | "project" | "reference";

export type WriteMemoryInput = {
  filename: string;
  type: MemoryType;
  name: string;
  description: string;
  body: string;
};

export type WriteMemoryResult =
  | { ok: true; name: string; path: string }
  | { ok: false; status: 400 | 409 | 413 | 500; error: string };

/**
 * CC 2.1.214 (G5) — emit a frontmatter value as a YAML-safe scalar. The writer
 * used to interpolate values raw (`description: ${v}`), so a value containing
 * ` #` was truncated by the engine's YAML parse at the inline comment, and a
 * value with a newline could inject further frontmatter keys. When the value
 * is a plain safe scalar it's emitted as-is (keeping existing files' diff and
 * roundtrip identity); otherwise it's emitted double-quoted via
 * `JSON.stringify`, which is a valid YAML double-quoted scalar (same escapes,
 * always single-line) and is reversed by `parseMemoryFrontmatter`.
 */
export function yamlScalar(value: string): string {
  const risky =
    value === "" ||
    /[:#\n\r"'\\]/.test(value) ||
    value !== value.trim() ||
    /^[-?&*!|>%@`[\]{},]/.test(value);
  return risky ? JSON.stringify(value) : value;
}

/**
 * Writes a new auto-memory file with the canonical frontmatter shape and
 * appends a one-line index entry to MEMORY.md (creating it if missing). Uses
 * O_EXCL on write so attempts to overwrite an existing file return 409.
 */
export async function writeMemoryFile(
  projectCwd: string,
  input: WriteMemoryInput,
): Promise<WriteMemoryResult> {
  if (!isValidMemoryFilename(input.filename)) {
    return { ok: false, status: 400, error: "invalid filename" };
  }
  if (!input.name.trim() || !input.description.trim()) {
    return { ok: false, status: 400, error: "name and description required" };
  }
  if (!["user", "feedback", "project", "reference"].includes(input.type)) {
    return { ok: false, status: 400, error: "invalid type" };
  }
  // CC 2.1.335 — refuse up front when MEMORY.md is in an encoding we can't
  // write back: the new memory could never be indexed, so writing it would
  // leave a file Claude never sees. Nothing is written.
  const indexBlocked = await memoryIndexUnwritableReason(projectCwd);
  if (indexBlocked) return { ok: false, status: 409, error: indexBlocked };
  const dir = autoMemoryDir(projectCwd);
  await fs.mkdir(dir, { recursive: true });
  // assertWithin is the path-injection barrier on the projectCwd → fs.*
  // flow. `input.filename` already passed `isValidMemoryFilename` above,
  // so this is defence-in-depth that also gives CodeQL a recognized
  // sanitizer.
  const target = assertWithin(dir, input.filename);
  // CC 2.1.214 parity: stamp an ISO `modified` timestamp in the frontmatter,
  // same as upstream's own memory-file writer. Refreshed on every write/patch
  // below so it always reflects the file's actual last-edit time.
  const content =
    `---\n` +
    `name: ${yamlScalar(input.name)}\n` +
    `description: ${yamlScalar(input.description)}\n` +
    `type: ${yamlScalar(input.type)}\n` +
    `modified: ${new Date().toISOString()}\n` +
    `---\n\n` +
    input.body;
  try {
    // O_EXCL — if the file exists, fs returns EEXIST; we map that to 409.
    await fs.writeFile(target, content, { flag: "wx", encoding: "utf8" });
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "EEXIST") return { ok: false, status: 409, error: "file already exists" };
    return { ok: false, status: 500, error: e.message };
  }
  const indexed = await appendMemoryIndex(projectCwd, input.filename, input.name, input.description);
  if (!indexed.ok) {
    // Roll back the memory file we just wrote so a rejected index entry
    // (over the size limit, or MEMORY.md's encoding changed under us since
    // the pre-check above) never leaves an unindexed file behind — the write
    // as a whole fails, matching upstream's "explicit error instead of silent
    // truncation" (the index isn't silently left inconsistent with disk).
    // Inline path-injection barrier: CodeQL's js/path-injection sanitizer
    // doesn't propagate through the await + branch above, so re-derive and
    // re-assert right at the fs.unlink call site (mirrors writeAgent in
    // agents.ts — see CLAUDE.md path-safety notes).
    const safeDir = resolve(dir);
    const rollbackTarget = resolve(safeDir, input.filename);
    if (rollbackTarget.startsWith(safeDir + sep)) {
      await fs.unlink(rollbackTarget).catch(() => {});
    }
    return indexed;
  }
  return { ok: true, name: input.filename, path: target };
}

export type ParsedMemory = {
  name: string;
  description: string;
  type: MemoryType | string;
  body: string;
  /** ISO timestamp from frontmatter, if present (CC 2.1.214 parity). */
  modified?: string;
};

/**
 * Loose frontmatter parse — pulls `name`/`description`/`type`/`modified` from
 * the first `--- … ---` block. Tolerates extra keys. A value written as a
 * double-quoted scalar (CC 2.1.214 / G5 — the writer quotes values containing
 * YAML-significant characters via `JSON.stringify`) is unquoted back to its
 * literal; a plain value is returned verbatim, so a roundtrip is identity.
 */
export function parseMemoryFrontmatter(raw: string): ParsedMemory | null {
  const m = raw.match(/^---\n([\s\S]*?)\n---\n?\n?([\s\S]*)$/);
  if (!m) return null;
  const fm = m[1];
  const body = m[2];
  const get = (key: string): string | null => {
    const re = new RegExp(`^${key}:\\s*(.*)$`, "m");
    const r = fm.match(re);
    if (!r) return null;
    const v = r[1].trim();
    // Reverse the writer's double-quoting. A JSON.stringify'd scalar is a valid
    // YAML double-quoted scalar, so JSON.parse recovers the literal exactly.
    if (v.length >= 2 && v.startsWith('"') && v.endsWith('"')) {
      try {
        const parsed = JSON.parse(v);
        if (typeof parsed === "string") return parsed;
      } catch {
        // Not JSON-parseable — fall through and return the raw text.
      }
    }
    return v;
  };
  const name = get("name") ?? "";
  const description = get("description") ?? "";
  const type = get("type") ?? "user";
  const modified = get("modified") ?? undefined;
  if (!name) return null;
  return { name, description, type, body, modified };
}

export type PatchMemoryInput = {
  filename: string;
  description?: string;
  type?: MemoryType;
  body?: string;
  /**
   * CC 2.1.347 — the `modifiedMs` the editor loaded the file with
   * (`readMemoryFileWithStat`). When set and the file's current mtime differs,
   * the patch is refused (409, `code: "stale"`) and nothing is written.
   * Omitted keeps the old last-writer-wins behaviour.
   */
  expectedModifiedMs?: number;
};

export const STALE_MEMORY_ERROR =
  "This memory changed on disk since you opened it. Reload to get the latest (your unsaved edits will be discarded).";

export type PatchMemoryResult =
  | { ok: true; path: string; parsed: ParsedMemory }
  /**
   * `code: "stale"` marks the CC 2.1.347 concurrency refusal so the UI can
   * offer Reload — distinct from the other 409s (unwritable encoding, blocked
   * MEMORY.md index), where reloading wouldn't help.
   */
  | { ok: false; status: 400 | 404 | 409 | 500; error: string; code?: "stale" };

/**
 * Rewrite an existing memory file in place. `name` is identity and is
 * preserved from the existing frontmatter; everything else falls back to the
 * existing value when the patch omits it. Also patches the matching
 * `MEMORY.md` index line in place when description changes.
 */
export async function patchMemoryFile(
  projectCwd: string,
  input: PatchMemoryInput,
): Promise<PatchMemoryResult> {
  if (!isValidMemoryFilename(input.filename)) {
    return { ok: false, status: 400, error: "invalid filename" };
  }
  if (input.type && !["user", "feedback", "project", "reference"].includes(input.type)) {
    return { ok: false, status: 400, error: "invalid type" };
  }
  if (input.expectedModifiedMs !== undefined) {
    // CC 2.1.347 — refuse to overwrite a memory that changed on disk (Claude's
    // own Write/Edit, another session, a hand edit) since the editor loaded
    // it. Checked before anything is read or written; strict equality is
    // safe because a float mtimeMs round-trips through JSON exactly.
    const safeDir = resolve(autoMemoryDir(projectCwd));
    const statTarget = resolve(safeDir, input.filename);
    if (!statTarget.startsWith(safeDir + sep)) {
      return { ok: false, status: 400, error: "invalid filename" };
    }
    let currentMs: number;
    try {
      currentMs = (await fs.stat(statTarget)).mtimeMs;
    } catch (err) {
      const e = err as NodeJS.ErrnoException;
      if (e.code === "ENOENT") return { ok: false, status: 404, error: "not found" };
      return { ok: false, status: 500, error: e.message };
    }
    if (currentMs !== input.expectedModifiedMs) {
      return { ok: false, status: 409, error: STALE_MEMORY_ERROR, code: "stale" };
    }
  }
  const target = join(autoMemoryDir(projectCwd), input.filename);
  let raw: string;
  let encoding: EditableTextEncoding;
  try {
    const read = await readEncoded(target);
    // An encoding we can't write back: refuse rather than convert it.
    if (!read.ok) return { ok: false, status: 409, error: read.reason };
    raw = read.text;
    encoding = read.encoding;
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return { ok: false, status: 404, error: "not found" };
    return { ok: false, status: 500, error: e.message };
  }
  const parsed = parseMemoryFrontmatter(raw);
  if (!parsed) {
    return { ok: false, status: 400, error: "unparseable frontmatter" };
  }
  const descriptionChanged = input.description !== undefined && input.description !== parsed.description;
  if (descriptionChanged) {
    // The index line carries the description — refuse before rewriting the
    // memory file if MEMORY.md can't be written back, so it never goes stale.
    const indexBlocked = await memoryIndexUnwritableReason(projectCwd);
    if (indexBlocked) return { ok: false, status: 409, error: indexBlocked };
  }
  const modified = new Date().toISOString();
  const next: ParsedMemory = {
    name: parsed.name, // identity — never patch
    description: input.description ?? parsed.description,
    type: input.type ?? parsed.type,
    body: input.body ?? parsed.body,
    modified,
  };
  const content =
    `---\n` +
    `name: ${yamlScalar(next.name)}\n` +
    `description: ${yamlScalar(next.description)}\n` +
    `type: ${yamlScalar(String(next.type))}\n` +
    `modified: ${modified}\n` +
    `---\n\n` +
    next.body;
  try {
    await writeFileReplacing(target, encodeText(content, encoding), { within: autoMemoryDir(projectCwd) });
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    return { ok: false, status: 500, error: e.message };
  }
  if (descriptionChanged) {
    await replaceMemoryIndexLine(projectCwd, input.filename, next.name, next.description);
  }
  return { ok: true, path: target, parsed: next };
}

export type DeleteMemoryResult =
  | { ok: true }
  | { ok: false; status: 400 | 404 | 409 | 500; error: string };

/**
 * Removes the memory file and its matching `(<filename>)` line in MEMORY.md
 * (other index lines untouched). Returns 404 if the file is already absent,
 * and 409 (nothing deleted) when MEMORY.md is in an encoding that can't be
 * written back — deleting anyway would leave a dangling index line.
 */
export async function deleteMemoryFile(
  projectCwd: string,
  filename: string,
): Promise<DeleteMemoryResult> {
  if (!isValidMemoryFilename(filename)) {
    return { ok: false, status: 400, error: "invalid filename" };
  }
  const target = join(autoMemoryDir(projectCwd), filename);
  try {
    await fs.access(target);
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return { ok: false, status: 404, error: "not found" };
    return { ok: false, status: 500, error: e.message };
  }
  const indexBlocked = await memoryIndexUnwritableReason(projectCwd);
  if (indexBlocked) return { ok: false, status: 409, error: indexBlocked };
  try {
    await fs.unlink(target);
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return { ok: false, status: 404, error: "not found" };
    return { ok: false, status: 500, error: e.message };
  }
  await removeMemoryIndexLine(projectCwd, filename);
  return { ok: true };
}

async function replaceMemoryIndexLine(
  projectCwd: string,
  filename: string,
  name: string,
  description: string,
): Promise<void> {
  const indexPath = join(autoMemoryDir(projectCwd), "MEMORY.md");
  const read = await readMemoryIndexForEdit(indexPath);
  if (!read) return;
  const marker = `(${filename})`;
  const lines = read.text.split("\n");
  let touched = false;
  for (let i = 0; i < lines.length; i++) {
    if (lines[i].includes(marker)) {
      lines[i] = `- [${name}](${filename}) — ${description}`;
      touched = true;
      break;
    }
  }
  if (!touched) return;
  await writeFileReplacing(indexPath, encodeText(lines.join("\n"), read.encoding), { within: autoMemoryDir(projectCwd) });
}

/**
 * MEMORY.md for an in-place line edit: `null` when it's missing, or when its
 * encoding can't be written back. Callers already refused the op up front
 * (`memoryIndexUnwritableReason`) in the latter case, so that branch only
 * covers the file changing in between — skip (with a warning) rather than
 * convert it.
 */
async function readMemoryIndexForEdit(
  indexPath: string,
): Promise<{ text: string; encoding: EditableTextEncoding } | null> {
  let read: ReadEncoded;
  try {
    read = await readEncoded(indexPath);
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw err;
  }
  if (!read.ok) {
    console.warn(`[auto-memory] not updating ${indexPath}: ${read.reason}`);
    return null;
  }
  return read;
}

async function removeMemoryIndexLine(projectCwd: string, filename: string): Promise<void> {
  const indexPath = join(autoMemoryDir(projectCwd), "MEMORY.md");
  const read = await readMemoryIndexForEdit(indexPath);
  if (!read) return;
  const marker = `(${filename})`;
  const lines = read.text.split("\n");
  const filtered = lines.filter((l) => !l.includes(marker));
  if (filtered.length === lines.length) return;
  await writeFileReplacing(indexPath, encodeText(filtered.join("\n"), read.encoding), { within: autoMemoryDir(projectCwd) });
}

/**
 * CC 2.1.210 parity: "Memory writes that leave a MEMORY.md index over its
 * read limit now produce an explicit error instead of silent truncation."
 * MEMORY.md is meant to stay a lightweight one-line-per-entry pointer index
 * (the actual content lives in the individual memory files); this is a
 * conservative cap chosen to catch genuinely degenerate growth (hundreds of
 * entries) without flagging normal usage.
 *
 * CC 2.1.354 parity — "Added a start-up warning and a /status line when auto
 * memory's MEMORY.md is over its 200-line or 25KB load limit". The engine
 * loads only the first 200 lines / 25KB of MEMORY.md, so the write guard now
 * refuses at that byte limit. 25_000 rather than 25_600: the release note
 * doesn't say which "KB" it means, and the smaller one never lets an append
 * through that the engine would cut. The line limit is a load limit only —
 * {@link memoryIndexLoadStatus} warns past it, appends are not refused.
 */
export const MEMORY_INDEX_READ_LIMIT_BYTES = 25_000;

/** CC 2.1.354 — the engine loads only the first 200 lines of MEMORY.md. */
export const MEMORY_INDEX_MAX_LINES = 200;

/**
 * CC 2.1.211 parity: "Improved the memory index over-limit warning to
 * measure only loaded content, excluding frontmatter and HTML comments."
 * MEMORY.md is generated as a plain pointer index with no frontmatter of
 * its own (see the doc comment above), but nothing stops a user from
 * hand-editing it to prepend a `--- … ---` block or drop in `<!-- -->`
 * annotations (e.g. "don't edit below this line"). Those bytes are never
 * loaded as index *content* — they'd just be noise counted against the
 * limit — so they're stripped before measuring, matching upstream's fix.
 */
export function measureMemoryIndexLoadedBytes(text: string): number {
  const withoutFrontmatter = text.replace(/^---\n[\s\S]*?\n---\n?/, "");
  const withoutComments = stripHtmlComments(withoutFrontmatter);
  return Buffer.byteLength(withoutComments, "utf8");
}

/**
 * Strips `<!-- ... -->` HTML comments from `text` in linear time.
 *
 * `text` ultimately derives from request bodies on `/api/memory/auto`
 * (`name`/`description` feed into `appendMemoryIndex` → here), so it's
 * attacker-controlled. A single global regex replace
 * (`/<!--[\s\S]*?-->/g`) is CodeQL-flagged js/polynomial-redos: on a
 * string starting with many repeated, unterminated `<!--` markers, the
 * engine's lazy scan-to-`-->` fails from the first start position only
 * after walking the whole remaining string, then retries from the next
 * `<!--` and walks it again — O(n²) on adversarial input. Scanning with
 * `indexOf` instead advances `cursor` monotonically, so the total work
 * across the whole call is bounded by O(n) regardless of how many `<!--`
 * markers appear.
 *
 * This also sidesteps js/incomplete-multi-character-sanitization: each
 * removed span runs from a `<!--` up to the *first* `-->` that follows
 * it, so nested/overlapping markers (e.g. `<!--<!---->`) are fully
 * consumed in the same pass rather than leaving a residual `<!--` behind.
 * An unterminated trailing `<!--` (no matching `-->` anywhere after it)
 * is left verbatim, matching the original regex's behaviour — it never
 * matches without a closing `-->`, so it never removes one either.
 */
function stripHtmlComments(text: string): string {
  let result = "";
  let cursor = 0;
  for (;;) {
    const start = text.indexOf("<!--", cursor);
    if (start === -1) {
      result += text.slice(cursor);
      return result;
    }
    const end = text.indexOf("-->", start + 4);
    if (end === -1) {
      result += text.slice(cursor);
      return result;
    }
    result += text.slice(cursor, start);
    cursor = end + 3;
  }
}

/** Lines in loaded MEMORY.md text; a trailing newline doesn't start a line (matches `wc -l`). */
export function countMemoryIndexLines(text: string): number {
  if (text === "") return 0;
  const parts = text.split("\n").length;
  return text.endsWith("\n") ? parts - 1 : parts;
}

export type MemoryIndexLoadStatus = {
  /** Absolute path of MEMORY.md. */
  path: string;
  /** Lines of loaded content (frontmatter and HTML comments excluded). */
  lines: number;
  /** UTF-8 bytes of loaded content (same exclusions). */
  bytes: number;
  overLines: boolean;
  overBytes: boolean;
};

/**
 * CC 2.1.354 — how much of a project's MEMORY.md the engine loads: its line
 * and byte counts (measured on loaded content, as `measureMemoryIndexLoadedBytes`
 * does) against {@link MEMORY_INDEX_MAX_LINES} / {@link MEMORY_INDEX_READ_LIMIT_BYTES}.
 * `null` when there is no MEMORY.md. Read with the sniffed encoding, so a
 * UTF-16 index is counted by its text, not its raw bytes.
 */
export async function memoryIndexLoadStatus(projectCwd: string): Promise<MemoryIndexLoadStatus | null> {
  const read = await readMemoryFileWithStat(projectCwd, "MEMORY.md");
  if (!read) return null;
  const withoutFrontmatter = read.content.replace(/^\uFEFF/, "").replace(/^---\n[\s\S]*?\n---\n?/, "");
  const loaded = stripHtmlComments(withoutFrontmatter);
  const lines = countMemoryIndexLines(loaded);
  const bytes = Buffer.byteLength(loaded, "utf8");
  return {
    path: join(autoMemoryDir(projectCwd), "MEMORY.md"),
    lines,
    bytes,
    overLines: lines > MEMORY_INDEX_MAX_LINES,
    overBytes: bytes > MEMORY_INDEX_READ_LIMIT_BYTES,
  };
}

/**
 * The /status and start-up wording for an over-limit MEMORY.md, or `null`
 * when it's within both limits. One sentence per limit it's over.
 */
export function memoryIndexLimitReason(status: MemoryIndexLoadStatus | null): string | null {
  if (!status || (!status.overLines && !status.overBytes)) return null;
  const parts: string[] = [];
  if (status.overLines) {
    parts.push(`MEMORY.md is ${status.lines} lines — only the first ${MEMORY_INDEX_MAX_LINES} load`);
  }
  if (status.overBytes) {
    // The file's size rounds up, so 25,001 bytes reads "25.1KB", never "25KB".
    const kbUp = (n: number) => `${Math.ceil(n / 100) / 10}KB`;
    const limitKb = `${MEMORY_INDEX_READ_LIMIT_BYTES / 1000}KB`;
    parts.push(`MEMORY.md is ${kbUp(status.bytes)} — only the first ${limitKb} load`);
  }
  return `${parts.join("; ")}. Move detail into topic files and keep MEMORY.md a short index.`;
}

export type AppendMemoryIndexResult =
  | { ok: true }
  /** 413 — over the read limit; 409 — MEMORY.md is in an encoding that can't be written back. */
  | { ok: false; status: 409 | 413; error: string };

/**
 * Idempotent: if any line in MEMORY.md already references `(<filename>)`, do
 * nothing. Otherwise append `- [<name>](<filename>) — <description>`. Creates
 * MEMORY.md if missing.
 *
 * Refuses (rather than silently truncating) when the append would push
 * MEMORY.md over `MEMORY_INDEX_READ_LIMIT_BYTES` (413), or when MEMORY.md is
 * in an encoding that can't be written back (409, CC 2.1.335) — the caller
 * (`writeMemoryFile`) rolls its memory file back on either, so a memory is
 * never left on disk without an index entry.
 */
export async function appendMemoryIndex(
  projectCwd: string,
  filename: string,
  name: string,
  description: string,
): Promise<AppendMemoryIndexResult> {
  const dir = autoMemoryDir(projectCwd);
  const indexPath = join(dir, "MEMORY.md");
  let existing = "";
  let encoding: EditableTextEncoding = "utf-8"; // a new MEMORY.md
  try {
    const read = await readEncoded(indexPath);
    // Refuse rather than convert the file; `writeMemoryFile` rolls back.
    if (!read.ok) return { ok: false, status: 409, error: read.reason };
    existing = read.text;
    encoding = read.encoding;
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code !== "ENOENT") throw err;
  }
  // Idempotency check: look for `(<filename>)` substring (markdown link target).
  const marker = `(${filename})`;
  if (existing.includes(marker)) return { ok: true };
  const line = `- [${name}](${filename}) — ${description}\n`;
  // Ensure separation from prior content.
  const sep = existing.length > 0 && !existing.endsWith("\n") ? "\n" : "";
  const next = existing + sep + line;
  if (measureMemoryIndexLoadedBytes(next) > MEMORY_INDEX_READ_LIMIT_BYTES) {
    return {
      ok: false,
      status: 413,
      error: `MEMORY.md index would exceed its ${MEMORY_INDEX_READ_LIMIT_BYTES}-byte read limit — trim older entries before adding more`,
    };
  }
  await writeFileReplacing(indexPath, encodeText(next, encoding), { within: dir });
  return { ok: true };
}
