/**
 * Helpers for turning project file references in the chat into links to the
 * in-app Files browser (`/<workspaceId>/files?path=<relPath>`).
 *
 * "Project file" means a path that resolves inside the active workspace's
 * root (cwd). Absolute paths are linkified only when they live under the
 * root; relative paths are accepted when they're clean (no `..` escape, no
 * url scheme, no npm scope). Everything else returns null so we never
 * linkify URLs, package specifiers (`@scope/pkg`), template tokens
 * (`{{VERSION}}`), shell snippets, or prose.
 *
 * Pure + framework-free so it can be unit-tested in isolation.
 */

function stripTrailingSlash(s: string): string {
  return s.replace(/\/+$/, "");
}

const URL_SCHEME_RE = /^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//;

/** `C:/…` — a Windows drive-letter absolute path, after normalisation. */
const DRIVE_PATH_RE = /^[A-Za-z]:\//;
/**
 * A raw local-file reference: `file://…` or `C:\…` / `C:/…`. Markdown link
 * destinations arrive percent-encoded (micromark's `normalizeUri` turns `\`
 * into `%5C`), so `C:%5C…` counts too.
 */
const LOCAL_FILE_REF_RE = /^(?:file:\/\/|[A-Za-z]:(?:[\\/]|%5C))/i;
/** Drive-letter path, raw or percent-encoded (`C:\`, `C:/`, `C:%5C`). */
const DRIVE_REF_RE = /^[A-Za-z]:(?:[\\/]|%5C)/i;

/**
 * True when `href` is a local-file reference — a `file://` URL or a Windows
 * drive-letter path. The chat routes these to the Files browser when they
 * resolve inside the workspace and never hands them to the OS otherwise.
 */
export function isLocalFileRef(href: string): boolean {
  return LOCAL_FILE_REF_RE.test(href.trim());
}

/**
 * CC 2.1.296 ([VSCode] "chat links written as a full Windows path, such as
 * C:\repo\file.ts or file:///C:/repo/file.ts, not opening the file") —
 * normalise the local-file spellings to one forward-slash form so the
 * workspace-prefix check below can match them:
 *
 *  - `file:///C:/repo/a.ts` → `C:/repo/a.ts`; `file:///home/u/a.ts` →
 *    `/home/u/a.ts` (percent-escapes decoded). A `file://host/…` UNC URL is
 *    returned unchanged (still a URL — never linkified).
 *  - `C:\repo\a.ts` (or a markdown href's `C:%5Crepo%5Ca.ts`) → `C:/repo/a.ts`.
 *
 * Anything else is returned trimmed but otherwise untouched.
 */
export function normalizeLocalPath(raw: string): string {
  let p = raw.trim();
  if (/^file:\/\//i.test(p)) {
    let rest = p.slice("file://".length);
    try {
      rest = decodeURIComponent(rest);
    } catch {
      return p; // malformed escape — leave it as an (unlinkable) URL
    }
    if (/^\/[A-Za-z]:[\\/]/.test(rest)) rest = rest.slice(1); // /C:/… → C:/…
    else if (!rest.startsWith("/")) return p; // file://host/share — UNC, not handled
    // Already decoded once — don't fall into the drive branch's decode below
    // (a literal `%41` in the name must stay `%41`).
    return DRIVE_REF_RE.test(rest) ? rest.replace(/\\/g, "/") : rest;
  }
  if (DRIVE_REF_RE.test(p)) {
    // A markdown href is percent-encoded (`C:%5Crepo%5Ca.ts`); decode it.
    if (p.includes("%")) {
      try {
        p = decodeURIComponent(p);
      } catch {
        return p;
      }
    }
    p = p.replace(/\\/g, "/");
  }
  return p;
}

const DRIVE_HEAD_RE = /^[A-Za-z]:$/;

/**
 * Join a relative path onto an absolute base and fold `.`/`..` segments,
 * posix-style (a drive base like `C:/repo` keeps its `C:` head). Null when
 * `..` would climb above the filesystem root.
 */
