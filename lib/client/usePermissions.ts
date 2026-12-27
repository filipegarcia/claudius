"use client";

import { useCallback, useEffect, useRef, useState } from "react";

export type RuleKind = "allow" | "ask" | "deny";
export type Scope = "user" | "project" | "local";

export type ScopedRules = Record<
  Scope,
  {
    allow: string[];
    ask: string[];
    deny: string[];
    blockReadsOutsideWorkingDirectories: boolean;
    blockWritesOutsideWorkingDirectories: boolean;
    /** CC 2.1.319 — only meaningful (and only offered) on the `user` scope. */
    denyInsteadOfPrompting: boolean;
  }
>;

const EMPTY: ScopedRules = {
  user: { allow: [], ask: [], deny: [], blockReadsOutsideWorkingDirectories: false, blockWritesOutsideWorkingDirectories: false, denyInsteadOfPrompting: false },
  project: { allow: [], ask: [], deny: [], blockReadsOutsideWorkingDirectories: false, blockWritesOutsideWorkingDirectories: false, denyInsteadOfPrompting: false },
  local: { allow: [], ask: [], deny: [], blockReadsOutsideWorkingDirectories: false, blockWritesOutsideWorkingDirectories: false, denyInsteadOfPrompting: false },
};

/**
 * `GET /api/settings/permissions` for a workspace root: `?cwd=` names it, as
 * `useSettings` does; `""` (no workspace) sends none, and the server reads
 * its own directory.
 */
export function permissionsUrl(cwd: string): string {
  return `/api/settings/permissions${cwd ? `?cwd=${encodeURIComponent(cwd)}` : ""}`;
}

/**
 * A `POST /api/settings/permissions` body, in the key order the Rust port
 * sends (rust/TODO.md U13g2): the scope, then the workspace root the
 * Project and Local files live under, then the change (`ruleDelta` or
 * `patch`). The Account (user) scope is `~/.claude/settings.json` whatever
 * the workspace, so it sends no `cwd`; nor does an empty / unknown root, so
 * the route keeps its own fallback (CC 2.1.354).
 */
export function permissionsBody(
  scope: Scope,
  cwd: string,
  change: { ruleDelta: { kind: RuleKind; add?: string[]; remove?: string[] } } | { patch: Record<string, unknown> },
): string {
  return JSON.stringify({ scope, cwd: scope === "user" || !cwd ? undefined : cwd, ...change });
}

/**
 * Load the per-scope permission rules. Pattern matches `useCost`
 * (refetchTrigger + AbortController + setState-in-callback).
 *
 * CC 2.1.354 — "Fixed /permissions sometimes showing none of a project's
 * saved rules in an open session". `cwd` is the active workspace's root
 * (`useActiveCwd()`); `null` means "still loading, don't fetch yet". Every
 * request carries it. Before, none did, so the route resolved the Project
 * and Local scopes against the server's `process.cwd()` — the app folder in
 * the packaged build — and showed (and wrote) that folder's rules instead
 * of the workspace's.
 */
