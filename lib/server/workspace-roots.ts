import { promises as fs, type Dirent } from "node:fs";
import { basename, dirname, resolve, sep } from "node:path";
import { getWorkspace, type Workspace } from "./workspaces-store";
import { getRepoRoot } from "./git";
import { customizationSrcDir, getCustomization } from "./customizations-store";
import { readSettings } from "./settings";

/**
 * The set of root directories the Files browser surfaces for a workspace.
 *
 * Multi-root is the union of two stores that today flow into the agent
 * separately and never see each other:
 *
 *  1. `workspace.defaults.additionalDirectories` — set via the New-workspace
 *     form; passed to the SDK as `Options.additionalDirectories` at session
 *     create (see `lib/shared/session-defaults.ts`).
 *  2. `permissions.additionalDirectories` in **project-scope** `settings.json`
 *     — what `/add-dir` writes (see `app/[workspaceId]/page.tsx` and
 *     `app/api/settings/additional-dirs/route.ts`). The SDK reads these
 *     directly from settings.json.
 *  3. The same key in **local-scope** `.claude/settings.local.json` — where
 *     the CLI remembers an add-dir and where users keep machine-specific
 *     folders. CC 2.1.349 parity ("Fixed skills and agents not loading from
 *     trusted folders listed in `permissions.additionalDirectories` in
 *     `.claude/settings.local.json`"): the engine honours that file, so the
 *     Files browser has to list its folders too.
 *
 * If the page read only (1), `/add-dir` would silently fail to add the
 * directory to the browser. Reading all of them — and de-duping in a deterministic
 * order so the `extra:<n>` id stays stable across calls — is the truthful
 * "what can the agent read" set.
 *
 * `extra:<n>` is opaque to the client: the index is allocated server-side
 * against this list and re-resolved on every request, so a removed dir
 * 404s rather than smuggling a forged base path through the route.
 */

export type WorkspaceRoot = {
  /** Stable selector. `primary` is the workspace cwd; others are `extra:<n>`. */
  id: string;
  /** Absolute, normalized path. */
  absPath: string;
  /**
   * Where this root came from. `primary` is `ws.rootPath`; `workspace` is the
   * workspace defaults list; `settings` is project-scope `settings.json`;
   * `local-settings` is `.claude/settings.local.json`.
   * Surfaced to the client for tooltip / badge labels only — never used to
   * resolve a path.
   */
  source: "primary" | "workspace" | "settings" | "local-settings";
};

/**
 * Build the full root list for `ws`. Order is stable:
 *
 *   primary → workspace defaults (in their declared order)
 *           → project-settings entries that aren't already covered
 *           → local-settings entries that aren't already covered.
 *
 * Dedup is by resolved absolute path so the same dir written to both stores
 * folds into one entry (the earlier `source` wins). Index is the position in
 * the returned array (so `extra:0` is the first extra, etc.).
 */
export async function listWorkspaceRoots(ws: Workspace): Promise<WorkspaceRoot[]> {
  const out: WorkspaceRoot[] = [];
  const seen = new Set<string>();
  const primary = resolve(ws.rootPath);
  out.push({ id: "primary", absPath: primary, source: "primary" });
  seen.add(primary);

  const fromWorkspace = ws.defaults?.additionalDirectories ?? [];
  for (const raw of fromWorkspace) {
    if (typeof raw !== "string" || !raw.trim()) continue;
    const abs = resolve(raw);
    if (seen.has(abs)) continue;
    seen.add(abs);
    out.push({ id: `extra:${out.length - 1}`, absPath: abs, source: "workspace" });
  }

  // Project-scope settings.json (what `/add-dir` writes), then local-scope
  // settings.local.json. Local comes last so existing `extra:<n>` ids stay
  // put. Each file is read on its own: a malformed or missing one is skipped
  // without dropping the roots the other file contributes.
  for (const [scope, source] of [
    ["project", "settings"],
    ["local", "local-settings"],
  ] as const) {
    try {
      const settings = await readSettings(scope, primary);
      const fromSettings = Array.isArray(settings.permissions?.additionalDirectories)
        ? (settings.permissions?.additionalDirectories as string[])
        : [];
      for (const raw of fromSettings) {
        if (typeof raw !== "string" || !raw.trim()) continue;
        // A relative entry is relative to the project, as the engine and
        // `permission-symlink.ts` read it — not to Claudius's own cwd.
        const abs = resolve(primary, raw);
        if (seen.has(abs)) continue;
        seen.add(abs);
        out.push({ id: `extra:${out.length - 1}`, absPath: abs, source });
      }
    } catch {
      // ignore; the other roots still serve the page.
    }
  }

  return out;
}

