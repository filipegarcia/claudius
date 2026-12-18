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
 * Ids are positional, not durable: `root:<n>` shifts when an earlier root
 * is added or removed (the `extra:<n>` index counts every unique root, repo
 * or not), and `nested:<n>` shifts when a child repo comes or goes. The
 * `/diff` overlay re-lists on a 404 and drops a pick that's no longer there.
 *
 * `absPath` (the toplevel) is server-only — {@link toPublicRepo} strips it
 * before anything reaches the client, and routes match a request's `?repo=`
 * against server-built candidates (see {@link resolveWorkspaceRepo}) rather
 * than ever deriving a path from it.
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
 * a normal clone, file for a worktree/submodule checkout), in name order so
 * `nested:<n>` is stable across calls. Lazy, so a per-id lookup stops probing
 * once it has found the repo it wants; yields at most {@link MAX_NESTED_REPOS}.
 */
async function* nestedRepoDirs(parent: string): AsyncGenerator<string> {
  let entries: Dirent[];
  try {
    entries = await fs.readdir(parent, { withFileTypes: true });
  } catch {
    return;
  }
  const names = entries
    .filter((e) => e.isDirectory() && !e.name.startsWith("."))
    .map((e) => e.name)
    .sort((a, b) => a.localeCompare(b))
    .slice(0, MAX_NESTED_PROBES);
  let found = 0;
  for (const name of names) {
    if (found >= MAX_NESTED_REPOS) return;
    const child = resolve(parent, name);
    try {
      await fs.stat(resolve(child, ".git"));
    } catch {
      continue; // not a repo — skip
    }
    found++;
    yield child;
  }
}

/** `extra:<n>` → `root:<n>`: an additional root's repo keeps the root's index. */
function repoIdForRoot(root: WorkspaceRoot): string {
  return root.id.replace(/^extra:/, "root:");
}

function makeRepo(id: string, source: WorkspaceRepo["source"], top: string): WorkspaceRepo {
  const abs = resolve(top);
  return { id, label: basename(abs) || abs, source, absPath: abs };
}

export async function listWorkspaceRepos(ws: Workspace): Promise<WorkspaceRepo[]> {
  const roots = await listWorkspaceRoots(ws);
  const tops = await Promise.all(roots.map((r) => getRepoRoot(r.absPath)));
  const out: WorkspaceRepo[] = [];
  const seen = new Set<string>();
  const add = (id: string, source: WorkspaceRepo["source"], top: string) => {
    const repo = makeRepo(id, source, top);
    if (seen.has(repo.absPath)) return;
    seen.add(repo.absPath);
    out.push(repo);
  };

  const primaryTop = tops[0];
  if (primaryTop) {
    add("primary", "primary", primaryTop);
  } else {
    const dirs: string[] = [];
    for await (const d of nestedRepoDirs(roots[0].absPath)) dirs.push(d);
    const nestedTops = await Promise.all(dirs.map((d) => getRepoRoot(d)));
    // A `.git` that rev-parse rejects (or a repeat toplevel) takes no index —
    // `resolveWorkspaceRepo` counts the same way.
    let n = 0;
    for (const top of nestedTops) {
      if (!top || seen.has(resolve(top))) continue;
      add(`nested:${n++}`, "nested", top);
    }
  }

  roots.forEach((root, i) => {
    if (i === 0) return;
    const top = tops[i];
    if (!top) return;
    // Same index as the root, so an earlier root that isn't a repo (or stops
    // being one) doesn't renumber this tab. Adding/removing an earlier root
    // still does — see the id note on `WorkspaceRepo`.
    add(repoIdForRoot(root), root.source, top);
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

const NESTED_ID = /^nested:(0|[1-9]\d*)$/;

/**
 * Resolve one repo id without building the whole list — each `git/status` /
 * `git/diff` call with `?repo=` lands here, twice per `/diff` refresh, so it
 * runs only the git calls the requested id needs:
 *
 *   - `primary`    → one `rev-parse` of the workspace folder.
 *   - `root:<n>`   → the root list (settings reads, no git), then one
 *                    `rev-parse` of the matching root.
 *   - `nested:<n>` → one `rev-parse` of the workspace folder (nested ids only
 *                    exist when it isn't a repo), then the child scan,
 *                    rev-parsing children in order until the n-th repo.
 *
 * Any id {@link listWorkspaceRepos} returns resolves to the same toplevel.
 * A `root:<n>` the list folded into an earlier tab (same work tree) still
 * resolves — to that same toplevel, which is a trusted root either way.
 * The returned `label` is the bare basename (routes only use `absPath`).
 */
async function resolveRepoById(ws: Workspace, id: string): Promise<WorkspaceRepo | null> {
  const primary = resolve(ws.rootPath);
  if (id === "primary") {
    const top = await getRepoRoot(primary);
    return top ? makeRepo("primary", "primary", top) : null;
  }
  if (id.startsWith("root:")) {
    // Match against ids built from the server's own root list — the request
    // value is only ever compared, never parsed into a path or index.
    const roots = await listWorkspaceRoots(ws);
    const root = roots.find((r) => r.id !== "primary" && repoIdForRoot(r) === id);
    if (!root) return null;
    const top = await getRepoRoot(root.absPath);
    return top ? makeRepo(id, root.source, top) : null;
  }
  const m = NESTED_ID.exec(id);
  if (!m) return null;
  const want = Number(m[1]);
  if (want >= MAX_NESTED_REPOS) return null;
  if (await getRepoRoot(primary)) return null;
  const seen = new Set<string>();
  let n = 0;
  for await (const dir of nestedRepoDirs(primary)) {
    const top = await getRepoRoot(dir);
    if (!top) continue;
    const abs = resolve(top);
    if (seen.has(abs)) continue;
    seen.add(abs);
    if (n === want) return makeRepo(id, "nested", abs);
    n++;
  }
  return null;
}

/**
 * Resolve a `?repo=` selector to its git toplevel. Missing/empty selects the
 * default (`repos[0]`). Returns `{ ws, repo: null }` when the workspace has
 * no repo at all and no selector was given (the caller keeps its
 * "not a repository" behaviour); returns null for an unknown workspace or an
 * unknown selector (→ 404).
 *
 * A selector is resolved on its own ({@link resolveRepoById}); only the
 * no-selector default builds the full list.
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
  if (!hasSelector) {
    const repos = await listWorkspaceRepos(ws);
    return { ws, repo: repos[0] ?? null };
  }
  const repo = await resolveRepoById(ws, selector as string);
  if (!repo) return null;
  return { ws, repo };
}
