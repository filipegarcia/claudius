"use client";

import { useEffect, useRef, useState } from "react";
import { ChevronDown, ChevronRight, CircuitBoard, FolderOpen, Image as ImageIcon, Type, X } from "lucide-react";
import { Overlay } from "@/components/overlays/Overlay";
import { DirectoryPicker } from "./DirectoryPicker";
import { ModelPicker } from "@/components/panels/widgets/ModelPicker";
import type { Icon, Workspace, WorkspaceDefaults } from "@/lib/server/workspaces-store";

const PRESET_COLORS = [
  "#d97757",
  "#5588dd",
  "#9d6cdd",
  "#2e9d8f",
  "#dd8e44",
  "#cc5577",
  "#33aabb",
  "#7d8a4c",
];

type Props = {
  initial?: Workspace;
  onCancel: () => void;
  onSubmit: (input: {
    name: string;
    rootPath: string;
    icon?: Icon;
    defaults?: WorkspaceDefaults;
  }) => Promise<{ ok: true; workspace: Workspace } | { ok: false; error: string }>;
  onIconUpload?: (id: string, file: File) => Promise<boolean>;
  /**
   * New-workspace only. Fires once the workspace exists AND any pending icon
   * upload has finished — the place for callers to navigate into it. Doing
   * the navigation inside `onSubmit` instead would race the icon upload
   * (a hard navigation aborts the in-flight request). If the icon upload
   * fails the form stays open with an error; closing it then still fires
   * `onCreated`, because the workspace exists and is already selected.
   */
  onCreated?: (workspace: Workspace) => void;
  onDelete?: () => Promise<void>;
};

type PendingImage = { file: File; previewUrl: string };

