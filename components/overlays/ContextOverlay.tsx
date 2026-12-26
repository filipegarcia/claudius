"use client";

import { useEffect, useState } from "react";
import { AlertTriangle } from "lucide-react";
import { Overlay } from "./Overlay";
import { isContextWindowExceeded } from "@/lib/shared/context-overflow";
import { buildContextBar, classifyContextCategory, mcpToolLabel } from "@/lib/shared/context-bar";

type ContextResponse = {
  categories: {
    /**
     * SDK 0.3.304 — stable row id ('system_prompt', 'mcp_instructions',
     * 'skills', 'messages', …). Unlike `name` it is not localizable prose, so
     * it is used as the React key and the per-row test id. Optional: absent
     * from a CLI that predates it; the SDK warns a later CLI may add values,
     * so this is typed as `string` and never switched on exhaustively.
     */
    id?: string;
    name: string;
    tokens: number;
    color: string;
    isDeferred?: boolean;
    /**
     * SDK 0.3.268 — classification of this row: 'used' occupies the window,
     * 'free' is the remaining window, 'buffer' is the compaction reserve,
     * 'deferred' rows are out-of-window tool schemas. The SDK's own doc
     * comment says to classify on this, never on `name` (which is
     * English/localizable prose). Optional so a CLI that predates the field
     * still round-trips — `classifyContextCategory` falls back to `id`/`name`.
     */
    kind?: "used" | "free" | "buffer" | "deferred";
  }[];
  totalTokens: number;
  maxTokens: number;
  rawMaxTokens: number;
  percentage: number;
  gridRows: { color: string; isFilled: boolean; categoryName: string; tokens: number; percentage: number; squareFullness: number }[][];
  model: string;
  memoryFiles: { path: string; type: string; tokens: number }[];
  mcpTools: { name: string; serverName: string; tokens: number; isLoaded?: boolean }[];
  /**
   * SDK 0.3.304 — the 'mcp_instructions' row broken down by server. Only the
   * row's total is measured; each server's share is estimated from the length
   * of its instruction text. Present only when the CLI answers on its own
   * stdio, so absent/empty → the section is simply not rendered.
   */
  mcpInstructions?: { serverName: string; tokens: number }[];
  /**
   * Custom agents' context cost. SDK 0.3.304 added `pluginId` (providing
   * plugin) and `path` (agent file on the CLI's machine); both stdio-only.
   */
  agents?: { agentType: string; source: string; pluginId?: string; path?: string; tokens: number }[];
  deferredBuiltinTools?: { name: string; tokens: number; isLoaded: boolean }[];
  // CC 2.1.261 parity ("/skill-doctor"). Per-skill token cost, already
  // computed by the SDK's getContextUsage() but not rendered until now.
  // `totalSkills` can exceed `skillFrontmatter.length` — skills that
  // contribute zero tokens (or aren't loaded into this session) are
  // counted but not itemized.
  skills?: {
    totalSkills: number;
    includedSkills: number;
    tokens: number;
    skillFrontmatter: {
      name: string;
      source: string;
      tokens: number;
      /** SDK 0.3.304 — providing plugin's name (not unique across marketplaces). */
      pluginName?: string;
      /** SDK 0.3.304 — providing plugin's id (name + marketplace); stdio-only. */
      pluginId?: string;
      /** SDK 0.3.304 — absolute path of the skill file on the CLI's machine; stdio-only. */
      path?: string;
    }[];
  };
  // CC 2.1.261 (H4) — names of skills invoked in the last 7 days (from the
  // SDK's usage behaviors). `null`/absent = signal unavailable → no "unused"
  // badge is shown (unknown ≠ unused).
  weeklyUsedSkills?: string[] | null;
};

function fmtTokens(n: number): string {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return `${(n / 1000).toFixed(1)}K`;
  return `${(n / 1_000_000).toFixed(2)}M`;
}

/**
 * Feature flag for the experimental token-grid renderer (see comment at
 * the call site). Hoisted to module scope so TypeScript treats it as a
 * proper boolean rather than collapsing the gated JSX into a known-dead
 * branch — the latter strips narrowing on `data` inside the block.
 */
