// Mirror of @anthropic-ai/claude-agent-sdk HOOK_EVENTS, with display metadata
// for the /hooks editor.

export const HOOK_EVENT_NAMES = [
  "PreToolUse",
  "PostToolUse",
  "PostToolUseFailure",
  "PostToolBatch",
  "Notification",
  "UserPromptSubmit",
  "UserPromptExpansion",
  "SessionStart",
  "SessionEnd",
  "Stop",
  "StopFailure",
  "Interrupt",
  "SubagentStart",
  "SubagentStop",
  "PreCompact",
  "PostCompact",
  "PreModelSwitch",
  "PostModelSwitch",
  "PermissionRequest",
  "PermissionDenied",
  "Setup",
  "TeammateIdle",
  "TaskCreated",
  "TaskCompleted",
  "Elicitation",
  "ElicitationResult",
  "ConfigChange",
  "WorktreeCreate",
  "WorktreeRemove",
  "InstructionsLoaded",
  "CwdChanged",
  "FileChanged",
  "DirectoryAdded",
  "MessageDisplay",
  "PreSkillShellCommand",
] as const;

export type HookEvent = (typeof HOOK_EVENT_NAMES)[number];

export type HookCategory = "tool" | "session" | "user" | "agent" | "compaction" | "model" | "permission" | "context" | "elicitation" | "fs" | "other";

export type HookEventSpec = {
  name: HookEvent;
  category: HookCategory;
  description: string;
  /** When the matcher field is meaningful (e.g. tool name for PreToolUse). */
  matcherHint?: string;
  /** Whether the hook can block the action (exit code 2, JSON deny). */
  canBlock?: boolean;
};

export const HOOK_EVENTS: HookEventSpec[] = [
  // Tool lifecycle
  { name: "PreToolUse", category: "tool", description: "Before any tool execution. Can deny.", matcherHint: "tool name (e.g. Bash, Read) or regex", canBlock: true },
  { name: "PostToolUse", category: "tool", description: "After successful tool execution. Can assert classifierContext to inform the auto-mode permission classifier.", matcherHint: "tool name or regex" },
  { name: "PostToolUseFailure", category: "tool", description: "After a tool execution that failed.", matcherHint: "tool name or regex" },
  { name: "PostToolBatch", category: "tool", description: "After a batch of tool calls in one assistant turn." },
  // SDK 0.3.332 — `HOOK_EVENTS` gained it (CC 2.1.332: "Added a
  // `PreSkillShellCommand` hook event that can refuse a skill or command's
  // inline shell commands as it loads"). Matched on the shell tool's name,
  // like PreToolUse.
  { name: "PreSkillShellCommand", category: "tool", description: "Before a skill or slash command runs an inline shell command as it loads. Can deny (deny, ask and defer all block it). Claude Code 2.1.331 and older show a dialog at start for a settings file naming it.", matcherHint: "Bash | PowerShell", canBlock: true },

  // Permissions
  { name: "PermissionRequest", category: "permission", description: "When Claude requests permission to use a tool.", matcherHint: "tool name", canBlock: true },
  { name: "PermissionDenied", category: "permission", description: "After a permission request is denied." },

  // Session lifecycle
  { name: "SessionStart", category: "session", description: "When a session is created or resumed.", matcherHint: "startup | resume | clear | compact | fork" },
  { name: "SessionEnd", category: "session", description: "When a session ends." },
  { name: "Setup", category: "session", description: "First-run setup before a session begins." },
  { name: "Stop", category: "session", description: "When the assistant finishes a turn (idle).", canBlock: true },
  { name: "StopFailure", category: "session", description: "When the assistant fails mid-turn (timeout/error)." },
  // SDK 0.3.335 — `HOOK_EVENTS` gained it (CC 2.1.335: "Added the `Interrupt`
  // hook event"). Input carries `source` (user | session | system), `reason`
  // (stop | permission_denied | rewind | other) and optional `via`
  // (terminal | client). Output is ignored, so it can't block.
  { name: "Interrupt", category: "session", description: "When an interrupt ends the main conversation's turn (Esc, Ctrl+C, a denied permission, a rewind). Input says who stopped it (source: user | session | system), why (reason) and how it arrived (via). Doesn't fire where the work goes on by itself or Claude Code is exiting. Output is ignored." },

  // User input
  { name: "UserPromptSubmit", category: "user", description: "When the user submits a prompt. Can rewrite or block.", canBlock: true },
  { name: "UserPromptExpansion", category: "user", description: "When the user prompt is expanded (skills, slash commands)." },

  // Subagents / tasks
  { name: "SubagentStart", category: "agent", description: "When a subagent starts." },
  { name: "SubagentStop", category: "agent", description: "When a subagent finishes." },
  { name: "TaskCreated", category: "agent", description: "When a Task tool spawns a subagent." },
  { name: "TaskCompleted", category: "agent", description: "When a Task tool subagent completes." },
  { name: "TeammateIdle", category: "agent", description: "When a multi-agent teammate goes idle." },

  // Compaction
  { name: "PreCompact", category: "compaction", description: "Before context compaction.", matcherHint: "manual | auto", canBlock: true },
  { name: "PostCompact", category: "compaction", description: "After context compaction completes." },

  // Model switching (SDK 0.3.251)
  { name: "PreModelSwitch", category: "model", description: "Before the model changes mid-session (command, picker, or sdk). Can allow, deny, or ask for confirmation — a headless session refuses when asked.", matcherHint: "command | picker | sdk", canBlock: true },
  { name: "PostModelSwitch", category: "model", description: "After the model changes mid-session (command, picker, sdk, automatic fallback, or resume). Can inject additionalContext for the new model's next request.", matcherHint: "command | picker | sdk | auto | resume" },

  // Context / config
  { name: "ConfigChange", category: "context", description: "When settings.json is modified mid-session." },
  { name: "CwdChanged", category: "context", description: "When the working directory changes." },
  { name: "InstructionsLoaded", category: "context", description: "When CLAUDE.md / rules are (re)loaded." },

  // Elicitation (user dialogs)
  { name: "Elicitation", category: "elicitation", description: "When an MCP server requests structured user input." },
  { name: "ElicitationResult", category: "elicitation", description: "When elicitation finishes." },

  // Worktrees / filesystem
  { name: "WorktreeCreate", category: "fs", description: "When a git worktree is created from Claude." },
  { name: "WorktreeRemove", category: "fs", description: "When a git worktree is removed." },
  { name: "FileChanged", category: "fs", description: "When a watched file changes on disk." },
  { name: "DirectoryAdded", category: "fs", description: "When a new working directory is registered mid-session (/add-dir or the SDK's register_repo_root control request).", matcherHint: "slash_command | register_repo_root" },

  // Message display
  { name: "MessageDisplay", category: "other", description: "When a message is about to be rendered to the user (last chance to rewrite).", canBlock: false },

  // Other
  { name: "Notification", category: "other", description: "Idle / waiting / permission-requested system notifications." },
];

