import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { promises as fs } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";

/**
 * CC 2.1.334 parity — "Fixed /memory naming ~/.claude/CLAUDE.md when
 * CLAUDE_CONFIG_DIR points elsewhere".
 *
 * With no account profile active Claudius passes the host env (including
 * CLAUDE_CONFIG_DIR) to the engine, which then loads
 * `<CLAUDE_CONFIG_DIR>/CLAUDE.md`. The Memory page's user scope and the
 * account-profile mirror source must follow the same dir.
 */

const { userClaudeDir } = await import("@/lib/server/claude-config-dir");
const { pathFor, readScope, relativeFromHome } = await import("@/lib/server/claudemd");
const { realClaudeDir } = await import("@/lib/server/accounts-store");

const ENV_KEYS = ["CLAUDE_CONFIG_DIR", "CLAUDIUS_ACCOUNTS_DIR"] as const;

describe("user CLAUDE.md follows CLAUDE_CONFIG_DIR", () => {
  const saved: Partial<Record<(typeof ENV_KEYS)[number], string | undefined>> = {};
  let tmp: string;

  beforeEach(async () => {
    for (const k of ENV_KEYS) saved[k] = process.env[k];
    tmp = await fs.mkdtemp(join(tmpdir(), "claudius-config-dir-"));
  });

  afterEach(async () => {
    for (const k of ENV_KEYS) {
      if (saved[k] === undefined) delete process.env[k];
      else process.env[k] = saved[k];
    }
    await fs.rm(tmp, { recursive: true, force: true });
  });

  test("unset → ~/.claude/CLAUDE.md", () => {
    delete process.env.CLAUDE_CONFIG_DIR;
    expect(userClaudeDir()).toBe(join(homedir(), ".claude"));
    expect(pathFor("user", tmp)).toBe(join(homedir(), ".claude", "CLAUDE.md"));
  });

  test("empty / whitespace → default ~/.claude", () => {
    process.env.CLAUDE_CONFIG_DIR = "";
    expect(pathFor("user", tmp)).toBe(join(homedir(), ".claude", "CLAUDE.md"));
    process.env.CLAUDE_CONFIG_DIR = "   ";
    expect(userClaudeDir()).toBe(join(homedir(), ".claude"));
  });

  test("set → <CLAUDE_CONFIG_DIR>/CLAUDE.md", () => {
    const dir = join(tmp, "claude-config");
    process.env.CLAUDE_CONFIG_DIR = dir;
    expect(userClaudeDir()).toBe(dir);
    expect(pathFor("user", "/some/project")).toBe(join(dir, "CLAUDE.md"));
  });

  test("relative value resolves to an absolute path", () => {
    process.env.CLAUDE_CONFIG_DIR = "rel/claude";
    expect(pathFor("user", tmp)).toBe(join(resolve("rel/claude"), "CLAUDE.md"));
  });

  test("project scopes are unaffected", () => {
    process.env.CLAUDE_CONFIG_DIR = join(tmp, "elsewhere");
    expect(pathFor("project", tmp)).toBe(join(tmp, "CLAUDE.md"));
    expect(pathFor("local", tmp)).toBe(join(tmp, "CLAUDE.local.md"));
  });

  test("readScope reads the user file from CLAUDE_CONFIG_DIR and labels it", async () => {
    const dir = join(tmp, "cfg");
    await fs.mkdir(dir, { recursive: true });
    await fs.writeFile(join(dir, "CLAUDE.md"), "# From config dir\n", "utf8");
    process.env.CLAUDE_CONFIG_DIR = dir;

    const file = await readScope("user", tmp);
    expect(file.path).toBe(join(dir, "CLAUDE.md"));
    expect(file.exists).toBe(true);
    expect(file.content).toBe("# From config dir\n");
    expect(file.displayPath).toBe(relativeFromHome(join(dir, "CLAUDE.md")));

    const project = await readScope("project", tmp);
    expect(project.displayPath).toBeUndefined();
  });

  test("relativeFromHome abbreviates paths under home only", () => {
    expect(relativeFromHome(join(homedir(), ".config", "claude", "CLAUDE.md"))).toBe(
      "~/.config/claude/CLAUDE.md",
    );
    expect(relativeFromHome("/opt/claude/CLAUDE.md")).toBe("/opt/claude/CLAUDE.md");
  });

  test("profile mirror source follows CLAUDE_CONFIG_DIR", () => {
    process.env.CLAUDIUS_ACCOUNTS_DIR = join(tmp, "accounts");
    delete process.env.CLAUDE_CONFIG_DIR;
    expect(realClaudeDir()).toBe(join(homedir(), ".claude"));
    process.env.CLAUDE_CONFIG_DIR = join(tmp, "cfg");
    expect(realClaudeDir()).toBe(join(tmp, "cfg"));
  });

  test("profile mirror never mirrors one of our own profile dirs", () => {
    process.env.CLAUDIUS_ACCOUNTS_DIR = join(tmp, "accounts");
    process.env.CLAUDE_CONFIG_DIR = join(tmp, "accounts", "profiles", "abc");
    expect(realClaudeDir()).toBe(join(homedir(), ".claude"));
  });
});
