import { promises as fs } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { listRules, readRule, rulesDir } from "@/lib/server/rules";

/**
 * CC 2.1.347 parity — "Changed (breaking) CLAUDE_CONFIG_DIR: when it's set,
 * ~/.claude instructions stop loading … link its rules to ~/.claude/rules".
 *
 * The engine reads user rules from `<CLAUDE_CONFIG_DIR>/rules` once the env
 * var is set, so the Memory page's user rules (and /doctor's rule-size check)
 * must follow `userClaudeDir()` like the user CLAUDE.md already does
 * (cc-parity-2.1.334-memory-config-dir.test.ts). Project rules are unaffected.
 */
describe("user rules follow CLAUDE_CONFIG_DIR", () => {
  let saved: string | undefined;
  let tmp: string;

  beforeEach(async () => {
    saved = process.env.CLAUDE_CONFIG_DIR;
    tmp = await fs.mkdtemp(join(tmpdir(), "claudius-rules-config-dir-"));
  });

  afterEach(async () => {
    if (saved === undefined) delete process.env.CLAUDE_CONFIG_DIR;
    else process.env.CLAUDE_CONFIG_DIR = saved;
    await fs.rm(tmp, { recursive: true, force: true });
  });

  test("unset → ~/.claude/rules", () => {
    delete process.env.CLAUDE_CONFIG_DIR;
    expect(rulesDir("user")).toBe(join(homedir(), ".claude", "rules"));
  });

  test("empty / whitespace → ~/.claude/rules", () => {
    process.env.CLAUDE_CONFIG_DIR = "  ";
    expect(rulesDir("user")).toBe(join(homedir(), ".claude", "rules"));
  });

  test("set → <CLAUDE_CONFIG_DIR>/rules", () => {
    process.env.CLAUDE_CONFIG_DIR = tmp;
    expect(rulesDir("user")).toBe(join(tmp, "rules"));
  });

  test("list / read go through the config dir", async () => {
    await fs.mkdir(join(tmp, "rules"), { recursive: true });
    await fs.writeFile(join(tmp, "rules", "style.md"), "Use tabs.\n", "utf8");
    process.env.CLAUDE_CONFIG_DIR = tmp;

    const files = await listRules("user");
    expect(files.map((f) => f.name)).toEqual(["style.md"]);
    expect(files[0].path).toBe(join(tmp, "rules", "style.md"));
    expect(await readRule("user", "style.md")).toBe("Use tabs.\n");
    // The path guard still holds under the config dir.
    expect(await readRule("user", "../../etc/passwd")).toBeNull();
  });

  test("project scope ignores CLAUDE_CONFIG_DIR", () => {
    process.env.CLAUDE_CONFIG_DIR = join(tmp, "elsewhere");
    expect(rulesDir("project", tmp)).toBe(join(tmp, ".claude", "rules"));
  });
});
