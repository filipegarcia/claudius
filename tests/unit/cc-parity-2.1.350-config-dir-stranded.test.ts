import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { promises as fs } from "node:fs";
import { join } from "node:path";

import { makeTempHome, type TmpHome } from "./helpers/tmp-home";
import { strandedDefaultInstructions } from "@/lib/server/claude-config-dir";
import { readAllScopes, readScope, withConfigDirNotice } from "@/lib/server/claudemd";

/**
 * CC 2.1.349 parity — "[VSCode] Added a one-time notice when
 * ~/.claude/CLAUDE.md no longer loads because CLAUDE_CONFIG_DIR is set".
 * The Memory page's user scope gets `strandedDefaults` naming the
 * `~/.claude` instruction files the engine now ignores.
 */
describe("strandedDefaultInstructions", () => {
  let home: TmpHome;
  let saved: string | undefined;

  beforeEach(async () => {
    saved = process.env.CLAUDE_CONFIG_DIR;
    home = makeTempHome();
    await fs.mkdir(join(home.home, ".claude", "rules", "team"), { recursive: true });
    await fs.writeFile(join(home.home, ".claude", "CLAUDE.md"), "# old instructions\n");
  });
  afterEach(() => {
    if (saved === undefined) delete process.env.CLAUDE_CONFIG_DIR;
    else process.env.CLAUDE_CONFIG_DIR = saved;
    home.restore();
  });

  test("nothing is stranded when CLAUDE_CONFIG_DIR is unset or blank", async () => {
    delete process.env.CLAUDE_CONFIG_DIR;
    await expect(strandedDefaultInstructions()).resolves.toEqual([]);
    process.env.CLAUDE_CONFIG_DIR = "  ";
    await expect(strandedDefaultInstructions()).resolves.toEqual([]);
  });

  test("nothing is stranded when the override is ~/.claude itself (also via a symlink)", async () => {
    process.env.CLAUDE_CONFIG_DIR = join(home.home, ".claude");
    await expect(strandedDefaultInstructions()).resolves.toEqual([]);
    await fs.symlink(join(home.home, ".claude"), join(home.home, "link"));
    process.env.CLAUDE_CONFIG_DIR = join(home.home, "link");
    await expect(strandedDefaultInstructions()).resolves.toEqual([]);
  });

  test("an override elsewhere strands ~/.claude/CLAUDE.md, and rules once they hold a .md", async () => {
    process.env.CLAUDE_CONFIG_DIR = join(home.home, "work-config");
    await expect(strandedDefaultInstructions()).resolves.toEqual(["~/.claude/CLAUDE.md"]);
    await fs.writeFile(join(home.home, ".claude", "rules", "team", "style.md"), "be terse\n");
    await expect(strandedDefaultInstructions()).resolves.toEqual(["~/.claude/CLAUDE.md", "~/.claude/rules/"]);
  });

  test("following the notice's advice (linking into the override) clears it", async () => {
    const override = join(home.home, "work-config");
    process.env.CLAUDE_CONFIG_DIR = override;
    await fs.writeFile(join(home.home, ".claude", "rules", "team", "style.md"), "be terse\n");
    await fs.mkdir(override, { recursive: true });
    await fs.symlink(join(home.home, ".claude", "CLAUDE.md"), join(override, "CLAUDE.md"));
    await expect(strandedDefaultInstructions()).resolves.toEqual(["~/.claude/rules/"]);
    await fs.symlink(join(home.home, ".claude", "rules"), join(override, "rules"));
    await expect(strandedDefaultInstructions()).resolves.toEqual([]);
  });

  test("withConfigDirNotice puts it on the user scope only, with the folder label", async () => {
    process.env.CLAUDE_CONFIG_DIR = join(home.home, "work-config");
    const scopes = withConfigDirNotice(await readAllScopes(home.home), await strandedDefaultInstructions());
    const user = scopes.find((f) => f.scope === "user")!;
    expect(user.displayPath).toBe("~/work-config/CLAUDE.md");
    expect(user.strandedDefaults).toEqual(["~/.claude/CLAUDE.md"]);
    expect(user.configDirDisplay).toBe("~/work-config");
    expect(scopes.find((f) => f.scope === "local")!.strandedDefaults).toBeUndefined();
    // Nothing stranded → scopes come back untouched.
    const plain = await readAllScopes(home.home);
    expect(withConfigDirNotice(plain, [])).toBe(plain);
    // readScope itself stays cheap: it never computes the notice.
    expect((await readScope("user", home.home)).strandedDefaults).toBeUndefined();
  });
});
