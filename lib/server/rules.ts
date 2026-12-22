import { promises as fs } from "node:fs";
import { join, resolve, sep } from "node:path";
import { userClaudeDir } from "./claude-config-dir";
import { assertAbsoluteUserPath, PathInjectionError } from "./safe-path";
import { writeFileReplacing } from "./write-file-replacing";
import { decodePreview, decodeText, detectTextEncoding, encodeText } from "@/lib/shared/text-encoding";

/**
 * Lean plain-text CRUD for Claude Code rule files under `.claude/rules/*.md`.
 *
 * Deliberately simpler than `auto-memory.ts`: a rule file's content is exactly
 * the raw markdown the user typed — NO frontmatter injection, NO type field,
 * NO MEMORY.md index. We list/create/edit/delete the files; the Claude Code CLI
 * is what consumes them at runtime (the bundled SDK does not auto-load them).
 *
 * CC 2.1.335 parity — "Fixed `/import` destroying an existing `CLAUDE.md`
 * that isn't saved as UTF-8". Rule files sit next to CLAUDE.md on the same
 * Memory page, so they get the same treatment as `claudemd.ts`: UTF-8, UTF-8
 * with BOM and UTF-16LE are decoded properly and saved back in their own
 * encoding (BOM included); anything else reads as a lossy, read-only preview
 * and an overwrite is refused with 409, leaving the file byte-identical.
 */

export type RuleScope = "user" | "project";

const FILENAME_RE = /^[\w.\-]+\.md$/;

/** Strict whitelist: a bare `*.md` filename with no path components. */
export function isValidRuleFilename(name: string): boolean {
  return FILENAME_RE.test(name);
}

/**
 * Resolve the rules directory for a scope.
 *  - "user"    → <userClaudeDir()>/rules — `~/.claude/rules`, or
 *                `$CLAUDE_CONFIG_DIR/rules` when that env var is set.
 *  - "project" → <projectCwd>/.claude/rules (cwd must be an absolute path).
 *
 * CC 2.1.347 parity — "Changed (breaking) CLAUDE_CONFIG_DIR: when it's set,
 * ~/.claude instructions stop loading … link its rules to ~/.claude/rules".
 * The engine now reads user rules from the config dir only, so the Memory
 * page's user rules follow the same dir as the user CLAUDE.md (claudemd.ts).
 *
 * `assertAbsoluteUserPath` rejects relative paths / null bytes and throws
 * `PathInjectionError` (which the route maps to 400). For project scope a
 * missing cwd is therefore an error, never a silent default.
 */
export function rulesDir(scope: RuleScope, projectCwd?: string | null): string {
  if (scope === "user") {
    return join(userClaudeDir(), "rules");
  }
  if (!projectCwd) {
    throw new PathInjectionError("project scope requires an absolute cwd");
  }
  return join(assertAbsoluteUserPath(projectCwd), ".claude", "rules");
}

export type RuleFile = {
  name: string;
  path: string;
  size: number;
  modifiedMs: number;
};

export async function listRules(scope: RuleScope, projectCwd?: string | null): Promise<RuleFile[]> {
  const dir = rulesDir(scope, projectCwd);
  let entries: string[];
  try {
    entries = await fs.readdir(dir);
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return [];
    throw err;
  }
  const out: RuleFile[] = [];
  for (const name of entries) {
    if (!name.endsWith(".md")) continue;
    const p = join(dir, name);
    try {
      const s = await fs.stat(p);
      // CC 2.1.345 — "Fixed rules in ~/.claude/rules being ignored when that
      // folder has a link that Claude Code can't read". `stat` follows links,
      // so a dangling link already lands in the catch; a link (or entry) that
      // resolves to a directory named `x.md` would otherwise be listed and
      // then blow up every reader with EISDIR. Only regular files are rules.
      if (!s.isFile()) continue;
      out.push({ name, path: p, size: s.size, modifiedMs: s.mtimeMs });
    } catch {
      // skip (dangling link / vanished between readdir and stat)
    }
  }
  out.sort((a, b) => b.modifiedMs - a.modifiedMs);
  return out;
}

export async function readRule(
  scope: RuleScope,
  name: string,
  projectCwd?: string | null,
): Promise<string | null> {
  return (await readRuleDetailed(scope, name, projectCwd))?.content ?? null;
}

export type RuleContent = {
  content: string;
  /** False when the file's encoding can't be written back — a save is refused (409). */
  editable: boolean;
  /** The text-encoding helper's reason, set when `editable` is false. */
  readOnlyReason?: string;
};