const RENDER_GRID: boolean = false;

/**
 * The SDK ships theme tokens (e.g. `"promptBorder"`, `"inactive"`, `"claude"`,
 * `"purple_FOR_SUBAGENTS_ONLY"`) instead of CSS color strings. Setting
 * `background: promptBorder` is invalid CSS and renders as transparent —
 * which is exactly the "empty bar" symptom users were seeing. Map every known
 * token to a dark-theme-friendly hex value, fall back to a name-hash palette
 * for anything unrecognized, and only pass through `c.color` if it parses as
 * a real CSS color (hex / rgb / rgba).
 */
const COLOR_TOKEN_MAP: Record<string, string> = {
  claude: "#d97757", // Claude brand orange — matches --accent
  warning: "#f5a524", // amber
  permission: "#7c9ef4", // soft blue
  inactive: "#6b7280", // mid gray, still visible on --panel-2
  promptBorder: "#3a3a44",
  purple_FOR_SUBAGENTS_ONLY: "#a78bfa",
  text: "#e5e7eb",
  error: "#ef4444",
  success: "#22c55e",
  info: "#38bdf8",
};

const FALLBACK_PALETTE = [
  "#60a5fa", "#34d399", "#fbbf24", "#f472b6", "#a78bfa",
  "#fb923c", "#22d3ee", "#f87171", "#a3e635", "#e879f9",
];

