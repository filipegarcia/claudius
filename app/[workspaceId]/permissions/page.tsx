"use client";

import { useState, useEffect, useRef } from "react";
import Link from "next/link";
import { ArrowLeft, Plus, X, Info, Clock, AlertTriangle, XCircle } from "lucide-react";
import { SideNav } from "@/components/nav/SideNav";
import { ScopeToggle, type Scope as IaScope } from "@/components/nav/ScopeToggle";
import { usePermissions, type RuleKind, type Scope } from "@/lib/client/usePermissions";
import { useAutoMode } from "@/lib/client/useAutoMode";
import { useActiveCwd } from "@/lib/client/useActiveCwd";
import { useRecentDenials } from "@/lib/client/useRecentDenials";
import {
  lintBashEnvWildcardRule,
  lintBashWildcardRule,
  lintMcpDrivePathRule,
  lintPermissionRule,
  lintTrailingGarbageRule,
  lintWindowsPathParen,
  permissionRuleRefusalMessage,
  validatePermissionRule,
} from "@/lib/shared/permission-rule-lint";
import { cn } from "@/lib/utils/cn";

const SCOPES: { id: Scope; label: string; path: string }[] = [
  { id: "user", label: "User", path: "~/.claude/settings.json" },
  { id: "project", label: "Project", path: ".claude/settings.json" },
  { id: "local", label: "Local", path: ".claude/settings.local.json" },
];

const KINDS: { id: RuleKind; label: string; tone: string }[] = [
  { id: "allow", label: "Allow", tone: "border-emerald-500/30 bg-emerald-500/5 text-emerald-200" },
  { id: "ask", label: "Ask", tone: "border-amber-500/30 bg-amber-500/5 text-amber-200" },
  { id: "deny", label: "Deny", tone: "border-red-500/30 bg-red-500/5 text-red-200" },
];

const SYNTAX_HINTS = [
  { example: "Bash", note: "all Bash commands" },
  { example: "Bash(npm run *)", note: "wildcard match" },
  { example: "Read", note: "all reads" },
  { example: "Read(./src/**)", note: "path-scoped (gitignore syntax)" },
  { example: "Edit(./src/**/*.ts)", note: "edits to TS files" },
  { example: "WebFetch(domain:example.com)", note: "domain whitelist" },
  { example: "mcp__server__tool", note: "specific MCP tool" },
  // CC 2.1.352 — deny/ask rules on one MCP tool's parameter.
  { example: "mcp__server__tool(param:value)", note: "deny/ask on one MCP parameter" },
];

