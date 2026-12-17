import { describe, expect, test } from "vitest";

import { validatePermissionRule } from "@/lib/shared/permission-rule-lint";

/**
 * CC 2.1.352 — "Added support in settings files for deny and ask rules on one
 * parameter of an MCP tool, such as `mcp__github__create_pull_request(repo:acme*)`".
 * Claudius's port of the engine's rule validator refused every parenthesised
 * MCP rule, so /permissions wouldn't add one and flagged existing ones as
 * "would be skipped at the next start".
 */
describe("validatePermissionRule — MCP parameter rules", () => {
  test.each(["deny", "ask"] as const)("a %s rule on one tool's parameter loads", (kind) => {
    expect(validatePermissionRule("mcp__github__create_pull_request(repo:acme*)", kind)).toEqual({ valid: true });
    expect(validatePermissionRule("mcp__srv__tool(x)", kind)).toEqual({ valid: true });
  });

  test("an allow rule with parentheses is still skipped", () => {
    const check = validatePermissionRule("mcp__github__create_pull_request(repo:acme*)", "allow");
    expect(check.valid).toBe(false);
    if (!check.valid) expect(check.error).toBe("MCP rules do not support patterns in parentheses");
  });

  test.each([
    ["mcp__github(repo:acme*)", "deny"],
    ["mcp__github__*(repo:acme*)", "ask"],
  ] as const)("%s (%s) — not one tool — gets the engine's reason", (rule, kind) => {
    const check = validatePermissionRule(rule, kind);
    expect(check.valid).toBe(false);
    if (!check.valid) {
      expect(check.error).toBe(
        "Parentheses in an MCP rule work only in deny and ask rules on one tool, as in mcp__server__tool(param:value)",
      );
      expect(check.suggestion).toContain("mcp__github__<tool>(param:value)");
    }
  });

  test("plain MCP rules are unchanged", () => {
    expect(validatePermissionRule("mcp__github__create_pull_request", "allow")).toEqual({ valid: true });
    expect(validatePermissionRule("mcp__github", "deny")).toEqual({ valid: true });
  });
});
