import { constants as fsConstants, promises as fs } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { assertWithin } from "./safe-path";
import { writeFileReplacing } from "./write-file-replacing";
import { userClaudeDir } from "./claude-config-dir";
import {
  decodePreview,
  decodeText,
  detectTextEncoding,
  encodeText,
  type DetectedTextEncoding,
  type EditableTextEncoding,
  type TextEncodingKind,
} from "@/lib/shared/text-encoding";

export type ClaudeMdScope = "user" | "project" | "project-claude" | "local";

export type ScopeFile = {
  scope: ClaudeMdScope;
  path: string;
  exists: boolean;
  content: string;
  /**
   * Whether a save is expected to succeed: W_OK on the file when it exists,
   * else on the nearest existing parent directory (writeScope mkdirs the
   * rest). CC 2.1.326 parity — "Fixed /memory opening a read-only file with
   * no warning that changes may not save".
   */
  writable: boolean;
  /**
   * Set on the "project" scope when this file is AGENTS.md rather than
   * CLAUDE.md — Claude Code 2.1.277 ("Added AGENTS.md support: in a project
   * with no CLAUDE.md, Claude Code reads AGENTS.md instead") reads AGENTS.md
   * for project instructions when no CLAUDE.md exists. Claudius's own Memory
   * page mirrors that so it shows the same file the live agent session
   * actually reads, instead of an empty "Project" tab. Absent (not `false`)
   * for every other scope and for "project" when CLAUDE.md exists.
   */
  usingAgentsFallback?: boolean;
  /**
   * `path` abbreviated with `~` when under the home dir — set on the "user"
   * scope only, so the Memory page can name the real user CLAUDE.md (which
   * follows CLAUDE_CONFIG_DIR) without knowing the server's home dir. CC
   * 2.1.334 parity — "Fixed /memory naming ~/.claude/CLAUDE.md when
   * CLAUDE_CONFIG_DIR points elsewhere".
   */
  displayPath?: string;
  /**
   * CC 2.1.349 parity, "user" scope only — instruction files left in
   * `~/.claude` that the engine no longer loads because `CLAUDE_CONFIG_DIR`
   * points elsewhere (`~/.claude/CLAUDE.md`, `~/.claude/rules/`). Omitted when
   * there are none.
   */
  strandedDefaults?: string[];
  /** With `strandedDefaults`: the `~`-relative config folder the engine reads
   * instead (the notice's copy and its per-folder dismissal key). */
  configDirDisplay?: string;
  /**
   * CC 2.1.352 parity, "user" scope only — `CLAUDE_CONFIG_DIR` starts with
   * `~`, which nothing expands, so Claude Code reads a `~` folder inside each
   * project. `value` is the variable as set; `suggested` the absolute path it
   * most likely meant. Omitted when it doesn't start with `~`.
   */
  configDirTilde?: { value: string; suggested?: string };
  /**
   * CC 2.1.335 parity — "Fixed `/import` destroying an existing `CLAUDE.md`
   * that isn't saved as UTF-8". The file's sniffed encoding (`utf-8` for a
   * file that doesn't exist yet). UTF-8, UTF-8 with BOM and UTF-16LE are
   * decoded properly and saved back in the same encoding; anything else is
   * `unsupported`, shown as a lossy preview, and refused on save.
   */
  encoding: TextEncodingKind;
  /** Human label for `encoding`, e.g. "UTF-16LE". */
  encodingLabel: string;
  /** False when the encoding can't be round-tripped — the editor must open read-only. */
  editable: boolean;
  /** Why `editable` is false, ready to show above the editor. */
  readOnlyReason?: string;
};

/**
 * Thrown by `writeScope` when the target file exists in an encoding Claudius
 * can't write back without converting it (Windows-1252, Shift-JIS, UTF-16BE,
 * …). The route maps it to a 409; the file is left untouched.
 */
export class ClaudeMdEncodingError extends Error {
  readonly path: string;
  constructor(path: string, reason: string) {
    super(reason);
    this.name = "ClaudeMdEncodingError";
    this.path = path;
  }
}

