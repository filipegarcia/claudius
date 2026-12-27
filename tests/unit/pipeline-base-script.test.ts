import { afterEach, describe, expect, test } from "vitest";
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

/**
 * scripts/pipeline-base.sh (`make pipeline-on-port` / `pipeline-on-main`):
 * switches the update host's checkout and env file to another base branch
 * and back, in throwaway repos with a bare origin. bun install and the
 * checks are off (PIPELINE_BASE_NO_INSTALL / _NO_CHECKS).
 */

const SCRIPT = resolve(__dirname, "../../scripts/pipeline-base.sh");
const TAG = "# added by scripts/pipeline-base.sh";
const tmps: string[] = [];

const gitEnv = {
  GIT_AUTHOR_NAME: "t",
  GIT_AUTHOR_EMAIL: "t@example.com",
  GIT_COMMITTER_NAME: "t",
  GIT_COMMITTER_EMAIL: "t@example.com",
  GIT_CONFIG_NOSYSTEM: "1",
};

function git(cwd: string, ...args: string[]): string {
  return execFileSync("git", ["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", ...args], {
    cwd,
    env: { ...process.env, ...gitEnv },
    encoding: "utf8",
  }).trim();
}

const pkg = (sdk: string) => JSON.stringify({ dependencies: { "@anthropic-ai/claude-agent-sdk": sdk } }, null, 2) + "\n";

/** origin with `main` and `feat/x`; a clone on main with an env file and a state.json. */
function world(opts: { singleBranch?: boolean; branchSdk?: string } = {}): string {
  const tmp = mkdtempSync(join(tmpdir(), "pipeline-base-"));
  tmps.push(tmp);
  const origin = join(tmp, "origin.git");
  const seed = join(tmp, "seed");
  git(tmp, "init", "-q", "--bare", "-b", "main", origin);
  git(tmp, "init", "-q", "-b", "main", seed);
  writeFileSync(join(seed, "package.json"), pkg("^0.3.358"));
  writeFileSync(join(seed, ".gitignore"), ".claudius/\n");
  git(seed, "add", ".");
  git(seed, "commit", "-q", "-m", "main");
  git(seed, "remote", "add", "origin", origin);
  git(seed, "push", "-q", "origin", "main");
  git(seed, "checkout", "-q", "-b", "feat/x");
  writeFileSync(join(seed, "port.txt"), "port\n");
  if (opts.branchSdk) writeFileSync(join(seed, "package.json"), pkg(opts.branchSdk));
  git(seed, "add", ".");
  git(seed, "commit", "-q", "-m", "port");
  git(seed, "push", "-q", "origin", "feat/x");
  const clone = join(tmp, "clone");
  git(tmp, "clone", "-q", ...(opts.singleBranch ? ["--single-branch", "-b", "main"] : []), origin, clone);
  mkdirSync(join(clone, ".claudius", "sdk-updater"), { recursive: true });
  writeFileSync(join(clone, ".claudius", "sdk-updater", "env"), "SDK_UPDATE_ROOM_SLUG=room\n");
  writeFileSync(join(clone, ".claudius", "sdk-updater", "state.json"), '{"v":1}\n');
  return clone;
}

function run(clone: string, args: string[], extra: Record<string, string> = {}) {
  const env: NodeJS.ProcessEnv = {
    ...process.env,
    ...gitEnv,
    PIPELINE_BASE_ROOT: clone,
    PIPELINE_BASE_NO_INSTALL: "1",
    PIPELINE_BASE_NO_CHECKS: "1",
    PIPELINE_BASE_TOOLCHAIN: "present",
    ...extra,
  };
  for (const k of ["PIPELINE_BASE_BRANCH", "AUTO_MERGE", "RESTORE_STATE"]) if (!(k in extra)) delete env[k];
  const r = spawnSync("bash", [SCRIPT, ...args], { env, encoding: "utf8" });
  return { status: r.status, out: r.stdout, err: r.stderr };
}

const envFile = (clone: string) => readFileSync(join(clone, ".claudius", "sdk-updater", "env"), "utf8");
const branch = (clone: string) => git(clone, "rev-parse", "--abbrev-ref", "HEAD");

