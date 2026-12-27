"use client";

import { useMemo, useState } from "react";
import Link from "next/link";
import {
  ArrowLeft,
  ChevronDown,
  ChevronRight,
  Plus,
  PowerOff,
  RefreshCw,
  Search,
  Trash2,
  Webhook,
  X,
} from "lucide-react";
import { SideNav } from "@/components/nav/SideNav";
import { ScopeToggle, type Scope as IaScope } from "@/components/nav/ScopeToggle";
import { useActiveCwd } from "@/lib/client/useActiveCwd";
import { useHooks } from "@/lib/client/useHooks";
import {
  agentHandlerAllowed,
  CATEGORY_LABELS,
  CATEGORY_ORDER,
  handlerBlocksOnFailure,
  handlerContinuesOnFailure,
  handlerTypeAllowed,
  HOOK_EVENTS,
  isLegacyAgentHook,
  isLegacyMcpToolHook,
  legacyAgentHookName,
  type HookCategory,
  type HookEvent,
  type HookEventSpec,
  type HookGroup,
  type HookHandler,
  type HookOnFailure,
  onFailureBlockIgnoredReason,
  promptHandlerAllowed,
} from "@/lib/shared/hook-events";
import type { SettingsScope } from "@/lib/server/settings";
import { cn } from "@/lib/utils/cn";

const SCOPE_LABELS: Record<SettingsScope, string> = {
  user: "User",
  project: "Project",
  local: "Local",
};