function joinAbsolute(base: string, rel: string): string | null {
  const absolute = base.startsWith("/");
  const out: string[] = [];
  for (const seg of `${base}/${rel}`.split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === "..") {
      // Never pop a drive head (`C:`).
      if (out.length === 0 || (out.length === 1 && !absolute && DRIVE_HEAD_RE.test(out[0]))) return null;
      out.pop();
      continue;
    }
    out.push(seg);
  }
  return absolute ? `/${out.join("/")}` : out.join("/");
}


/**
 * Resolve `raw` to a workspace-root-relative path (forward-slash), or null
 * when it isn't a file inside the workspace. `cwd` is the workspace root
 * (absolute path).
 *
 * CC 2.1.337 parity — "Fixed clicking a file path in a reply showing 'File
 * could not be read' after Claude had changed folder". `baseDir` is Claude's
 * current folder (`session.agentCwd`). When it differs from the root, a
 * relative `raw` is resolved against it first (so `index.ts` after a
 * `cd packages/web` opens `packages/web/index.ts`, and `../shared/x.ts` works),
 * then kept only if it still lands inside the workspace.
 */
export function toWorkspaceRelative(raw: string, cwd: string, baseDir?: string | null): string | null {
  if (!raw || typeof raw !== "string") return null;
  let p = normalizeLocalPath(raw);
  if (!p) return null;
  if (URL_SCHEME_RE.test(p)) return null; // http://, file://host/…, vscode://, …
  if (p.startsWith("@")) return null; // npm scope specifier
  if (p.startsWith("~")) return null; // home shorthand — not workspace-relative

  const root = stripTrailingSlash(normalizeLocalPath(cwd ?? ""));
  const isDrive = DRIVE_PATH_RE.test(p);
  if (p.startsWith("/") || isDrive) {
    // Absolute path — linkable only when it lives under the workspace root.
    if (!root) return null;
    // Windows paths compare case-insensitively (C:\Repo ≡ c:\repo).
    const cmp = isDrive ? p.toLowerCase() : p;
    const cmpRoot = isDrive ? root.toLowerCase() : root;
    if (cmp === cmpRoot) return null; // the root dir itself: nothing to open
    if (!cmp.startsWith(cmpRoot + "/")) return null;
    p = p.slice(root.length + 1);
  } else {
    p = p.replace(/^\.\/+/, ""); // drop a leading ./
    const base = baseDir ? stripTrailingSlash(normalizeLocalPath(baseDir)) : "";
    const isAbsBase = base.startsWith("/") || DRIVE_PATH_RE.test(base);
    const sameAsRoot = DRIVE_PATH_RE.test(base) ? base.toLowerCase() === root.toLowerCase() : base === root;
    if (root && base && isAbsBase && !sameAsRoot) {
      const abs = joinAbsolute(base, p);
      return abs === null ? null : toWorkspaceRelative(abs, cwd);
    }
  }
  p = stripTrailingSlash(p);
  if (!p || p.startsWith("/")) return null;
  if (p === ".." || p.split("/").includes("..")) return null; // no climbing out
  return p;
}

const FILE_EXT_RE =
  /\.(?:md|mdx|markdown|txt|json|jsonc|ya?ml|toml|ini|env|lock|ts|tsx|js|jsx|mjs|cjs|css|scss|sass|less|html?|xml|svg|png|jpe?g|gif|webp|avif|ico|bmp|pdf|py|rb|go|rs|java|kt|swift|c|h|cc|cpp|hpp|cs|php|sh|bash|zsh|sql|prisma|graphql|gql|vue|svelte|astro)$/i;

