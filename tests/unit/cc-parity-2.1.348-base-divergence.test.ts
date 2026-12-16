/**
 * CC 2.1.348 parity — "Improved Remote Control and cloud sessions on desktop
 * and web: they now show how far the branch is behind its base, and when its
 * pull request has new commits to pull".
 *
 * `getBaseDivergence` (git page chips) against a real origin + clone, plus
 * the PR normalizers carrying `baseRefName` / `headRefOid` and the chip copy.
 */
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { getBaseDivergence } from "@/lib/server/git";
import { normalizeGithubPr, normalizeGitlabMr } from "@/lib/shared/pr-badge";
import { baseDivergenceLabel } from "@/lib/shared/base-divergence";

function gitEnv(): NodeJS.ProcessEnv {
  const env = { ...process.env };
  for (const k of Object.keys(env)) {
    if (k.startsWith("GIT_")) delete env[k];
  }
  return {
    ...env,
    GIT_AUTHOR_NAME: "test",
    GIT_AUTHOR_EMAIL: "test@example.com",
    GIT_COMMITTER_NAME: "test",
    GIT_COMMITTER_EMAIL: "test@example.com",
    GIT_TERMINAL_PROMPT: "0",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_CONFIG_SYSTEM: "/dev/null",
  };
}

const g = (args: string[], cwd: string) =>
  execFileSync("git", args, { cwd, encoding: "utf8", env: gitEnv(), stdio: ["ignore", "pipe", "pipe"] }).trim();

function commit(cwd: string, file: string, msg: string) {
  writeFileSync(join(cwd, file), `${msg}\n`);
  g(["add", "."], cwd);
  g(["commit", "-q", "-m", msg], cwd);
}

let tmp: string;
let upstream: string; // a working repo standing in for "someone else"
let clone: string; // the workspace
const savedEnv: Record<string, string | undefined> = {};

beforeEach(() => {
  for (const k of Object.keys(process.env)) {
    if (k.startsWith("GIT_")) {
      savedEnv[k] = process.env[k];
      delete process.env[k];
    }
  }
  process.env.GIT_CONFIG_GLOBAL = "/dev/null";
  process.env.GIT_CONFIG_SYSTEM = "/dev/null";
  tmp = mkdtempSync(join(tmpdir(), "claudius-base-divergence-"));
  const bare = join(tmp, "origin.git");
  upstream = join(tmp, "upstream");
  clone = join(tmp, "clone");
  g(["init", "-q", "--bare", "-b", "main", bare], tmp);
  g(["clone", "-q", bare, upstream], tmp);
  g(["checkout", "-q", "-b", "main"], upstream);
  commit(upstream, "a.txt", "init");
  g(["push", "-q", "origin", "main"], upstream);
  g(["clone", "-q", bare, clone], tmp);
  g(["checkout", "-q", "-b", "feature"], clone);
  commit(clone, "f.txt", "feature work");
  g(["push", "-q", "-u", "origin", "feature"], clone);
});

afterEach(() => {
  rmSync(tmp, { recursive: true, force: true });
  delete process.env.GIT_CONFIG_GLOBAL;
  delete process.env.GIT_CONFIG_SYSTEM;
  for (const [k, v] of Object.entries(savedEnv)) {
    if (v === undefined) delete process.env[k];
    else process.env[k] = v;
  }
});

