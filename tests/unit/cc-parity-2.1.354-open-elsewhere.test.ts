import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { findSessionOpenElsewhere, type PeerSourceRoots } from "@/lib/server/peer-source";
import { openElsewhereNotice, openElsewhereWhere, parseOpenElsewhere } from "@/lib/shared/open-elsewhere";

/**
 * CC 2.1.354 — "Added a notice when you resume a conversation in a terminal
 * while it's still open in the desktop app or another terminal". Claudius's
 * resume asks the CLI session registry (`~/.claude/sessions/<pid>.json`)
 * before it spawns.
 */

const SESSION = "a9e0f784-70a0-4534-98e9-cba0ef2577dd";
const OTHER = "615bc074-933a-43e0-977e-6be1350f6f30";
// The parent of this worker is alive; this pid is essentially never alive.
const LIVE_PID = process.ppid;
const DEAD_PID = 999_999;

describe("findSessionOpenElsewhere", () => {
  let tmp: string;
  let roots: PeerSourceRoots;

  beforeEach(() => {
    tmp = mkdtempSync(join(tmpdir(), "claudius-open-elsewhere-"));
    roots = { claudeDir: join(tmp, "claude"), profilesRoot: join(tmp, "accounts", "profiles") };
    mkdirSync(join(roots.claudeDir, "sessions"), { recursive: true });
  });

  afterEach(() => {
    rmSync(tmp, { recursive: true, force: true });
  });

  function writeRegistry(dir: string, rec: Record<string, unknown>) {
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, `${rec.pid}.json`), JSON.stringify(rec));
  }

  test("finds a live process that has the conversation open", async () => {
    writeRegistry(join(roots.claudeDir, "sessions"), {
      pid: LIVE_PID,
      sessionId: SESSION,
      name: "fix the layout",
      entrypoint: "cli",
    });
    expect(await findSessionOpenElsewhere(SESSION, roots)).toEqual({
      pid: LIVE_PID,
      name: "fix the layout",
      entrypoint: "cli",
    });
  });

  test("checks a profile's own registry dir too", async () => {
    writeRegistry(join(roots.profilesRoot, "acc_x", "sessions"), {
      pid: LIVE_PID,
      sessionId: SESSION,
      entrypoint: "claude-desktop",
    });
    expect((await findSessionOpenElsewhere(SESSION, roots))?.entrypoint).toBe("claude-desktop");
  });

  test("ignores a record left by a process that has exited", async () => {
    writeRegistry(join(roots.claudeDir, "sessions"), { pid: DEAD_PID, sessionId: SESSION, entrypoint: "cli" });
    expect(await findSessionOpenElsewhere(SESSION, roots)).toBeNull();
  });

  test("ignores other sessions, this server's own pid, and malformed ids", async () => {
    writeRegistry(join(roots.claudeDir, "sessions"), { pid: LIVE_PID, sessionId: OTHER });
    writeRegistry(join(roots.claudeDir, "sessions"), { pid: process.pid, sessionId: SESSION });
    expect(await findSessionOpenElsewhere(SESSION, roots)).toBeNull();
    expect(await findSessionOpenElsewhere("../etc", roots)).toBeNull();
  });
});

describe("open-elsewhere notice copy", () => {
  test("names where the other copy is open", () => {
    expect(openElsewhereWhere("cli")).toBe("a terminal");
    expect(openElsewhereWhere("claude-desktop")).toBe("the Claude desktop app");
    expect(openElsewhereWhere("claude-vscode")).toBe("VS Code");
    expect(openElsewhereWhere(null)).toBe("another app or terminal");
    expect(openElsewhereNotice({ pid: 4242, name: "refactor", entrypoint: "cli" })).toMatch(
      /^This conversation \(refactor\) is still open in a terminal\. /,
    );
    expect(openElsewhereNotice({ pid: 4242, name: null, entrypoint: "cli" })).toMatch(
      /^This conversation is still open in a terminal\. Claude in each copy won't see the other's turns/,
    );
  });

  test("parses only a well-formed response field", () => {
    expect(parseOpenElsewhere({ pid: 12, name: "x", entrypoint: "cli" })).toEqual({ pid: 12, name: "x", entrypoint: "cli" });
    expect(parseOpenElsewhere({ pid: 12 })).toEqual({ pid: 12, name: null, entrypoint: null });
    expect(parseOpenElsewhere({ pid: "12" })).toBeNull();
    expect(parseOpenElsewhere(undefined)).toBeNull();
  });
});
