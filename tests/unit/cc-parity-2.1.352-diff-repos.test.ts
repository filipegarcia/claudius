import { execFileSync } from "node:child_process";
import { mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import * as git from "@/lib/server/git";
import { createWorkspace, type Workspace } from "@/lib/server/workspaces-store";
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

// Wrap the real `getRepoRoot` in a spy so the per-id tests can count how
// many `git rev-parse` calls a `?repo=` lookup costs.
vi.mock("@/lib/server/git", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/server/git")>();
  return { ...actual, getRepoRoot: vi.fn(actual.getRepoRoot) };
});
const getRepoRootSpy = vi.mocked(git.getRepoRoot);

/** Every listed id must resolve, on its own, to the same toplevel. */
async function expectListAndPerIdAgree(ws: Workspace): Promise<void> {
  const repos = await listWorkspaceRepos(ws);
  for (const r of repos) {
    expect((await resolveWorkspaceRepo(ws.id, r.id))?.repo?.absPath, r.id).toBe(r.absPath);
  }
}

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

/**
 * Review fix: `git/status` / `git/diff` with `?repo=` used to rebuild the
 * whole list (a rev-parse per root, the child scan, a rev-parse per nested
 * repo) on every call — twice per `/diff` refresh. A selector now resolves on
 * its own, running only the git calls that id needs, and must agree with the
 * list for every id the list hands out.
 */
describe("resolveWorkspaceRepo — per-id resolution", () => {
  let home: TmpHome;

  beforeEach(() => {
    home = makeTempHome();
    getRepoRootSpy.mockClear();
  });
  afterEach(() => {
    home.restore();
  });

  test("`primary` and `root:<n>` cost one rev-parse each, and match the list", async () => {
    const proj = join(home.home, "proj");
    gitInit(proj);
    const plain = join(home.home, "plain");
    mkdirSync(plain, { recursive: true });
    const a = join(home.home, "lib-a");
    gitInit(a);
    const b = join(home.home, "lib-b");
    gitInit(b);

    const ws = await createWorkspace({
      name: "Proj",
      rootPath: proj,
      // A non-repo root between repo roots keeps its index slot.
      defaults: { additionalDirectories: [a, plain, b] },
    });
    const repos = await listWorkspaceRepos(ws);
    expect(repos.map((r) => r.id)).toEqual(["primary", "root:0", "root:2"]);
    await expectListAndPerIdAgree(ws);

    getRepoRootSpy.mockClear();
    expect((await resolveWorkspaceRepo(ws.id, "primary"))?.repo?.absPath).toBe(realpathSync(proj));
    expect(getRepoRootSpy).toHaveBeenCalledTimes(1);

    getRepoRootSpy.mockClear();
    const r2 = await resolveWorkspaceRepo(ws.id, "root:2");
    expect(r2?.repo).toMatchObject({ id: "root:2", source: "workspace", absPath: realpathSync(b) });
    expect(getRepoRootSpy).toHaveBeenCalledTimes(1);
    expect(getRepoRootSpy).toHaveBeenCalledWith(b);

    // The non-repo root, a missing index, and nested ids (the primary IS a
    // repo, so the list never hands those out) are all unknown.
    expect(await resolveWorkspaceRepo(ws.id, "root:1")).toBeNull();
    expect(await resolveWorkspaceRepo(ws.id, "root:9")).toBeNull();
    expect(await resolveWorkspaceRepo(ws.id, "nested:0")).toBeNull();
  });

  test("`nested:<n>` rev-parses only up to the n-th repo, skipping a broken .git", async () => {
    const parent = join(home.home, "projects");
    gitInit(join(parent, "a-api"));
    // A `.git` file that points nowhere: probed, but rev-parse rejects it, so
    // it must not take an index in either the list or the per-id lookup.
    mkdirSync(join(parent, "b-broken"), { recursive: true });
    writeFileSync(join(parent, "b-broken", ".git"), "gitdir: /nonexistent\n");
    gitInit(join(parent, "c-web"));
    gitInit(join(parent, "d-docs"));

    const ws = await createWorkspace({ name: "Multi", rootPath: parent });
    const repos = await listWorkspaceRepos(ws);
    expect(repos.map((r) => [r.id, r.label])).toEqual([
      ["nested:0", "a-api"],
      ["nested:1", "c-web"],
      ["nested:2", "d-docs"],
    ]);
    await expectListAndPerIdAgree(ws);

    getRepoRootSpy.mockClear();
    expect((await resolveWorkspaceRepo(ws.id, "nested:1"))?.repo?.absPath).toBe(
      realpathSync(join(parent, "c-web")),
    );
    // The workspace folder, a-api, b-broken, c-web — d-docs is never touched.
    expect(getRepoRootSpy).toHaveBeenCalledTimes(4);

    // `primary` isn't a repo here; out-of-range and non-canonical ids miss.
    expect(await resolveWorkspaceRepo(ws.id, "primary")).toBeNull();
    expect(await resolveWorkspaceRepo(ws.id, "nested:3")).toBeNull();
    for (const bad of ["nested:01", "nested:1e0", "nested:-1", "nested:", "root:", "extra:0", "../a-api"]) {
      expect(await resolveWorkspaceRepo(ws.id, bad), bad).toBeNull();
    }
  });
});
