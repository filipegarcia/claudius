"use client";

import { useCallback, useEffect, useState } from "react";

export type Scope = "user" | "project" | "project-claude" | "local";

export type ScopeFile = {
  scope: Scope;
  path: string;
  exists: boolean;
  content: string;
  /** Mirrors `lib/server/claudemd.ts` — false when a save is expected to fail (read-only file/dir). */
  writable: boolean;
  /** Mirrors `lib/server/claudemd.ts` — set when "project" resolved to AGENTS.md. */
  usingAgentsFallback?: boolean;
  /** Mirrors `lib/server/claudemd.ts` — `~`-abbreviated path, "user" scope only. */
  displayPath?: string;
  /** Mirrors `lib/server/claudemd.ts` (CC 2.1.349) — `~/.claude` instruction
   * files the engine ignores because `CLAUDE_CONFIG_DIR` points elsewhere. */
  strandedDefaults?: string[];
  /** With `strandedDefaults`: the `~`-relative config folder in use. */
  configDirDisplay?: string;
  /** Mirrors `lib/server/claudemd.ts` (CC 2.1.352) — `CLAUDE_CONFIG_DIR`
   * starts with `~`, which isn't expanded. */
  configDirTilde?: { value: string; suggested?: string };
  /**
   * Mirrors `lib/server/claudemd.ts` (CC 2.1.335) — the file's encoding.
   * UTF-8 / UTF-8+BOM / UTF-16LE round-trip; "unsupported" can't be saved.
   */
  encoding?: "utf-8" | "utf-8-bom" | "utf-16le" | "unsupported";
  encodingLabel?: string;
  /** False when the encoding can't be round-tripped — open read-only, show `readOnlyReason`. */
  editable?: boolean;
  readOnlyReason?: string;
};

export type ResolvedSegment = {
  scope: Scope | "import";
  source: string;
  content: string;
  depth: number;
};

export type ResolvedHierarchy = {
  cwd: string;
  scopes: Array<{ scope: Scope; path: string; exists: boolean; segments: ResolvedSegment[] }>;
  totalChars: number;
};

/**
 * Load the resolved CLAUDE.md hierarchy for `cwd`. Pattern matches `useCost`
 * (refetchTrigger + AbortController + setState-in-callback).
 */
export function useClaudeMd(cwd: string | null) {
  const [scopes, setScopes] = useState<ScopeFile[]>([]);
  const [resolved, setResolved] = useState<ResolvedHierarchy | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [refetchTrigger, setRefetchTrigger] = useState(0);

  useEffect(() => {
    if (!cwd) return;
    const controller = new AbortController();
    const qs = `?cwd=${encodeURIComponent(cwd)}`;

    Promise.all([
      fetch(`/api/claudemd${qs}`, { signal: controller.signal }),
      fetch(`/api/claudemd${qs}&resolved=1`, { signal: controller.signal }),
    ])
      .then(async ([aRes, rRes]) => {
        if (!aRes.ok) throw new Error(`HTTP ${aRes.status}`);
        const a = (await aRes.json()) as { scopes: ScopeFile[] };
        const r = rRes.ok ? ((await rRes.json()) as ResolvedHierarchy) : null;
        return { a, r };
      })
      .then(({ a, r }) => {
        setScopes(a.scopes);
        if (r) setResolved(r);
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
  }, [cwd, refetchTrigger]);

  const refresh = useCallback(() => {
    setLoading(true);
    setRefetchTrigger((n) => n + 1);
  }, []);

  const save = useCallback(
    async (
      scope: Scope,
      content: string,
    ): Promise<{ ok: true } | { ok: false; status: number; error: string }> => {
      if (!cwd) return { ok: false, status: 0, error: "no cwd" };
      let res: Response;
      try {
        res = await fetch("/api/claudemd", {
          method: "PUT",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ scope, cwd, content }),
        });
      } catch (err) {
        return { ok: false, status: 0, error: err instanceof Error ? err.message : String(err) };
      }
      if (!res.ok) {
        const err = (await res.json().catch(() => ({}))) as { error?: string };
        return { ok: false, status: res.status, error: err.error ?? `HTTP ${res.status}` };
      }
      refresh();
      return { ok: true };
    },
    [cwd, refresh],
  );

  return { scopes, resolved, loading, error, refresh, save };
}
