import { promises as fs } from "node:fs";
import { execFile } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";
import { createForkWorktree, forkWorktreeCwd, inheritForkWorktree } from "@/lib/server/fork-worktrees";

const execFileP = promisify(execFile);

async function makeRepo(): Promise<string> {
  const dir = await fs.mkdtemp(join(tmpdir(), "claudius-rewind-repo-"));
  await execFileP("git", ["-C", dir, "init", "-q"]);
  await execFileP("git", ["-C", dir, "config", "user.email", "t@t.co"]);
  await execFileP("git", ["-C", dir, "config", "user.name", "T"]);
  await fs.writeFile(join(dir, "README.md"), "hi\n");
  await execFileP("git", ["-C", dir, "add", "-A"]);
  await execFileP("git", ["-C", dir, "commit", "-q", "-m", "init"]);
  return dir;
}

/**
 * CC 2.1.341 parity — "Fixed Claude working outside its worktree after you
 * rewind or edit a message". A rewind forks the session; the fork now
 * inherits the source's `/fork` worktree instead of resuming on the main
 * checkout its transcript starts in.
 */
describe("inheritForkWorktree", () => {
  let home: TmpHome;
  const repos: string[] = [];

  beforeEach(() => {
    home = makeTempHome();
  });
  afterEach(async () => {
    home.restore();
    for (const r of repos.splice(0)) await fs.rm(r, { recursive: true, force: true });
  });

  test("a rewound copy of a worktree fork resumes in the same worktree", async () => {
    const repo = await makeRepo();
    repos.push(repo);
    const source = "abcdabcd-0000-0000-0000-000000000001";
    const rewound = "abcdabcd-0000-0000-0000-000000000002";
    const created = await createForkWorktree(repo, source);
    expect(created.ok).toBe(true);
    const wt = created.ok ? created.worktree.path : "";

    expect(await forkWorktreeCwd(rewound)).toBeNull();
    expect(await inheritForkWorktree(source, rewound)).toBe(wt);
    const got = await forkWorktreeCwd(rewound);
    expect(got?.cwd).toBe(wt);
    // The source keeps its own record.
    expect((await forkWorktreeCwd(source))?.cwd).toBe(wt);
  });

  test("a source with no worktree gives the fork none", async () => {
    expect(await inheritForkWorktree("no-such-source", "new-fork")).toBeNull();
    expect(await forkWorktreeCwd("new-fork")).toBeNull();
  });
});