/** The read-only notice for a memory file whose encoding can't be round-tripped. */
export function encodingReadOnlyReason(
  fileName: string,
  detected: Extract<DetectedTextEncoding, { editable: false }>,
): string {
  const what =
    detected.guess === "legacy"
      ? `isn't saved as UTF-8 (likely Windows-1252, Shift-JIS or GBK)`
      : detected.guess === "binary"
        ? "contains NUL bytes (binary, or UTF-16 Claudius couldn't identify)"
        : `is saved as ${detected.label}`;
  return `This ${fileName} ${what}. Claudius opens it read-only so saving can't corrupt it.`;
}

/** Decode a memory file's bytes, keeping the encoding so a save can write it back the same way. */
function decodeScopeBytes(
  path: string,
  bytes: Uint8Array,
): Pick<ScopeFile, "content" | "encoding" | "encodingLabel" | "editable" | "readOnlyReason"> {
  const detected = detectTextEncoding(bytes);
  if (detected.editable) {
    return {
      content: decodeText(bytes, detected.encoding),
      encoding: detected.encoding,
      encodingLabel: detected.label,
      editable: true,
    };
  }
  return {
    content: decodePreview(bytes, detected.guess),
    encoding: detected.encoding,
    encodingLabel: detected.label,
    editable: false,
    readOnlyReason: encodingReadOnlyReason(basename(path), detected),
  };
}

/** Fields for a scope whose file doesn't exist yet — a save creates it as UTF-8. */
const NEW_FILE_ENCODING = { encoding: "utf-8", encodingLabel: "UTF-8", editable: true } as const;

export type ResolvedSegment = {
  scope: ClaudeMdScope | "import";
  source: string;
  content: string;
  /** 0 = top-level, increases with @path import depth. */
  depth: number;
};

const MAX_IMPORT_HOPS = 5;

export function pathFor(scope: ClaudeMdScope, projectCwd: string): string {
  // assertWithin acts as the path-injection barrier on the projectCwd →
  // fs.* flow. The relative segment is always a constant string, so the
  // check is effectively a "this is inside the workspace" guard.
  // CC 2.1.334 parity — "Fixed /memory naming ~/.claude/CLAUDE.md when
  // CLAUDE_CONFIG_DIR points elsewhere": the user scope follows the same
  // config dir the engine loads it from.
  if (scope === "user") return assertWithin(userClaudeDir(), "CLAUDE.md");
  if (scope === "project") return assertWithin(projectCwd, "CLAUDE.md");
  if (scope === "project-claude") return assertWithin(projectCwd, join(".claude", "CLAUDE.md"));
  return assertWithin(projectCwd, "CLAUDE.local.md");
}

/** AGENTS.md path for the project-scope fallback — same directory as CLAUDE.md. */
function agentsPathFor(projectCwd: string): string {
  return assertWithin(projectCwd, "AGENTS.md");
}

/**
 * W_OK probe for a server-resolved scope path (never user input — callers
 * pass `pathFor`/`agentsPathFor` output). Walks up to the nearest existing
 * ancestor when the file doesn't exist yet, since that's the directory the
 * `mkdir -p` + write in `writeScope` would have to create entries in.
 */
async function isWritable(path: string, exists: boolean): Promise<boolean> {
  let probe = exists ? path : dirname(path);
  for (;;) {
    try {
      await fs.access(probe, fsConstants.W_OK);
      return true;
    } catch (err) {
      const e = err as NodeJS.ErrnoException;
      if (exists || e.code !== "ENOENT") return false;
    }
    const parent = dirname(probe);
    if (parent === probe) return false;
    probe = parent;
  }
}

export async function readScope(scope: ClaudeMdScope, projectCwd: string): Promise<ScopeFile> {
  const file = await readScopeFile(scope, projectCwd);
  // CC 2.1.334 parity — the user scope can live outside ~/.claude now
  // (CLAUDE_CONFIG_DIR), so hand the Memory page a ready-to-show label.
  return scope === "user" ? { ...file, displayPath: relativeFromHome(file.path) } : file;
}

