import { execFile } from "node:child_process";
import { promises as fs, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.335 parity — "Fixed `~/.claude.json` being replaced with default
 * settings at startup when the drive returned an I/O error or timed out".
 *
 * Claudius never writes `~/.claude.json`, but two of its own stores had the
 * same bug: a read that failed for ANY reason came back as defaults, and the
 * next write persisted them over the real file.
 *   - `lib/server/updater/settings.ts` — `{ mode: "disabled" }` became the
 *     default `cc-merge`, so the boot check would auto-apply updates.
 *   - `lib/server/fork-worktrees.ts` — the fork → worktree index was wiped.
 */

const execFileP = promisify(execFile);

function ioError(code = "EIO"): NodeJS.ErrnoException {
  return Object.assign(new Error(`${code}: i/o error, read`), { code });
}

/** Make `fs.promises.readFile` fail with EIO for `target` only; everything else calls through. */
function failReadsOf(target: string, times = Infinity) {
  const orig = fs.readFile.bind(fs);
  let left = times;
  return vi.spyOn(fs, "readFile").mockImplementation(((p: unknown, ...rest: unknown[]) => {
    if (p === target && left > 0) {
      left--;
      return Promise.reject(ioError());
    }
    return (orig as (...a: unknown[]) => Promise<unknown>)(p, ...rest);
  }) as typeof fs.readFile);
}

describe("updater settings — an I/O error never resets the file to defaults", () => {
  let home: TmpHome;
  let mod: typeof import("@/lib/server/updater/settings");
  let file: string;
  const USER_FILE = {
    mode: "disabled",
    remote: "upstream",
    branch: "stable",
    intervalHours: 6,
    state: { lastCheckAt: 123, status: { kind: "idle" } },
  };

  beforeEach(async () => {
    home = makeTempHome();
    vi.resetModules();
    mod = await import("@/lib/server/updater/settings");
    file = mod.updaterSettingsPath();
    // Guard: never touch the developer's real updater.json.
    expect(file.startsWith(home.home)).toBe(true);
  });
  afterEach(() => {
    vi.restoreAllMocks();
    home.restore();
  });

  async function seed(text = JSON.stringify(USER_FILE, null, 2) + "\n"): Promise<string> {
    await fs.mkdir(join(home.home, ".claude", ".claudius"), { recursive: true });
    await fs.writeFile(file, text, "utf8");
    return text;
  }

  test("a missing file still yields the defaults (and a patch creates it)", async () => {
    expect(await mod.getUpdaterSettings()).toEqual({
      mode: "cc-merge",
      remote: "origin",
      branch: "main",
      intervalHours: 24,
    });
    await mod.patchUpdaterState({ lastCheckAt: 5 });
    expect(JSON.parse(readFileSync(file, "utf8")).state.lastCheckAt).toBe(5);
  });

  test("EIO on read throws instead of returning defaults", async () => {
    await seed();
    failReadsOf(file, 1);
    await expect(mod.getUpdaterSettings()).rejects.toMatchObject({ code: "EIO" });
    // Next read (drive recovered) sees the user's real settings.
    expect((await mod.getUpdaterSettings()).mode).toBe("disabled");
  });

  test("patchUpdaterState / patchUpdaterSettings after an EIO leave the file untouched", async () => {
    const before = await seed();
    failReadsOf(file);
    await expect(mod.patchUpdaterState({ lastCheckAt: Date.now() })).rejects.toMatchObject({ code: "EIO" });
    await expect(mod.setUpdaterStatus({ kind: "checking", startedAt: 1 })).rejects.toMatchObject({ code: "EIO" });
    await expect(mod.patchUpdaterSettings({ intervalHours: 12 })).rejects.toMatchObject({ code: "EIO" });
    vi.restoreAllMocks();
    expect(readFileSync(file, "utf8")).toBe(before);
  });

  test("a file that was read but doesn't parse keeps the old defaults fallback (so the UI can save over it)", async () => {
    await seed('{"mode": "disabled", ');
    vi.spyOn(console, "warn").mockImplementation(() => {});
    await expect(mod.readUpdaterFile()).resolves.toMatchObject({ mode: "cc-merge" });
  });

  test("writes are atomic and leave no temp files behind", async () => {
    await seed();
    await mod.patchUpdaterSettings({ intervalHours: 12 });
    const parsed = JSON.parse(readFileSync(file, "utf8"));
    expect(parsed.mode).toBe("disabled");
    expect(parsed.intervalHours).toBe(12);
    expect(await fs.readdir(join(home.home, ".claude", ".claudius"))).toEqual(["updater.json"]);
  });
});

async function makeRepo(): Promise<string> {
  const dir = await fs.mkdtemp(join(tmpdir(), "claudius-fork-ioerr-"));
  await execFileP("git", ["-C", dir, "init", "-q"]);
  await execFileP("git", ["-C", dir, "config", "user.email", "t@t.co"]);
  await execFileP("git", ["-C", dir, "config", "user.name", "T"]);
  await fs.writeFile(join(dir, "README.md"), "hi\n");
  await execFileP("git", ["-C", dir, "add", "-A"]);
  await execFileP("git", ["-C", dir, "commit", "-q", "-m", "init"]);
  return dir;
}

describe("fork worktree index — an I/O error never wipes the records", () => {
  let home: TmpHome;
  let mod: typeof import("@/lib/server/fork-worktrees");
  let indexPath: string;
  const repos: string[] = [];

  beforeEach(async () => {
    home = makeTempHome();
    vi.resetModules();
    mod = await import("@/lib/server/fork-worktrees");
    indexPath = join(home.home, ".claude", ".claudius", "fork-worktrees", "index.json");
  });
  afterEach(async () => {
    vi.restoreAllMocks();
    home.restore();
    for (const r of repos.splice(0)) await fs.rm(r, { recursive: true, force: true });
  });

  test("createForkWorktree refuses (no worktree, index untouched) when the index read fails", async () => {
    const repo = await makeRepo();
    repos.push(repo);
    const first = await mod.createForkWorktree(repo, "aaaa0000-first");
    expect(first.ok).toBe(true);
    const before = readFileSync(indexPath, "utf8");
    expect(Object.keys(JSON.parse(before).forks)).toEqual(["aaaa0000-first"]);

    failReadsOf(indexPath);
    const second = await mod.createForkWorktree(repo, "bbbb1111-second");
    expect(second).toEqual({ ok: false, reason: "couldn't read the fork worktree index (EIO)" });
    // The read-only lookup throws too (callers `.catch(() => null)`), never writes.
    await expect(mod.forkWorktreeCwd("aaaa0000-first")).rejects.toMatchObject({ code: "EIO" });
    vi.restoreAllMocks();

    expect(readFileSync(indexPath, "utf8")).toBe(before);
    // No orphan worktree/branch for the refused fork.
    const { stdout } = await execFileP("git", ["-C", repo, "branch", "--list", "claudius/fork-bbbb1111"]);
    expect(stdout.trim()).toBe("");
    expect((await mod.forkWorktreeCwd("aaaa0000-first"))?.cwd).toBe(first.ok ? first.worktree.path : "");
  });

  test("an index read failing only at record time keeps the other records (no empty write)", async () => {
    const repo = await makeRepo();
    repos.push(repo);
    await mod.createForkWorktree(repo, "cccc2222-first");
    const before = readFileSync(indexPath, "utf8");

    // First read (the pre-check) succeeds, the second (right before the write) fails.
    const orig = fs.readFile.bind(fs);
    let calls = 0;
    vi.spyOn(fs, "readFile").mockImplementation(((p: unknown, ...rest: unknown[]) => {
      if (p === indexPath && ++calls === 2) return Promise.reject(ioError());
      return (orig as (...a: unknown[]) => Promise<unknown>)(p, ...rest);
    }) as typeof fs.readFile);
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});

    const res = await mod.createForkWorktree(repo, "dddd3333-second");
    expect(res.ok).toBe(true);
    expect(warn).toHaveBeenCalled();
    vi.restoreAllMocks();
    expect(readFileSync(indexPath, "utf8")).toBe(before);
  });

  test("a corrupt index is moved aside (bytes kept) and forks keep working", async () => {
    const repo = await makeRepo();
    repos.push(repo);
    const dir = join(home.home, ".claude", ".claudius", "fork-worktrees");
    await fs.mkdir(dir, { recursive: true });
    await fs.writeFile(indexPath, '{"version":1,"forks":{"x":', "utf8");
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const res = await mod.createForkWorktree(repo, "eeee4444-corrupt");
    vi.restoreAllMocks();
    expect(res.ok).toBe(true);
    const aside = (await fs.readdir(dir)).find((f) => f.startsWith("index.json.corrupt-"));
    expect(aside).toBeDefined();
    expect(readFileSync(join(dir, aside!), "utf8")).toBe('{"version":1,"forks":{"x":');
    expect(Object.keys(JSON.parse(readFileSync(indexPath, "utf8")).forks)).toEqual(["eeee4444-corrupt"]);
  });

  test("a missing index is still an empty one, and writes leave no temp files", async () => {
    expect(await mod.forkWorktreeCwd("nope")).toBeNull();
    const repo = await makeRepo();
    repos.push(repo);
    expect((await mod.createForkWorktree(repo, "ffff5555-new")).ok).toBe(true);
    const entries = await fs.readdir(join(home.home, ".claude", ".claudius", "fork-worktrees"));
    expect(entries.filter((e) => e.endsWith(".tmp"))).toEqual([]);
  });
});
