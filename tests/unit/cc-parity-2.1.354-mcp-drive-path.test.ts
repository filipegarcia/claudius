import { describe, expect, test } from "vitest";
import { lintMcpDrivePathRule, validatePermissionRule } from "@/lib/shared/permission-rule-lint";

/**
 * CC 2.1.354 — "Fixed a missing warning for MCP deny and ask rules with a
 * C:/ path and no parameter name". `mcp__fs__read_file(C:/repo/**)` loads as
 * a rule on a parameter named `C`, so it never matches.
 */
describe("lintMcpDrivePathRule", () => {
  test.each([
    ["mcp__fs__read_file(C:/repo/**)", "C", "mcp__fs__read_file(path:C:/repo/**)"],
    ["mcp__fs__read_file(c:\\repo\\**)", "c", "mcp__fs__read_file(path:c:\\repo\\**)"],
    ["  mcp__fs__write_file(D:/data/*)  ", "D", "mcp__fs__write_file(path:D:/data/*)"],
  ])("flags %j", (rule, drive, suggestion) => {
    expect(lintMcpDrivePathRule(rule)).toEqual({ rule: rule.trim(), drive, suggestion });
  });

  test("the engine still loads such a deny/ask rule — it's a warning, not a refusal", () => {
    expect(validatePermissionRule("mcp__fs__read_file(C:/repo/**)", "deny")).toEqual({ valid: true });
    expect(validatePermissionRule("mcp__fs__read_file(C:/repo/**)", "ask")).toEqual({ valid: true });
  });

  test.each([
    "mcp__fs__read_file(path:C:/repo/**)", // a real parameter name
    "mcp__github__create_pull_request(repo:acme*)",
    "mcp__fs__read_file(C:repo)", // no slash after the colon
    "mcp__fs__read_file(CD:/x)", // not a single letter
    "mcp__fs__read_file", // no parentheses
    "mcp__fs(C:/repo/**)", // server-level rule
    "mcp__fs__*(C:/repo/**)", // wildcard tool
    "Read(C:/repo/**)", // not MCP
    "Edit(//c/repo/**)",
    "mcp__fs__read_file(C:/repo/**) trailing", // malformed shape
  ])("does not flag %j", (rule) => {
    expect(lintMcpDrivePathRule(rule)).toBeNull();
  });
});