export const CATEGORY_LABELS: Record<HookCategory, string> = {
  tool: "Tool lifecycle",
  permission: "Permissions",
  session: "Session lifecycle",
  user: "User input",
  agent: "Subagents & tasks",
  compaction: "Compaction",
  model: "Model switching",
  context: "Context & config",
  elicitation: "Elicitation",
  fs: "Worktrees & files",
  other: "Other",
};

export const CATEGORY_ORDER: HookCategory[] = [
  "tool",
  "permission",
  "session",
  "user",
  "agent",
  "compaction",
  "model",
  "context",
  "elicitation",
  "fs",
  "other",
];

// ─── Handler shapes ──────────────────────────────────────────────────────

export type HandlerType = "command" | "http" | "prompt" | "agent" | "mcp_tool";

/**
 * CC 2.1.271 — hook events that keep a durable transcript pill. These are the
 * one-time lifecycle hooks (always emitted, low volume). Every other hook event
 * (PreToolUse, PostToolUse, UserPromptSubmit, …) streams with `includeHookEvents`
 * and is shown as a transient "Running <event> hook · Ns" status-line indicator
 * instead, to avoid flooding the transcript with a pill per tool call.
 */
export const HOOK_PILL_EVENTS: ReadonlySet<string> = new Set([
  "SessionStart",
  "Setup",
  "SubagentStart",
  "SessionEnd",
]);

/** Whether a hook event's completion gets a durable transcript pill: the
 * one-time lifecycle hooks always do, and ANY hook that failed does (so the
 * error stays visible); a routine success of a frequent hook does not. */
export function hookEventGetsDurablePill(event: string, failed: boolean): boolean {
  return failed || HOOK_PILL_EVENTS.has(event);
}

/**
 * CC 2.1.295 parity — `onFailure: "block"` on `command` and `http` hooks makes
 * the hook fail-closed: if it can't start, times out, or exits with an
 * unexpected code, the engine BLOCKS the action instead of letting it through.
 * Absent (the default) keeps the historical fail-open behaviour. CC 2.1.328
 * adds it to `mcp_tool` hooks too (see {@link handlerSupportsOnFailure}).
 */
export type HookOnFailure = "block" | "continue";