/** `readRule` plus whether the file can be saved back without converting its encoding. */
export async function readRuleDetailed(
  scope: RuleScope,
  name: string,
  projectCwd?: string | null,
): Promise<RuleContent | null> {
  if (!isValidRuleFilename(name)) return null;
  // Inline path-injection barrier (CodeQL `js/path-injection`). The taint
  // source is the API route's request (app/api/memory/rules/route.ts), and
  // CodeQL does NOT propagate a helper-function barrier (assertWithin) across
  // that route → lib call boundary — the resolve()+startsWith check must be
  // visible right at the sink, and as a PLAIN `!startsWith` (a compound
  // `!== base && !startsWith` suppresses the StartsWith sanitizer). FILENAME_RE
  // already blocks path components; this is the recognized sanitizer.
  const base = resolve(rulesDir(scope, projectCwd));
  const target = resolve(base, name);
  if (!target.startsWith(base + sep)) return null;
  try {
    const bytes = await fs.readFile(target);
    const detected = detectTextEncoding(bytes);
    if (detected.editable) return { content: decodeText(bytes, detected.encoding), editable: true };
    return { content: decodePreview(bytes, detected.guess), editable: false, readOnlyReason: detected.reason };
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return null;
    throw err;
  }
}

export type WriteRuleResult =
  | { ok: true; name: string; path: string }
  | { ok: false; status: 400 | 404 | 409 | 500; error: string };

/**
 * Write a rule file with the raw body verbatim. With `overwrite` false (the
 * default) this is a create: O_EXCL means an existing file returns 409. With
 * `overwrite` true this is an edit of an existing file — it requires the file
 * to already exist (404 otherwise) so PATCH never silently creates, and it is
 * written back in the file's existing encoding (409 when that encoding can't
 * be round-tripped — the file is left untouched). A new file is UTF-8.
 */
export async function writeRule(
  scope: RuleScope,
  name: string,
  body: string,
  projectCwd?: string | null,
  overwrite = false,
): Promise<WriteRuleResult> {
  if (!isValidRuleFilename(name)) {
    return { ok: false, status: 400, error: "invalid filename" };
  }
  const base = resolve(rulesDir(scope, projectCwd));
  await fs.mkdir(base, { recursive: true });
  // Inline path-injection barrier (see readRule): resolve()+plain `!startsWith`
  // right at the sink, because CodeQL won't carry a helper barrier across the
  // API route → rules.ts call boundary. Guards every fs.* sink below (all use
  // `target`, no reassignment / call boundary between here and them).
  const target = resolve(base, name);
  if (!target.startsWith(base + sep)) {
    return { ok: false, status: 400, error: "invalid path" };
  }
  if (overwrite) {
    // Edit semantics: the file must already exist or this is a 404. (A plain
    // overwrite write would otherwise create the file silently.) Read it to
    // sniff its encoding so the save doesn't convert it (CC 2.1.335).
    let existing: Buffer;
    try {
      existing = await fs.readFile(target);
    } catch (err) {
      const e = err as NodeJS.ErrnoException;
      if (e.code === "ENOENT") return { ok: false, status: 404, error: "not found" };
      return { ok: false, status: 500, error: e.message };
    }
    const detected = detectTextEncoding(existing);
    if (!detected.editable) return { ok: false, status: 409, error: detected.reason };
    try {
      await writeFileReplacing(target, encodeText(body, detected.encoding), { within: base });
    } catch (err) {
      return { ok: false, status: 500, error: (err as Error).message };
    }
    return { ok: true, name, path: target };
  }
  try {
    // O_EXCL — if the file exists, fs returns EEXIST; we map that to 409.
    await fs.writeFile(target, body, { flag: "wx", encoding: "utf8" });
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "EEXIST") return { ok: false, status: 409, error: "file already exists" };
    return { ok: false, status: 500, error: e.message };
  }
  return { ok: true, name, path: target };
}

export type DeleteRuleResult =
  | { ok: true }
  | { ok: false; status: 400 | 404 | 500; error: string };

export async function deleteRule(
  scope: RuleScope,
  name: string,
  projectCwd?: string | null,
): Promise<DeleteRuleResult> {
  if (!isValidRuleFilename(name)) {
    return { ok: false, status: 400, error: "invalid filename" };
  }
  // Inline path-injection barrier (see readRule).
  const base = resolve(rulesDir(scope, projectCwd));
  const target = resolve(base, name);
  if (!target.startsWith(base + sep)) {
    return { ok: false, status: 400, error: "invalid path" };
  }
  try {
    await fs.unlink(target);
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return { ok: false, status: 404, error: "not found" };
    return { ok: false, status: 500, error: e.message };
  }
  return { ok: true };
}
