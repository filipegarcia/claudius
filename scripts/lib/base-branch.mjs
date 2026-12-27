/**
 * scripts/lib/base-branch.mjs — the branch the update pipelines work against.
 *
 * Both pipelines (scripts/sdk-update/, scripts/cc-parity/) cut their branches
 * from this branch's origin ref, diff and gate against it, open their PRs
 * into it and return the working tree to it when a run finishes. It is `main`
 * unless `PIPELINE_BASE_BRANCH` names another branch, e.g. a long-lived
 * feature branch the pipelines should be tried on before it merges into main.
 *
 * Read at call time, never cached at import, so a test (or a process that
 * changes its env) always sees the current value. scripts/update-pipeline.sh
 * reads the same variable from the same env file and applies the same name
 * rules in bash before it self-syncs the checkout.
 *
 * Imported by the orchestrators, check.ts, merge-gate.ts and runtime-state.mjs
 * (the pre-push hook's fallback base for a new branch).
 */

/** The base when `PIPELINE_BASE_BRANCH` is unset. */
export const DEFAULT_BASE_BRANCH = "main";

/**
 * True when `name` is a branch name this pipeline is willing to pass to git
 * and gh: only `A-Z a-z 0-9 . _ / -`, and git's structural rules on top (no
 * leading `-` that git would read as an option, no `..`, no `//`, no leading
 * or trailing `/`, no trailing `.`, no component starting with `.` or ending
 * in `.lock`, not `HEAD`). Stricter than `git check-ref-format`, on purpose.
 *
 * @param {unknown} name
 * @returns {boolean}
 */
export function isValidBranchName(name) {
  if (typeof name !== "string" || name === "") return false;
  if (!/^[A-Za-z0-9._/-]+$/.test(name)) return false;
  if (name.startsWith("-") || name.startsWith("/") || name.endsWith("/") || name.endsWith(".")) return false;
  if (name.includes("..") || name.includes("//")) return false;
  if (name === "HEAD") return false;
  return name.split("/").every((part) => !part.startsWith(".") && !part.endsWith(".lock"));
}

/**
 * The base branch: `PIPELINE_BASE_BRANCH`, or `main` when it is unset. A set
 * but empty or unsafe value throws rather than falling back, so a typo in the
 * env file can't quietly point a run at the wrong branch.
 *
 * @param {Record<string, string | undefined>} [env]
 * @returns {string}
 */
export function baseBranch(env = process.env) {
  const raw = env.PIPELINE_BASE_BRANCH;
  if (raw === undefined) return DEFAULT_BASE_BRANCH;
  if (!isValidBranchName(raw)) {
    throw new Error(
      `PIPELINE_BASE_BRANCH=${JSON.stringify(raw)} is not a branch name the update pipeline accepts ` +
        `(letters, digits and . _ / - only; no leading "-" or "/", no "..", "//", trailing "/" or ".", ` +
        `component starting with "." or ending in ".lock"). Unset it to use "${DEFAULT_BASE_BRANCH}".`,
    );
  }
  return raw;
}

/**
 * The base branch's remote-tracking ref, `origin/<base>` (`origin/main` by default).
 *
 * @param {Record<string, string | undefined>} [env]
 * @returns {string}
 */
export function baseRef(env = process.env) {
  return `origin/${baseBranch(env)}`;
}

/**
 * The name a pipeline branch gets for the current base. Unchanged on `main`.
 * On any other base it gains `-on-<base with "/" as "-">`, so a run against
 * that base can never resume, push to or reopen the branch (and PR) of a run
 * against main for the same version, or the other way round: the two share
 * the version-derived name otherwise. E.g. `sdk-update/0.3.360` becomes
 * `sdk-update/0.3.360-on-feat-rust-port-2026-11-16`.
 *
 * @param {string} name
 * @param {Record<string, string | undefined>} [env]
 * @returns {string}
 */
export function pipelineBranchName(name, env = process.env) {
  const base = baseBranch(env);
  return base === DEFAULT_BASE_BRANCH ? name : `${name}-on-${base.replace(/\//g, "-")}`;
}
