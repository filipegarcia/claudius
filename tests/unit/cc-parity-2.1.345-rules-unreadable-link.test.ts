import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { promises as fs } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

/**
 * CC 2.1.345 parity — "Fixed rules in ~/.claude/rules being ignored when that
 * folder has a link that Claude Code can't read".
 *
 * A `~/.claude/rules` holding one good rule next to (a) a symlink to a
 * chmod-000 file and (b) a directory named `bad.md` must:
 *  - list only regular files (the directory is dropped by `listRules`);
 *  - not reject GET /api/doctor, and the size check must still count the
 *    good rule (the unreadable link is skipped, not fatal).
 *
 * `os.homedir()` is read at call time, so pointing HOME at a temp dir
 * exercises the real handler against a fake user rules folder.
 */

const { GET } = await import("@/app/api/doctor/route");
const { listRules, readRuleDetailed } = await import("@/lib/server/rules");
const { createWorkspace } = await import("@/lib/server/workspaces-store");

type Check = { id: string; status: string; detail?: string };

// chmod 000 doesn't stop root from reading — the EACCES leg is meaningless there.
const isRoot = typeof process.getuid === "function" && process.getuid() === 0;

describe("CC 2.1.345 — unreadable links in ~/.claude/rules", () => {
  const originalHome = process.env.HOME;
  let fakeHome: string;
  let projectDir: string;
  let rulesDir: string;
  let lockedFile: string;

  beforeEach(async () => {
    fakeHome = await fs.mkdtemp(join(tmpdir(), "claudius-rules-link-home-"));
    process.env.HOME = fakeHome;
    projectDir = await fs.mkdtemp(join(tmpdir(), "claudius-rules-link-proj-"));
    rulesDir = join(fakeHome, ".claude", "rules");
    await fs.mkdir(rulesDir, { recursive: true });

    const big = Array.from({ length: 400 }, (_, i) => `Rule line ${i}.`).join("\n") + "\n";
    await fs.writeFile(join(rulesDir, "good.md"), big, "utf8");

    lockedFile = join(fakeHome, "locked-target.md");
    await fs.writeFile(lockedFile, "secret\n", "utf8");
    await fs.chmod(lockedFile, 0o000);
    await fs.symlink(lockedFile, join(rulesDir, "locked.md"));

    await fs.mkdir(join(rulesDir, "bad.md"));
  });

  afterEach(async () => {
    if (originalHome === undefined) delete process.env.HOME;
    else process.env.HOME = originalHome;
    await fs.chmod(lockedFile, 0o644).catch(() => {});
    await fs.rm(fakeHome, { recursive: true, force: true });
    await fs.rm(projectDir, { recursive: true, force: true });
  });

  test("listRules skips a directory named *.md but keeps regular files", async () => {
    const names = (await listRules("user")).map((r) => r.name).sort();
    expect(names).toContain("good.md");
    expect(names).not.toContain("bad.md");
    // The unreadable link still resolves to a regular file — it stays listed
    // so the Memory editor can surface the real read error for it.
    expect(names).toContain("locked.md");
  });

  test.skipIf(isRoot)("readRuleDetailed still surfaces the real EACCES for the Memory editor", async () => {
    await expect(readRuleDetailed("user", "locked.md")).rejects.toMatchObject({ code: "EACCES" });
  });

  test("GET /api/doctor doesn't throw and still counts the good rule", async () => {
    const ws = await createWorkspace({ name: "Linked rules", rootPath: projectDir });
    const res = await GET();
    expect(res.status).toBe(200);
    const { checks } = (await res.json()) as { checks: Check[] };
    const check = checks.find((c) => c.id === `claude-md-size:${ws.id}`);
    expect(check).toBeDefined();
    expect(check?.status).toBe("warn");
    // Only good.md is counted: bad.md isn't listed, locked.md is unreadable
    // (as root it reads fine and adds one more source/line — allow for that).
    if (isRoot) {
      expect(check?.detail).toMatch(/^40[01] lines/);
    } else {
      expect(check?.detail).toMatch(/^400 lines .* across 1 instruction file /);
    }
  });
});