afterEach(() => {
  for (const t of tmps.splice(0)) rmSync(t, { recursive: true, force: true });
});

describe("scripts/pipeline-base.sh", () => {
  test("use checks the branch out, writes tagged env lines and backs state up once", () => {
    const clone = world();
    const r = run(clone, ["use", "feat/x"]);
    expect(r.status, r.err).toBe(0);
    expect(branch(clone)).toBe("feat/x");
    expect(git(clone, "rev-parse", "HEAD")).toBe(git(clone, "rev-parse", "origin/feat/x"));
    expect(envFile(clone)).toBe(
      `SDK_UPDATE_ROOM_SLUG=room\nPIPELINE_BASE_BRANCH=feat/x ${TAG}\nUPDATE_AUTO_MERGE=review ${TAG}\n`,
    );
    const state = join(clone, ".claudius", "sdk-updater", "state.json");
    expect(readFileSync(`${state}.main-backup`, "utf8")).toBe('{"v":1}\n');

    // Again, after a run changed state: no duplicate lines, main's backup kept.
    writeFileSync(state, '{"v":2}\n');
    expect(run(clone, ["use", "feat/x"]).status).toBe(0);
    expect(envFile(clone)).toBe(
      `SDK_UPDATE_ROOM_SLUG=room\nPIPELINE_BASE_BRANCH=feat/x ${TAG}\nUPDATE_AUTO_MERGE=review ${TAG}\n`,
    );
    expect(readFileSync(`${state}.main-backup`, "utf8")).toBe('{"v":1}\n');
  });

  test("keeps the user's own UPDATE_AUTO_MERGE and replaces an untagged base line", () => {
    const clone = world();
    writeFileSync(join(clone, ".claudius", "sdk-updater", "env"), "UPDATE_AUTO_MERGE=1\nPIPELINE_BASE_BRANCH=old\n");
    expect(run(clone, ["use", "feat/x"]).status).toBe(0);
    expect(envFile(clone)).toBe(`UPDATE_AUTO_MERGE=1\nPIPELINE_BASE_BRANCH=feat/x ${TAG}\n`);
  });

  test("AUTO_MERGE=1 adds no review line; a missing toolchain skips the rust gate; cc-parity's env follows", () => {
    const clone = world();
    mkdirSync(join(clone, ".claudius", "cc-parity"), { recursive: true });
    writeFileSync(join(clone, ".claudius", "cc-parity", "env"), "X=1\n");
    const r = run(clone, ["use", "feat/x"], { AUTO_MERGE: "1", PIPELINE_BASE_TOOLCHAIN: "missing" });
    expect(r.status, r.err).toBe(0);
    expect(r.err).toContain("cargo or node 22 is missing");
    expect(envFile(clone)).toBe(
      `SDK_UPDATE_ROOM_SLUG=room\nPIPELINE_BASE_BRANCH=feat/x ${TAG}\n` +
        `SDK_UPDATE_SKIP_GATES=rust ${TAG}\nCC_PARITY_SKIP_GATES=rust ${TAG}\n`,
    );
    expect(readFileSync(join(clone, ".claudius", "cc-parity", "env"), "utf8")).toBe(`X=1\nPIPELINE_BASE_BRANCH=feat/x ${TAG}\n`);
  });

  test("refuses while a run holds the lock, with tracked changes, and for bad names", () => {
    const clone = world();
    mkdirSync(join(clone, ".claudius", "run.lock.d"), { recursive: true });
    writeFileSync(join(clone, ".claudius", "run.lock.d", "holder.pid"), String(process.pid));
    let r = run(clone, ["use", "feat/x"]);
    expect(r.status).toBe(1);
    expect(r.err).toContain("a pipeline run is live");
    expect(branch(clone)).toBe("main");
    rmSync(join(clone, ".claudius", "run.lock.d"), { recursive: true });

    writeFileSync(join(clone, "package.json"), pkg("^9"));
    r = run(clone, ["use", "feat/x"]);
    expect(r.status).toBe(1);
    expect(r.err).toContain("uncommitted changes");
    git(clone, "checkout", "--", "package.json");

    for (const bad of ["../x", "-x", "a..b", "main"]) {
      expect(run(clone, ["use", bad]).status, bad).toBe(1);
    }
    expect(envFile(clone)).toBe("SDK_UPDATE_ROOM_SLUG=room\n");
  });

  test("a --single-branch clone gets the branch added to its fetch list", () => {
    const clone = world({ singleBranch: true });
    const r = run(clone, ["use", "feat/x"]);
    expect(r.status, r.err).toBe(0);
    expect(r.out).toContain("--single-branch");
    expect(branch(clone)).toBe("feat/x");
    expect(git(clone, "config", "--get-all", "remote.origin.fetch")).toContain("refs/heads/feat/x:refs/remotes/origin/feat/x");
  });

  test("…even when origin/<branch> was already fetched by an explicit refspec", () => {
    // The update host's first try: `git fetch origin B:refs/remotes/origin/B`
    // creates the ref, but `git checkout B` then can't track it, and a plain
    // `git fetch origin B` never moves it again.
    const clone = world({ singleBranch: true });
    git(clone, "fetch", "-q", "origin", "feat/x:refs/remotes/origin/feat/x");
    const r = run(clone, ["use", "feat/x"]);
    expect(r.status, r.err).toBe(0);
    expect(branch(clone)).toBe("feat/x");
    expect(git(clone, "rev-parse", "--abbrev-ref", "feat/x@{upstream}")).toBe("origin/feat/x");
    expect(git(clone, "config", "--get-all", "remote.origin.fetch")).toContain("refs/heads/feat/x:refs/remotes/origin/feat/x");
  });

  test("a full clone's fetch list is left alone", () => {
    const clone = world();
    expect(run(clone, ["use", "feat/x"]).status).toBe(0);
    expect(git(clone, "config", "--get-all", "remote.origin.fetch")).toBe("+refs/heads/*:refs/remotes/origin/*");
  });

  test("warns when the branch's SDK range differs from main's", () => {
    const clone = world({ branchSdk: "^0.3.352" });
    const r = run(clone, ["use", "feat/x"]);
    expect(r.status).toBe(0);
    expect(r.err).toContain("merge main into feat/x first");
  });

  test("main undoes it, keeping state unless RESTORE_STATE=1", () => {
    const clone = world();
    mkdirSync(join(clone, ".claudius", "cc-parity"), { recursive: true });
    writeFileSync(join(clone, ".claudius", "cc-parity", "env"), "X=1\n");
    const state = join(clone, ".claudius", "sdk-updater", "state.json");
    expect(run(clone, ["use", "feat/x"]).status).toBe(0);
    writeFileSync(state, '{"v":2}\n');

    let r = run(clone, ["main"]);
    expect(r.status, r.err).toBe(0);
    expect(branch(clone)).toBe("main");
    expect(envFile(clone)).toBe("SDK_UPDATE_ROOM_SLUG=room\n");
    expect(readFileSync(join(clone, ".claudius", "cc-parity", "env"), "utf8")).toBe("X=1\n");
    expect(readFileSync(state, "utf8")).toBe('{"v":2}\n');
    expect(existsSync(`${state}.main-backup`)).toBe(true);

    expect(run(clone, ["use", "feat/x"]).status).toBe(0);
    r = run(clone, ["main"], { RESTORE_STATE: "1" });
    expect(r.status, r.err).toBe(0);
    expect(readFileSync(state, "utf8")).toBe('{"v":1}\n');
    expect(existsSync(`${state}.main-backup`)).toBe(false);
  });

  test("status names the checkout and the base", () => {
    const clone = world();
    expect(run(clone, ["use", "feat/x"]).status).toBe(0);
    const r = run(clone, ["status"]);
    expect(r.status).toBe(0);
    expect(r.out).toContain("checkout: feat/x");
    expect(r.out).toContain("PIPELINE_BASE_BRANCH=feat/x");
    expect(r.out).toContain("also: UPDATE_AUTO_MERGE=review");
  });
});
