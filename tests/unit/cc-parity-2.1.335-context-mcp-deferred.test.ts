import { describe, expect, test } from "vitest";
import { mcpToolDeferralActive, mcpToolLabel, type ContextBarCategory } from "@/lib/shared/context-bar";

/**
 * CC 2.1.335 — "Fixed `/context` listing MCP tools as deferred after the API
 * endpoint had refused tool search". The engine adds an `mcp_tools_deferred`
 * row only when MCP schemas are deferred; without it every tool is loaded.
 */

const USED: ContextBarCategory[] = [
  { id: "system_prompt", name: "System prompt", tokens: 4000, kind: "used" },
  { id: "mcp_tools", name: "MCP tools", tokens: 9000, kind: "used" },
  { id: "free_space", name: "Free space", tokens: 150_000, kind: "free" },
];
const MCP_DEFERRED: ContextBarCategory = {
  id: "mcp_tools_deferred",
  name: "MCP tools (deferred)",
  tokens: 1800,
  kind: "deferred",
  isDeferred: true,
};
const SYSTEM_DEFERRED: ContextBarCategory = {
  id: "system_tools_deferred",
  name: "System tools (deferred)",
  tokens: 1200,
  kind: "deferred",
  isDeferred: true,
};

describe("mcpToolLabel", () => {
  test("no deferred MCP row (tool search refused): isLoaded false still reads loaded", () => {
    expect(mcpToolLabel({ isLoaded: false }, USED)).toBe("loaded");
    expect(mcpToolLabel({}, USED)).toBe("loaded");
    expect(mcpToolLabel({ isLoaded: true }, USED)).toBe("loaded");
  });

  test("deferral active: only isLoaded === false is deferred", () => {
    const cats = [...USED, MCP_DEFERRED];
    expect(mcpToolLabel({ isLoaded: false }, cats)).toBe("deferred");
    expect(mcpToolLabel({ isLoaded: true }, cats)).toBe("loaded");
    // undefined is not proof of deferral.
    expect(mcpToolLabel({}, cats)).toBe("loaded");
  });

  test("built-in tool deferral alone does not defer MCP tools", () => {
    const cats = [...USED, SYSTEM_DEFERRED];
    expect(mcpToolDeferralActive(cats)).toBe(false);
    expect(mcpToolLabel({ isLoaded: false }, cats)).toBe("loaded");
  });

  test("a CLI that predates category ids falls back to any deferred row", () => {
    const legacy: ContextBarCategory[] = [
      { name: "System prompt", tokens: 4000 },
      { name: "MCP tools (deferred)", tokens: 1800, isDeferred: true },
    ];
    expect(mcpToolDeferralActive(legacy)).toBe(true);
    expect(mcpToolLabel({ isLoaded: false }, legacy)).toBe("deferred");
    expect(mcpToolLabel({ isLoaded: false }, [{ name: "System prompt", tokens: 4000 }])).toBe("loaded");
  });
});
