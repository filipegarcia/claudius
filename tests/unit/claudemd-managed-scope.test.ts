import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { pathFor, resolveHierarchy, writeScope } from "@/lib/server/claudemd";

/**
 * Pins the read-only "managed policy" CLAUDE.md row (Memory & Files cheat-sheet
 * item). The managed scope is an org/MDM-installed file at a fixed absolute path
 * that sits at the top of the resolution order and must never be writable from
 * the app.
 */
describe("claudemd managed scope", () => {
  let cwd: string;

  beforeEach(() => {
    cwd = mkdtempSync(join(tmpdir(), "claudemd-managed-"));
  });

  afterEach(() => {
    rmSync(cwd, { recursive: true, force: true });
  });

  test("pathFor returns the fixed /etc path, invariant to projectCwd", () => {
    expect(pathFor("managed", cwd)).toBe("/etc/claude-code/CLAUDE.md");
    // The path must NOT be derived from (or contain) the workspace cwd.
    expect(pathFor("managed", "/some/other/workspace")).toBe("/etc/claude-code/CLAUDE.md");
    expect(pathFor("managed", cwd)).not.toContain(cwd);
  });

  test("writeScope rejects the managed scope and writes nothing", async () => {
    await expect(writeScope("managed", cwd, "policy")).rejects.toThrow(/read-only/i);
    // The guard runs before any fs work, so the tmp workspace stays empty.
    expect(readdirSync(cwd)).toHaveLength(0);
  });

  test("resolveHierarchy omits the managed row when the policy file is absent", async () => {
    // /etc/claude-code/CLAUDE.md does not exist on the test runner, so the row
    // is skipped entirely (no placeholder). Asserting the robust invariant —
    // not a brittle length/index check — keeps this from flaking if the order
    // of the other scopes shifts.
    const resolved = await resolveHierarchy(cwd);
    expect(resolved.scopes.every((s) => s.scope !== "managed")).toBe(true);
    // The remaining scopes still resolve normally.
    expect(resolved.scopes.map((s) => s.scope)).toEqual([
      "user",
      "project",
      "project-claude",
      "local",
    ]);
  });
});