export function WorkspaceForm({
  initial,
  onCancel,
  onSubmit,
  onIconUpload,
  onCreated,
  onDelete,
}: Props) {
  // Set once a new workspace has been created, so a retry after a failed icon
  // upload doesn't create a duplicate, and closing the form still hands off
  // to `onCreated`.
  const createdRef = useRef<Workspace | null>(null);
  const close = () => {
    const created = createdRef.current;
    if (created && onCreated) onCreated(created);
    else onCancel();
  };
  const [name, setName] = useState(initial?.name ?? "");
  const [rootPath, setRootPath] = useState(initial?.rootPath ?? "");
  const [iconKind, setIconKind] = useState<"letter" | "image">(initial?.icon.kind ?? "letter");
  const [letter, setLetter] = useState(
    initial?.icon.kind === "letter" ? initial.icon.letter : (initial?.name ?? "C").charAt(0).toUpperCase(),
  );
  const [color, setColor] = useState(
    initial?.icon.kind === "letter" ? initial.icon.color : PRESET_COLORS[0],
  );
  const [pendingImage, setPendingImage] = useState<PendingImage | null>(null);
  const [defaultModel, setDefaultModel] = useState(initial?.defaults?.model ?? "");
  const [defaultMode, setDefaultMode] = useState<"" | NonNullable<WorkspaceDefaults["permissionMode"]>>(
    // For new workspaces, prefill `bypassPermissions` so agents can run
    // unattended out of the box (matches how most users actually use this).
    // When editing, respect whatever was previously saved — including "".
    initial ? (initial.defaults?.permissionMode ?? "") : "bypassPermissions",
  );
  // Default main-thread agent (SDK Options.agent). Sourced from the file-based
  // agents in this workspace's .claude/agents (+ ~/.claude/agents); "" = the
  // default agent. Built-in agents (general-purpose, Explore) aren't listed
  // here because they're plugin-provided, not on disk pre-session.
  const [defaultAgent, setDefaultAgent] = useState(initial?.defaults?.agent ?? "");
  // Spend cap (USD) for new sessions — empty string = no cap. Stored as text so
  // the input can be cleared; coerced to a positive number on submit.
  const [defaultBudget, setDefaultBudget] = useState(
    initial?.defaults?.maxBudgetUsd != null ? String(initial.defaults.maxBudgetUsd) : "",
  );
  // Soft token budget (model paces against it) — empty = no hint.
  const [defaultTaskBudget, setDefaultTaskBudget] = useState(
    initial?.defaults?.taskBudgetTokens != null ? String(initial.defaults.taskBudgetTokens) : "",
  );
  // Hard turn cap — empty = no cap.
  const [defaultMaxTurns, setDefaultMaxTurns] = useState(
    initial?.defaults?.maxTurns != null ? String(initial.defaults.maxTurns) : "",
  );
  // Fallback model id — empty = no fallback. Plain text (not the model picker)
  // since it's an advanced field and accepts any model id alias.
  const [defaultFallback, setDefaultFallback] = useState(initial?.defaults?.fallbackModel ?? "");
  // Sandbox toggle — runs shell commands in the engine's sandbox (Seatbelt on
  // macOS, bubblewrap on Linux/WSL). The Session forwards
  // `failIfUnavailable: false` so a machine without sandbox support degrades
  // to unsandboxed rather than a fatal config error.
  const [defaultSandbox, setDefaultSandbox] = useState<boolean>(
    initial?.defaults?.sandboxEnabled === true,
  );
  // Skip filesystem isolation while keeping network egress control (CC
  // 2.1.216's `sandbox.filesystem.disabled`). Only meaningful when the
  // sandbox itself is on — cleared alongside it on save.
  const [defaultSandboxNoFs, setDefaultSandboxNoFs] = useState<boolean>(
    initial?.defaults?.sandboxFilesystemDisabled === true,
  );
  // CC 2.1.219 — sandbox network egress allow-list. One domain per line; the
  // "strict" toggle makes the list exhaustive (deny everything else). Only
  // meaningful when the sandbox is on — cleared alongside it on save.
  const [defaultSandboxDomains, setDefaultSandboxDomains] = useState<string>(
    (initial?.defaults?.sandboxNetworkAllowedDomains ?? []).join("\n"),
  );
  const [defaultSandboxStrict, setDefaultSandboxStrict] = useState<boolean>(
    initial?.defaults?.sandboxNetworkStrictAllowlist === true,
  );
  // CC 2.1.341 — Claude Code stopped letting sandboxed commands read saved
  // logins (SSH keys, cloud CLI credentials) by default. Opt back in per
  // workspace (`sandbox.credentials.preset: "none"`). Only meaningful when the
  // sandbox is on — cleared alongside it on save.
  const [defaultSandboxLogins, setDefaultSandboxLogins] = useState<boolean>(
    initial?.defaults?.sandboxAllowSavedLogins === true,
  );
  // SDK 0.3.346 — macOS sandbox: allow `git clone` / `git init` in the cwd
  // (`sandbox.allowNewRepositories`). Cleared alongside the sandbox on save.
  const [defaultSandboxNewRepos, setDefaultSandboxNewRepos] = useState<boolean>(
    initial?.defaults?.sandboxAllowNewRepositories === true,
  );
  // 1M-token context beta — off by default; raises cost a lot and is Sonnet-only.
  const [default1m, setDefault1m] = useState<boolean>(
    initial?.defaults?.enable1mContext === true,
  );
  // Ephemeral sessions = persistSession:false. Off by default (sessions persist).
  const [defaultEphemeral, setDefaultEphemeral] = useState<boolean>(
    initial?.defaults?.persistSession === false,
  );
  // Restricted mode (CC 2.1.248 `--restricted`): block Bash/BashOutput/KillBash
  // + WebFetch and refuse bypassPermissions. Off by default.
  const [defaultRestricted, setDefaultRestricted] = useState<boolean>(
    initial?.defaults?.restrictedMode === true,
  );
  // Extra system-prompt steering appended to the Claude Code preset.
  const [defaultSysAppend, setDefaultSysAppend] = useState(
    initial?.defaults?.systemPromptAppend ?? "",
  );
  // Custom plan-mode workflow body (applies in plan permission mode).
  const [defaultPlanInstr, setDefaultPlanInstr] = useState(
    initial?.defaults?.planModeInstructions ?? "",
  );
  // Additional directories the agent may access (one absolute path per line).
  const [defaultAddlDirs, setDefaultAddlDirs] = useState(
    (initial?.defaults?.additionalDirectories ?? []).join("\n"),
  );
  const [agentNames, setAgentNames] = useState<string[]>([]);
  // The block below the basic Model / Permission mode / Agent fields is
  // collapsed by default so the form doesn't look intimidating on first use.
  // When editing a workspace that already has any advanced default set, we
  // auto-expand so the user sees what's currently in effect.
  const initialDefaults = initial?.defaults;
  const hasAdvancedSaved = !!(
    initialDefaults?.maxBudgetUsd ||
    initialDefaults?.fallbackModel ||
    initialDefaults?.taskBudgetTokens ||
    initialDefaults?.maxTurns ||
    initialDefaults?.sandboxEnabled ||
    initialDefaults?.sandboxFilesystemDisabled ||
    initialDefaults?.enable1mContext ||
    initialDefaults?.persistSession === false ||
    initialDefaults?.restrictedMode ||
    initialDefaults?.systemPromptAppend ||
    initialDefaults?.planModeInstructions ||
    (initialDefaults?.additionalDirectories?.length ?? 0) > 0
  );
  const [showAdvanced, setShowAdvanced] = useState(hasAdvancedSaved);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [showPicker, setShowPicker] = useState(false);
  const [showModelPicker, setShowModelPicker] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);
  const modelTriggerRef = useRef<HTMLButtonElement>(null);

  // When creating a new workspace, the auto-derived letter follows the
  // first non-whitespace character of `name`. The user is also free to
  // override `letter` directly (color/letter swatch picker), so we don't
  // overwrite an explicit choice — only re-derive when `name` changes.
  // Done via the "store previous props" pattern so the setState isn't
  // inside an effect body.
  // https://react.dev/reference/react/useState#storing-information-from-previous-renders
  const [lastName, setLastName] = useState(name);
  if (lastName !== name) {
    setLastName(name);
    if (!initial) setLetter((name.match(/\S/)?.[0] ?? "C").toUpperCase());
  }

  // Revoke object URLs on change/unmount.
  useEffect(() => {
    return () => {
      if (pendingImage) URL.revokeObjectURL(pendingImage.previewUrl);
    };
  }, [pendingImage]);

  // Load the file-based agents available in this workspace so the default-agent
  // dropdown can list them. Best-effort; the fetch only sets state in its async
  // callback (no synchronous setState in the effect body).
  useEffect(() => {
    const cwd = rootPath.trim();
    if (!cwd) return;
    let cancelled = false;
    fetch(`/api/agents?cwd=${encodeURIComponent(cwd)}`)
      .then((r) => (r.ok ? r.json() : null))
      .then((d: { scopes?: Array<{ files?: Array<{ name?: string }> }> } | null) => {
        if (cancelled || !d) return;
        const names = new Set<string>();
        for (const s of d.scopes ?? []) {
          for (const f of s.files ?? []) {
            if (typeof f.name === "string") names.add(f.name);
          }
        }
        setAgentNames([...names].sort((a, b) => a.localeCompare(b)));
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [rootPath]);

  function pickImageFile(file: File) {
    if (pendingImage) URL.revokeObjectURL(pendingImage.previewUrl);
    setPendingImage({ file, previewUrl: URL.createObjectURL(file) });
    setIconKind("image");
  }

  async function submit() {
    setError(null);
    if (!name.trim()) return setError("name required");
    if (!rootPath.trim()) return setError("rootPath required");
    setSubmitting(true);
    try {
      // Letter icon: just submit. Image icon: submit (saves with letter as
      // placeholder), then upload the file — the upload helper PATCHes the
      // icon field to {kind:"image", ext} once it lands.
      const icon: Icon | undefined = iconKind === "letter" ? { kind: "letter", letter, color } : undefined;
      const defaults: WorkspaceDefaults = {
        // Carry forward any defaults the user didn't surface in this v1 form
        // (mcpServerIds, autoMemoryEnabled, claudeMdExcludes, additionalDirectories).
        ...(initial?.defaults ?? {}),
      };
      if (defaultModel.trim()) defaults.model = defaultModel.trim();
      else delete defaults.model;
      if (defaultMode) defaults.permissionMode = defaultMode;
      else delete defaults.permissionMode;
      if (defaultAgent.trim()) defaults.agent = defaultAgent.trim();
      else delete defaults.agent;
      const budget = Number(defaultBudget);
      if (defaultBudget.trim() && Number.isFinite(budget) && budget > 0) defaults.maxBudgetUsd = budget;
      else delete defaults.maxBudgetUsd;
      const taskBudget = Number(defaultTaskBudget);
      if (defaultTaskBudget.trim() && Number.isFinite(taskBudget) && taskBudget > 0)
        defaults.taskBudgetTokens = Math.floor(taskBudget);
      else delete defaults.taskBudgetTokens;
      const turns = Number(defaultMaxTurns);
      if (defaultMaxTurns.trim() && Number.isFinite(turns) && turns > 0)
        defaults.maxTurns = Math.floor(turns);
      else delete defaults.maxTurns;
      if (defaultFallback.trim()) defaults.fallbackModel = defaultFallback.trim();
      else delete defaults.fallbackModel;
      if (defaultSandbox) defaults.sandboxEnabled = true;
      else delete defaults.sandboxEnabled;
      if (defaultSandbox && defaultSandboxNoFs) defaults.sandboxFilesystemDisabled = true;
      else delete defaults.sandboxFilesystemDisabled;
      // Without filesystem isolation saved logins are readable anyway.
      if (defaultSandbox && !defaultSandboxNoFs && defaultSandboxLogins) defaults.sandboxAllowSavedLogins = true;
      else delete defaults.sandboxAllowSavedLogins;
      if (defaultSandbox && defaultSandboxNewRepos) defaults.sandboxAllowNewRepositories = true;
      else delete defaults.sandboxAllowNewRepositories;
      // CC 2.1.219 — network allow-list, only when the sandbox is on.
      const sandboxDomains = defaultSandboxDomains
        .split("\n")
        .map((d) => d.trim())
        .filter(Boolean);
      if (defaultSandbox && sandboxDomains.length > 0)
        defaults.sandboxNetworkAllowedDomains = sandboxDomains;
      else delete defaults.sandboxNetworkAllowedDomains;
      if (defaultSandbox && defaultSandboxStrict) defaults.sandboxNetworkStrictAllowlist = true;
      else delete defaults.sandboxNetworkStrictAllowlist;
      if (default1m) defaults.enable1mContext = true;
      else delete defaults.enable1mContext;
      if (defaultEphemeral) defaults.persistSession = false;
      else delete defaults.persistSession;
      if (defaultRestricted) defaults.restrictedMode = true;
      else delete defaults.restrictedMode;
      if (defaultSysAppend.trim()) defaults.systemPromptAppend = defaultSysAppend.trim();
      else delete defaults.systemPromptAppend;
      if (defaultPlanInstr.trim()) defaults.planModeInstructions = defaultPlanInstr.trim();
      else delete defaults.planModeInstructions;
      const dirs = defaultAddlDirs
        .split("\n")
        .map((d) => d.trim())
        .filter(Boolean);
      if (dirs.length > 0) defaults.additionalDirectories = dirs;
      else delete defaults.additionalDirectories;
      const r = createdRef.current
        ? ({ ok: true, workspace: createdRef.current } as const)
        : await onSubmit({
            name: name.trim(),
            rootPath: rootPath.trim(),
            icon,
            defaults,
          });
      if (!r.ok) {
        setError(r.error);
        return;
      }
      if (!initial) createdRef.current = r.workspace;
      if (pendingImage && onIconUpload) {
        const ok = await onIconUpload(r.workspace.id, pendingImage.file);
        if (!ok) {
          setError("workspace saved, but icon upload failed");
          return;
        }
      }
      if (!initial) onCreated?.(r.workspace);
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <>
      <Overlay
        title={initial ? `Edit ${initial.name}` : "New workspace"}
        subtitle="Workspace"
        onClose={close}
        width={520}
      >
        <div className="space-y-3 px-4 py-4">
          <Field label="Name">
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="Claudius"
              className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-sm focus:outline-none"
            />
          </Field>
          <Field label="Root folder (absolute path)">
            <div className="flex gap-2">
              <input
                value={rootPath}
                onChange={(e) => setRootPath(e.target.value)}
                placeholder="/Users/you/projects/claudius"
                className="flex-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
              />
              <button
                type="button"
                onClick={() => setShowPicker(true)}
                title="Browse for folder"
                className="flex shrink-0 items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel)] px-2 py-1.5 text-xs hover:bg-[var(--panel-2)]"
              >
                <FolderOpen className="h-3 w-3" /> Browse…
              </button>
            </div>
          </Field>
          <div>
            <div className="mb-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">Icon</div>
            <div className="flex gap-2">
              <button
                type="button"
                onClick={() => setIconKind("letter")}
                className={`flex items-center gap-1 rounded-md border px-2 py-1 text-xs ${
                  iconKind === "letter"
                    ? "border-[var(--accent)] bg-[var(--panel-2)]"
                    : "border-[var(--border)] bg-[var(--panel)]"
                }`}
              >
                <Type className="h-3 w-3" /> Letter
              </button>
              <button
                type="button"
                onClick={() => setIconKind("image")}
                className={`flex items-center gap-1 rounded-md border px-2 py-1 text-xs ${
                  iconKind === "image"
                    ? "border-[var(--accent)] bg-[var(--panel-2)]"
                    : "border-[var(--border)] bg-[var(--panel)]"
                }`}
              >
                <ImageIcon className="h-3 w-3" /> Image
              </button>
            </div>
            {iconKind === "letter" ? (
              <div className="mt-2 flex items-center gap-3">
                <div
                  className="flex h-12 w-12 shrink-0 items-center justify-center rounded-lg font-semibold text-white"
                  style={{ background: color, fontSize: 24 }}
                >
                  {letter || "?"}
                </div>
                <div className="flex flex-col gap-1">
                  <input
                    value={letter}
                    onChange={(e) => setLetter(e.target.value.slice(0, 2))}
                    className="w-16 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-xs focus:outline-none"
                  />
                  <div className="flex gap-1">
                    {PRESET_COLORS.map((c) => (
                      <button
                        key={c}
                        type="button"
                        onClick={() => setColor(c)}
                        className={`h-4 w-4 rounded border ${
                          c === color ? "ring-2 ring-[var(--foreground)] ring-offset-2 ring-offset-[var(--panel)]" : ""
                        }`}
                        style={{ background: c, borderColor: c }}
                      />
                    ))}
                  </div>
                </div>
              </div>
            ) : (
              <div className="mt-2 flex items-start gap-3">
                {pendingImage ? (
                  <div className="relative">
                    {/* eslint-disable-next-line @next/next/no-img-element */}
                    <img
                      // `startsWith("blob:")` is the runtime allowlist;
                      // `encodeURI` is the CodeQL sanitizer barrier.
                      // CodeQL's js/xss-through-dom propagates taint
                      // through `URL.createObjectURL` (modeled as a flow
                      // step, not a sanitizer) so the resulting blob URL
                      // is still considered tainted at the JSX sink.
                      // CodeQL recognizes `encodeURI` (along with
                      // encodeURIComponent and escape) as a sanitizer for
                      // this query; `encodeURI` is a no-op on a valid
                      // `blob:` URL since it doesn't encode `:`, `/`, or
                      // hex chars, so the rendered preview still works.
                      // Earlier attempts (a15877f, 044258f, and the
                      // inline `new URL().protocol === "blob:"` that
                      // briefly replaced this) didn't satisfy CodeQL —
                      // see those commits for context.
                      src={pendingImage.previewUrl.startsWith("blob:") ? encodeURI(pendingImage.previewUrl) : ""}
                      alt="preview"
                      className="h-12 w-12 rounded-lg border border-[var(--border)] object-cover"
                    />
                    <button
                      type="button"
                      onClick={() => {
                        URL.revokeObjectURL(pendingImage.previewUrl);
                        setPendingImage(null);
                      }}
                      title="Remove"
                      className="absolute -right-1.5 -top-1.5 flex h-4 w-4 items-center justify-center rounded-full border border-[var(--border)] bg-[var(--panel)] text-[var(--muted)] hover:text-red-400"
                    >
                      <X className="h-2.5 w-2.5" />
                    </button>
                  </div>
                ) : initial?.icon.kind === "image" ? (
                  // eslint-disable-next-line @next/next/no-img-element
                  <img
                    src={`/api/workspaces/${initial.id}/icon`}
                    alt="current"
                    className="h-12 w-12 rounded-lg border border-[var(--border)] object-cover"
                  />
                ) : (
                  <div className="flex h-12 w-12 items-center justify-center rounded-lg border border-dashed border-[var(--border)] text-[var(--muted)]">
                    <ImageIcon className="h-5 w-5" />
                  </div>
                )}
                <div className="flex flex-col gap-1">
                  <button
                    type="button"
                    onClick={() => fileRef.current?.click()}
                    className="rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-3 py-1.5 text-xs hover:bg-[var(--panel)]"
                  >
                    Choose image…
                  </button>
                  <span className="text-[11px] text-[var(--muted)]">PNG / JPEG / WebP, ≤2 MB</span>
                </div>
                <input
                  ref={fileRef}
                  type="file"
                  accept="image/png,image/jpeg,image/webp"
                  hidden
                  onChange={(e) => {
                    const f = e.target.files?.[0];
                    if (f) pickImageFile(f);
                    e.target.value = "";
                  }}
                />
              </div>
            )}
          </div>
          <div>
            <div className="mb-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">
              Defaults for new sessions
            </div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              <Field label="Model">
                {/* Same picker used in the right-rail SessionCard — fed
                    by the sessionless `/api/models` endpoint. Empty value
                    is treated as "(Inherit machine default)" via the
                    picker's `showInherit` option. */}
                <button
                  ref={modelTriggerRef}
                  type="button"
                  onClick={() => setShowModelPicker((o) => !o)}
                  aria-haspopup="dialog"
                  aria-expanded={showModelPicker}
                  className="flex w-full items-center gap-1.5 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-left font-mono text-xs hover:bg-[var(--panel)] focus:outline-none"
                >
                  <CircuitBoard className="h-3 w-3 shrink-0 text-[var(--accent)]" />
                  <span
                    className={
                      defaultModel
                        ? "truncate"
                        : "truncate text-[var(--muted)]"
                    }
                  >
                    {defaultModel || "(inherit machine default)"}
                  </span>
                  <ChevronDown
                    className={`ml-auto h-3 w-3 shrink-0 text-[var(--muted)] transition-transform ${
                      showModelPicker ? "rotate-180" : ""
                    }`}
                  />
                </button>
              </Field>
              <Field label="Permission mode">
                <select
                  value={defaultMode}
                  onChange={(e) => setDefaultMode(e.target.value as typeof defaultMode)}
                  className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
                >
                  {/* CC 2.1.321 parity — "Fixed /config showing Manual as the
                      default permission mode when new sessions start in auto
                      mode". Leaving this unset doesn't inherit anything:
                      createWorkspace stamps DEFAULT_WORKSPACE_DEFAULTS
                      (permissionMode "auto"), so say so. */}
                  <option value="">(auto — Claudius default)</option>
                  <option value="default">default</option>
                  <option value="acceptEdits">acceptEdits</option>
                  <option value="plan">plan</option>
                  <option value="bypassPermissions">bypassPermissions</option>
                </select>
              </Field>
            </div>
            <Field label="Agent">
              <select
                value={defaultAgent}
                onChange={(e) => setDefaultAgent(e.target.value)}
                className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
              >
                <option value="">(default agent)</option>
                {/* Keep a saved value selectable even if its file is gone or
                    it's a non-file agent we didn't enumerate. */}
                {defaultAgent && !agentNames.includes(defaultAgent) && (
                  <option value={defaultAgent}>{defaultAgent}</option>
                )}
                {agentNames.map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
              </select>
            </Field>
            <button
              type="button"
              onClick={() => setShowAdvanced((o) => !o)}
              aria-expanded={showAdvanced}
              className="mt-2 flex items-center gap-1 text-[10px] uppercase tracking-wide text-[var(--muted)] hover:text-[var(--foreground)]"
            >
              {showAdvanced ? (
                <ChevronDown className="h-3 w-3" />
              ) : (
                <ChevronRight className="h-3 w-3" />
              )}
              <span>Advanced</span>
            </button>
            {showAdvanced && (
              <div className="mt-1">
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  <Field label="Spend cap (USD)">
                    <input
                      type="number"
                      inputMode="decimal"
                      min="0"
                      step="0.5"
                      value={defaultBudget}
                      onChange={(e) => setDefaultBudget(e.target.value)}
                      placeholder="no cap"
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
                    />
                  </Field>
                  <Field label="Fallback model">
                    <input
                      type="text"
                      value={defaultFallback}
                      onChange={(e) => setDefaultFallback(e.target.value)}
                      placeholder="none (e.g. claude-haiku-4-5)"
                      spellCheck={false}
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
                    />
                  </Field>
                  <Field label="Token budget (soft)">
                    <input
                      type="number"
                      inputMode="numeric"
                      min="0"
                      step="10000"
                      value={defaultTaskBudget}
                      onChange={(e) => setDefaultTaskBudget(e.target.value)}
                      placeholder="no hint"
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
                    />
                  </Field>
                  <Field label="Max turns">
                    <input
                      type="number"
                      inputMode="numeric"
                      min="0"
                      step="1"
                      value={defaultMaxTurns}
                      onChange={(e) => setDefaultMaxTurns(e.target.value)}
                      placeholder="no cap"
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
                    />
                  </Field>
                </div>
                <label className="mt-2 flex cursor-pointer items-center gap-2 text-xs">
                  <input
                    type="checkbox"
                    checked={defaultSandbox}
                    onChange={(e) => {
                      setDefaultSandbox(e.target.checked);
                      // Reset the nested option when the parent turns off —
                      // otherwise re-checking Sandbox later would silently
                      // re-reveal "Skip filesystem isolation" already
                      // checked, with no visible state change to explain why.
                      if (!e.target.checked) {
                        setDefaultSandboxNoFs(false);
                        setDefaultSandboxStrict(false);
                        setDefaultSandboxLogins(false);
                        setDefaultSandboxNewRepos(false);
                      }
                    }}
                    className="h-3 w-3 rounded border-[var(--border)] bg-[var(--panel-2)]"
                  />
                  <span>Sandbox shell commands</span>
                  <span className="text-[10px] text-[var(--muted)]">
                    macOS (Seatbelt) and Linux (bubblewrap).
                  </span>
                </label>
                {defaultSandbox && (
                  <label className="mt-2 ml-5 flex cursor-pointer items-center gap-2 text-xs">
                    <input
                      type="checkbox"
                      checked={defaultSandboxNoFs}
                      onChange={(e) => setDefaultSandboxNoFs(e.target.checked)}
                      className="h-3 w-3 rounded border-[var(--border)] bg-[var(--panel-2)]"
                    />
                    <span>Skip filesystem isolation</span>
                    <span className="text-[10px] text-[var(--muted)]">
                      Keeps network egress control; commands see the real
                      filesystem.
                    </span>
                  </label>
                )}
                {defaultSandbox && (
                  <label
                    className={`mt-2 ml-5 flex items-center gap-2 text-xs ${defaultSandboxNoFs ? "opacity-60" : "cursor-pointer"}`}
                  >
                    <input
                      type="checkbox"
                      data-testid="workspace-sandbox-saved-logins"
                      checked={defaultSandboxLogins && !defaultSandboxNoFs}
                      disabled={defaultSandboxNoFs}
                      onChange={(e) => setDefaultSandboxLogins(e.target.checked)}
                      className="h-3 w-3 rounded border-[var(--border)] bg-[var(--panel-2)]"
                    />
                    <span>Let sandboxed commands read saved logins</span>
                    <span className="text-[10px] text-[var(--muted)]">
                      {defaultSandboxNoFs
                        ? "Already readable without filesystem isolation."
                        : "For git over SSH and cloud CLIs: exposes ~/.ssh, ~/.aws, gcloud, GnuPG and Claude's own sign-in."}
                    </span>
                  </label>
                )}
                {defaultSandbox && (
                  <label className="mt-2 ml-5 flex cursor-pointer items-center gap-2 text-xs">
                    <input
                      type="checkbox"
                      data-testid="workspace-sandbox-new-repos"
                      checked={defaultSandboxNewRepos}
                      onChange={(e) => setDefaultSandboxNewRepos(e.target.checked)}
                      className="h-3 w-3 rounded border-[var(--border)] bg-[var(--panel-2)]"
                    />
                    <span>Let sandboxed commands create git repositories</span>
                    <span className="text-[10px] text-[var(--muted)]">
                      macOS: allows git clone / git init in the working directory. Existing repositories stay protected.
                    </span>
                  </label>
                )}
                {defaultSandbox && (
                  <div className="mt-2 ml-5 text-xs">
                    <div className="mb-1 flex items-center gap-2">
                      <span>Network allow-list</span>
                      <span className="text-[10px] text-[var(--muted)]">
                        One domain per line (e.g. <code className="font-mono">api.github.com</code>).
                      </span>
                    </div>
                    <textarea
                      data-testid="workspace-sandbox-domains"
                      value={defaultSandboxDomains}
                      onChange={(e) => setDefaultSandboxDomains(e.target.value)}
                      rows={3}
                      spellCheck={false}
                      placeholder={"api.github.com\nregistry.npmjs.org"}
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] focus:outline-none"
                    />
                    <label className="mt-1 flex cursor-pointer items-center gap-2">
                      <input
                        type="checkbox"
                        data-testid="workspace-sandbox-strict"
                        checked={defaultSandboxStrict}
                        onChange={(e) => setDefaultSandboxStrict(e.target.checked)}
                        className="h-3 w-3 rounded border-[var(--border)] bg-[var(--panel-2)]"
                      />
                      <span>Strict allow-list</span>
                      <span className="text-[10px] text-[var(--muted)]">
                        Deny every domain not listed above (instead of adding to
                        the defaults).
                      </span>
                    </label>
                  </div>
                )}
                <label className="mt-2 flex cursor-pointer items-center gap-2 text-xs">
                  <input
                    type="checkbox"
                    checked={default1m}
                    onChange={(e) => setDefault1m(e.target.checked)}
                    className="h-3 w-3 rounded border-[var(--border)] bg-[var(--panel-2)]"
                  />
                  <span>1M context window</span>
                  <span className="text-[10px] text-[var(--muted)]">
                    Only needed for Sonnet 4/4.5; newer models include 1M by
                    default. Significantly higher cost.
                  </span>
                </label>
                <label className="mt-2 flex cursor-pointer items-center gap-2 text-xs">
                  <input
                    type="checkbox"
                    checked={defaultEphemeral}
                    onChange={(e) => setDefaultEphemeral(e.target.checked)}
                    className="h-3 w-3 rounded border-[var(--border)] bg-[var(--panel-2)]"
                  />
                  <span>Ephemeral sessions</span>
                  <span className="text-[10px] text-[var(--muted)]">
                    Not saved to disk — can&apos;t be resumed or shown in history.
                  </span>
                </label>
                <label className="mt-2 flex cursor-pointer items-center gap-2 text-xs">
                  <input
                    type="checkbox"
                    data-testid="workspace-restricted-mode"
                    checked={defaultRestricted}
                    onChange={(e) => setDefaultRestricted(e.target.checked)}
                    className="h-3 w-3 rounded border-[var(--border)] bg-[var(--panel-2)]"
                  />
                  <span>Restricted mode</span>
                  <span className="text-[10px] text-[var(--muted)]">
                    Blocks command/code tools (Bash) and web fetch, and refuses
                    bypass-permissions. File edits stay confined to the workspace.
                  </span>
                </label>
                <Field label="System prompt append">
                  <textarea
                    value={defaultSysAppend}
                    onChange={(e) => setDefaultSysAppend(e.target.value)}
                    placeholder="Extra steering added to every session (e.g. &quot;Always use TypeScript&quot;). Distinct from CLAUDE.md."
                    rows={3}
                    className="w-full resize-y rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
                  />
                </Field>
                <Field label="Plan-mode instructions">
                  <textarea
                    value={defaultPlanInstr}
                    onChange={(e) => setDefaultPlanInstr(e.target.value)}
                    placeholder="Custom plan-mode workflow steps (used only in plan mode). Empty = default workflow."
                    rows={3}
                    className="w-full resize-y rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
                  />
                </Field>
                <Field label="Additional directories">
                  <textarea
                    value={defaultAddlDirs}
                    onChange={(e) => setDefaultAddlDirs(e.target.value)}
                    placeholder={"One absolute path per line — extra dirs the agent may access beyond the workspace root."}
                    rows={2}
                    spellCheck={false}
                    className="w-full resize-y rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
                  />
                </Field>
              </div>
            )}
            <p className="mt-2 text-[10px] text-[var(--muted)]">
              Apply only to new sessions. An explicit per-session override still wins.
              Setting an agent also applies its own model.
            </p>
          </div>
          {error && (
            <div className="rounded-md border border-red-500/30 bg-red-500/10 px-2 py-1 text-[11px] text-red-300">
              {error}
            </div>
          )}
        </div>
        <div className="flex items-center gap-2 border-t border-[var(--border)] bg-[var(--panel-2)]/50 px-4 py-3">
          {onDelete && initial && (
            <button
              onClick={async () => {
                if (
                  confirm(`Delete workspace "${initial.name}"? Sessions and files on disk are unaffected.`)
                ) {
                  await onDelete();
                }
              }}
              className="rounded-md border border-red-500/30 bg-red-500/10 px-3 py-1.5 text-xs text-red-300 hover:bg-red-500/20"
            >
              Delete
            </button>
          )}
          <button
            onClick={close}
            className="ml-auto rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-3 py-1.5 text-xs hover:bg-[var(--panel)]"
          >
            Cancel
          </button>
          <button
            onClick={submit}
            disabled={submitting || !name.trim() || !rootPath.trim()}
            className="rounded-md bg-[var(--accent)] px-3 py-1.5 text-xs text-white hover:opacity-90 disabled:opacity-40"
          >
            {submitting ? "Saving…" : "Save"}
          </button>
        </div>
      </Overlay>
      {showPicker && (
        <DirectoryPicker
          initialPath={rootPath || undefined}
          onCancel={() => setShowPicker(false)}
          onPick={(p) => {
            setRootPath(p);
            setShowPicker(false);
          }}
        />
      )}
      {showModelPicker && (
        <ModelPicker
          sessionId={null}
          source="global"
          currentModel={defaultModel || null}
          anchorRef={modelTriggerRef}
          onClose={() => setShowModelPicker(false)}
          onPickModel={(value) => {
            // Empty string from the picker means "Inherit" — that's
            // what we store as `defaultModel === ""`, which the submit
            // path translates to "no `defaults.model`".
            setDefaultModel(value);
            setShowModelPicker(false);
          }}
          // Re-picking the current row keeps the saved spelling; just close.
          onRepick={() => setShowModelPicker(false)}
          showInherit
        />
      )}
    </>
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
