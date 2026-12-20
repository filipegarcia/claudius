/**
 * CC 2.1.334 parity — "Fixed /context drawing the compact buffer as used space
 * when auto-compact is off."
 *
 * The engine ships a reserved compaction buffer row in `getContextUsage()`'s
 * categories: `{ id: 'autocompact_buffer', name: 'Autocompact buffer' }` when
 * auto-compact is on and `{ id: 'compact_buffer', name: 'Compact buffer' }`
 * when it is off, both `kind: 'buffer'`. The /context stacked bar used to
 * treat every non-"free" row as used, so the buffer was drawn as a gray used
 * segment sorted among the real ones — and the free label (max − total) also
 * counted it as free, so bar and label disagreed.
 *
 * This module classifies each row (`used` | `buffer` | `free` | `deferred`)
 * and derives the bar's segments: colored `used` rows, the free filler, and a
 * single trailing reserved segment for the buffer — the CLI draws it at the
 * bar's trailing edge in both auto-compact modes.
 */

export type ContextRowKind = "used" | "buffer" | "free" | "deferred";

export type ContextBarCategory = {
  id?: string;
  name: string;
  tokens: number;
  color?: string;
  isDeferred?: boolean;
  /**
   * SDK 0.3.268 classification. Typed loosely so a later CLI's new value
   * falls through to the id/name fallbacks instead of failing to type-check.
   */
  kind?: string;
};

const FREE_IDS = new Set(["free_space"]);
const BUFFER_IDS = new Set(["autocompact_buffer", "compact_buffer"]);
const FREE_NAMES = new Set(["free space"]);
const BUFFER_NAMES = new Set(["autocompact buffer", "compact buffer"]);

/**
 * Classify one /context row. `kind` wins when it is a known value (the SDK's
 * doc comment says to classify on it, never on the localizable `name`); a CLI
 * that predates `kind` falls back to the stable `id`, then `isDeferred`, then
 * the English `name`.
 */
export function classifyContextCategory(c: ContextBarCategory): ContextRowKind {
  if (c.kind === "used" || c.kind === "buffer" || c.kind === "free" || c.kind === "deferred") {
    return c.kind;
  }
  if (c.id) {
    if (FREE_IDS.has(c.id)) return "free";
    if (BUFFER_IDS.has(c.id)) return "buffer";
  }
  if (c.isDeferred) return "deferred";
  if (!c.id) {
    const name = c.name.trim().toLowerCase();
    if (FREE_NAMES.has(name)) return "free";
    if (BUFFER_NAMES.has(name)) return "buffer";
  }
  return "used";
}

export type ContextBarModel<C extends ContextBarCategory> = {
  /** Rows that occupy the window, biggest first (zero-token rows dropped). */
  used: C[];
  /** Reserved compaction-buffer rows (normally exactly one). */
  buffer: C[];
  bufferTokens: number;
  /** Remaining window, excluding the reserved buffer. */
  freeTokens: number;
};

/**
 * Split categories into the bar's segments. `freeTokens` comes from the
 * `kind: 'free'` row when the engine reports one (the engine already nets the
 * buffer out of it); otherwise it is `max − total − buffer`, so the free
 * label never counts the reserve as free.
 */
export function buildContextBar<C extends ContextBarCategory>(
  categories: readonly C[],
  totalTokens: number,
  maxTokens: number,
): ContextBarModel<C> {
  const used: C[] = [];
  const buffer: C[] = [];
  let freeRowTokens: number | null = null;
  for (const c of categories) {
    switch (classifyContextCategory(c)) {
      case "used":
        if (c.tokens > 0) used.push(c);
        break;
      case "buffer":
        if (c.tokens > 0) buffer.push(c);
        break;
      case "free":
        freeRowTokens = (freeRowTokens ?? 0) + Math.max(0, c.tokens);
        break;
      case "deferred":
        // Out-of-window tool schemas — listed for awareness, excluded from
        // usage math (sdk.d.ts).
        break;
    }
  }
  used.sort((a, b) => b.tokens - a.tokens);
  const bufferTokens = buffer.reduce((sum, c) => sum + c.tokens, 0);
  const freeTokens =
    freeRowTokens ?? Math.max(0, maxTokens - totalTokens - bufferTokens);
  return { used, buffer, bufferTokens, freeTokens };
}

/**
 * CC 2.1.335 parity — "Fixed `/context` listing MCP tools as deferred after
 * the API endpoint had refused tool search".
 *
 * The engine adds an `mcp_tools_deferred` category only when MCP tool schemas
 * are actually deferred (deferred tokens > 0); the CLI shows the loaded /
 * deferred split only then. Claudius printed "deferred" for every MCP tool
 * whose `isLoaded` wasn't true — including `undefined` and every tool of a
 * session where tool search was refused and all schemas sit in the window.
 *
 * "deferred" only when deferral is active AND the tool is explicitly not
 * loaded. `system_tools_deferred` (also `kind: 'deferred'`) is about built-in
 * tools and does not count. A CLI that predates category ids falls back to
 * any row classified deferred.
 */
export function mcpToolDeferralActive(categories: readonly ContextBarCategory[]): boolean {
  if (categories.some((c) => c.id === "mcp_tools_deferred")) return true;
  if (categories.some((c) => c.id)) return false;
  return categories.some((c) => classifyContextCategory(c) === "deferred");
}

export function mcpToolLabel(
  tool: { isLoaded?: boolean },
  categories: readonly ContextBarCategory[],
): "loaded" | "deferred" {
  return tool.isLoaded === false && mcpToolDeferralActive(categories) ? "deferred" : "loaded";
}