function isCssColor(s: string): boolean {
  // Cheap accept for things that already are CSS-valid: hex (#abc / #aabbcc /
  // #aabbccdd), rgb()/rgba(), hsl(). Named CSS colors like "red" also work but
  // the SDK doesn't use bare names — it uses theme tokens — so we don't try
  // to enumerate the X11 list here.
  if (/^#([0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(s)) return true;
  if (/^rgba?\(/i.test(s)) return true;
  if (/^hsla?\(/i.test(s)) return true;
  return false;
}

function hashIndex(s: string, mod: number): number {
  let h = 0;
  for (let i = 0; i < s.length; i++) h = (h * 31 + s.charCodeAt(i)) | 0;
  return Math.abs(h) % mod;
}

function colorForCategory(name: string, sdkColor: string | undefined): string {
  if (sdkColor && isCssColor(sdkColor)) return sdkColor;
  if (sdkColor && COLOR_TOKEN_MAP[sdkColor]) return COLOR_TOKEN_MAP[sdkColor];
  return FALLBACK_PALETTE[hashIndex(name, FALLBACK_PALETTE.length)];
}

type Props = {
  sessionId: string | null;
  onClose: () => void;
};

export function ContextOverlay({ sessionId, onClose }: Props) {
  const [data, setData] = useState<ContextResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

  // Flip loading true the moment the session id changes — runs in
  // render so it stays out of the fetch effect's body (Pattern C).
  // https://react.dev/reference/react/useState#storing-information-from-previous-renders
  const [lastSessionId, setLastSessionId] = useState(sessionId);
  if (lastSessionId !== sessionId) {
    setLastSessionId(sessionId);
    if (sessionId) setLoading(true);
  }

  useEffect(() => {
    if (!sessionId) return;
    const controller = new AbortController();
    fetch(`/api/sessions/${sessionId}/context`, { signal: controller.signal })
      .then(async (r) => {
        if (!r.ok) throw new Error(`HTTP ${r.status}`);
        return (await r.json()) as ContextResponse;
      })
      .then((d) => {
        setData(d);
        setError(null);
      })
      .catch((err: unknown) => {
        if (err instanceof DOMException && err.name === "AbortError") return;
        setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (!controller.signal.aborted) setLoading(false);
      });
    return () => controller.abort();
  }, [sessionId]);

  return (
    <Overlay title="Context window" subtitle={`/context · ${data?.model ?? ""}`} onClose={onClose} width={760}>
      {loading && <div className="px-4 py-6 text-center text-sm text-[var(--muted)]">Loading…</div>}
      {error && <div className="px-4 py-6 text-center text-sm text-red-400">{error}</div>}
      {data && (
        <div className="space-y-5 px-4 py-4">
          {/* CC 2.1.216 (F6) — the overlay warns when usage is over the
              context window, mirroring the in-chat ContextWarningBanner
              (shared `> 100` boundary). Without this the overlay showed a
              bare "N%" with no indication the window had been exceeded. */}
          {isContextWindowExceeded(data.percentage) && (
            <div
              data-testid="context-overlay-exceeded"
              className="flex items-start gap-2 rounded-md border border-red-500/40 bg-red-500/10 px-3 py-2 text-[12px] text-red-100 light-theme:text-red-800"
            >
              <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-red-400" />
              <span>
                <span className="font-medium">
                  Context window exceeded — {Math.round(data.percentage)}% full
                </span>{" "}
                <span className="opacity-80">
                  — over the model&apos;s context limit. Run{" "}
                  <span className="font-mono">/compact</span> to summarize, or{" "}
                  <span className="font-mono">/clear</span> to start fresh, to continue.
                </span>
              </span>
            </div>
          )}
          <div>
            <div className="mb-2 flex items-baseline justify-between text-[11px] text-[var(--muted)]">
              <span>
                <span className="font-mono text-sm text-[var(--foreground)]">{fmtTokens(data.totalTokens)}</span> /{" "}
                {fmtTokens(data.maxTokens)} tokens · {data.percentage}%
              </span>
              <span>
                raw cap {fmtTokens(data.rawMaxTokens)}
              </span>
            </div>
            <StackedBar
              categories={data.categories}
              totalTokens={data.totalTokens}
              maxTokens={data.maxTokens}
            />
            {/*
              The SDK ships a `gridRows` mosaic shape — each cell colored
              by category with opacity reflecting fill level. In the
              current build it returns rows whose cells all have
              `isFilled: false`, which renders as an invisible grid
              (unfilled cells use a near-transparent backdrop). Keeping
              the renderer here so we can re-enable when the upstream
              data is reliable; gate kept for safety.
              The `false &&` short-circuit confuses TS's narrowing inside
              this `{data && (…)}` block, so we route through a typed
              constant flag instead of a bare literal.
            */}
            {RENDER_GRID && hasRenderableGrid(data.gridRows) && (
              <Grid grid={data.gridRows} />
            )}
          </div>
          <Section title="Categories">
            <ul className="grid grid-cols-1 gap-1 text-xs sm:grid-cols-2">
              {data.categories.map((c) => {
                // CC 2.1.334 parity — the compaction reserve is not used
                // space: tag it "reserved" with the bar's hatched swatch
                // (likewise "free" / "deferred") so the legend agrees with
                // the bar instead of listing it like a used row.
                const kind = classifyContextCategory(c);
                return (
                  <li
                    key={c.id ?? c.name}
                    data-testid="context-category-row"
                    data-category-id={c.id}
                    data-kind={kind}
                    className="flex items-center gap-2 rounded-md bg-[var(--panel-2)]/40 px-2 py-1"
                  >
                    {kind === "buffer" ? (
                      <span className="h-2 w-2 shrink-0 rounded-sm border border-[var(--border)] bg-[repeating-linear-gradient(-45deg,rgba(107,114,128,0.6)_0_1px,transparent_1px_3px)]" />
                    ) : (
                      <span
                        className="h-2 w-2 shrink-0 rounded-sm"
                        style={{ background: colorForCategory(c.name, c.color) }}
                      />
                    )}
                    <span className={`flex-1 truncate ${kind === "used" ? "" : "text-[var(--muted)]"}`}>{c.name}</span>
                    {kind !== "used" && (
                      <span
                        data-testid="context-category-kind"
                        className="shrink-0 rounded bg-[var(--panel-2)] px-1 text-[9px] uppercase tracking-wide text-[var(--muted)]"
                      >
                        {kind === "buffer" ? "reserved" : kind}
                      </span>
                    )}
                    <span className="font-mono text-[var(--muted)]">{fmtTokens(c.tokens)}</span>
                  </li>
                );
              })}
            </ul>
          </Section>
          {data.memoryFiles.length > 0 && (
            <Section title={`Memory files (${data.memoryFiles.length})`}>
              <ul className="space-y-1 text-xs">
                {data.memoryFiles.map((f) => (
                  <li key={f.path} className="flex items-baseline justify-between gap-2 rounded-md bg-[var(--panel-2)]/40 px-2 py-1">
                    <span className="truncate font-mono">{f.path}</span>
                    <span className="text-[var(--muted)]">
                      {f.type} · {fmtTokens(f.tokens)}
                    </span>
                  </li>
                ))}
              </ul>
            </Section>
          )}
          {data.mcpTools.length > 0 && (
            <Section title={`MCP tools (${data.mcpTools.length})`}>
              <ul className="space-y-1 text-xs" data-testid="context-mcp-tools">
                {data.mcpTools.map((t) => (
                  <li
                    key={`${t.serverName}/${t.name}`}
                    data-testid="context-mcp-tool-row"
                    className="flex items-baseline justify-between gap-2 rounded-md bg-[var(--panel-2)]/40 px-2 py-1"
                  >
                    <span className="truncate font-mono">
                      {t.serverName}.{t.name}
                    </span>
                    <span className="text-[var(--muted)]">
                      {/* CC 2.1.335 — "deferred" only while MCP deferral is active. */}
                      <span data-testid="context-mcp-tool-label">{mcpToolLabel(t, data.categories)}</span> ·{" "}
                      {fmtTokens(t.tokens)}
                    </span>
                  </li>
                ))}
              </ul>
            </Section>
          )}
          {data.mcpInstructions && data.mcpInstructions.length > 0 && (
            <Section title={`MCP server instructions (${data.mcpInstructions.length})`}>
              <p className="mb-2 text-[10px] text-[var(--muted)]">
                Each server&apos;s estimated share of the &ldquo;MCP instructions&rdquo; row, sorted by cost.
              </p>
              <ul className="space-y-1 text-xs" data-testid="mcp-instructions-list">
                {[...data.mcpInstructions]
                  .sort((a, b) => b.tokens - a.tokens)
                  .map((m) => (
                    <li
                      key={m.serverName}
                      data-testid="mcp-instructions-row"
                      className="flex items-baseline justify-between gap-2 rounded-md bg-[var(--panel-2)]/40 px-2 py-1"
                    >
                      <span className="truncate font-mono">{m.serverName}</span>
                      <span className="text-[var(--muted)]">~{fmtTokens(m.tokens)}</span>
                    </li>
                  ))}
              </ul>
            </Section>
          )}
          {data.agents && data.agents.length > 0 && (
            <Section title={`Custom agents (${data.agents.length})`}>
              <ul className="space-y-1 text-xs" data-testid="agent-cost-list">
                {[...data.agents]
                  .sort((a, b) => b.tokens - a.tokens)
                  .map((a) => (
                    <li
                      key={`${a.source}/${a.pluginId ?? ""}/${a.agentType}`}
                      data-testid="agent-cost-row"
                      title={a.path}
                      className="flex items-baseline justify-between gap-2 rounded-md bg-[var(--panel-2)]/40 px-2 py-1"
                    >
                      <span className="truncate font-mono">{a.agentType}</span>
                      <span className="text-[var(--muted)]">
                        {a.source}
                        {a.pluginId && <span data-testid="agent-plugin-id"> ({a.pluginId})</span>} ·{" "}
                        {fmtTokens(a.tokens)}
                      </span>
                    </li>
                  ))}
              </ul>
            </Section>
          )}
          {data.skills && data.skills.skillFrontmatter.length > 0 && (
            <Section title={`Skills (${data.skills.includedSkills}/${data.skills.totalSkills} loaded · ${fmtTokens(data.skills.tokens)})`}>
              <p className="mb-2 text-[10px] text-[var(--muted)]">
                Sorted by context cost — the priciest, least-essential skills to prune are usually at the top.
                {Array.isArray(data.weeklyUsedSkills) && (
                  <> Skills unused in the last 7 days are flagged.</>
                )}
              </p>
              <ul className="space-y-1 text-xs" data-testid="skill-cost-list">
                {[...data.skills.skillFrontmatter]
                  .sort((a, b) => b.tokens - a.tokens)
                  .map((s) => {
                    // CC 2.1.261 (H4) — only flag "unused" when the weekly
                    // signal is actually present (unknown ≠ unused).
                    const unused =
                      Array.isArray(data.weeklyUsedSkills) &&
                      !data.weeklyUsedSkills.some((u) => u.toLowerCase() === s.name.toLowerCase());
                    return (
                      <li
                        key={`${s.source}/${s.pluginId ?? ""}/${s.name}`}
                        data-testid="skill-cost-row"
                        title={s.path}
                        className="flex items-baseline justify-between gap-2 rounded-md bg-[var(--panel-2)]/40 px-2 py-1"
                      >
                        <span className="flex min-w-0 items-center gap-1.5 truncate">
                          <span className="truncate font-mono">/{s.name}</span>
                          {unused && (
                            <span
                              data-testid="skill-unused-badge"
                              className="shrink-0 rounded bg-amber-500/15 px-1 text-[9px] uppercase tracking-wide text-amber-400"
                              title="Not invoked in the last 7 days — a prune candidate"
                            >
                              unused 7d
                            </span>
                          )}
                        </span>
                        <span className="text-[var(--muted)]">
                          {s.source}
                          {s.pluginName && (
                            <span data-testid="skill-plugin-name" title={s.pluginId}>
                              {" "}
                              ({s.pluginName})
                            </span>
                          )}{" "}
                          · {fmtTokens(s.tokens)}
                        </span>
                      </li>
                    );
                  })}
              </ul>
            </Section>
          )}
          {data.deferredBuiltinTools && data.deferredBuiltinTools.length > 0 && (
            <Section title="Deferred built-in tools">
              <ul className="space-y-1 text-xs">
                {data.deferredBuiltinTools.map((t) => (
                  <li key={t.name} className="flex items-baseline justify-between gap-2 rounded-md bg-[var(--panel-2)]/40 px-2 py-1">
                    <span className="truncate font-mono">{t.name}</span>
                    <span className="text-[var(--muted)]">
                      {t.isLoaded ? "loaded" : "deferred"} · {fmtTokens(t.tokens)}
                    </span>
                  </li>
                ))}
              </ul>
            </Section>
          )}
        </div>
      )}
    </Overlay>
  );
}

/**
 * The SDK *should* deliver a non-trivial mosaic in `gridRows` — rows × cells
 * with at least one cell each. Some builds return empty rows (or no rows at
 * all), in which case we fall back to a horizontal stacked bar from the
 * category totals so the box is never blank.
 */
function hasRenderableGrid(grid: ContextResponse["gridRows"]): boolean {
  if (!Array.isArray(grid) || grid.length === 0) return false;
  return grid.some((row) => Array.isArray(row) && row.length > 0);
}

function StackedBar({
  categories,
  totalTokens,
  maxTokens,
}: {
  categories: ContextResponse["categories"];
  totalTokens: number;
  maxTokens: number;
}) {
  const denom = Math.max(maxTokens, totalTokens, 1);
  const used = Math.min(1, totalTokens / denom);
  // CC 2.1.334 parity — "Fixed /context drawing the compact buffer as used
  // space when auto-compact is off." Classify rows on `kind` (SDK 0.3.268;
  // id/name fallbacks for an older CLI): only `used` rows get colored
  // segments, the compaction reserve ('autocompact_buffer' when auto-compact
  // is on, 'compact_buffer' when off) becomes one trailing reserved segment
  // after the free filler — the CLI draws it there in both modes — and
  // `deferred` rows stay out of the bar entirely. Free comes from the
  // `kind: 'free'` row, so the label no longer counts the reserve as free.
  const { used: usedCategories, buffer, bufferTokens, freeTokens } = buildContextBar(
    categories,
    totalTokens,
    maxTokens,
  );
  const bufferName = buffer.map((c) => c.name).join(" + ");
  return (
    <div className="rounded-md border border-[var(--border)] bg-[var(--panel)]/40 p-4">
      <div
        data-testid="context-bar"
        className="relative flex h-12 w-full overflow-hidden rounded-md bg-[var(--panel-2)]/40"
        role="img"
        aria-label={
          bufferTokens > 0
            ? `${Math.round(used * 100)} percent of context used, ${bufferTokens.toLocaleString()} tokens reserved`
            : `${Math.round(used * 100)} percent of context used`
        }
      >
        {usedCategories.map((c) => {
          const share = c.tokens / denom;
          return (
            <div
              key={c.id ?? c.name}
              data-testid="context-bar-segment"
              data-kind={classifyContextCategory(c)}
              data-category-id={c.id}
              title={`${c.name} · ${c.tokens.toLocaleString()} tok (${Math.round((c.tokens / Math.max(totalTokens, 1)) * 100)}% of used)`}
              style={{ background: colorForCategory(c.name, c.color), width: `${share * 100}%` }}
              className="h-full hover:brightness-125 transition"
            />
          );
        })}
        {freeTokens > 0 && (
          <div
            data-testid="context-bar-free"
            title={`Free space · ${freeTokens.toLocaleString()} tok`}
            className="h-full flex-1 bg-[repeating-linear-gradient(45deg,transparent_0_6px,rgba(255,255,255,0.04)_6px_12px)]"
          />
        )}
        {bufferTokens > 0 && (
          <div
            data-testid="context-bar-buffer"
            title={`${bufferName} · ${bufferTokens.toLocaleString()} tok (reserved)`}
            style={{ width: `${(bufferTokens / denom) * 100}%` }}
            className="h-full shrink-0 border-l border-[var(--border)] bg-[repeating-linear-gradient(-45deg,rgba(107,114,128,0.35)_0_3px,rgba(107,114,128,0.12)_3px_6px)]"
          />
        )}
      </div>
      <div className="mt-2 flex items-baseline justify-between text-[10px] text-[var(--muted)]">
        <span>
          <span className="text-[var(--foreground)] font-mono">{Math.round(used * 100)}%</span> used &middot;{" "}
          {fmtTokens(totalTokens)} / {fmtTokens(maxTokens)} tokens
        </span>
        <span>
          {bufferTokens > 0 && (
            <span data-testid="context-bar-buffer-label">
              {fmtTokens(bufferTokens)} reserved &middot;{" "}
            </span>
          )}
          <span data-testid="context-bar-free-label">{fmtTokens(freeTokens)} free</span>
        </span>
      </div>
    </div>
  );
}

function Grid({ grid }: { grid: ContextResponse["gridRows"] }) {
  if (grid.length === 0) return null;
  return (
    <div className="overflow-hidden rounded-md border border-[var(--border)] bg-[var(--panel)]/40 p-2">
      <div className="grid gap-[2px]" style={{ gridTemplateRows: `repeat(${grid.length}, 14px)` }}>
        {grid.map((row, ri) => (
          <div key={ri} className="grid gap-[2px]" style={{ gridTemplateColumns: `repeat(${row.length}, 14px)` }}>
            {row.map((cell, ci) => (
              <div
                key={ci}
                title={`${cell.categoryName} · ${cell.tokens.toLocaleString()} tok`}
                className="rounded-[2px]"
                style={{
                  background: cell.isFilled
                    ? colorForCategory(cell.categoryName, cell.color)
                    : "color-mix(in oklab, var(--panel-2) 80%, transparent)",
                  opacity: cell.isFilled ? Math.max(0.35, cell.squareFullness || 1) : 0.4,
                }}
              />
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section>
      <h3 className="mb-2 text-[10px] font-medium uppercase tracking-wide text-[var(--muted)]">{title}</h3>
      {children}
    </section>
  );
}