/**
 * Resolve a `?root=` selector to its trusted base path. Returns null when
 * `selector` is unknown — the route handler maps that to a 404.
 *
 * Default (undefined / empty) is `primary`, matching the pre-multi-root
 * behaviour so callers that don't pass a root keep working.
 */
export async function resolveWorkspaceRoot(
  workspaceId: string,
  selector: string | null | undefined,
): Promise<{ ws: Workspace | null; root: WorkspaceRoot } | null> {
  // Customizations are not backed by a workspace; the Files/Git panes pass the
  // `cust_<id>` id here. They're single-root (the editable mirror), so only
  // `primary` resolves — there are no additional directories.
  if (workspaceId.startsWith("cust_")) {
    const cust = await getCustomization(workspaceId).catch(() => null);
    if (!cust) return null;
    const id = selector && selector.length > 0 ? selector : "primary";
    if (id !== "primary") return null;
    return {
      ws: null,
      root: { id: "primary", absPath: resolve(customizationSrcDir(workspaceId)), source: "primary" },
    };
  }
  const ws = await getWorkspace(workspaceId);
  if (!ws) return null;
  const id = selector && selector.length > 0 ? selector : "primary";
  const roots = await listWorkspaceRoots(ws);
  const root = roots.find((r) => r.id === id);
  if (!root) return null;
  return { ws, root };
}

/**
 * CC 2.1.352 parity — "Added tabs to /diff for your session's repositories,
 * such as one added with /add-dir, and /diff support for sessions started in
 * a folder that holds several repositories".
 *
 * One entry per distinct git work tree the session can see:
 *
 *   - `primary`   — the repo containing `ws.rootPath`, when it is inside one.
 *   - `nested:<n>` — when the primary folder is NOT a repo, each immediate
 *                    child directory holding a `.git` (dot-dirs skipped,
 *                    capped at {@link MAX_NESTED_REPOS}). They take the
 *                    primary's slot, so `repos[0]` is always the default.
 *   - `root:<n>`  — the repo containing additional root `extra:<n>` (from
 *                    `listWorkspaceRoots`), unless it's the same work tree as
 *                    one already listed (e.g. an add-dir inside the primary
 *                    repo).
 *
 * Dedup is by `git rev-parse --show-toplevel`, which returns the realpath, so
 * two roots reaching the same repo through different spellings fold.
 *
 * `absPath` (the toplevel) is server-only — {@link toPublicRepo} strips it
 * before anything reaches the client, and routes look a request's `?repo=`
 * up in a freshly built list (see {@link resolveWorkspaceRepo}) rather than
 * ever deriving a path from it.
 */
export type WorkspaceRepo = {
  id: string;
  /** Display label (toplevel basename, disambiguated on collision). */
  label: string;
  source: WorkspaceRoot["source"] | "nested";
  /** Absolute git toplevel. Never sent to the client. */
  absPath: string;
};

export type PublicWorkspaceRepo = Omit<WorkspaceRepo, "absPath">;

/** Cap on nested repos surfaced for a multi-repo parent folder. */
export const MAX_NESTED_REPOS = 20;
/** Cap on child directories probed for a `.git` (bounds a huge parent dir). */
const MAX_NESTED_PROBES = 500;

export function toPublicRepo(r: WorkspaceRepo): PublicWorkspaceRepo {
  return { id: r.id, label: r.label, source: r.source };
}

/**
 * Immediate child directories of `parent` that hold a `.git` entry (dir for
 * a normal clone, file for a worktree/submodule checkout). Sorted by name so
 * `nested:<n>` is stable across calls.
 */
