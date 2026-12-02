import { describe, expect, test } from "vitest";

import { buildContextBar, classifyContextCategory } from "@/lib/shared/context-bar";

/**
 * CC 2.1.334 parity — "Fixed /context drawing the compact buffer as used space
 * when auto-compact is off."
 */
describe("classifyContextCategory (CC 2.1.334)", () => {
  test("kind wins when present", () => {
    expect(classifyContextCategory({ id: "messages", name: "Messages", tokens: 1, kind: "used" })).toBe("used");
    expect(classifyContextCategory({ id: "compact_buffer", name: "Compact buffer", tokens: 1, kind: "buffer" })).toBe("buffer");
    expect(classifyContextCategory({ id: "free_space", name: "Free space", tokens: 1, kind: "free" })).toBe("free");
    expect(classifyContextCategory({ id: "mcp_tools_deferred", name: "MCP tools (deferred)", tokens: 1, kind: "deferred" })).toBe("deferred");
    // kind beats a contradicting name.
    expect(classifyContextCategory({ name: "Free space", tokens: 1, kind: "used" })).toBe("used");
  });

  test("falls back to the stable id when kind is missing", () => {
    expect(classifyContextCategory({ id: "free_space", name: "Espace libre", tokens: 1 })).toBe("free");
    expect(classifyContextCategory({ id: "autocompact_buffer", name: "x", tokens: 1 })).toBe("buffer");
    expect(classifyContextCategory({ id: "compact_buffer", name: "x", tokens: 1 })).toBe("buffer");
    expect(classifyContextCategory({ id: "messages", name: "Free space", tokens: 1 })).toBe("used");
  });

  test("falls back to isDeferred, then the English name", () => {
    expect(classifyContextCategory({ id: "system_tools_deferred", name: "x", tokens: 1, isDeferred: true })).toBe("deferred");
    expect(classifyContextCategory({ name: "Free space", tokens: 1 })).toBe("free");
    expect(classifyContextCategory({ name: "Autocompact buffer", tokens: 1 })).toBe("buffer");
    expect(classifyContextCategory({ name: "Compact buffer", tokens: 1 })).toBe("buffer");
    expect(classifyContextCategory({ name: "System prompt", tokens: 1 })).toBe("used");
  });

  test("an unknown future kind falls through to the fallbacks", () => {
    expect(classifyContextCategory({ id: "compact_buffer", name: "x", tokens: 1, kind: "mystery" })).toBe("buffer");
    expect(classifyContextCategory({ id: "new_row", name: "x", tokens: 1, kind: "mystery" })).toBe("used");
  });
});

describe("buildContextBar (CC 2.1.334)", () => {
  const AUTO_OFF = [
    { id: "system_prompt", name: "System prompt", tokens: 4000, color: "claude", kind: "used" },
    { id: "messages", name: "Messages", tokens: 8000, color: "text", kind: "used" },
    { id: "mcp_tools_deferred", name: "MCP tools (deferred)", tokens: 900, color: "inactive", kind: "deferred", isDeferred: true },
    { id: "compact_buffer", name: "Compact buffer", tokens: 3000, color: "inactive", kind: "buffer" },
    { id: "free_space", name: "Free space", tokens: 185_000, color: "inactive", kind: "free" },
  ];

  test("the compact buffer is not a used segment", () => {
    const bar = buildContextBar(AUTO_OFF, 12_000, 200_000);
    expect(bar.used.map((c) => c.id)).toEqual(["messages", "system_prompt"]);
    expect(bar.buffer.map((c) => c.id)).toEqual(["compact_buffer"]);
    expect(bar.bufferTokens).toBe(3000);
  });

  test("free comes from the free row, not max − total", () => {
    const bar = buildContextBar(AUTO_OFF, 12_000, 200_000);
    expect(bar.freeTokens).toBe(185_000);
  });

  test("without a free row, free nets out the buffer", () => {
    const rows = AUTO_OFF.filter((c) => c.kind !== "free");
    expect(buildContextBar(rows, 12_000, 200_000).freeTokens).toBe(185_000);
    // Clamped at zero when the window is overfull.
    expect(buildContextBar(rows, 199_000, 200_000).freeTokens).toBe(0);
  });

  test("autocompact buffer (auto-compact on) is classified the same way", () => {
    const rows = AUTO_OFF.map((c) =>
      c.id === "compact_buffer" ? { ...c, id: "autocompact_buffer", name: "Autocompact buffer", tokens: 33_000 } : c,
    );
    const bar = buildContextBar(rows, 12_000, 200_000);
    expect(bar.used.some((c) => c.kind === "buffer")).toBe(false);
    expect(bar.bufferTokens).toBe(33_000);
  });

  test("an older CLI without kind or id still separates the buffer by name", () => {
    const rows = AUTO_OFF.map(({ name, tokens, color }) => ({ name, tokens, color }));
    const bar = buildContextBar(rows, 12_000, 200_000);
    expect(bar.buffer.map((c) => c.name)).toEqual(["Compact buffer"]);
    expect(bar.used.map((c) => c.name)).not.toContain("Compact buffer");
    expect(bar.used.map((c) => c.name)).not.toContain("Free space");
    expect(bar.freeTokens).toBe(185_000);
  });

  test("zero-token rows are dropped", () => {
    const bar = buildContextBar(
      [
        { name: "Skills", tokens: 0, kind: "used" },
        { name: "Compact buffer", tokens: 0, kind: "buffer" },
      ],
      0,
      1000,
    );
    expect(bar.used).toEqual([]);
    expect(bar.buffer).toEqual([]);
    expect(bar.bufferTokens).toBe(0);
    expect(bar.freeTokens).toBe(1000);
  });
});
