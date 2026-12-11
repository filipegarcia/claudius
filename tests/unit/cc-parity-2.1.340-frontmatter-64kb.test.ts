import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { promises as fs } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

/**
 * CC 2.1.340 parity — "Changed skills, commands, and agents from a project or
 * plugin to not load if the frontmatter at the top of their file is over
 * 64 KB; /status names the file". Claudius's /status and /doctor list of
 * broken config files (CC 2.1.327) now names such project files too.
 */

const { frontmatterTooLarge, FRONTMATTER_MAX_BYTES } = await import("@/lib/server/agents");
const { listConfigFileProblems } = await import("@/lib/server/config-file-problems");

const big = (bytes: number) => `---\nname: big\ndescription: ${"x".repeat(bytes)}\n---\nBody\n`;
const OVER = big(FRONTMATTER_MAX_BYTES);
const UNDER = big(1000);

describe("frontmatterTooLarge", () => {
  test("flags frontmatter over 64 KB, counting UTF-8 bytes", () => {
    expect(frontmatterTooLarge(OVER)).toMatch(/over 64 KB/);
    expect(frontmatterTooLarge(UNDER)).toBeNull();
    // 22k three-byte characters ≈ 66 KB of UTF-8, but only 22k code units.
    expect(frontmatterTooLarge(`---\ndescription: ${"€".repeat(22_000)}\n---\n`)).toMatch(/over 64 KB/);
  });

  test("a big body with small frontmatter is fine, as is no frontmatter", () => {
    expect(frontmatterTooLarge(`---\nname: a\n---\n${"y".repeat(200_000)}`)).toBeNull();
    expect(frontmatterTooLarge("y".repeat(200_000))).toBeNull();
  });
});

describe("config file problems name oversized project frontmatter", () => {
  const originalHome = process.env.HOME;
  let fakeHome: string;
  let projectDir: string;

  async function write(path: string, text: string) {
    await fs.mkdir(join(path, ".."), { recursive: true });
    await fs.writeFile(path, text, "utf8");
  }

  beforeEach(async () => {
    fakeHome = await fs.mkdtemp(join(tmpdir(), "claudius-fm64-home-"));
    process.env.HOME = fakeHome;
    projectDir = await fs.mkdtemp(join(tmpdir(), "claudius-fm64-proj-"));
  });
  afterEach(async () => {
    if (originalHome === undefined) delete process.env.HOME;
    else process.env.HOME = originalHome;
    await fs.rm(fakeHome, { recursive: true, force: true });
    await fs.rm(projectDir, { recursive: true, force: true });
  });

  test("project agents and skills are flagged; user-scope ones still load and aren't", async () => {
    await write(join(projectDir, ".claude", "agents", "huge.md"), OVER);
    await write(join(projectDir, ".claude", "skills", "huge-skill", "SKILL.md"), OVER);
    await write(join(projectDir, ".claude", "agents", "small.md"), UNDER);
    await write(join(fakeHome, ".claude", "agents", "user-huge.md"), OVER);

    const problems = await listConfigFileProblems([{ id: "ws1", name: "Proj", rootPath: projectDir }]);
    const summary = problems.map((p) => [p.kind, p.scope, p.name, p.reason]);
    expect(summary).toEqual([
      ["agent", "project", "huge", "Frontmatter is over 64 KB, so Claude Code won't load this file"],
      ["skill", "project", "huge-skill", "Frontmatter is over 64 KB, so Claude Code won't load this file"],
    ]);
  });
});
