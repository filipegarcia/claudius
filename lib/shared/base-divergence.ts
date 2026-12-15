/**
 * CC 2.1.348 parity — how far the current branch is behind its base, and
 * whether its open PR has commits to pull. Computed server-side by
 * `getBaseDivergence` (`lib/server/git.ts`); this is the browser-safe shape
 * and the git page's chip wording.
 */
export type BaseDivergence = {
  /** Base branch name, e.g. "main". */
  base: string;
  /** The ref the counts were taken against, e.g. "origin/main". */
  baseRef: string;
  /** Commits on the base that this branch doesn't have. */
  behind: number;
  /** Commits on this branch that the base doesn't have. */
  ahead: number;
  /** The PR's head has commits this branch doesn't. */
  prHasNewCommits: boolean;
};

const commits = (n: number) => `${n} commit${n === 1 ? "" : "s"}`;

/** Chip text ("↓3 behind main") and its tooltip. */
export function baseDivergenceLabel(d: BaseDivergence): { text: string; title: string } {
  const ahead = d.ahead > 0 ? ` It has ${commits(d.ahead)} the base doesn't.` : "";
  return {
    text: `↓${d.behind} behind ${d.base}`,
    title: `This branch is ${commits(d.behind)} behind ${d.baseRef}, as of the last fetch.${ahead} Merge or rebase onto ${d.base} to catch up.`,
  };
}