export default function HooksPage() {
  const cwd = useActiveCwd();
  const [scope, setScope] = useState<SettingsScope>("project");
  const [showAdd, setShowAdd] = useState(false);
  const [iaScope, setIaScope] = useState<IaScope>("workspace");
  // Search — Chrome/Firefox-style filter over the hook events by name/description.
  const [query, setQuery] = useState("");

  // Keep `scope` in the visible set when the IA toggle flips.
  function setIaScopeWithSnap(next: IaScope) {
    setIaScope(next);
    if (next === "account") setScope("user");
    else if (scope === "user") setScope("project");
  }

  const hooks = useHooks(cwd);
  const active = hooks.scopes.find((s) => s.scope === scope);

  const grouped = useMemo(() => {
    const map = new Map<HookCategory, Array<{ spec: HookEventSpec; groups: HookGroup[] }>>();
    for (const spec of HOOK_EVENTS) {
      const groups = active?.hooks?.[spec.name] ?? [];
      const arr = map.get(spec.category) ?? [];
      arr.push({ spec, groups });
      map.set(spec.category, arr);
    }
    return map;
  }, [active]);

  const totalConfigured = useMemo(() => {
    let n = 0;
    for (const s of hooks.scopes) {
      for (const arr of Object.values(s.hooks)) n += arr?.length ?? 0;
    }
    return n;
  }, [hooks.scopes]);

  // Filter events by name/description. A category-label match reveals all of
  // its events; categories with no matching event are dropped.
  const q = query.trim().toLowerCase();
  const filteredCategories = CATEGORY_ORDER.map((cat) => {
    const items = grouped.get(cat) ?? [];
    const catMatch = !q || CATEGORY_LABELS[cat].toLowerCase().includes(q);
    const visible = catMatch
      ? items
      : items.filter((it) => `${it.spec.name} ${it.spec.description}`.toLowerCase().includes(q));
    return { cat, items, visible };
  }).filter((c) => c.visible.length > 0);
  const noHookMatches = !!q && filteredCategories.length === 0;

  return (
    <div className="flex h-full">
      <SideNav running={false} />
      <main data-pane-name="hooks-main" className="flex h-full flex-1 flex-col overflow-hidden">
        <header className="flex h-9 shrink-0 items-center gap-3 border-b border-[var(--border)] bg-[var(--panel)] px-4 text-xs">
          <Link href="/" className="flex items-center gap-1 text-[var(--muted)] hover:text-[var(--foreground)]">
            <ArrowLeft className="h-3.5 w-3.5" /> Chat
          </Link>
          <span className="opacity-50">·</span>
          <Webhook className="h-3.5 w-3.5 text-[var(--muted)]" />
          <span className="font-medium">Hooks</span>
          <ScopeToggle value={iaScope} onChange={setIaScopeWithSnap} />
          <span className="text-[var(--muted)]">({totalConfigured} configured)</span>
          {hooks.loading && <span className="text-[var(--muted)]">loading…</span>}
          {hooks.error && <span className="text-red-400">{hooks.error}</span>}
          <div className="flex-1 px-3">
            <div className="relative mx-auto max-w-md">
              <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--muted)]" />
              <input
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="Search hooks"
                aria-label="Search hooks"
                className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] py-1 pl-8 pr-7 text-xs focus:outline-none"
              />
              {query && (
                <button
                  onClick={() => setQuery("")}
                  title="Clear search"
                  aria-label="Clear search"
                  className="absolute right-1.5 top-1/2 flex h-5 w-5 -translate-y-1/2 items-center justify-center rounded text-[var(--muted)] hover:text-[var(--foreground)]"
                >
                  <X className="h-3 w-3" />
                </button>
              )}
            </div>
          </div>
          <button
            onClick={() => hooks.refresh()}
            className="flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 hover:bg-[var(--panel)]"
          >
            <RefreshCw className="h-3 w-3" /> Refresh
          </button>
          <button
            onClick={() => setShowAdd((s) => !s)}
            className="flex items-center gap-1 rounded-md bg-[var(--accent)] px-2 py-0.5 text-white hover:opacity-90"
          >
            <Plus className="h-3 w-3" /> Add
          </button>
        </header>

        <div className="flex items-center gap-2 border-b border-[var(--border)] bg-[var(--panel)]/40 px-4 py-2">
          {((iaScope === "account" ? ["user"] : ["project", "local"]) as SettingsScope[]).map((s) => {
            const sc = hooks.scopes.find((x) => x.scope === s);
            const total = sc ? Object.values(sc.hooks).reduce((n, a) => n + (a?.length ?? 0), 0) : 0;
            return (
              <button
                key={s}
                onClick={() => setScope(s)}
                className={cn(
                  "rounded-md border border-[var(--border)] px-3 py-1 text-xs",
                  scope === s ? "bg-[var(--panel-2)]" : "bg-[var(--panel)] text-[var(--muted)] hover:text-[var(--foreground)]",
                )}
                title={sc?.path}
              >
                {SCOPE_LABELS[s]}
                <span className="ml-1 text-[10px] text-[var(--muted)]">{total}</span>
              </button>
            );
          })}
          <span className="ml-2 truncate font-mono text-[10px] text-[var(--muted)]">{active?.path ?? "—"}</span>
          <label className="ml-auto flex items-center gap-1.5 text-[11px] text-[var(--muted)]">
            <input
              type="checkbox"
              checked={!!active?.disableAllHooks}
              onChange={(e) => hooks.setDisabled(scope, e.target.checked)}
              className="h-3 w-3"
            />
            <PowerOff className="h-3 w-3" />
            disableAllHooks
          </label>
        </div>

        <div className="flex-1 overflow-y-auto scroll-thin">
          <div className="mx-auto max-w-4xl px-6 py-6">
            {showAdd && (
              <AddHookForm
                scope={scope}
                onCancel={() => setShowAdd(false)}
                onSubmit={async (event, group) => {
                  const ok = await hooks.add(scope, event, group);
                  if (ok) setShowAdd(false);
                }}
              />
            )}

            {filteredCategories.map(({ cat, items, visible }) => {
              const hasAny = items.some((it) => it.groups.length > 0);
              return (
                <section key={cat} className="mb-5">
                  <h2 className="mb-2 text-[11px] font-medium uppercase tracking-wide text-[var(--muted)]">
                    {CATEGORY_LABELS[cat]}
                  </h2>
                  <ul className="space-y-1.5">
                    {visible.map((it) => (
                      <EventRow
                        key={it.spec.name}
                        spec={it.spec}
                        groups={it.groups}
                        onDelete={(i) => hooks.remove(scope, it.spec.name, i)}
                        emphasize={!hasAny ? false : it.groups.length > 0}
                      />
                    ))}
                  </ul>
                </section>
              );
            })}

            {noHookMatches && (
              <div className="py-10 text-center text-sm text-[var(--muted)]">
                No hooks match “{query}”.
              </div>
            )}
          </div>
        </div>
      </main>
    </div>
  );
}