const PATH_PUNCT_RE = /[()<>{}[\]|*?"'`$!,;\s]/;

/** A path with the line/column a reference named (both 1-based). */
export type PathWithLine = { path: string; line?: number; col?: number };

/** Largest line/column number a link may carry — anything above is noise. */
export const MAX_LINE = 10_000_000;

/** A positive integer in 1..MAX_LINE from a digit string, else undefined. */
function boundedPositive(digits: string | undefined): number | undefined {
  if (!digits || !/^\d{1,8}$/.test(digits)) return undefined;
  const n = Number(digits);
  return n >= 1 && n <= MAX_LINE ? n : undefined;
}

/**
 * Trailing location suffix: `:N` / `:N:C` / `:N-M` (compiler style) or `#LN` /
 * `#LNCM` / `#LN-LM` (GitHub style). `$`-anchored, so a drive letter's `C:`
 * is never read as one.
 */
const LINE_SUFFIX_RE = /(?::(\d+)(?::(\d+)|-\d+)?|#L(\d+)(?:C(\d+))?(?:-L?\d+(?:C\d+)?)?)$/;

/**
 * CC 2.1.335 parity — "click a file path in a reply or tool row to see the
 * file beside the chat, at the line named". Split a reference into its path
 * and the line/column it names: `src/a.ts:42`, `src/a.ts:42:7`,
 * `src/a.ts#L42`, `src/a.ts#L42C7`, `src/a.ts#L10-L20` (→ line 10). The
 * suffix is always dropped from `path`; `line`/`col` are set only when they
 * are integers in 1..{@link MAX_LINE} (`:0` or a 12-digit number yields the
 * bare path with no line).
 */
export function parseLineSuffix(s: string): PathWithLine {
  const m = LINE_SUFFIX_RE.exec(s);
  if (!m || m.index === 0) return { path: s };
  const path = s.slice(0, m.index);
  const line = boundedPositive(m[1] ?? m[3]);
  if (line === undefined) return { path };
  const col = boundedPositive(m[2] ?? m[4]);
  return col === undefined ? { path, line } : { path, line, col };
}

/**
 * Drop a trailing `:line` / `:line:col` suffix (e.g. `src/app.ts:42`), or a
 * GitHub-style `#L42` / `#L42C7` / `#L10-L20` (CC 2.1.335).
 */
export function stripLineSuffix(s: string): string {
  return parseLineSuffix(s).path;
}

/**
 * CC 2.1.335 — the `?line=` value of a Files URL as a 1-based line number,
 * or undefined when it's absent or not an integer in 1..{@link MAX_LINE}.
 */
export function parseLineParam(raw: string | null | undefined): number | undefined {
  return boundedPositive(raw?.trim());
}

/**
 * Conservative test for "this inline-code span looks like a project file
 * path". Used to decide whether to linkify single-backtick spans in
 * assistant text. Tuned to avoid false positives on the things that
 * commonly sit in backticks: shell commands, template tokens like
 * `{{VERSION}}`, package specifiers, function calls, prose. Requires a
 * recognised file extension and a clean, single-token path.
 */
export function looksLikeFilePath(s: string): boolean {
  if (!s) return false;
  const t = stripLineSuffix(normalizeLocalPath(s));
  if (!t || t.length > 200) return false;
  if (PATH_PUNCT_RE.test(t)) return false; // spaces / code-ish punctuation
  if (t.startsWith("@") || t.startsWith("~")) return false;
  if (URL_SCHEME_RE.test(t)) return false;
  return FILE_EXT_RE.test(t);
}

/** Any URL scheme (`mailto:`, `https:`, `vscode:`, `data:` …), not only `scheme://`. */
const ANY_SCHEME_RE = /^[a-z][a-z0-9+.-]*:/i;

/**
 * CC 2.1.332 — "[VSCode] Fixed most links to files without an extension, to
 * folders, and with a line and column doing nothing".
 *
 * The workspace path a markdown link's href points at, or null when the href
 * isn't a workspace path. Unlike {@link looksLikeFilePath} (which decides
 * whether bare inline code is a path, so it needs a file extension), a link
 * is an explicit reference: any relative href without a scheme, query or
 * fragment counts — `Makefile`, `src/lib/`, `./LICENSE:3`. Whether it names
 * a file or a folder is left to the Files view. The `:line[:col]` suffix is
 * dropped, percent-escapes are decoded (`my%20notes` → `my notes`), and
 * `file://` / `C:\…` refs resolve as before. Paths outside the workspace,
 * `..` escapes, `~` and `@scope` stay unlinked (null).
 */
export function linkHrefWorkspacePath(href: string, cwd: string): string | null {
  return linkHrefWorkspaceTarget(href, cwd)?.path ?? null;
}

/**
 * CC 2.1.335 parity — {@link linkHrefWorkspacePath} plus the line the href
 * names. `[x](src/a.ts:42)` and `[x](src/a.ts#L42)` both resolve to
 * `{ path: "src/a.ts", line: 42 }`; a `#L…` fragment is the only fragment
 * accepted (`README#install` stays null).
 */
export function linkHrefWorkspaceTarget(
  href: string,
  cwd: string,
  baseDir?: string | null,
): PathWithLine | null {
  const raw = href.trim();
  if (!raw || raw.startsWith("#") || raw.startsWith("//")) return null;
  const { path: stripped, ...loc } = parseLineSuffix(raw);
  const withLine = (path: string | null): PathWithLine | null => (path === null ? null : { path, ...loc });
  // Drive letters (`C:\…`, `C:%5C…`) and `file://` before the scheme check —
  // `C:` reads as a scheme. normalizeLocalPath decodes them itself.
  if (isLocalFileRef(stripped)) return withLine(toWorkspaceRelative(stripped, cwd, baseDir));
  if (ANY_SCHEME_RE.test(stripped) || /[?#]/.test(stripped)) return null;
  let decoded: string;
  try {
    decoded = decodeURIComponent(stripped);
  } catch {
    return null; // malformed escape
  }
  if (/[\u0000-\u001f\u007f]/.test(decoded) || decoded.includes("\\")) return null;
  return withLine(toWorkspaceRelative(decoded, cwd, baseDir));
}

/**
 * Build the in-app Files browser URL for a workspace-relative path.
 * CC 2.1.335 — an optional 1-based `line` adds `&line=N` so the Files view
 * scrolls to and highlights it; an out-of-range line is left off.
 */
export function filesHref(workspaceId: string, relPath: string, line?: number): string {
  const base = `/${workspaceId}/files?path=${encodeURIComponent(relPath)}`;
  const n = typeof line === "number" && Number.isInteger(line) && line >= 1 && line <= MAX_LINE ? line : undefined;
  return n === undefined ? base : `${base}&line=${n}`;
}

/**
 * Pick the best path string to insert into a chat composer for a dropped file.
 *
 * Inputs come from two channels:
 *  - `absPath`: the OS absolute path, recovered via Electron's
 *    `webUtils.getPathForFile`. `null` when running in a regular browser, or
 *    when Electron can't recover a path (e.g. a `File` backed by a blob).
 *  - `basename`: `File.name` — always available, but loses the directory.
 *  - `cwd`: the active session's working directory (workspace root).
 *
 * Resolution:
 *  1. No `absPath` (web build, or unavailable) → fall back to `basename` so we
 *     at least insert something familiar to the user.
 *  2. `absPath` inside `cwd` → crop the `cwd + "/"` prefix and return the
 *     project-relative path. This is the common case: drops from inside the
 *     workspace get the same shape as a manual `@`-mention pick.
 *  3. `absPath` outside `cwd` (or `cwd` unknown) → return the absolute path
 *     verbatim. Cross-project drops keep the full path so the user (or a
 *     subsequent `/add-dir`) can give Claude permission to read it.
 *
 * Trailing-slash safe: `cwd` is stripped of trailing slashes before the
 * prefix check, so `/foo` doesn't spuriously match `/foo-bar/x`.
 */
export function resolveDroppedPath(
  absPath: string | null,
  basename: string,
  cwd: string | null,
): string {
  if (!absPath) return basename;
  if (!cwd) return absPath;
  const root = stripTrailingSlash(cwd);
  if (!root) return absPath;
  if (absPath === root) return absPath; // the root dir itself — defensive
  if (absPath.startsWith(root + "/")) {
    return absPath.slice(root.length + 1);
  }
  return absPath;
}