async function readScopeFile(scope: ClaudeMdScope, projectCwd: string): Promise<ScopeFile> {
  const path = pathFor(scope, projectCwd);
  try {
    const bytes = await fs.readFile(path);
    return { scope, path, exists: true, ...decodeScopeBytes(path, bytes), writable: await isWritable(path, true) };
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code !== "ENOENT") throw err;
  }
  if (scope !== "project") {
    return { scope, path, exists: false, content: "", ...NEW_FILE_ENCODING, writable: await isWritable(path, false) };
  }
  // No CLAUDE.md — Claude Code 2.1.277's AGENTS.md fallback. Only the
  // "project" scope is ambiguous this way (user/project-claude/local all
  // have one canonical file); see the ScopeFile.usingAgentsFallback doc.
  const agentsPath = agentsPathFor(projectCwd);
  try {
    const bytes = await fs.readFile(agentsPath);
    return {
      scope,
      path: agentsPath,
      exists: true,
      ...decodeScopeBytes(agentsPath, bytes),
      writable: await isWritable(agentsPath, true),
      usingAgentsFallback: true,
    };
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") {
      return { scope, path, exists: false, content: "", ...NEW_FILE_ENCODING, writable: await isWritable(path, false) };
    }
    throw err;
  }
}

/**
 * Which file a "project" scope write should target — mirrors `readScope`'s
 * fallback so a save lands wherever the editor's content actually came
 * from: CLAUDE.md when it already exists, AGENTS.md when it's the active
 * fallback (CLAUDE.md absent, AGENTS.md present), else CLAUDE.md as the
 * default target for a brand-new project (matches Claude Code's own
 * default — AGENTS.md is only read, never created, by the fallback).
 */
async function resolveProjectWritePath(projectCwd: string): Promise<string> {
  const claudePath = pathFor("project", projectCwd);
  try {
    await fs.access(claudePath);
    return claudePath;
  } catch {
    // fall through to the AGENTS.md check below
  }
  const agentsPath = agentsPathFor(projectCwd);
  try {
    await fs.access(agentsPath);
    return agentsPath;
  } catch {
    return claudePath;
  }
}

export async function writeScope(
  scope: ClaudeMdScope,
  projectCwd: string,
  content: string,
): Promise<{ path: string }> {
  const path =
    scope === "project" ? await resolveProjectWritePath(projectCwd) : pathFor(scope, projectCwd);
  // CC 2.1.335 parity — "Fixed `/import` destroying an existing `CLAUDE.md`
  // that isn't saved as UTF-8". Write back in the file's existing encoding
  // (BOM included); refuse one we'd have to convert. A missing file is new
  // and written as UTF-8.
  let encoding: EditableTextEncoding = "utf-8";
  let existing: Buffer | null = null;
  try {
    existing = await fs.readFile(path);
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code !== "ENOENT") throw err;
  }
  if (existing) {
    const detected = detectTextEncoding(existing);
    if (!detected.editable) {
      throw new ClaudeMdEncodingError(path, encodingReadOnlyReason(basename(path), detected));
    }
    encoding = detected.encoding;
  }
  await fs.mkdir(dirname(path), { recursive: true });
  await writeFileReplacing(path, encodeText(content, encoding), { within: dirname(path) });
  return { path };
}

/**
 * CC 2.1.349 parity — attach the Memory page's `CLAUDE_CONFIG_DIR` notice
 * data to the user scope. Pure; the GET route computes `stranded` (only for
 * the page's scope list, not every `readScope` caller) and passes `[]` when
 * an account profile is active, since a profile's config dir mirrors
 * `~/.claude` and the engine does load those files then.
 */
/** CC 2.1.352 — why the user CLAUDE.md is read-only under a `~` CLAUDE_CONFIG_DIR. */
export const TILDE_READ_ONLY_REASON =
  "Read-only: CLAUDE_CONFIG_DIR starts with ~, so this isn't the file Claude Code loads. Set it to a full path and restart Claudius to edit it here.";

export function withConfigDirNotice(
  scopes: ScopeFile[],
  stranded: string[],
  tilde?: { value: string; suggested?: string } | null,
): ScopeFile[] {
  // CC 2.1.352 — a `~` CLAUDE_CONFIG_DIR gets its own warning instead: the
  // stranded-files notice would name a folder the engine doesn't read.
  // The user file then resolves against the server's cwd — not a file the
  // engine loads — so it opens read-only: saving would create a literal `~`
  // folder there.
  if (tilde) {
    return scopes.map((f) =>
      f.scope === "user"
        ? { ...f, configDirTilde: tilde, editable: false, readOnlyReason: TILDE_READ_ONLY_REASON }
        : f,
    );
  }
  if (stranded.length === 0) return scopes;
  return scopes.map((f) =>
    f.scope === "user"
      ? { ...f, strandedDefaults: stranded, configDirDisplay: relativeFromHome(userClaudeDir()) }
      : f,
  );
}

