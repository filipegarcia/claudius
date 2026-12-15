"use client";

import { useEffect, useState } from "react";
import type { ClaudeSettings } from "@/lib/server/settings";
import type { PromptCacheTtl } from "@/lib/shared/prompt-cache";

/**
 * The user-scope `promptCacheTtl` setting (CC 2.1.347 — feeds the status
 * line's "cache Nm" chip), or `null` when unset / automatic. Read from user
 * scope, matching the sibling setting hooks (`useClockOptions`,
 * `useProseMaxWidth`). `null` here means "infer from the last cache write";
 * see `resolvePromptCacheTtl`. The `CLAUDE_CODE_PROMPT_CACHE_TTL` env var
 * outranks this in the engine and isn't visible to the client.
 */
export function usePromptCacheTtl(cwd: string | null): PromptCacheTtl | null {
  const [ttl, setTtl] = useState<PromptCacheTtl | null>(null);

  useEffect(() => {
    if (cwd == null) return;
    const controller = new AbortController();
    fetch(`/api/settings?scope=user&cwd=${encodeURIComponent(cwd)}`, { signal: controller.signal })
      .then(async (res) => {
        if (!res.ok) return;
        const data = (await res.json()) as { settings: ClaudeSettings };
        const v = data.settings.promptCacheTtl;
        setTtl(v === "5m" || v === "1h" ? v : null);
      })
      .catch((err: unknown) => {
        if (err instanceof DOMException && err.name === "AbortError") return;
      });
    return () => controller.abort();
  }, [cwd]);

  return ttl;
}
