import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { homedir } from "node:os";
import { join } from "node:path";

import { configDirTilde } from "@/lib/server/claude-config-dir";
import { withConfigDirNotice, type ScopeFile } from "@/lib/server/claudemd";

/**
 * CC 2.1.352 parity — "Added a warning at startup when CLAUDE_CONFIG_DIR
 * starts with `~`: it isn't expanded, so each project gets its own config
 * folder". The Memory page's user scope carries `configDirTilde` so the User
 * tab can warn, in place of the stranded-files notice (whose folder label
 * would be wrong).
 */
describe("configDirTilde", () => {
  let saved: string | undefined;
  beforeEach(() => {
    saved = process.env.CLAUDE_CONFIG_DIR;
  });
  afterEach(() => {
    if (saved === undefined) delete process.env.CLAUDE_CONFIG_DIR;
    else process.env.CLAUDE_CONFIG_DIR = saved;
  });

  test("null when unset, blank or already absolute", () => {
    delete process.env.CLAUDE_CONFIG_DIR;
    expect(configDirTilde()).toBeNull();
    process.env.CLAUDE_CONFIG_DIR = "   ";
    expect(configDirTilde()).toBeNull();
    process.env.CLAUDE_CONFIG_DIR = "/Users/me/cc";
    expect(configDirTilde()).toBeNull();
  });

  test("~/… suggests the home-relative absolute path", () => {
    process.env.CLAUDE_CONFIG_DIR = " ~/cc ";
    expect(configDirTilde()).toEqual({ value: "~/cc", suggested: join(homedir(), "cc") });
    process.env.CLAUDE_CONFIG_DIR = "~";
    expect(configDirTilde()).toEqual({ value: "~", suggested: homedir() });
  });

  test("~user/… is flagged without a guess", () => {
    process.env.CLAUDE_CONFIG_DIR = "~bob/cc";
    expect(configDirTilde()).toEqual({ value: "~bob/cc" });
  });
});

describe("withConfigDirNotice — tilde", () => {
  const scopes = [
    { scope: "user", path: "/x/CLAUDE.md", exists: false, content: "" },
    { scope: "project", path: "/p/CLAUDE.md", exists: false, content: "" },
  ] as unknown as ScopeFile[];

  test("attaches the tilde warning to the user scope only, without the stranded notice", () => {
    const out = withConfigDirNotice(scopes, ["~/.claude/CLAUDE.md"], { value: "~/cc", suggested: "/h/cc" });
    expect(out[0].configDirTilde).toEqual({ value: "~/cc", suggested: "/h/cc" });
    expect(out[0].strandedDefaults).toBeUndefined();
    // Read-only: saving would create a literal `~` folder in the server's cwd.
    expect(out[0].editable).toBe(false);
    expect(out[0].readOnlyReason).toContain("CLAUDE_CONFIG_DIR starts with ~");
    expect(out[1].editable).toBeUndefined();
    expect(out[1].configDirTilde).toBeUndefined();
  });

  test("no tilde keeps the 2.1.349 behaviour", () => {
    const out = withConfigDirNotice(scopes, ["~/.claude/CLAUDE.md"], null);
    expect(out[0].configDirTilde).toBeUndefined();
    expect(out[0].strandedDefaults).toEqual(["~/.claude/CLAUDE.md"]);
  });
});