describe("getBaseDivergence", () => {
  test("counts commits on origin/main (the remote default) the branch lacks, after a fetch", async () => {
    commit(upstream, "b.txt", "main 1");
    commit(upstream, "c.txt", "main 2");
    g(["push", "-q", "origin", "main"], upstream);

    // Never fetches by itself: before a fetch the base looks unchanged.
    expect(await getBaseDivergence(clone)).toMatchObject({ base: "main", baseRef: "origin/main", behind: 0, ahead: 1 });

    g(["fetch", "-q", "origin"], clone);
    expect(await getBaseDivergence(clone)).toEqual({
      base: "main",
      baseRef: "origin/main",
      behind: 2,
      ahead: 1,
      prHasNewCommits: false,
    });
  });

  test("uses the PR's base branch when there is one", async () => {
    g(["checkout", "-q", "-b", "release", "origin/main"], upstream);
    commit(upstream, "r.txt", "release fix");
    g(["push", "-q", "origin", "release"], upstream);
    g(["fetch", "-q", "origin"], clone);
    expect(await getBaseDivergence(clone, { prBase: "release" })).toMatchObject({
      base: "release",
      baseRef: "origin/release",
      behind: 1,
    });
  });

  test("an invalid PR base falls back to the remote default", async () => {
    expect(await getBaseDivergence(clone, { prBase: "--upload-pack=evil" })).toMatchObject({ base: "main" });
  });

  test("the PR head: HEAD itself or already merged in → nothing new", async () => {
    const head = g(["rev-parse", "HEAD"], clone);
    expect((await getBaseDivergence(clone, { prHeadOid: head }))?.prHasNewCommits).toBe(false);
    const parent = g(["rev-parse", "HEAD~1"], clone);
    expect((await getBaseDivergence(clone, { prHeadOid: parent }))?.prHasNewCommits).toBe(false);
  });

  test("the PR head has commits this clone lacks (not fetched yet) → new commits to pull", async () => {
    // Someone else pushes to the PR branch.
    g(["fetch", "-q", "origin", "feature"], upstream);
    g(["checkout", "-q", "-b", "feature", "origin/feature"], upstream);
    commit(upstream, "g.txt", "review fix");
    g(["push", "-q", "origin", "feature"], upstream);
    const prHead = g(["rev-parse", "HEAD"], upstream);

    expect((await getBaseDivergence(clone, { prHeadOid: prHead }))?.prHasNewCommits).toBe(true);
    // Still new after a fetch (fetched, not yet pulled)…
    g(["fetch", "-q", "origin"], clone);
    expect((await getBaseDivergence(clone, { prHeadOid: prHead }))?.prHasNewCommits).toBe(true);
    // …and gone once pulled.
    g(["merge", "-q", "--ff-only", "origin/feature"], clone);
    expect((await getBaseDivergence(clone, { prHeadOid: prHead }))?.prHasNewCommits).toBe(false);
  });

  test("a non-SHA PR head is ignored", async () => {
    expect((await getBaseDivergence(clone, { prHeadOid: "HEAD~1" }))?.prHasNewCommits).toBe(false);
  });

  test("on the base branch itself there's nothing to be behind", async () => {
    g(["checkout", "-q", "main"], clone);
    expect(await getBaseDivergence(clone)).toMatchObject({ base: "main", behind: 0, ahead: 0 });
  });

  test("a detached HEAD or a non-repo returns null", async () => {
    g(["checkout", "-q", "--detach"], clone);
    expect(await getBaseDivergence(clone)).toBeNull();
    expect(await getBaseDivergence(tmp)).toBeNull();
  });
});

describe("PR normalizers carry the base and head", () => {
  test("GitHub baseRefName / headRefOid", () => {
    const b = normalizeGithubPr({ number: 7, state: "OPEN", baseRefName: "main", headRefOid: "a".repeat(40) });
    expect(b).toMatchObject({ baseRefName: "main", headRefOid: "a".repeat(40) });
    expect(normalizeGithubPr({ number: 7, state: "OPEN" })).not.toHaveProperty("baseRefName");
  });

  test("GitLab target_branch / sha", () => {
    const b = normalizeGitlabMr({ iid: 3, state: "opened", target_branch: "develop", sha: "b".repeat(40) });
    expect(b).toMatchObject({ baseRefName: "develop", headRefOid: "b".repeat(40) });
  });
});

describe("baseDivergenceLabel", () => {
  test("chip text and tooltip", () => {
    const l = baseDivergenceLabel({ base: "main", baseRef: "origin/main", behind: 3, ahead: 1, prHasNewCommits: false });
    expect(l.text).toBe("↓3 behind main");
    expect(l.title).toBe(
      "This branch is 3 commits behind origin/main, as of the last fetch. It has 1 commit the base doesn't. Merge or rebase onto main to catch up.",
    );
  });
});