export default function PermissionsPage() {
  // The active workspace's root: the rules are read from and written to its
  // project and local settings files, as the Settings page's are (CC 2.1.354,
  // rust/TODO.md U13g2), and the denials lookup below matches on it. Auto
  // mode needs no cwd: `autoMode` lives in the user file only.
  const cwd = useActiveCwd();
  const {
    rules,
    loading,
    error,
    saveError,
    updateRules,
    updateBlockReadsOutsideWorkingDirectories,
    updateBlockWritesOutsideWorkingDirectories,
    updateDenyInsteadOfPrompting,
  } = usePermissions(cwd);
  const [scope, setScope] = useState<Scope>("project");
  const [iaScope, setIaScope] = useState<IaScope>("workspace");
  // CC 2.1.246 parity — the "Auto mode" tab only exists in account ("user")
  // scope, matching upstream (`autoMode` is read from `~/.claude/settings.json`
  // only). Forced back to "rules" whenever the user leaves account scope so
  // switching to Project/Local never leaves an unreachable tab selected.
  const [tab, setTab] = useState<"rules" | "auto-mode">("rules");
  // CC 2.1.327 — the Auto mode tab's last failed save, lifted here so it
  // shows in the same out-of-scroll strip as a failed rule save.
  const [autoModeSaveError, setAutoModeSaveError] = useState<string | null>(null);

  // Find the live session matching the active workspace CWD so we can surface
  // its recent-denial ring buffer (CC 2.1.193 parity). Same pattern as McpPage.
  const [sessionId, setSessionId] = useState<string | null>(null);
  useEffect(() => {
    if (cwd == null) return;
    let cancelled = false;
    fetch("/api/sessions")
      .then((r) => r.json())
      .then((arr: Array<{ id?: string; cwd?: string }>) => {
        if (cancelled) return;
        if (!Array.isArray(arr)) { setSessionId(null); return; }
        const match = cwd ? arr.find((s) => s.cwd === cwd) : arr[0];
        setSessionId(match?.id ?? null);
      })
      .catch(() => { if (!cancelled) setSessionId(null); });
    return () => { cancelled = true; };
  }, [cwd]);

  const { denials } = useRecentDenials(sessionId);

  function setIaScopeWithSnap(next: IaScope) {
    setIaScope(next);
    if (next === "account") setScope("user");
    else {
      if (scope === "user") setScope("project");
      setTab("rules");
    }
  }

  const visibleScopes = iaScope === "account"
    ? SCOPES.filter((s) => s.id === "user")
    : SCOPES.filter((s) => s.id !== "user");

  function add(kind: RuleKind, value: string) {
    const v = value.trim();
    if (!v) return;
    // CC 2.1.332 — never save a rule the engine skips at start (the column
    // shows why; the API refuses it too).
    if (!validatePermissionRule(v, kind).valid) return;
    const cur = rules[scope][kind];
    if (cur.includes(v)) return;
    void updateRules(scope, kind, [...cur, v], { add: [v] });
  }

  function remove(kind: RuleKind, value: string) {
    const cur = rules[scope][kind];
    void updateRules(
      scope,
      kind,
      cur.filter((r) => r !== value),
      { remove: [value] },
    );
  }

  return (
    <div className="flex h-full">
      <SideNav running={false} />
      <main data-pane-name="permissions-main" className="flex h-full flex-1 flex-col overflow-hidden">
        <header className="flex h-9 shrink-0 items-center gap-3 border-b border-[var(--border)] bg-[var(--panel)] px-4 text-xs">
          <Link href="/" className="flex items-center gap-1 text-[var(--muted)] hover:text-[var(--foreground)]">
            <ArrowLeft className="h-3.5 w-3.5" /> Chat
          </Link>
          <span className="opacity-50">·</span>
          <span className="font-medium">Permissions</span>
          <ScopeToggle value={iaScope} onChange={setIaScopeWithSnap} />
          {error && <span className="ml-3 text-red-400">{error}</span>}
          {loading && <span className="ml-3 text-[var(--muted)]">loading…</span>}
        </header>

        {/* CC 2.1.326 — a rule that didn't reach disk is rolled back; say so,
            and name the settings file, instead of letting it look saved. Out of
            the scroll area so it's seen wherever the failed edit was made.
            CC 2.1.327 — an Auto mode save that didn't land uses the same strip. */}
        {saveError && <SaveErrorStrip testId="permissions-save-error" message={saveError} />}
        {autoModeSaveError && <SaveErrorStrip testId="auto-mode-save-error" message={autoModeSaveError} />}
        <div className="flex-1 overflow-y-auto scroll-thin">
          <div className="mx-auto max-w-4xl px-6 py-6">
            <div className="mb-4 flex items-center gap-2">
              {visibleScopes.map((s) => (
                <button
                  key={s.id}
                  onClick={() => setScope(s.id)}
                  className={cn(
                    "rounded-md border border-[var(--border)] px-3 py-1.5 text-sm",
                    scope === s.id
                      ? "bg-[var(--panel-2)] text-[var(--foreground)]"
                      : "bg-[var(--panel)] text-[var(--muted)] hover:text-[var(--foreground)]",
                  )}
                  title={s.path}
                >
                  {s.label}
                </button>
              ))}
              <span className="ml-2 font-mono text-[10px] text-[var(--muted)]">
                {SCOPES.find((s) => s.id === scope)?.path}
              </span>
            </div>

            {/* CC 2.1.246 parity — "Auto mode" tab, account (user) scope
                only: upstream reads `autoMode` from `~/.claude/settings.json`
                exclusively, so this has no Project/Local equivalent. */}
            {iaScope === "account" && (
              <div className="mb-4 flex items-center gap-2">
                {(
                  [
                    { id: "rules", label: "Rules" },
                    { id: "auto-mode", label: "Auto mode" },
                  ] as const
                ).map((t) => (
                  <button
                    key={t.id}
                    data-testid={`permissions-tab-${t.id}`}
                    onClick={() => setTab(t.id)}
                    className={cn(
                      "rounded-md border border-[var(--border)] px-3 py-1.5 text-sm",
                      tab === t.id
                        ? "bg-[var(--panel-2)] text-[var(--foreground)]"
                        : "bg-[var(--panel)] text-[var(--muted)] hover:text-[var(--foreground)]",
                    )}
                  >
                    {t.label}
                  </button>
                ))}
              </div>
            )}

            {tab === "auto-mode" && iaScope === "account" ? (
              <AutoModeTab onSaveErrorChange={setAutoModeSaveError} />
            ) : (
              <>
                {/* CC 2.1.257 parity — "Added a one-time prompt in auto mode
                    before the first file read outside the working
                    directories, with the option to block such reads
                    (permissions.blockReadsOutsideWorkingDirectories)".
                    Claudius has no one-time-prompt equivalent (auto mode's
                    classifier is server-side, inside the SDK), so the
                    setting itself is exposed as a plain per-scope toggle —
                    "true in any settings source wins", same as upstream. */}
                <div className="mb-4 rounded-lg border border-[var(--border)] bg-[var(--panel)]/40 p-3 text-xs">
                  <label className="flex items-start gap-2">
                    <input
                      type="checkbox"
                      data-testid="block-reads-outside-working-dirs"
                      checked={rules[scope].blockReadsOutsideWorkingDirectories}
                      // Disabled until the initial GET lands: otherwise a toggle
                      // flipped during load is clobbered when the (stale) fetch
                      // result replaces the optimistic state.
                      disabled={loading}
                      onChange={(e) =>
                        void updateBlockReadsOutsideWorkingDirectories(scope, e.target.checked)
                      }
                      className="mt-0.5"
                    />
                    <span>
                      <span className="font-medium text-[var(--foreground)]">
                        Block reads outside working directories
                      </span>
                      <p className="mt-0.5 text-[10px] text-[var(--muted)]">
                        Refuse Read/Grep/Glob/LSP file access outside this session&apos;s working
                        directories, in every permission mode. Enabled in any scope applies
                        everywhere.
                      </p>
                    </span>
                  </label>
                  {/* SDK 0.3.314 — write-side twin
                      (permissions.blockWritesOutsideWorkingDirectories):
                      Write/Edit/NotebookEdit outside the working
                      directories; no allow rule lifts it. */}
                  <label className="mt-3 flex items-start gap-2">
                    <input
                      type="checkbox"
                      data-testid="block-writes-outside-working-dirs"
                      checked={rules[scope].blockWritesOutsideWorkingDirectories}
                      disabled={loading}
                      onChange={(e) =>
                        void updateBlockWritesOutsideWorkingDirectories(scope, e.target.checked)
                      }
                      className="mt-0.5"
                    />
                    <span>
                      <span className="font-medium text-[var(--foreground)]">
                        Block writes outside working directories
                      </span>
                      <p className="mt-0.5 text-[10px] text-[var(--muted)]">
                        Refuse Write/Edit/NotebookEdit file access outside this session&apos;s
                        working directories, in every permission mode. No allow rule lifts it.
                        Enabled in any scope applies everywhere.
                      </p>
                    </span>
                  </label>
                  {/* CC 2.1.319 parity — permissions.denyInsteadOfPrompting.
                      Account scope only: the engine reads it from user,
                      --settings and managed sources, never project/local. */}
                  {iaScope === "account" && (
                    <label className="mt-3 flex items-start gap-2">
                      <input
                        type="checkbox"
                        data-testid="deny-instead-of-prompting"
                        checked={rules.user.denyInsteadOfPrompting}
                        disabled={loading}
                        onChange={(e) => void updateDenyInsteadOfPrompting(e.target.checked)}
                        className="mt-0.5"
                      />
                      <span>
                        <span className="font-medium text-[var(--foreground)]">
                          Deny instead of prompting
                        </span>
                        <p className="mt-0.5 text-[10px] text-[var(--muted)]">
                          A tool call that would wait for your approval is denied and the turn
                          continues. Permission cards, questions and plan approval stop appearing
                          and MCP input requests are cancelled; only allow rules, the permission
                          mode, auto mode and PermissionRequest hooks still let calls through.
                          Saved in ~/.claude/settings.json, so it also applies to the terminal
                          CLI.
                        </p>
                      </span>
                    </label>
                  )}
                </div>

                <div className="mb-6 rounded-lg border border-[var(--border)] bg-[var(--panel)]/40 p-3 text-xs">
                  <div className="mb-2 flex items-center gap-1.5 text-[var(--muted)]">
                    <Info className="h-3.5 w-3.5" />
                    Rule syntax
                  </div>
                  <div className="grid grid-cols-1 gap-1 sm:grid-cols-2">
                    {SYNTAX_HINTS.map((h) => (
                      <div key={h.example} className="flex items-baseline gap-2">
                        <code className="font-mono text-[var(--foreground)]">{h.example}</code>
                        <span className="text-[var(--muted)]">{h.note}</span>
                      </div>
                    ))}
                  </div>
                </div>

                <div className="grid grid-cols-1 gap-4 lg:grid-cols-3">
                  {KINDS.map((k) => (
                    <RuleColumn
                      key={k.id}
                      kind={k.id}
                      label={k.label}
                      tone={k.tone}
                      rules={rules[scope][k.id]}
                      onAdd={(v) => add(k.id, v)}
                      onRemove={(v) => remove(k.id, v)}
                    />
                  ))}
                </div>

                {/* Recent Denials — CC 2.1.193 parity */}
                <div
                  data-testid="recent-denials-section"
                  className="mt-6 rounded-lg border border-[var(--border)] bg-[var(--panel)]/40 p-4"
                >
                  <div className="mb-3 flex items-center gap-1.5 text-xs font-medium text-[var(--muted)]">
                    <Clock className="h-3.5 w-3.5" />
                    Recent Denials
                    {denials.length > 0 && (
                      <span className="ml-1 opacity-70">({denials.length})</span>
                    )}
                  </div>
                  {denials.length === 0 ? (
                    <p className="text-[11px] text-[var(--muted)]">
                      No permission denials recorded for this session.
                    </p>
                  ) : (
                    <div className="space-y-1.5">
                      {[...denials].reverse().map((d, i) => (
                        <div
                          key={i}
                          data-testid="recent-denial-entry"
                          className="flex items-center gap-2 rounded-md border border-red-500/20 bg-red-500/5 px-2.5 py-1.5 text-xs"
                        >
                          <code className="font-mono text-red-200">{d.toolName}</code>
                          <span className="text-[var(--muted)]">·</span>
                          <span className="text-[var(--muted)]">{d.reasonType}</span>
                          <span className="ml-auto font-mono text-[10px] text-[var(--muted)]">
                            {new Date(d.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </>
            )}
          </div>
        </div>
      </main>
    </div>
  );
}

/**
 * CC 2.1.246 parity — "Added an Auto mode tab to /permissions for viewing
 * and editing auto mode classifier rules". The classifier itself runs
 * server-side (engine feature, arrives via the SDK); this tab only exposes
 * its configuration (`autoMode.{environment,allow,soft_deny,hard_deny}` in
 * `~/.claude/settings.json`) — four freeform prose-string lists, each with a
 * `$defaults` toggle for whether Anthropic's built-in rules stay in effect
 * alongside the user's own.
 */
function SaveErrorStrip({ testId, message }: { testId: string; message: string }) {
  return (
    <div
      role="alert"
      data-testid={testId}
      className="flex shrink-0 items-start gap-2 border-b border-red-500/30 bg-red-500/10 px-4 py-2 text-xs text-red-300"
    >
      <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
      <span className="min-w-0 [overflow-wrap:anywhere]">{message}</span>
    </div>
  );
}

function AutoModeTab({ onSaveErrorChange }: { onSaveErrorChange: (message: string | null) => void }) {
  const { config, loading, error, saveError, updateConfig, reset } = useAutoMode();
  // CC 2.1.327 — the message survives the rollback refetch; the page shows
  // it above the scroll area so it's seen wherever the failed edit was made.
  useEffect(() => {
    onSaveErrorChange(saveError);
  }, [saveError, onSaveErrorChange]);
  const hasConfig =
    (["environment", "allow", "soft_deny", "hard_deny"] as const).some(
      (k) => (config[k]?.length ?? 0) > 0,
    ) || config.classifyAllShell !== undefined;
  return (
    <div className="space-y-4">
      <div className="rounded-lg border border-[var(--border)] bg-[var(--panel)]/40 p-3 text-xs text-[var(--muted)]">
        <div className="mb-1 flex items-center gap-1.5 font-medium text-[var(--foreground)]">
          <Info className="h-3.5 w-3.5" />
          Auto mode classifier configuration
          {/* CC 2.1.212 — `claude auto-mode reset`. */}
          <button
            data-testid="auto-mode-reset"
            disabled={!hasConfig}
            onClick={() => {
              if (
                confirm(
                  "Reset auto mode to defaults? This clears your Environment / Allow / Soft deny / Hard deny lists and reverts the classifier to its built-in configuration.",
                )
              )
                void reset();
            }}
            className="ml-auto rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 text-[11px] text-[var(--muted)] hover:text-[var(--foreground)] disabled:opacity-40"
            title={hasConfig ? "Restore the default auto-mode configuration" : "Already at defaults"}
          >
            Reset to defaults
          </button>
        </div>
        Auto mode routes tool calls through a server-side classifier instead of asking you. These
        sections tell it what to trust — the classifier&apos;s own judgment isn&apos;t something
        Claudius can override, only inform. Saved to{" "}
        <code className="font-mono text-[var(--foreground)]">~/.claude/settings.json</code>.
        {loading && <span className="ml-2">loading…</span>}
        {error && <span className="ml-2 text-red-400">{error}</span>}
      </div>
      {/* SDK 0.3.312 — `autoMode.classifyAllShell`. */}
      <label
        className="flex items-start gap-2 rounded-lg border border-[var(--border)] bg-[var(--panel)]/40 p-3 text-xs"
      >
        <input
          type="checkbox"
          data-testid="auto-mode-classify-all-shell"
          className="mt-0.5"
          checked={config.classifyAllShell === true}
          onChange={(e) => void updateConfig({ classifyAllShell: e.target.checked })}
        />
        <span>
          <span className="font-medium text-[var(--foreground)]">Classify all shell commands</span>
          <span className="mt-0.5 block text-[10px] text-[var(--muted)]">
            Suspend every Bash/PowerShell allow rule while Auto mode is active so all shell commands
            go through the classifier — safer, but more classifier calls. Off by default.
          </span>
        </span>
      </label>
      <AutoModeSection
        id="environment"
        title="Environment"
        description="What the classifier treats as inside your trust boundary — repos, buckets, domains, services. One entry per line, in plain prose."
        value={config.environment}
        onSave={(next) => void updateConfig({ environment: next })}
      />
      <AutoModeSection
        id="allow"
        title="Allow"
        description="Exceptions to the soft-deny rules below — routine actions the classifier should stop flagging."
        value={config.allow}
        onSave={(next) => void updateConfig({ allow: next })}
      />
      <AutoModeSection
        id="soft-deny"
        title="Soft deny"
        description="Destructive actions the classifier blocks unless your message states the exact intent."
        value={config.soft_deny}
        onSave={(next) => void updateConfig({ soft_deny: next })}
      />
      <AutoModeSection
        id="hard-deny"
        title="Hard deny"
        description="Unconditional boundaries — never overridden by allow rules or stated intent."
        value={config.hard_deny}
        onSave={(next) => void updateConfig({ hard_deny: next })}
      />
    </div>
  );
}

type AutoModeSectionProps = {
  /** Used only to derive this section's `data-testid`s — not an `AutoModeConfig` key (avoids the "soft_deny" vs "soft-deny" testid-casing mismatch). */
  id: string;
  title: string;
  description: string;
  value: string[] | undefined;
  onSave: (next: string[]) => void;
};

/**
 * One `autoMode.*` list as a document editor: a multi-line textarea (one
 * rule per line) plus a "Keep built-in rules" checkbox that adds/removes the
 * literal `"$defaults"` sentinel from the saved array. Commits on blur or on
 * toggling the checkbox — not per keystroke — so typing a multi-line prose
 * rule doesn't fire a save per character.
 */
function AutoModeSection({ id, title, description, value, onSave }: AutoModeSectionProps) {
  const keepDefaults = !!value?.includes("$defaults");
  const customLines = (value ?? []).filter((v) => v !== "$defaults");
  const [draft, setDraft] = useState(customLines.join("\n"));
  // Tracks the last value we either loaded or committed, so an upstream
  // refresh (e.g. after a failed save triggers `refresh()`) can resync the
  // textarea without clobbering in-progress typing on every parent re-render.
  const lastSyncedRef = useRef(customLines.join("\n"));

  useEffect(() => {
    const joined = (value ?? []).filter((v) => v !== "$defaults").join("\n");
    if (joined !== lastSyncedRef.current) {
      lastSyncedRef.current = joined;
      setDraft(joined);
    }
  }, [value]);

  function commit(nextDraft: string, nextKeepDefaults: boolean) {
    const lines = nextDraft
      .split("\n")
      .map((l) => l.trim())
      .filter(Boolean);
    lastSyncedRef.current = lines.join("\n");
    onSave(nextKeepDefaults ? ["$defaults", ...lines] : lines);
  }

  return (
    <div className="rounded-lg border border-[var(--border)] bg-[var(--panel)]/40 p-3">
      <div className="mb-1 flex items-center justify-between gap-2">
        <div className="text-xs font-medium uppercase tracking-wide text-[var(--foreground)]">
          {title}
        </div>
        <label className="flex items-center gap-1.5 text-[10px] text-[var(--muted)]">
          <input
            type="checkbox"
            data-testid={`auto-mode-${id}-keep-defaults`}
            checked={keepDefaults}
            onChange={(e) => commit(draft, e.target.checked)}
          />
          Keep built-in rules
        </label>
      </div>
      <p className="mb-2 text-[10px] text-[var(--muted)]">{description}</p>
      <textarea
        data-testid={`auto-mode-${id}`}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => commit(draft, keepDefaults)}
        placeholder="One rule per line, in plain prose…"
        rows={4}
        className="w-full resize-y rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-[11px] focus:border-[var(--accent)]/60 focus:outline-none"
      />
    </div>
  );
}

type ColumnProps = {
  kind: RuleKind;
  label: string;
  tone: string;
  rules: string[];
  onAdd: (v: string) => void;
  onRemove: (v: string) => void;
};

function RuleColumn({ kind, label, tone, rules, onAdd, onRemove }: ColumnProps) {
  const [draft, setDraft] = useState("");
  // CC 2.1.332 — "Improved `/permissions` to refuse a rule that would be
  // skipped at the next start, such as `rm -rf` with no tool name, and to
  // show the reason". Set when Add is pressed on such a rule; the draft stays
  // so it can be fixed, and typing clears the message.
  const [refusal, setRefusal] = useState<{ error: string; suggestion?: string } | null>(null);
  const draftWouldBeSkipped = !!draft.trim() && !validatePermissionRule(draft.trim(), kind).valid;
  const stillSaves = draftWouldBeSkipped
    ? " Claude Code would skip it at the next start, so it can't be added."
    : " The rule will still save as typed.";
  // CC 2.1.210 parity: `Write(path)` / `NotebookEdit(path)` / `Glob(path)`
  // don't support path scoping — warn (don't block; the rule still saves,
  // matching upstream's "warn at startup" rather than reject) both as the
  // user types and for rules already saved from before this check existed.
  const draftLint = lintPermissionRule(draft);
  // CC 2.1.246 parity: a Bash *allow* rule with a wildcard before a fixed
  // trailing token (e.g. `Bash(git * main)`) also matches options inserted
  // in between — warn, don't block, same as the check above. Scoped to
  // `allow` because a rule matching more than intended is a safety concern
  // only when it widens what auto-runs; over-matching an `ask`/`deny` rule
  // just asks/denies more, which isn't a risk.
  // CC 2.1.323 parity: a `*` in a variable's value (`Bash(PORT=* npm run
  // dev)`) also matches spaces, so the rule approves other commands placed
  // before the named one. Allow-only, same reasoning as the check below. It
  // is the wider hole, so it wins over the subcommand-wildcard warning.
  const draftEnvLint = kind === "allow" ? lintBashEnvWildcardRule(draft) : null;
  const draftBashLint = kind === "allow" && !draftEnvLint ? lintBashWildcardRule(draft) : null;
  // CC 2.1.260 parity: text after a rule's closing parenthesis never
  // matched anything and was silently ignored — warn instead, same
  // "don't block, the rule still saves as typed" treatment as the two
  // lints above. Applies to every kind (allow/ask/deny), not just allow —
  // trailing garbage is a shape problem, not a widen-what-auto-runs one.
  const draftTrailingLint = lintTrailingGarbageRule(draft);
  // CC 2.1.260 parity: `\(` / `\)` in a rule (a Windows path like
  // `Edit(C:\dir\(name)\**)`) is ambiguous against the scope parenthesis —
  // warn and suggest forward slashes. Same non-blocking treatment.
  const draftWinLint = lintWindowsPathParen(draft);
  // CC 2.1.354: an MCP deny/ask rule whose parentheses hold a bare Windows
  // path (`mcp__fs__read_file(C:/repo/**)`) reads `C` as the parameter name.
  // Not for allow — such a rule is refused outright.
  const draftMcpDriveLint = kind !== "allow" ? lintMcpDrivePathRule(draft) : null;
  return (
    <div className={cn("rounded-lg border bg-[var(--panel)]/40", tone)}>
      <div className="border-b border-current/30 px-3 py-2 text-xs font-medium uppercase tracking-wide">
        {label} <span className="ml-1 opacity-70">({rules.length})</span>
      </div>
      <div className="space-y-1.5 p-3">
        {rules.length === 0 && (
          <div className="text-[11px] text-[var(--muted)]">No rules in this scope.</div>
        )}
        {rules.map((r) => {
          const lint = lintPermissionRule(r);
          const envLint = kind === "allow" ? lintBashEnvWildcardRule(r) : null;
          const bashLint = kind === "allow" && !envLint ? lintBashWildcardRule(r) : null;
          const trailingLint = lintTrailingGarbageRule(r);
          const winLint = lintWindowsPathParen(r);
          const mcpDriveLint = kind !== "allow" ? lintMcpDrivePathRule(r) : null;
          // CC 2.1.332 — a rule already in the file that the engine drops at
          // start (hand-edited, or saved before this check) is flagged.
          const skippedReason = permissionRuleRefusalMessage(validatePermissionRule(r, kind));
          return (
            <div
              key={r}
              className="group flex items-center gap-1.5 rounded-md border border-[var(--border)] bg-[var(--panel-2)]/60 px-2 py-1"
            >
              {skippedReason && (
                <span
                  data-testid="permission-rule-skipped-icon"
                  title={`Claude Code skips this rule at start: ${skippedReason}`}
                >
                  <XCircle className="h-3 w-3 shrink-0 text-red-400" />
                </span>
              )}
              {lint && (
                <span
                  data-testid="permission-rule-warning-icon"
                  title={`${lint.tool}(path) isn't a supported path-scoped rule — use ${lint.suggestion} instead`}
                >
                  <AlertTriangle className="h-3 w-3 shrink-0 text-amber-400" />
                </span>
              )}
              {bashLint && (
                <span
                  data-testid="permission-rule-bash-wildcard-warning-icon"
                  title={`The wildcard in "${bashLint.command}" sits before a fixed word — it also matches options inserted in between, not just the subcommand you intended`}
                >
                  <AlertTriangle className="h-3 w-3 shrink-0 text-amber-400" />
                </span>
              )}
              {envLint && (
                <span
                  data-testid="permission-rule-bash-env-wildcard-warning-icon"
                  title={`The * in a variable's value also matches spaces — this rule can approve a different command that has "${envLint.command}" later in the line. Use an exact value.`}
                >
                  <AlertTriangle className="h-3 w-3 shrink-0 text-amber-400" />
                </span>
              )}
              {trailingLint && (
                <span
                  data-testid="permission-rule-trailing-garbage-warning-icon"
                  title={`"${trailingLint.trailing}" after the closing parenthesis never matches anything — this rule is invalid`}
                >
                  <AlertTriangle className="h-3 w-3 shrink-0 text-amber-400" />
                </span>
              )}
              {winLint && (
                <span
                  data-testid="permission-rule-windows-paren-warning-icon"
                  title={`"${winLint.sequence}" is ambiguous against the rule's scope parenthesis — use forward slashes (C:/dir/...) in Windows paths`}
                >
                  <AlertTriangle className="h-3 w-3 shrink-0 text-amber-400" />
                </span>
              )}
              {mcpDriveLint && (
                <span
                  data-testid="permission-rule-mcp-drive-path-warning-icon"
                  title={`This looks like a Windows path, not a parameter name — an MCP rule's parentheses take param:value, e.g. ${mcpDriveLint.suggestion}`}
                >
                  <AlertTriangle className="h-3 w-3 shrink-0 text-amber-400" />
                </span>
              )}
              <code className="flex-1 truncate font-mono text-xs text-[var(--foreground)]">{r}</code>
              <button
                onClick={() => onRemove(r)}
                className="rounded p-0.5 text-[var(--muted)] opacity-0 group-hover:opacity-100 hover:bg-[var(--panel)] hover:text-[var(--foreground)]"
                title="Remove"
              >
                <X className="h-3 w-3" />
              </button>
            </div>
          );
        })}
        <form
          onSubmit={(e) => {
            e.preventDefault();
            const check = validatePermissionRule(draft.trim(), kind);
            if (draft.trim() && !check.valid) {
              setRefusal({ error: check.error, suggestion: check.suggestion });
              return;
            }
            onAdd(draft);
            setDraft("");
          }}
          className="flex items-center gap-1 pt-1"
        >
          <input
            value={draft}
            onChange={(e) => {
              setDraft(e.target.value);
              setRefusal(null);
            }}
            aria-invalid={!!refusal}
            placeholder="add rule"
            className="flex-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-xs focus:border-[var(--accent)]/60 focus:outline-none"
          />
          <button
            type="submit"
            disabled={!draft.trim()}
            className="rounded-md bg-[var(--accent)] p-1 text-white hover:opacity-90 disabled:opacity-40"
          >
            <Plus className="h-3.5 w-3.5" />
          </button>
        </form>
        {refusal && (
          <p
            data-testid="permission-rule-refused"
            role="alert"
            className="flex items-start gap-1 text-[10px] text-red-300"
          >
            <XCircle className="mt-px h-3 w-3 shrink-0" />
            <span>
              Not added — Claude Code would skip this rule at the next start: {refusal.error}.
              {refusal.suggestion && <> {refusal.suggestion}.</>}
            </span>
          </p>
        )}
        {draftLint && (
          <p
            data-testid="permission-rule-warning"
            className="flex items-start gap-1 text-[10px] text-amber-400"
          >
            <AlertTriangle className="mt-px h-3 w-3 shrink-0" />
            <span>
              <code className="font-mono">{draftLint.tool}(path)</code> isn&apos;t a supported
              path-scoped rule — use <code className="font-mono">{draftLint.suggestion}</code> instead.
              {stillSaves}
            </span>
          </p>
        )}
        {draftBashLint && (
          <p
            data-testid="permission-rule-bash-wildcard-warning"
            className="flex items-start gap-1 text-[10px] text-amber-400"
          >
            <AlertTriangle className="mt-px h-3 w-3 shrink-0" />
            <span>
              The wildcard in <code className="font-mono">{draftBashLint.command}</code> sits before a
              fixed word — it also matches options inserted in between (e.g. a flag), not just the
              subcommand you intended.{stillSaves}
            </span>
          </p>
        )}
        {draftEnvLint && (
          <p
            data-testid="permission-rule-bash-env-wildcard-warning"
            className="flex items-start gap-1 text-[10px] text-amber-400"
          >
            <AlertTriangle className="mt-px h-3 w-3 shrink-0" />
            <span>
              <code className="font-mono">{draftEnvLint.rule}</code> has a * in a variable&apos;s value.
              A * also matches spaces, so this rule can also approve a different command that has{" "}
              <code className="font-mono">{draftEnvLint.command}</code> later in the line, without a
              prompt. Give the variable an exact value instead.{stillSaves}
            </span>
          </p>
        )}
        {draftTrailingLint && (
          <p
            data-testid="permission-rule-trailing-garbage-warning"
            className="flex items-start gap-1 text-[10px] text-amber-400"
          >
            <AlertTriangle className="mt-px h-3 w-3 shrink-0" />
            <span>
              <code className="font-mono">{draftTrailingLint.trailing}</code> after the closing
              parenthesis never matches anything — this rule is invalid.{stillSaves}
            </span>
          </p>
        )}
        {draftWinLint && (
          <p
            data-testid="permission-rule-windows-paren-warning"
            className="flex items-start gap-1 text-[10px] text-amber-400"
          >
            <AlertTriangle className="mt-px h-3 w-3 shrink-0" />
            <span>
              <code className="font-mono">{draftWinLint.sequence}</code> is ambiguous against the
              rule&apos;s scope parenthesis — in a Windows path use forward slashes (
              <code className="font-mono">C:/dir/(name)/**</code>).{stillSaves}
            </span>
          </p>
        )}
        {draftMcpDriveLint && (
          <p
            data-testid="permission-rule-mcp-drive-path-warning"
            className="flex items-start gap-1 text-[10px] text-amber-400"
          >
            <AlertTriangle className="mt-px h-3 w-3 shrink-0" />
            <span>
              This looks like a Windows path, not a parameter name — an MCP rule&apos;s parentheses
              take <code className="font-mono">param:value</code>, e.g.{" "}
              <code className="font-mono">{draftMcpDriveLint.suggestion}</code>. As typed, the parameter
              name is <code className="font-mono">{draftMcpDriveLint.drive}</code>.{stillSaves}
            </span>
          </p>
        )}
      </div>
    </div>
  );
}