export function usePermissions(cwd: string | null) {
  const [rules, setRules] = useState<ScopedRules>(EMPTY);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  // CC 2.1.326 — a failed save keeps its message through the rollback
  // refetch (which clears `error` on success); only a later successful save
  // clears it. Without this the rule vanished and so did the warning.
  const [saveError, setSaveError] = useState<string | null>(null);
  const [refetchTrigger, setRefetchTrigger] = useState(0);
  // The workspace currently shown, for responses that land after a switch.
  const cwdRef = useRef(cwd);
  useEffect(() => {
    cwdRef.current = cwd;
  }, [cwd]);

  useEffect(() => {
    if (cwd == null) return;
    const controller = new AbortController();

    fetch(permissionsUrl(cwd), { signal: controller.signal })
      .then(async (res) => {
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        return (await res.json()) as Record<
          Scope,
          {
            allow?: string[];
            ask?: string[];
            deny?: string[];
            blockReadsOutsideWorkingDirectories?: boolean;
            blockWritesOutsideWorkingDirectories?: boolean;
            denyInsteadOfPrompting?: boolean;
          }
        >;
      })
      .then((data) => {
        const normalized: ScopedRules = {
          user: {
            allow: data.user?.allow ?? [],
            ask: data.user?.ask ?? [],
            deny: data.user?.deny ?? [],
            blockReadsOutsideWorkingDirectories: data.user?.blockReadsOutsideWorkingDirectories ?? false,
            blockWritesOutsideWorkingDirectories: data.user?.blockWritesOutsideWorkingDirectories ?? false,
            denyInsteadOfPrompting: data.user?.denyInsteadOfPrompting === true,
          },
          project: {
            allow: data.project?.allow ?? [],
            ask: data.project?.ask ?? [],
            deny: data.project?.deny ?? [],
            blockReadsOutsideWorkingDirectories: data.project?.blockReadsOutsideWorkingDirectories ?? false,
            blockWritesOutsideWorkingDirectories: data.project?.blockWritesOutsideWorkingDirectories ?? false,
            denyInsteadOfPrompting: data.project?.denyInsteadOfPrompting === true,
          },
          local: {
            allow: data.local?.allow ?? [],
            ask: data.local?.ask ?? [],
            deny: data.local?.deny ?? [],
            blockReadsOutsideWorkingDirectories: data.local?.blockReadsOutsideWorkingDirectories ?? false,
            blockWritesOutsideWorkingDirectories: data.local?.blockWritesOutsideWorkingDirectories ?? false,
            denyInsteadOfPrompting: data.local?.denyInsteadOfPrompting === true,
          },
        };
        setRules(normalized);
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
  }, [refetchTrigger, cwd]);

  const refresh = useCallback(() => {
    setLoading(true);
    setRefetchTrigger((n) => n + 1);
  }, []);

  /**
   * CC 2.1.326 — after a POST: on failure show the server's message (it names
   * the settings file that couldn't be written) and roll back with a refetch.
   * Returns whether the save landed. `forCwd` is the workspace a Project or
   * Local save was for: if the user has switched workspace since, the result
   * (an error naming the old workspace's file, or the rollback refetch)
   * belongs to that workspace and is not shown here.
   */
  const settle = useCallback(
    async (res: Response, forCwd?: string | null): Promise<boolean> => {
      if (forCwd !== undefined && cwdRef.current !== forCwd) return res.ok;
      if (res.ok) {
        setSaveError(null);
        return true;
      }
      const body = (await res.json().catch(() => null)) as { error?: unknown } | null;
      setSaveError(typeof body?.error === "string" && body.error ? body.error : `save failed: ${res.status}`);
      refresh();
      return false;
    },
    [refresh],
  );

  /**
   * CC 2.1.323 — pass `delta` (the rules added / removed) and only that is
   * sent; the server applies it to a fresh read of the file, so a rule
   * hand-added since the page loaded isn't dropped. Without it, the whole
   * `next` list replaces the file's.
   */
  const updateRules = useCallback(
    async (scope: Scope, kind: RuleKind, next: string[], delta?: { add?: string[]; remove?: string[] }) => {
      // Still loading the workspace: a save now would go to the server's
      // own folder (the CC 2.1.354 bug), so drop it.
      if (cwd == null) return;
      // Optimistic local update. We patch onto the latest `rules` via the
      // functional setter so the closure doesn't capture a stale snapshot
      // when called twice in rapid succession.
      setRules((prev) => ({ ...prev, [scope]: { ...prev[scope], [kind]: next } }));
      const res = await fetch("/api/settings/permissions", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: permissionsBody(scope, cwd, delta ? { ruleDelta: { kind, ...delta } } : { patch: { [kind]: next } }),
      });
      if (!(await settle(res, scope === "user" ? undefined : cwd))) return;
      if (!delta) return;
      // The server merged the delta into a fresh read: show that list, which
      // also holds any rule added to the file since the page loaded.
      const body = (await res.json().catch(() => null)) as {
        settings?: { permissions?: Partial<Record<RuleKind, unknown>> };
      } | null;
      const merged = body?.settings?.permissions?.[kind];
      // The user switched workspace while this save was in flight: its list
      // belongs to the previous workspace (the file write already went there).
      if (cwdRef.current !== cwd) return;
      if (Array.isArray(merged) && merged.every((r) => typeof r === "string")) {
        setRules((prev) => ({ ...prev, [scope]: { ...prev[scope], [kind]: merged } }));
      }
    },
    [settle, cwd],
  );

  // CC 2.1.257 parity — same optimistic-update / rollback-on-failure shape
  // as `updateRules`, but for the single `blockReadsOutsideWorkingDirectories`
  // boolean rather than a rule-kind array.
  const updateBlockReadsOutsideWorkingDirectories = useCallback(
    async (scope: Scope, next: boolean) => {
      // Still loading the workspace: a save now would go to the server's
      // own folder (the CC 2.1.354 bug), so drop it.
      if (cwd == null) return;
      setRules((prev) => ({ ...prev, [scope]: { ...prev[scope], blockReadsOutsideWorkingDirectories: next } }));
      const res = await fetch("/api/settings/permissions", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: permissionsBody(scope, cwd, { patch: { blockReadsOutsideWorkingDirectories: next } }),
      });
      await settle(res, scope === "user" ? undefined : cwd);
    },
    [settle, cwd],
  );

  // SDK 0.3.314 — write-side twin of the reads toggle above.
  const updateBlockWritesOutsideWorkingDirectories = useCallback(
    async (scope: Scope, next: boolean) => {
      // Still loading the workspace: a save now would go to the server's
      // own folder (the CC 2.1.354 bug), so drop it.
      if (cwd == null) return;
      setRules((prev) => ({ ...prev, [scope]: { ...prev[scope], blockWritesOutsideWorkingDirectories: next } }));
      const res = await fetch("/api/settings/permissions", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: permissionsBody(scope, cwd, { patch: { blockWritesOutsideWorkingDirectories: next } }),
      });
      await settle(res, scope === "user" ? undefined : cwd);
    },
    [settle, cwd],
  );

  // CC 2.1.319 — `permissions.denyInsteadOfPrompting`. Scope hardcoded to
  // "user": the engine ignores it in project / local settings (same reason
  // `updateAutoMode` is user-only).
  const updateDenyInsteadOfPrompting = useCallback(
    async (next: boolean) => {
      // Still loading the workspace: a save now would go to the server's
      // own folder (the CC 2.1.354 bug), so drop it.
      if (cwd == null) return;
      setRules((prev) => ({ ...prev, user: { ...prev.user, denyInsteadOfPrompting: next } }));
      const res = await fetch("/api/settings/permissions", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: permissionsBody("user", cwd, { patch: { denyInsteadOfPrompting: next } }),
      });
      await settle(res);
    },
    [settle, cwd],
  );

  return {
    rules,
    loading,
    error,
    saveError,
    refresh,
    updateRules,
    updateBlockReadsOutsideWorkingDirectories,
    updateBlockWritesOutsideWorkingDirectories,
    updateDenyInsteadOfPrompting,
  };
}