async function findNestedRepoDirs(parent: string): Promise<string[]> {
  let entries: Dirent[];
  try {
    entries = await fs.readdir(parent, { withFileTypes: true });
  } catch {
    return [];
  }
  const names = entries
    .filter((e) => e.isDirectory() && !e.name.startsWith("."))
    .map((e) => e.name)
    .sort((a, b) => a.localeCompare(b))
    .slice(0, MAX_NESTED_PROBES);
  const out: string[] = [];
  for (const name of names) {
    if (out.length >= MAX_NESTED_REPOS) break;
    const child = resolve(parent, name);
    try {
      await fs.stat(resolve(child, ".git"));
      out.push(child);
    } catch {
      // not a repo — skip
    }
  }
  return out;
}

export async function listWorkspaceRepos(ws: Workspace): Promise<WorkspaceRepo[]> {
  const roots = await listWorkspaceRoots(ws);
  const tops = await Promise.all(roots.map((r) => getRepoRoot(r.absPath)));
  const out: WorkspaceRepo[] = [];
  const seen = new Set<string>();
  const add = (id: string, source: WorkspaceRepo["source"], top: string) => {
    const abs = resolve(top);
    if (seen.has(abs)) return;
    seen.add(abs);
    out.push({ id, label: basename(abs) || abs, source, absPath: abs });
  };

  const primaryTop = tops[0];
  if (primaryTop) {
    add("primary", "primary", primaryTop);
  } else {
    const dirs = await findNestedRepoDirs(roots[0].absPath);
    const nestedTops = await Promise.all(dirs.map((d) => getRepoRoot(d)));
    let n = 0;
    for (const top of nestedTops) {
      if (!top) continue;
      add(`nested:${n++}`, "nested", top);
    }
  }

  roots.forEach((root, i) => {
    if (i === 0) return;
    const top = tops[i];
    if (!top) return;
    // `extra:<n>` → `root:<n>`: same index, so the tab survives a sibling
    // add-dir that isn't a repo coming or going earlier in the list.
    add(root.id.replace(/^extra:/, "root:"), root.source, top);
  });

  // Two repos with the same folder name (e.g. `~/a/app` and `~/b/app`) would
  // render identical tabs — prefix the parent folder for those.
  const counts = new Map<string, number>();
  for (const r of out) counts.set(r.label, (counts.get(r.label) ?? 0) + 1);
  for (const r of out) {
    if ((counts.get(r.label) ?? 0) > 1) {
      r.label = `${basename(dirname(r.absPath))}${sep}${r.label}`;
    }
  }
  return out;
}

/**
 * Resolve a `?repo=` selector to its git toplevel. Missing/empty selects the
 * default (`repos[0]`). Returns `{ ws, repo: null }` when the workspace has
 * no repo at all and no selector was given (the caller keeps its
 * "not a repository" behaviour); returns null for an unknown workspace or an
 * unknown selector (→ 404).
 *
 * Customizations (`cust_<id>`) are single-root: only `primary` resolves, at
 * the customization's mirror dir.
 */
export async function resolveWorkspaceRepo(
  workspaceId: string,
  selector: string | null | undefined,
): Promise<{ ws: Workspace | null; repo: WorkspaceRepo | null } | null> {
  const hasSelector = Boolean(selector && selector.length > 0);
  if (workspaceId.startsWith("cust_")) {
    const cust = await getCustomization(workspaceId).catch(() => null);
    if (!cust) return null;
    if (hasSelector && selector !== "primary") return null;
    const top = await getRepoRoot(resolve(customizationSrcDir(workspaceId)));
    return {
      ws: null,
      repo: top ? { id: "primary", label: basename(top), source: "primary", absPath: resolve(top) } : null,
    };
  }
  const ws = await getWorkspace(workspaceId);
  if (!ws) return null;
  const repos = await listWorkspaceRepos(ws);
  if (!hasSelector) return { ws, repo: repos[0] ?? null };
  const repo = repos.find((r) => r.id === selector);
  if (!repo) return null;
  return { ws, repo };
}