function EventRow({
  spec,
  groups,
  onDelete,
  emphasize,
}: {
  spec: HookEventSpec;
  groups: HookGroup[];
  onDelete: (idx: number) => void;
  emphasize: boolean;
}) {
  const [open, setOpen] = useState(groups.length > 0);
  const dim = !emphasize && groups.length === 0;
  return (
    <li
      className={cn(
        "rounded-md border border-[var(--border)] bg-[var(--panel)]/40",
        dim && "opacity-60",
      )}
    >
      <button
        onClick={() => setOpen((o) => !o)}
        className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-xs"
      >
        {open ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
        <span className="font-mono">{spec.name}</span>
        <span className="truncate text-[var(--muted)]">— {spec.description}</span>
        {spec.canBlock && (
          <span className="ml-auto rounded-md border border-amber-500/30 bg-amber-500/10 px-1.5 py-0.5 text-[10px] text-amber-200">
            can block
          </span>
        )}
        <span
          className={cn(
            "ml-2 rounded-md border px-1.5 py-0.5 text-[10px]",
            groups.length > 0
              ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
              : "border-[var(--border)] text-[var(--muted)]",
          )}
        >
          {groups.length}
        </span>
      </button>
      {open && groups.length > 0 && (
        <ul className="border-t border-[var(--border)]">
          {groups.map((g, i) => (
            <li key={i} className="border-b border-[var(--border)] px-3 py-2 last:border-b-0">
              <div className="mb-1 flex items-center gap-2 text-[11px]">
                <span className="text-[var(--muted)]">matcher:</span>
                <code className="font-mono">{g.matcher === "" ? '""' : g.matcher ?? "*"}</code>
                <button
                  onClick={() => {
                    if (confirm(`Remove this hook for ${spec.name}?`)) onDelete(i);
                  }}
                  className="ml-auto rounded p-0.5 text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-red-400"
                  title="Remove"
                >
                  <Trash2 className="h-3 w-3" />
                </button>
              </div>
              <ul className="space-y-1">
                {g.hooks.map((h, j) => (
                  <li key={j} className="rounded-md bg-[var(--panel-2)]/40 px-2 py-1 font-mono text-[11px]">
                    <span className="text-[var(--accent)]">[{h.type}]</span>{" "}
                    {h.type === "command" && <span>{h.command}</span>}
                    {h.type === "http" && <span>{(h.method ?? "POST")} {h.url}</span>}
                    {h.type === "prompt" && <span>{h.prompt.slice(0, 80)}</span>}
                    {h.type === "agent" && !isLegacyAgentHook(h) && <span>{h.prompt.slice(0, 80)}</span>}
                    {/* CC 2.1.300 — the old `{agent: "<name>"}` shape has no
                        `prompt`, so the engine skips it at load. */}
                    {isLegacyAgentHook(h) && (
                      <>
                        {legacyAgentHookName(h) && <span>{legacyAgentHookName(h)}</span>}
                        <span
                          data-testid="hook-agent-legacy"
                          title="Saved in an old shape ({agent: name}) with no prompt — Claude Code skips it when loading settings, so it never runs. Remove it and add it again with what to verify."
                          className="ml-2 rounded border border-amber-500/40 bg-amber-500/10 px-1 py-0.5 text-[10px] text-amber-300"
                        >
                          won&apos;t run — no prompt
                        </span>
                      </>
                    )}
                    {(h.type === "agent" || h.type === "prompt") && typeof h.model === "string" && h.model && (
                      <span data-testid="hook-model-badge" className="ml-2 text-[var(--muted)]">
                        model={h.model}
                      </span>
                    )}
                    {/* CC 2.1.280 — an agent hook on PermissionRequest won't
                        run; flag the stale config so the author fixes it.
                        SDK 0.3.332 — nor a prompt or agent hook on
                        PreSkillShellCommand (it refuses every command). */}
                    {(h.type === "agent" || h.type === "prompt") &&
                      !isLegacyAgentHook(h) &&
                      !handlerTypeAllowed(h.type, spec.name) && (
                      <span
                        data-testid="hook-handler-disallowed"
                        title={`The engine won't run a ${h.type} hook on this event — use command or http`}
                        className="ml-2 rounded border border-amber-500/40 bg-amber-500/10 px-1 py-0.5 text-[10px] text-amber-300"
                      >
                        won&apos;t run on {spec.name}
                      </span>
                    )}
                    {h.type === "mcp_tool" && (
                      <span>{typeof h.server === "string" ? `${h.server} · ${h.tool}` : h.tool}</span>
                    )}
                    {/* CC 2.1.328 — the old `{tool: "mcp__srv__tool",
                        arguments}` shape has no `server`, so the engine skips
                        it at load; `arguments` is never read (it's `input`). */}
                    {isLegacyMcpToolHook(h) && (
                      <span
                        data-testid="hook-mcp-tool-legacy"
                        title={
                          typeof (h as { server?: unknown }).server !== "string"
                            ? "Saved in an old shape with no server — Claude Code skips it when loading settings, so it never runs. Remove it and add it again with its server and tool."
                            : "Saved with an \"arguments\" key Claude Code doesn't read (it reads \"input\") — the tool is called without them. Remove it and add it again."
                        }
                        className="ml-2 rounded border border-amber-500/40 bg-amber-500/10 px-1 py-0.5 text-[10px] text-amber-300"
                      >
                        {typeof (h as { server?: unknown }).server !== "string"
                          ? "won't run — no server"
                          : "arguments ignored"}
                      </span>
                    )}
                    {"timeout" in h && h.timeout != null && (
                      <span className="ml-2 text-[var(--muted)]">timeout={h.timeout}s</span>
                    )}
                    {"async" in h && h.async && <span className="ml-2 text-[var(--muted)]">async</span>}
                    {"once" in h && h.once && <span className="ml-2 text-[var(--muted)]">once</span>}
                    {/* CC 2.1.295 parity — fail-closed hook: a crash/timeout/
                        unexpected exit blocks the action. The engine ignores
                        it on a background command hook and on Stop-like
                        events, so flag those instead of claiming fail-closed. */}
                    {handlerBlocksOnFailure(h) && "onFailure" in h && (() => {
                      const ignored = onFailureBlockIgnoredReason({
                        type: h.type,
                        event: spec.name,
                        onFailure: h.onFailure,
                        async: "async" in h ? h.async : undefined,
                        asyncRewake: "asyncRewake" in h ? h.asyncRewake : undefined,
                      });
                      return ignored ? (
                        <span
                          data-testid="hook-onfailure-ignored"
                          title={
                            ignored === "event"
                              ? `Claude Code ignores onFailure: "block" on ${spec.name} — a failure here never blocks`
                              : "A background hook can't block the action — it has already proceeded by the time the hook fails"
                          }
                          className="ml-2 rounded border border-amber-500/40 bg-amber-500/10 px-1 py-0.5 text-[10px] text-amber-300"
                        >
                          {ignored === "event" ? `onFailure ignored on ${spec.name}` : `onFailure ignored (${ignored})`}
                        </span>
                      ) : (
                        <span
                          data-testid="hook-onfailure-badge"
                          title={
                            h.type === "mcp_tool"
                              ? "If the server isn't connected or signed in, or the call times out, errors or answers with invalid JSON, the action is blocked"
                              : "If this hook can't start, times out, or exits with an unexpected code, the action is blocked"
                          }
                          className="ml-2 text-[var(--muted)]"
                        >
                          onFailure=block
                        </span>
                      );
                    })()}
                    {/* CC 2.1.353 — explicit fail-open chip. Since CC 2.1.354 an
                        unset mcp_tool hook also goes ahead (after a retry). */}
                    {handlerContinuesOnFailure(h) && (
                      <span
                        data-testid="hook-onfailure-continue-badge"
                        title={
                          h.type === "mcp_tool"
                            ? "If the call fails — including when the server's connection or session is lost — the failure is reported and the action goes ahead"
                            : "Set explicitly to fail-open: if this hook fails, the failure is reported and the action goes ahead (also what happens when it's unset)"
                        }
                        className="ml-2 text-[var(--muted)]"
                      >
                        onFailure=continue
                      </span>
                    )}
                    {"continueOnBlock" in h && h.continueOnBlock && <span className="ml-2 text-[var(--muted)]">continueOnBlock</span>}
                    {"if" in h && h.if && <span className="ml-2 text-[var(--muted)]">if={h.if}</span>}
                  </li>
                ))}
              </ul>
            </li>
          ))}
        </ul>
      )}
      {open && spec.matcherHint && groups.length === 0 && (
        <div className="border-t border-[var(--border)] px-3 py-2 text-[11px] text-[var(--muted)]">
          matcher hint: <code className="font-mono">{spec.matcherHint}</code>
        </div>
      )}
    </li>
  );
}

function AddHookForm({
  scope,
  onCancel,
  onSubmit,
}: {
  scope: SettingsScope;
  onCancel: () => void;
  onSubmit: (event: HookEvent, group: HookGroup) => Promise<void>;
}) {
  const [event, setEvent] = useState<HookEvent>("PostToolUse");
  const [matcher, setMatcher] = useState("");
  const [type, setType] = useState<HookHandler["type"]>("command");
  const [command, setCommand] = useState("");
  const [url, setUrl] = useState("");
  const [method, setMethod] = useState<"POST" | "GET">("POST");
  const [headersText, setHeadersText] = useState("");
  const [prompt, setPrompt] = useState("");
  const [model, setModel] = useState("");
  // CC 2.1.328 — an mcp_tool hook names its server and the tool's own name
  // separately; its arguments go under `input`.
  const [server, setServer] = useState("");
  const [tool, setTool] = useState("");
  const [inputText, setInputText] = useState("");
  const [timeout, setTimeout] = useState<number | "">("");
  const [async, setAsync] = useState(false);
  const [asyncRewake, setAsyncRewake] = useState(false);
  const [once, setOnce] = useState(false);
  // CC 2.1.295 parity — fail-closed (`onFailure: "block"`); unchecked = key absent.
  const [blockOnFailure, setBlockOnFailure] = useState(false);
  // CC 2.1.353 added the three-way mcp_tool choice: unset (engine default),
  // "continue" and "block". CC 2.1.354 made unset retry a dropped connection
  // and then let the action go ahead; "block" is the fail-closed option.
  const [mcpOnFailure, setMcpOnFailure] = useState<"" | HookOnFailure>("");
  const effectiveOnFailure: HookOnFailure | undefined =
    type === "mcp_tool" ? mcpOnFailure || undefined : blockOnFailure ? "block" : undefined;
  const onFailureIgnored = onFailureBlockIgnoredReason({
    type,
    event,
    onFailure: effectiveOnFailure,
    async,
    asyncRewake,
  });
  const [continueOnBlock, setContinueOnBlock] = useState(false);
  const [ifRule, setIfRule] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  function parseRecord(text: string): { ok: true; value: Record<string, string> } | { ok: false; error: string } {
    if (!text.trim()) return { ok: true, value: {} };
    try {
      const obj = JSON.parse(text);
      if (typeof obj !== "object" || Array.isArray(obj) || obj === null)
        return { ok: false, error: "must be a JSON object" };
      const out: Record<string, string> = {};
      for (const [k, v] of Object.entries(obj)) out[k] = String(v);
      return { ok: true, value: out };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }
  function parseArgs(text: string): { ok: true; value: Record<string, unknown> } | { ok: false; error: string } {
    if (!text.trim()) return { ok: true, value: {} };
    try {
      const obj = JSON.parse(text);
      if (typeof obj !== "object" || Array.isArray(obj) || obj === null)
        return { ok: false, error: "must be a JSON object" };
      return { ok: true, value: obj as Record<string, unknown> };
    } catch (err) {
      return { ok: false, error: err instanceof Error ? err.message : String(err) };
    }
  }

  async function submit() {
    setError(null);
    let handler: HookHandler;
    if (type === "command") {
      if (!command.trim()) return setError("command required");
      handler = {
        type: "command",
        command: command.trim(),
        ...(timeout !== "" ? { timeout: Number(timeout) } : {}),
        ...(async ? { async: true } : {}),
        ...(asyncRewake ? { asyncRewake: true } : {}),
        ...(once ? { once: true } : {}),
        ...(blockOnFailure ? { onFailure: "block" as const } : {}),
        ...(ifRule.trim() ? { if: ifRule.trim() } : {}),
      };
    } else if (type === "http") {
      if (!url.trim()) return setError("url required");
      const headers = parseRecord(headersText);
      if (!headers.ok) return setError(`headers: ${headers.error}`);
      handler = {
        type: "http",
        url: url.trim(),
        method,
        ...(Object.keys(headers.value).length ? { headers: headers.value } : {}),
        ...(timeout !== "" ? { timeout: Number(timeout) } : {}),
        ...(async ? { async: true } : {}),
        ...(asyncRewake ? { asyncRewake: true } : {}),
        ...(once ? { once: true } : {}),
        ...(blockOnFailure ? { onFailure: "block" as const } : {}),
        ...(ifRule.trim() ? { if: ifRule.trim() } : {}),
      };
    } else if (type === "prompt") {
      if (!prompt.trim()) return setError("prompt required");
      // SDK 0.3.332 — a prompt hook on PreSkillShellCommand refuses every
      // skill shell command instead of running.
      if (!promptHandlerAllowed(event))
        return setError(`prompt hooks don't run on ${event} — use command or http`);
      handler = {
        type: "prompt",
        prompt,
        ...(model.trim() ? { model: model.trim() } : {}),
        ...(timeout !== "" ? { timeout: Number(timeout) } : {}),
        ...(continueOnBlock ? { continueOnBlock: true } : {}),
        ...(once ? { once: true } : {}),
        ...(ifRule.trim() ? { if: ifRule.trim() } : {}),
      };
    } else if (type === "agent") {
      // CC 2.1.300 — an agent hook is `{prompt, model?}`: a verifier prompt
      // the engine runs on `model` (Haiku when unset; aliases like `haiku`
      // resolve). The old `{agent: name}` shape was skipped by the engine.
      if (!prompt.trim()) return setError("prompt required");
      // CC 2.1.280 — the engine won't run an agent hook on these events.
      if (!agentHandlerAllowed(event))
        return setError(`agent hooks don't run on ${event} — use command or http`);
      handler = {
        type: "agent",
        prompt,
        ...(model.trim() ? { model: model.trim() } : {}),
        ...(timeout !== "" ? { timeout: Number(timeout) } : {}),
        ...(once ? { once: true } : {}),
        ...(ifRule.trim() ? { if: ifRule.trim() } : {}),
      };
    } else {
      // CC 2.1.328 — the engine's shape is `{server, tool, input?}`; the old
      // `{tool: "mcp__srv__tool", arguments}` never loaded (no `server`).
      if (!server.trim()) return setError("server required");
      if (!tool.trim()) return setError("tool required");
      if (tool.trim().startsWith("mcp__"))
        return setError("tool is the tool's own name on the server (e.g. notify), not mcp__server__tool");
      const input = parseArgs(inputText);
      if (!input.ok) return setError(`input: ${input.error}`);
      handler = {
        type: "mcp_tool",
        server: server.trim(),
        tool: tool.trim(),
        ...(Object.keys(input.value).length ? { input: input.value } : {}),
        ...(timeout !== "" ? { timeout: Number(timeout) } : {}),
        ...(once ? { once: true } : {}),
        ...(mcpOnFailure ? { onFailure: mcpOnFailure } : {}),
        ...(ifRule.trim() ? { if: ifRule.trim() } : {}),
      };
    }

    const group: HookGroup = {
      ...(matcher !== "" ? { matcher } : {}),
      hooks: [handler],
    };

    setSubmitting(true);
    try {
      await onSubmit(event, group);
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
      className="mb-4 rounded-lg border border-[var(--border)] bg-[var(--panel)]/60 p-4"
    >
      <div className="mb-3 flex items-center gap-2 text-xs">
        <Webhook className="h-3.5 w-3.5 text-[var(--accent)]" />
        <span className="font-medium">Add hook to {SCOPE_LABELS[scope]} scope</span>
      </div>
      <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
        <Field label="Event">
          <select
            value={event}
            onChange={(e) => {
              const next = e.target.value as HookEvent;
              setEvent(next);
              // CC 2.1.280 — if `agent` was selected, it's invalid on an
              // agent-disallowed event; fall back to `command`. SDK 0.3.332 —
              // same for `prompt` (PreSkillShellCommand).
              if (!handlerTypeAllowed(type, next)) setType("command");
            }}
            className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
          >
            {HOOK_EVENTS.map((e) => (
              <option key={e.name} value={e.name}>
                {e.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Matcher (string, pipe-list, or regex)">
          <input
            value={matcher}
            onChange={(e) => setMatcher(e.target.value)}
            placeholder={HOOK_EVENTS.find((s) => s.name === event)?.matcherHint ?? "(any)"}
            className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
          />
        </Field>
        <Field label="Handler type">
          <select
            value={type}
            onChange={(e) => setType(e.target.value as HookHandler["type"])}
            className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
          >
            <option value="command">command</option>
            <option value="http">http</option>
            {/* SDK 0.3.332 — the bundled CLI's "prompt and agent hooks don't
                run on PreSkillShellCommand": the engine refuses every command. */}
            {promptHandlerAllowed(event) && <option value="prompt">prompt</option>}
            {/* CC 2.1.280 — `agent` hooks don't run on PermissionRequest; the
                engine fails them. Don't offer it for those events. */}
            {agentHandlerAllowed(event) && <option value="agent">agent</option>}
            <option value="mcp_tool">mcp_tool</option>
          </select>
          {(!agentHandlerAllowed(event) || !promptHandlerAllowed(event)) && (
            <p data-testid="hook-handler-types-hint" className="mt-1 text-[11px] text-[var(--muted)]">
              {promptHandlerAllowed(event) ? (
                <code className="font-mono">agent</code>
              ) : (
                <>
                  <code className="font-mono">prompt</code> and <code className="font-mono">agent</code>
                </>
              )}{" "}
              handlers can&apos;t run on <code className="font-mono">{event}</code> — use{" "}
              <code className="font-mono">command</code> or <code className="font-mono">http</code>.
            </p>
          )}
        </Field>
      </div>

      {type === "command" && (
        <div className="mt-2">
          <Field label="Command">
            <input
              value={command}
              onChange={(e) => setCommand(e.target.value)}
              placeholder="/path/to/script.sh"
              className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
            />
          </Field>
        </div>
      )}
      {type === "http" && (
        <div className="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-[1fr_auto]">
          <Field label="URL">
            <input
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="https://hooks.example.com/claude"
              className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
            />
          </Field>
          <Field label="Method">
            <select
              value={method}
              onChange={(e) => setMethod(e.target.value as "POST" | "GET")}
              className="rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
            >
              <option value="POST">POST</option>
              <option value="GET">GET</option>
            </select>
          </Field>
          <div className="sm:col-span-2">
            <Field label="Headers (JSON)">
              <textarea
                rows={2}
                value={headersText}
                onChange={(e) => setHeadersText(e.target.value)}
                placeholder='{"Authorization":"Bearer …"}'
                className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
              />
            </Field>
          </div>
        </div>
      )}
      {(type === "prompt" || type === "agent") && (
        <div className="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-[1fr_14rem]">
          <Field label={type === "agent" ? "What to verify" : "Prompt"}>
            <textarea
              rows={3}
              value={prompt}
              onChange={(e) => setPrompt(e.target.value)}
              data-testid="hook-prompt-input"
              placeholder={
                type === "agent"
                  ? "Verify that unit tests ran and passed. $ARGUMENTS is the hook input JSON."
                  : "System-style instruction injected when this event fires"
              }
              className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
            />
          </Field>
          {/* CC 2.1.300 — the model the hook runs on. Aliases (haiku, sonnet,
              opus) resolve; unset means the engine default (Haiku for agent
              hooks, the small fast model for prompt hooks), and an
              unavailable model falls back to the session's. */}
          <Field label="Model (optional)">
            <input
              value={model}
              onChange={(e) => setModel(e.target.value)}
              data-testid="hook-model-input"
              placeholder={type === "agent" ? "haiku (default)" : "small fast model (default)"}
              className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
            />
            <p className="mt-1 text-[11px] text-[var(--muted)]">
              An alias like <code className="font-mono">haiku</code> or a full model id.
            </p>
          </Field>
        </div>
      )}
      {type === "mcp_tool" && (
        <div className="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-2">
          <Field label="Server (an already-configured MCP server)">
            <input
              value={server}
              onChange={(e) => setServer(e.target.value)}
              data-testid="hook-mcp-server-input"
              placeholder="myserver"
              className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
            />
          </Field>
          <Field label="Tool (its name on that server)">
            <input
              value={tool}
              onChange={(e) => setTool(e.target.value)}
              data-testid="hook-mcp-tool-input"
              placeholder="notify"
              className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
            />
          </Field>
          <div className="sm:col-span-2">
            {/* String values interpolate from the hook input JSON. */}
            <Field label="Input (JSON)">
              <textarea
                rows={2}
                value={inputText}
                onChange={(e) => setInputText(e.target.value)}
                data-testid="hook-mcp-input"
                placeholder='{"path":"${tool_input.file_path}"}'
                className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
              />
            </Field>
          </div>
        </div>
      )}

      {/* The async toggles exist only on command and http hooks; mcp_tool
          gets its own grid (and its own onFailure toggle) below. */}
      {(type === "command" || type === "http") && (
        <div className="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-5">
          {/* The engine reads a hook's `timeout` in seconds (sdk.d.ts: "Timeout
              in seconds for this specific command/request") — the old "ms"
              label turned a typed 5000 into an ~83-minute timeout. */}
          <Field label="Timeout (seconds)">
            <input
              type="number"
              min={0}
              value={timeout}
              onChange={(e) => setTimeout(e.target.value ? Number(e.target.value) : "")}
              placeholder="(default)"
              className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
            />
          </Field>
          <ToggleField label="async" checked={async} onChange={setAsync} />
          <ToggleField label="asyncRewake" checked={asyncRewake} onChange={setAsyncRewake} />
          <ToggleField label="once" checked={once} onChange={setOnce} />
          <ToggleField
            label="onFailure: block"
            checked={blockOnFailure}
            onChange={setBlockOnFailure}
            testId="hook-onfailure-block-toggle"
            title="If the hook can't start, times out, or exits with an unexpected code, block the action instead of letting it through. Needs Claude Code 2.1.295 or later; older engines ignore it."
          />
          {onFailureIgnored === "async" || onFailureIgnored === "asyncRewake" ? (
            <p
              data-testid="hook-onfailure-async-hint"
              className="text-[11px] text-amber-300 sm:col-span-5"
            >
              A background (<code className="font-mono">async</code> / <code className="font-mono">asyncRewake</code>)
              hook can&apos;t block the action — it has already proceeded by the time the hook fails.
            </p>
          ) : onFailureIgnored === "event" ? (
            <p
              data-testid="hook-onfailure-event-hint"
              className="text-[11px] text-amber-300 sm:col-span-5"
            >
              Claude Code ignores <code className="font-mono">onFailure: block</code> on{" "}
              <code className="font-mono">{event}</code> — a failure here is reported but never blocks.
            </p>
          ) : null}
        </div>
      )}
      {(type === "prompt" || type === "agent" || type === "mcp_tool") && (
        <div className="mt-3 grid grid-cols-1 gap-2 sm:grid-cols-3">
          {/* Agent, prompt and mcp_tool hooks take a timeout too (seconds; an
              agent hook's default is 60). */}
          {(type === "prompt" || type === "agent" || type === "mcp_tool") && (
            <Field label="Timeout (seconds)">
              <input
                type="number"
                min={0}
                value={timeout}
                onChange={(e) => setTimeout(e.target.value ? Number(e.target.value) : "")}
                data-testid="hook-timeout-input"
                placeholder={type === "agent" ? "60 (default)" : "(default)"}
                className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
              />
            </Field>
          )}
          <ToggleField label="once" checked={once} onChange={setOnce} />
          {type === "prompt" && (
            <ToggleField label="continueOnBlock" checked={continueOnBlock} onChange={setContinueOnBlock} />
          )}
          {/* CC 2.1.328 — "Added `"onFailure": "block"` for `mcp_tool` hooks,
              as for command and HTTP hooks: a hook whose call fails blocks
              the action". No async here: mcp_tool hooks don't have it. */}
          {type === "mcp_tool" && (
            <Field label="On failure">
              <select
                value={mcpOnFailure}
                onChange={(e) => setMcpOnFailure(e.target.value as "" | HookOnFailure)}
                data-testid="hook-mcp-onfailure-select"
                title="What happens when the call fails: the server isn't connected or signed in, or the call times out, errors or answers with invalid JSON."
                className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
              >
                <option value="">default (unset)</option>
                <option value="continue">continue — let the action go ahead</option>
                <option value="block">block — stop the action</option>
              </select>
            </Field>
          )}
          {/* CC 2.1.354 — unset retries a dropped connection, then lets the
              action go ahead (2.1.353's "blocks in some cases" was reverted). */}
          {type === "mcp_tool" && !mcpOnFailure && (
            <p data-testid="hook-mcp-onfailure-default-note" className="text-[11px] text-[var(--muted)] sm:col-span-3">
              Left unset, Claude Code retries the call when this server restarts or its connection drops, so
              the hook may run twice, then lets the action go ahead. Choose{" "}
              <code className="font-mono">block</code> to stop the action if the retry fails.
            </p>
          )}
          {type === "mcp_tool" && mcpOnFailure === "block" && (
            <p
              data-testid={onFailureIgnored === "event" ? "hook-onfailure-event-hint" : "hook-mcp-onfailure-note"}
              className={cn(
                "text-[11px] sm:col-span-3",
                onFailureIgnored === "event" ? "text-amber-300" : "text-[var(--muted)]",
              )}
            >
              {onFailureIgnored === "event" ? (
                <>
                  Claude Code ignores <code className="font-mono">onFailure: block</code> on{" "}
                  <code className="font-mono">{event}</code> — a failure here is reported but never blocks.
                </>
              ) : (
                <>
                  With <code className="font-mono">block</code>, the tool must answer with a hook&apos;s JSON
                  output, <code className="font-mono">{"{}"}</code> or nothing — plain text or an image also counts
                  as a failure (except on PreCompact and WorktreeCreate, where text is the answer).
                </>
              )}
            </p>
          )}
        </div>
      )}

      <div className="mt-3">
        <Field label="If (rule filter — runs only when tool call matches, e.g. Bash(git *))">
          <input
            value={ifRule}
            onChange={(e) => setIfRule(e.target.value)}
            placeholder="(always)"
            className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
          />
        </Field>
      </div>

      {error && (
        <div className="mt-2 rounded-md border border-red-500/30 bg-red-500/10 px-2 py-1 text-[11px] text-red-300">
          {error}
        </div>
      )}
      <div className="mt-3 flex justify-end gap-2">
        <button
          type="button"
          onClick={onCancel}
          className="rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-3 py-1.5 text-xs hover:bg-[var(--panel)]"
        >
          Cancel
        </button>
        <button
          type="submit"
          disabled={submitting}
          className="rounded-md bg-[var(--accent)] px-3 py-1.5 text-xs text-white hover:opacity-90 disabled:opacity-40"
        >
          {submitting ? "Saving…" : "Save"}
        </button>
      </div>
    </form>
  );
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <label className="block">
      <div className="mb-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">{label}</div>
      {children}
    </label>
  );
}

function ToggleField({
  label,
  checked,
  onChange,
  testId,
  title,
}: {
  label: string;
  checked: boolean;
  onChange: (b: boolean) => void;
  testId?: string;
  title?: string;
}) {
  return (
    <label
      title={title}
      className="flex items-center gap-2 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs"
    >
      <input
        type="checkbox"
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
        data-testid={testId}
        className="h-3 w-3"
      />
      <span>{label}</span>
    </label>
  );
}
