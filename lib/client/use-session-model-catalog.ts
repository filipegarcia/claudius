"use client";

import { useEffect, useState } from "react";
import type { SlashArgModel } from "@/lib/shared/slash-args";

/**
 * CC 2.1.335 — the session's model catalog (`GET /api/sessions/:id/model`,
 * the same list the ModelPicker shows) for the composer's `/model` / `/effort`
 * / `/advisor` argument menu. Fetched lazily — only once `wanted` turns true
 * (an argument menu that needs it opened) — and once per session. Returns
 * null until it loads or when it can't (no session, 503 while resuming): the
 * menu then falls back to static options.
 */
export function useSessionModelCatalog(sessionId: string | null, wanted: boolean): SlashArgModel[] | null {
  const [catalog, setCatalog] = useState<{ sessionId: string; models: SlashArgModel[] } | null>(null);
  const have = catalog !== null && catalog.sessionId === sessionId;
  const shouldFetch = wanted && !!sessionId && !have;

  useEffect(() => {
    if (!shouldFetch || !sessionId) return;
    const controller = new AbortController();
    fetch(`/api/sessions/${sessionId}/model`, { signal: controller.signal })
      .then(async (r) => {
        if (!r.ok) throw new Error(`HTTP ${r.status}`);
        const data = (await r.json()) as { models?: SlashArgModel[] };
        if (controller.signal.aborted) return;
        setCatalog({ sessionId, models: Array.isArray(data.models) ? data.models : [] });
      })
      .catch(() => {
        // Static options only; a later open retries.
      });
    return () => controller.abort();
  }, [shouldFetch, sessionId]);

  return have ? catalog.models : null;
}