export async function readAllScopes(projectCwd: string): Promise<ScopeFile[]> {
  return Promise.all(
    (["user", "project", "project-claude", "local"] as ClaudeMdScope[]).map((s) =>
      readScope(s, projectCwd),
    ),
  );
}

/**
 * The import path of a whole-line `@path` directive, or null.
 *
 * CC 2.1.339 parity — "Fixed CLAUDE.md imports of Markdown files not loading
 * when a comma or period follows". The engine now loads `@notes.md.` and
 * `@notes.md,` as `notes.md`. Strip that trailing punctuation too, so the
 * memory viewer and `/doctor` don't report "(missing)". It is only stripped
 * after a `.md` extension, so a real dotted file name is untouched.
 */
export function importPathFromLine(line: string): string | null {
  const m = /^@(\S+)\s*$/.exec(line.trim());
  if (!m) return null;
  return m[1].replace(/(\.md)[.,]+$/i, "$1");
}

/**
 * Resolves a CLAUDE.md, expanding `@path` import directives recursively. Imports
 * at the start of a line that match `@<path>` are replaced with the file's
 * content (max 5 hops, with cycle detection).
 *
 * Returns a flat list of segments — one per file inlined — so the UI can show
 * provenance.
 */
export async function resolveContent(
  content: string,
  baseDir: string,
  visited: Set<string> = new Set(),
  depth = 0,
): Promise<ResolvedSegment[]> {
  if (depth > MAX_IMPORT_HOPS) {
    return [
      {
        scope: "import",
        source: "(max import depth exceeded)",
        content: "",
        depth,
      },
    ];
  }

  // Split on @path lines while preserving in-order rendering.
  const segments: ResolvedSegment[] = [];
  const lines = content.split("\n");
  let buffer: string[] = [];
  const flush = (label: string) => {
    if (buffer.length === 0) return;
    segments.push({ scope: "import", source: label, content: buffer.join("\n"), depth });
    buffer = [];
  };

  for (const line of lines) {
    const importPath = importPathFromLine(line);
    if (importPath) {
      flush("(inline)");
      const abs = isAbsolute(importPath) ? importPath : resolve(baseDir, importPath);
      if (visited.has(abs)) {
        segments.push({ scope: "import", source: `${importPath} (cycle)`, content: "", depth });
        continue;
      }
      try {
        const inner = await fs.readFile(abs, "utf8");
        visited.add(abs);
        const inlined = await resolveContent(inner, dirname(abs), visited, depth + 1);
        for (const s of inlined) {
          segments.push({ ...s, source: `@${importPath} → ${s.source}` });
        }
      } catch {
        segments.push({ scope: "import", source: `${importPath} (missing)`, content: "", depth });
      }
    } else {
      buffer.push(line);
    }
  }
  flush("(inline)");

  return segments;
}

export type ResolvedHierarchy = {
  cwd: string;
  scopes: Array<{ scope: ClaudeMdScope; path: string; exists: boolean; segments: ResolvedSegment[] }>;
  totalChars: number;
};

export async function resolveHierarchy(projectCwd: string): Promise<ResolvedHierarchy> {
  const order: ClaudeMdScope[] = ["user", "project", "project-claude", "local"];
  const scopes: ResolvedHierarchy["scopes"] = [];
  let totalChars = 0;
  for (const scope of order) {
    const file = await readScope(scope, projectCwd);
    if (!file.exists) {
      scopes.push({ scope, path: file.path, exists: false, segments: [] });
      continue;
    }
    const segments = await resolveContent(file.content, dirname(file.path));
    for (const s of segments) totalChars += s.content.length;
    scopes.push({ scope, path: file.path, exists: true, segments });
  }
  return { cwd: projectCwd, scopes, totalChars };
}

export function relativeFromHome(p: string): string {
  const h = homedir();
  if (p.startsWith(h + "/")) return "~/" + relative(h, p);
  return p;
}
