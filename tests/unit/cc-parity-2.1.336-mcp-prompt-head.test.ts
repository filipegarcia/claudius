import { describe, expect, test } from "vitest";
import { findSlashCommand, isMcpPromptHead, isSlashCommandHead } from "@/lib/shared/slash-commands";

/**
 * CC 2.1.336 — "Fixed typed `/mcp__server__prompt` commands going out as plain
 * text … while the server was still connecting". Claudius refused such a head
 * as "Unknown command" while the prompt wasn't listed yet; it is now forwarded.
 */
describe("isMcpPromptHead", () => {
  test("matches mcp__<server>__<prompt>", () => {
    expect(isMcpPromptHead("mcp__github__review_pr")).toBe(true);
    expect(isMcpPromptHead("mcp__my-server__p")).toBe(true);
    expect(isMcpPromptHead("mcp__srv__ns:prompt")).toBe(true);
  });
  test("needs both a server and a prompt part", () => {
    expect(isMcpPromptHead("mcp__")).toBe(false);
    expect(isMcpPromptHead("mcp__github")).toBe(false);
    expect(isMcpPromptHead("mcp__github__")).toBe(false);
    expect(isMcpPromptHead("mcp____p")).toBe(false);
  });
  test("other commands, typos and non-command heads are not MCP prompts", () => {
    expect(isMcpPromptHead("model")).toBe(false);
    expect(isMcpPromptHead("mcp")).toBe(false);
    expect(isMcpPromptHead("xmcp__a__b")).toBe(false);
    expect(isMcpPromptHead("mcp__a__b/c")).toBe(false);
    expect(isMcpPromptHead("mcp__a b__c")).toBe(false);
  });
  test("an MCP prompt head is command-shaped but not a Claudius registry command", () => {
    expect(isSlashCommandHead("mcp__srv__p")).toBe(true);
    expect(findSlashCommand("mcp__srv__p")).toBeUndefined();
  });
  test("a long hostile head is decided quickly", () => {
    const head = `mcp__${"_".repeat(50_000)}x`;
    const t0 = performance.now();
    isMcpPromptHead(head);
    expect(performance.now() - t0).toBeLessThan(200);
  });
});
