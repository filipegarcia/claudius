import { execFileSync } from "node:child_process";
import { mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { createWorkspace } from "@/lib/server/workspaces-store";
import {
  listWorkspaceRepos,
  resolveWorkspaceRepo,
  toPublicRepo,
} from "@/lib/server/workspace-roots";
import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.352 — "Added tabs to /diff for your session's repositories, such as
 * one added with /add-dir, and /diff support for sessions started in a folder
 * that holds several repositories".
 *
 * `listWorkspaceRepos` is the server-side list behind `GET git/repos` and the
 * `?repo=` lookup on `git/status` / `git/diff`. Paths are compared through
 * `realpathSync` because git reports the realpath of its toplevel (on macOS
 * the tmpdir `/var/…` is really `/private/var/…`).
 */

function gitInit(dir: string): void {
  mkdirSync(dir, { recursive: true });
  execFileSync("git", ["init", "-q"], { cwd: dir });
}

describe("listWorkspaceRepos", () => {
  let home: TmpHome;

  beforeEach(() => {
    home = makeTempHome();
  });
  afterEach(() => {
    home.restore();
  });

  test("a parent folder holding several repos lists each as nested:<n>", async () => {
    const parent = join(home.home, "projects");
    gitInit(join(parent, "api"));
    gitInit(join(parent, "web"));
    // Not repos / not scanned: a plain dir, a dot-dir with a .git, a file.
    mkdirSync(join(parent, "notes"), { recursive: true });
    gitInit(join(parent, ".hidden"));
    writeFileSync(join(parent, "README.md"), "hi");

    const ws = await createWorkspace({ name: "Multi", rootPath: parent });
    const repos = await listWorkspaceRepos(ws);
    expect(repos.map((r) => r.id)).toEqual(["nested:0", "nested:1"]);
    expect(repos.map((r) => r.label)).toEqual(["api", "web"]);
    expect(repos.map((r) => r.source)).toEqual(["nested", "nested"]);
    expect(repos[0].absPath).toBe(realpathSync(join(parent, "api")));
    expect(repos[1].absPath).toBe(realpathSync(join(parent, "web")));

    // The public shape never carries the path.
    expect(toPublicRepo(repos[0])).toEqual({ id: "nested:0", label: "api", source: "nested" });

    // Resolver: no selector → first repo; known id → that repo; unknown → null.
    expect((await resolveWorkspaceRepo(ws.id, null))?.repo?.id).toBe("nested:0");
    expect((await resolveWorkspaceRepo(ws.id, "nested:1"))?.repo?.absPath).toBe(
      realpathSync(join(parent, "web")),
    );
    expect(await resolveWorkspaceRepo(ws.id, "nested:9")).toBeNull();
    expect(await resolveWorkspaceRepo(ws.id, "../../etc")).toBeNull();
  });

  test("a primary that is a repo lists just `primary` (children aren't scanned)", async () => {
    const proj = join(home.home, "proj");
    gitInit(proj);
    // A vendored clone inside the primary repo isn't a separate tab.
    gitInit(join(proj, "vendor-lib"));

    const ws = await createWorkspace({ name: "Proj", rootPath: proj });
    const repos = await listWorkspaceRepos(ws);
    expect(repos).toEqual([
      { id: "primary", label: "proj", source: "primary", absPath: realpathSync(proj) },
    ]);
    expect((await resolveWorkspaceRepo(ws.id, undefined))?.repo?.id).toBe("primary");
  });

  test("an add-dir that is its own repo becomes root:<n>; one inside the primary repo is deduped", async () => {
    const proj = join(home.home, "proj");
    gitInit(proj);
    const inside = join(proj, "packages", "core");
    mkdirSync(inside, { recursive: true });
    const other = join(home.home, "shared-lib");
    gitInit(other);
    const plain = join(home.home, "not-a-repo");
    mkdirSync(plain, { recursive: true });

    const ws = await createWorkspace({
      name: "Proj",
      rootPath: proj,
      defaults: { additionalDirectories: [inside, plain, other] },
    });
    const repos = await listWorkspaceRepos(ws);
    // extra:0 (inside primary) folds into primary, extra:1 isn't a repo,
    // extra:2 keeps its index as root:2.
    expect(repos.map((r) => r.id)).toEqual(["primary", "root:2"]);
    expect(repos[1]).toMatchObject({ label: "shared-lib", source: "workspace" });
    expect(repos[1].absPath).toBe(realpathSync(other));
  });

  test("a folder with no repos at all yields an empty list", async () => {
    const empty = join(home.home, "empty");
    mkdirSync(join(empty, "a"), { recursive: true });
    const ws = await createWorkspace({ name: "Empty", rootPath: empty });
    expect(await listWorkspaceRepos(ws)).toEqual([]);
    expect((await resolveWorkspaceRepo(ws.id, null))?.repo).toBeNull();
    expect(await resolveWorkspaceRepo(ws.id, "primary")).toBeNull();
  });
});