export type HookHandler =
  | { type: "command"; command: string; timeout?: number; async?: boolean; asyncRewake?: boolean; once?: boolean; if?: string; onFailure?: HookOnFailure }
  | { type: "http"; url: string; method?: "POST" | "GET"; headers?: Record<string, string>; timeout?: number; async?: boolean; asyncRewake?: boolean; once?: boolean; if?: string; onFailure?: HookOnFailure }
  | { type: "prompt"; prompt: string; model?: string; timeout?: number; continueOnBlock?: boolean; once?: boolean; if?: string }
  // CC 2.1.300 — an agent hook is a verifier PROMPT run on a model (Haiku by
  // default), not a named subagent: `{type:"agent", prompt, model?}` per the
  // engine schema (sdk.d.ts). See `isLegacyAgentHook` for the old shape.
  | { type: "agent"; prompt: string; model?: string; timeout?: number; once?: boolean; if?: string }
  // CC 2.1.328 — the engine schema (sdk.d.ts) is `{type:"mcp_tool", server,
  // tool, input?}`: `server` names an already-configured MCP server and `tool`
  // is the tool's own name on it. See `isLegacyMcpToolHook` for the shape
  // earlier Claudius builds saved.
  | {
      type: "mcp_tool";
      server: string;
      tool: string;
      input?: Record<string, unknown>;
      timeout?: number;
      statusMessage?: string;
      once?: boolean;
      if?: string;
      onFailure?: HookOnFailure;
    };

/**
 * CC 2.1.280 — the engine refuses to RUN an `agent`-type hook on these events
 * (it fails the hook and points the author at `command`/`http` instead). The
 * `PermissionRequest` case is a safety boundary: a sub-agent deciding whether
 * to grant a permission is a privilege-escalation shape. The editor mirrors
 * this — it neither offers nor saves an `agent` handler on such an event.
 * SDK 0.3.332 adds `PreSkillShellCommand` (see the prompt list below).
 */
export const AGENT_HANDLER_DISALLOWED_EVENTS: readonly HookEvent[] = ["PermissionRequest", "PreSkillShellCommand"];

/**
 * SDK 0.3.332 — "prompt and agent hooks don't run on PreSkillShellCommand"
 * (bundled 2.1.332 CLI). Such a handler isn't skipped: the engine reports it
 * as a blocking error, so it refuses EVERY skill shell command. The editor
 * neither offers nor saves a `prompt` handler on these events.
 */
export const PROMPT_HANDLER_DISALLOWED_EVENTS: readonly HookEvent[] = ["PreSkillShellCommand"];

/**
 * CC 2.1.300 — earlier Claudius builds saved agent hooks as
 * `{type:"agent", agent:"<name>"}`. The engine's schema has no `agent` key and
 * requires `prompt`, so it skips such an entry at load ("Invalid agent hook
 * (prompt: … received undefined); entry ignored") — the hook never runs. The
 * editor flags these so the user can re-create them. Takes `unknown` because
 * the legacy shape is outside `HookHandler`.
 */
export function isLegacyAgentHook(h: unknown): boolean {
  if (!h || typeof h !== "object") return false;
  const o = h as { type?: unknown; prompt?: unknown };
  // The engine schema only needs `prompt` to be a string — an empty one still
  // loads — so only a missing/non-string prompt is the skipped shape.
  return o.type === "agent" && typeof o.prompt !== "string";
}

/** The legacy agent hook's subagent name, for display. */
export function legacyAgentHookName(h: unknown): string | null {
  if (!isLegacyAgentHook(h)) return null;
  const name = (h as { agent?: unknown }).agent;
  return typeof name === "string" && name.trim() ? name : null;
}

/**
 * CC 2.1.328 — earlier Claudius builds saved `mcp_tool` hooks as
 * `{type:"mcp_tool", tool:"mcp__server__tool", arguments}`. The engine schema
 * requires `server` (so such an entry never loads) and reads arguments from
 * `input` (so `arguments` is dropped). The editor flags these so the user can
 * re-create them. Takes `unknown` because the legacy shape is outside
 * `HookHandler`.
 */
export function isLegacyMcpToolHook(h: unknown): boolean {
  if (!h || typeof h !== "object") return false;
  const o = h as { type?: unknown; server?: unknown };
  return o.type === "mcp_tool" && (typeof o.server !== "string" || "arguments" in o);
}

/** Whether an `agent`-type hook handler may be attached to `event`. */
export function agentHandlerAllowed(event: HookEvent): boolean {
  return !AGENT_HANDLER_DISALLOWED_EVENTS.includes(event);
}

/** Whether a `prompt`-type hook handler may be attached to `event`. */
export function promptHandlerAllowed(event: HookEvent): boolean {
  return !PROMPT_HANDLER_DISALLOWED_EVENTS.includes(event);
}

