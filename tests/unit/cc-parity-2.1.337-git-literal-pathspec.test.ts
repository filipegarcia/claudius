/**
 * CC 2.1.337 parity — "Fixed the diff of an edit … showing another file's
 * changes when the file name holds brackets or a star".
 *
 * Git reads a plain pathspec as a glob, so `a[1].txt` also matched `a1.txt`
 * and `b*.txt` also matched `bb.txt`. On the Git page and the `/diff` overlay
 * that showed another file's hunks; on stage/unstage/discard/delete it acted
 * on the other file too — discard's `clean -fd` permanently deleted an
 * untracked neighbour. Every path-scoped call now passes `:(literal)<path>`.
 *
 * A real repo is the only faithful check: the bug is in git's pathspec
 * matching, not in our code.
 */
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { getDiff, getDiffForCommit, literalPathspec, stagePaths } from "@/lib/server/git";

function gitEnv(): NodeJS.ProcessEnv {
  // Strip GIT_* (a pre-commit hook exports GIT_INDEX_FILE for the outer repo)
  // and pin config so a developer's global settings can't leak in.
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

function gitSync(args: string[], cwd: string): string {
  return execFileSync("git", args, { cwd, encoding: "utf8", env: gitEnv() }).trim();
}

let repo: string;
const read = (p: string) => readFileSync(join(repo, p), "utf8");
const write = (p: string, s: string) => writeFileSync(join(repo, p), s);

beforeEach(() => {
  repo = mkdtempSync(join(tmpdir(), "claudius-literal-pathspec-"));
  gitSync(["init", "-q", "-b", "main"], repo);
  write("a[1].txt", "bracket base\n");
  write("a1.txt", "plain base\n");
  write("b*.txt", "star base\n");
  write("bb.txt", "bb base\n");
  gitSync(["add", "."], repo);
  gitSync(["commit", "-qm", "base"], repo);
});

afterEach(() => {
  rmSync(repo, { recursive: true, force: true });
});

describe("literalPathspec", () => {
  test("prefixes the literal magic", () => {
    expect(literalPathspec("a[1].txt")).toBe(":(literal)a[1].txt");
  });
});

describe("diffs scope to the one named file", () => {
  test("worktree diff of a[1].txt leaves a1.txt out", async () => {
    write("a[1].txt", "bracket base\nbracket edit\n");
    write("a1.txt", "plain base\nplain edit\n");
    const r = await getDiff(repo, "a[1].txt", "worktree");
    if ("code" in r) throw new Error(r.message);
    expect(r.diff).toContain("bracket edit");
    expect(r.diff).not.toContain("plain edit");
    expect(r.diff).not.toContain("a1.txt");
  });

  test("staged diff of b*.txt leaves bb.txt out", async () => {
    write("b*.txt", "star base\nstar edit\n");
    write("bb.txt", "bb base\nbb edit\n");
    gitSync(["add", "."], repo);
    const r = await getDiff(repo, "b*.txt", "staged");
    if ("code" in r) throw new Error(r.message);
    expect(r.diff).toContain("star edit");
    expect(r.diff).not.toContain("bb edit");
  });

  test("the commit-message diff covers only the selected files", async () => {
    write("a[1].txt", "bracket base\nbracket edit\n");
    write("a1.txt", "plain base\nplain edit\n");
    const r = await getDiffForCommit(repo, ["a[1].txt"]);
    if ("code" in r) throw new Error(r.message);
    expect(r.diff).toContain("bracket edit");
    expect(r.diff).not.toContain("plain edit");
  });
});

describe("stage / unstage / discard / remove touch only the named file", () => {
  test("stage and unstage", async () => {
    write("a[1].txt", "bracket edit\n");
    write("a1.txt", "plain edit\n");
    expect(await stagePaths(repo, ["a[1].txt"], "stage")).toEqual({ ok: true });
    expect(gitSync(["diff", "--cached", "--name-only"], repo)).toBe("a[1].txt");

    gitSync(["add", "a1.txt"], repo);
    expect(await stagePaths(repo, ["a[1].txt"], "unstage")).toEqual({ ok: true });
    expect(gitSync(["diff", "--cached", "--name-only"], repo)).toBe("a1.txt");
  });

  test("discard reverts a[1].txt without reverting a1.txt or deleting an untracked a2.txt", async () => {
    write("a[1].txt", "bracket edit\n");
    write("a1.txt", "plain edit\n");
    write("a2.txt", "untracked neighbour\n");
    expect(await stagePaths(repo, ["a[1].txt"], "discard")).toEqual({ ok: true });
    expect(read("a[1].txt")).toBe("bracket base\n");
    expect(read("a1.txt")).toBe("plain edit\n");
    expect(existsSync(join(repo, "a2.txt"))).toBe(true);
  });

  test("discarding an untracked c[1].txt keeps an untracked c1.txt", async () => {
    write("c[1].txt", "new bracket\n");
    write("c1.txt", "new plain\n");
    expect(await stagePaths(repo, ["c[1].txt"], "discard")).toEqual({ ok: true });
    expect(existsSync(join(repo, "c[1].txt"))).toBe(false);
    expect(existsSync(join(repo, "c1.txt"))).toBe(true);
  });

  test("remove deletes b*.txt and keeps bb.txt with its edit", async () => {
    // stagePaths only acts on paths `git status` lists, so both are modified.
    write("b*.txt", "star edit\n");
    write("bb.txt", "bb edit\n");
    expect(await stagePaths(repo, ["b*.txt"], "remove")).toEqual({ ok: true });
    expect(existsSync(join(repo, "b*.txt"))).toBe(false);
    expect(read("bb.txt")).toBe("bb edit\n");
  });

  test("plain names and nested paths still work", async () => {
    mkdirSync(join(repo, "dir"));
    write("dir/x.txt", "x\n");
    write("a1.txt", "plain edit\n");
    expect(await stagePaths(repo, ["dir/x.txt", "a1.txt"], "stage")).toEqual({ ok: true });
    expect(gitSync(["diff", "--cached", "--name-only"], repo).split("\n").sort()).toEqual([
      "a1.txt",
      "dir/x.txt",
    ]);
  });
});

describe("an inherited GIT_LITERAL_PATHSPECS doesn't break the literal prefix", () => {
  test("the diff still finds a[1].txt", async () => {
    const prev = process.env.GIT_LITERAL_PATHSPECS;
    process.env.GIT_LITERAL_PATHSPECS = "1";
    try {
      write("a[1].txt", "bracket base\nbracket edit\n");
      const r = await getDiff(repo, "a[1].txt", "worktree");
      if ("code" in r) throw new Error(r.message);
      expect(r.diff).toContain("bracket edit");
    } finally {
      if (prev === undefined) delete process.env.GIT_LITERAL_PATHSPECS;
      else process.env.GIT_LITERAL_PATHSPECS = prev;
    }
  });
});