/** Whether the engine runs a handler of `type` on `event` (SDK 0.3.332). */
export function handlerTypeAllowed(type: HandlerType, event: HookEvent): boolean {
  if (type === "agent") return agentHandlerAllowed(event);
  if (type === "prompt") return promptHandlerAllowed(event);
  return true;
}

/**
 * CC 2.1.295 parity — handler types that accept `onFailure: "block"`. CC 2.1.328
 * — "Added `"onFailure": "block"` for `mcp_tool` hooks, as for command and HTTP
 * hooks": the action is blocked while the call fails (server not connected or
 * not signed in, timeout, error, invalid JSON).
 */
export function handlerSupportsOnFailure(type: HandlerType): type is "command" | "http" | "mcp_tool" {
  return type === "command" || type === "http" || type === "mcp_tool";
}

/**
 * Whether a saved handler is explicitly fail-open (`onFailure: "continue"`).
 * CC 2.1.353 made an unset `mcp_tool` hook block in some cases when its
 * server's connection was lost; CC 2.1.354 reverted that ("Changed `mcp_tool`
 * hooks to retry, so they may run twice, instead of blocking"), so unset and
 * `"continue"` now both let the action go ahead. The chip still marks the
 * explicit choice.
 */
export function handlerContinuesOnFailure(h: HookHandler): boolean {
  return handlerSupportsOnFailure(h.type) && "onFailure" in h && h.onFailure === "continue";
}

/** Whether a saved handler is configured fail-closed (`onFailure: "block"`). */
export function handlerBlocksOnFailure(h: HookHandler): boolean {
  return handlerSupportsOnFailure(h.type) && "onFailure" in h && h.onFailure === "block";
}

/**
 * CC 2.1.295 parity — events on which the engine ignores `onFailure: "block"`
 * (it logs `not blocking (onFailure: "block" is ignored on <event>)` and lets
 * the action through). Mirrors the bundled 2.1.295 CLI and the SDK's
 * `onFailure` JSDoc: "Ignored for async hooks and on Stop, SubagentStop,
 * TaskCompleted and TeammateIdle".
 */
export const ON_FAILURE_IGNORED_EVENTS: readonly HookEvent[] = [
  "Stop",
  "SubagentStop",
  "TaskCompleted",
  "TeammateIdle",
];

/**
 * CC 2.1.328 — an `mcp_tool` hook's `onFailure` has a wider ignored set than
 * command/http: the SDK JSDoc reads "Ignored on Setup, SessionStart, Stop,
 * SubagentStop, TaskCompleted and TeammateIdle".
 */
export const MCP_TOOL_ON_FAILURE_IGNORED_EVENTS: readonly HookEvent[] = [
  "Setup",
  "SessionStart",
  ...ON_FAILURE_IGNORED_EVENTS,
];

/** The events on which the engine ignores `onFailure: "block"` for `type`. */
export function onFailureIgnoredEvents(type: HandlerType): readonly HookEvent[] {
  return type === "mcp_tool" ? MCP_TOOL_ON_FAILURE_IGNORED_EVENTS : ON_FAILURE_IGNORED_EVENTS;
}

/** Why a saved/drafted `onFailure: "block"` has no effect. */
export type OnFailureIgnoredReason = "async" | "asyncRewake" | "event";

/**
 * CC 2.1.295 parity — why `onFailure: "block"` would be ignored by the engine,
 * or `null` when it takes effect (or isn't set). Two cases, both read from the
 * bundled 2.1.295 CLI:
 * - a background **command** hook (`async` / `asyncRewake`): the action has
 *   already proceeded by the time the hook fails. The engine only applies this
 *   to `command` handlers — an `http` handler's block holds regardless.
 * - an event in {@link onFailureIgnoredEvents} for the handler type (an
 *   `mcp_tool` hook has no `async`, and also ignores it on Setup and
 *   SessionStart — CC 2.1.328).
 * The editor shows a hint for these combos but still lets them save (the engine
 * ignores the key rather than rejecting the hook).
 */
export function onFailureBlockIgnoredReason(opts: {
  type: HandlerType;
  event?: HookEvent;
  onFailure?: HookOnFailure;
  async?: boolean;
  asyncRewake?: boolean;
}): OnFailureIgnoredReason | null {
  if (opts.onFailure !== "block" || !handlerSupportsOnFailure(opts.type)) return null;
  if (opts.type === "command") {
    if (opts.async) return "async";
    if (opts.asyncRewake) return "asyncRewake";
  }
  if (opts.event && onFailureIgnoredEvents(opts.type).includes(opts.event)) return "event";
  return null;
}

/** Settings.json hooks shape: { [Event]: [{ matcher?, hooks: HookHandler[] }] } */
export type HookGroup = {
  matcher?: string;
  hooks: HookHandler[];
};

export type HooksMap = Partial<Record<HookEvent, HookGroup[]>>;
