import { AsyncLocalStorage } from "node:async_hooks";
import { promises as fs } from "node:fs";
import { applyRuleDelta } from "@/lib/shared/settings-patch";
import { homedir } from "node:os";
import { basename, dirname, join } from "node:path";
import type { WorktreeSettings } from "@/lib/shared/worktree-settings";
import type { ModelPickerSettings } from "@/lib/shared/model-picker-settings";
import { sanitizeJsonParseReason, settingsSaveFailedMessage } from "@/lib/shared/settings-load-error";

import { assertWithin } from "./safe-path";

export type SettingsScope = "user" | "project" | "local";

export type PermissionRules = {
  allow?: string[];
  ask?: string[];
  deny?: string[];
  defaultMode?: string;
  /**
   * SDK 0.3.312 — `permissions.disableAutoMode`: the nested spelling of the
   * single-literal "disable Auto mode" flag (see `ClaudeSettings.disableAutoMode`
   * for the top-level one). Honoured through `isAutoModeDisabled`.
   */
  disableAutoMode?: "disable";
  additionalDirectories?: string[];
  /**
   * CC 2.1.257 — "Refuse file-tool reads (Read, Grep, Glob, LSP) outside
   * the working directories in every permission mode; true in any settings
   * source wins." Upstream also shows a one-time auto-mode prompt offering
   * to flip this on the first out-of-workspace read; Claudius has no
   * equivalent one-time-prompt UI (auto mode's classifier runs server-side
   * in the SDK), so this is exposed as a plain settings toggle instead —
   * same treatment as `additionalDirectories` above (also per-scope, "true
   * anywhere wins" is enforced by the SDK reading every scope, not by
   * Claudius merging them itself).
   */
  blockReadsOutsideWorkingDirectories?: boolean;
  /**
   * SDK 0.3.314 — "Refuse file-tool writes (Write, Edit, NotebookEdit)
   * outside the working directories in every permission mode; true in any
   * settings source wins. No allow rule lifts it." Write-side twin of
   * `blockReadsOutsideWorkingDirectories`; same per-scope plain toggle.
   */
  blockWritesOutsideWorkingDirectories?: boolean;
  /**
   * CC 2.1.319 — `permissions.denyInsteadOfPrompting`: a tool call that would
   * wait on a permission prompt is denied and the turn continues. The engine
   * applies it before an SDK host's `canUseTool` (so Claudius's permission
   * cards, AskUserQuestion forms and plan approval stop appearing, and MCP
   * elicitations are cancelled) and reads it only from user, `--settings` and
   * managed sources — never project or local settings. Claudius therefore
   * offers it on the account (user) scope only.
   */
  denyInsteadOfPrompting?: boolean;
};

/**
 * CC 2.1.246 — configuration for Auto mode's server-side risk classifier.
 * Mirrors the SDK's `Settings.autoMode` shape exactly: each key is an array
 * of freeform prose strings (NOT tool-pattern rules like `permissions.*` —
 * the classifier reads them as natural-language guidance, not syntax). The
 * classifier itself runs server-side and is unaffected by Claudius; this
 * type only carries the config a user can hand it.
 *
 * The literal string `"$defaults"` inside any of these arrays means "splice
 * Anthropic's built-in rules for this section in at this position" —
 * omitting it replaces the built-in list entirely for that section. Claudius
 * doesn't interpret `"$defaults"`; it's stored and round-tripped verbatim,
 * same as every other string in these arrays, and it's the SDK/classifier
 * that expands it.
 *
 * Upstream reads `autoMode` from `~/.claude/settings.json` only — never
 * project or project-local scope (a checked-in repo or build step
 * shouldn't be able to widen what the classifier trusts) — so this field is
 * only ever written via `updateAutoMode`, which hardcodes the "user" scope.
 */
export type AutoModeConfig = {
  environment?: string[];
  allow?: string[];
  soft_deny?: string[];
  hard_deny?: string[];
  /**
   * SDK 0.3.312 — when true, every Bash/PowerShell allow rule is suspended
   * while Auto mode is active so ALL shell commands are routed through the
   * classifier (higher safety, more classifier calls). Default false.
   */
  classifyAllShell?: boolean;
};

/**
 * Rich spinner-tip entry (Claude Code 2.1.247). The bare-string form is still
 * accepted; an object entry contributes its `text`. `id`/`cooldownSessions`/
 * `priority` are carried for shape-compatibility — Claudius overrides ride the
 * shared dismiss-weighting, so they don't currently change rotation behaviour.
 */
export type SpinnerTipEntry = {
  id?: string;
  text: string;
  cooldownSessions?: number;
  priority?: number;
};

export type ClaudeSettings = {
  model?: string;
  theme?: string;
  outputStyle?: string;
  permissions?: PermissionRules;
  hooks?: Record<string, unknown>;
  mcpServers?: Record<string, unknown>;
  /** `string[] | boolean | {…}` per sdk.d.ts — only `true` turns a marketplace plugin on. */
  enabledPlugins?: Record<string, unknown>;
  autoMemoryEnabled?: boolean;
  // Predicted next-user-prompt chips (PromptSuggestions). The SDK's canonical
  // settings key: "When false, prompt suggestions are disabled. When absent or
  // true, prompt suggestions are enabled." Read at session start in
  // `session.ts` and forwarded to the SDK's `Options.promptSuggestions`.
  promptSuggestionEnabled?: boolean;
  // `:shortcode:` emoji autocomplete in the prompt composer (Claude Code
  // 2.1.217: "Added emoji shortcode autocomplete in the prompt input: type
  // `:heart:` to insert ❤️, or `:hea` for suggestions — disable with the
  // `emojiCompletionEnabled` setting"). Mirrors the CLI's key name and
  // absent/true = enabled, false = disabled contract exactly. Read client-side
  // by `useEmojiCompletionEnabled` (user scope only — a personal composer
  // preference, same reasoning as `disableAutoMode`); purely a browser-side
  // text-replacement behavior, so there's no server/SDK forwarding involved.
  emojiCompletionEnabled?: boolean;
  // Spellcheck underline in the prompt input (Claude Code 2.1.235: "Added an
  // optional spellcheck setting that underlines misspelled words in the
  // prompt input as you type, using your installed aspell, hunspell, or
  // ispell"). Deliberately NOT named `spellcheck` — the SDK already defines
  // that key as an OBJECT (`{ enabled?, checker?, language?, color? }`, see
  // `sdk.d.ts` ~L7280) read from the same `~/.claude/settings.json` this
  // file writes. Reusing the name would let toggling this row silently wipe
  // (or misread) a user's real CLI spellcheck config the next time they run
  // `claude` — a boolean here would shadow/clobber that object. `xxxEnabled`
  // also matches every other composer preference in this file
  // (`emojiCompletionEnabled`, `promptSuggestionEnabled`, …).
  //
  // Also NOT the CLI's default — the CLI defaults its (differently-shaped)
  // setting OFF because a terminal has no native spellcheck to fall back on;
  // Claudius's composer is a real `<textarea>`, which browsers already
  // spellcheck for free with no code at all. Defaulting this to off would be
  // a silent regression for every existing user, so here absent/true =
  // enabled (browser-native spellcheck), false = disabled.
  //
  // Read client-side by `useSpellcheckEnabled` (user scope only — a personal
  // composer preference, same reasoning as `emojiCompletionEnabled`); purely
  // a browser-native attribute toggle, no server/SDK forwarding involved.
  spellcheckEnabled?: boolean;
  // Always show each chat message's time (CC 2.1.290 parity: "[VSCode]
  // Changed message timestamps to show by default"). The SDK's own
  // `showMessageTimestamps` key ("Stamp each message with its arrival time"),
  // shared with the CLI. Claudius follows the VS Code default — absent/true =
  // always shown, false = shown on hover only (the pre-2.1.290 look). Read
  // client-side by `useShowMessageTimestamps` (user scope only, same reasoning
  // as `emojiCompletionEnabled`).
  showMessageTimestamps?: boolean;
  // Session recap — the "where were we?" one-liner the client shows when the
  // user returns to a tab after being blurred for ≥5 min. Mirrors the
  // (internal) Claude Code TUI key `awaySummaryEnabled`: `false` disables the
  // banner entirely; omitted/true keeps it on. The generation is server-side
  // (lib/server/session-recap.ts) — there's no SDK option to forward because
  // the SDK's recap is TUI-rendered; Claudius reads this directly.
  sessionRecapEnabled?: boolean;
  // Rotating spinner tips ("Tip: …" under the working spinner). Mirrors the
  // Claude Code CLI keys: `false` disables the rotation entirely, omitted/true
  // leaves it on. Read at session start and forwarded to `selectTips()` via the
  // cached `spinnerTipsConfig` on Session.
  spinnerTipsEnabled?: boolean;
  // CC 2.1.332 — custom verbs for the working row (CLI shape `{ mode, verbs }`;
  // "append" adds to the default line, "replace" uses only these). Read at
  // session start from the merged settings, managed included; see
  // `lib/shared/spinner-verbs.ts`.
  spinnerVerbs?: { mode?: "append" | "replace"; verbs?: string[] };
  // Per-user override for the spinner-tip rotation. Mirrors the CLI shape:
  // `{ excludeDefault?: boolean, tips?: (string | SpinnerTipEntry)[] }`. Each
  // entry is mapped to a `custom-tip-${index}` Tip object with no command.
  // When `excludeDefault` is true, the override REPLACES the built-in catalog;
  // otherwise the override entries are appended to it. Unlike built-in tips,
  // custom tips intentionally have no `requires*` gates and (matching the CLI's
  // `cooldownSessions:0` for overrides) ride the same dismiss-weighting as
  // everything else — see DISMISSED_TIP_SHOW_PROBABILITY.
  //
  // Claude Code 2.1.247 made the rich object form `{ id, text, cooldownSessions,
  // priority }` canonical alongside the bare-string form (and added `tipsFile` /
  // `label` for org-provisioned tip sets). Claudius accepts both entry shapes —
  // an object entry contributes its `text` — so a settings file written in the
  // now-canonical object form isn't silently discarded (see Session.start()'s
  // normalization). `tipsFile` (a path to load tips from) and the group `label`
  // are org-provisioning knobs with no browser-settings surface and are ignored.
  spinnerTipsOverride?: {
    excludeDefault?: boolean;
    tips?: Array<string | SpinnerTipEntry>;
    tipsFile?: string;
    label?: string;
  };
  // How the server-side message queue dispatches new user messages
  // typed while the agent is mid-turn (or waiting on a permission/ask
  // prompt). Mirrors the Claude Code TUI's "fast-pipe" affordance: the
  // CLI pushes the new user input into the SDK's input pipe IMMEDIATELY,
  // so the model picks it up as soon as the current turn yields — no
  // queue-strip delay.
  //
  //   • `"wait"` (default) — the message sits visibly in the
  //     QueueIndicator strip; the server drains exactly one item per
  //     `result` / answer transition. Users get edit/cancel/reorder
  //     control before each message dispatches. Best when you often
  //     change your mind mid-turn or want to batch refinements before
  //     they run.
  //
  //   • `"asap"` — the server skips its DB queue entirely and calls
  //     `sendInput()` directly on every send, even mid-turn. The SDK's
  //     inputQueue picks up the message and runs it as the very next
  //     turn. No queue strip; the user bubble appears immediately. Best
  //     when you want TUI parity ("Claude reads my follow-up the
  //     instant this turn finishes").
  //
  // Per-message override: the QueueIndicator strip's "Send now" button
  // forces a single queued message through the asap path on demand,
  // regardless of this setting.
  queueDispatchMode?: "wait" | "asap";
  // Community chat preferences. Persisted at the user scope so the
  // first-visit consent prompt and the nickname picker don't reappear
  // after a Claudius upgrade, an Electron reinstall, or a switch
  // between the desktop app and the browser — they all share the same
  // `~/.claude/settings.json`.
  //   • `communityConsent` — "yes" the user has opted in to opening
  //     an SSE connection to the chat-server; "no" they've opted out.
  //     Undefined means "no decision yet" (show the prompt).
  //   • `communityNick` — the nickname they picked on first connect.
  //     Undefined means "ask them on next connect."
  communityConsent?: "yes" | "no";
  communityNick?: string;
  // Git worktree creation options (the --worktree flag / EnterWorktree).
  // Mirrors the SDK's `Settings.worktree` shape.
  worktree?: WorktreeSettings;
  // Disable Auto mode (the SDK's autonomous permission mode) entirely.
  // Mirrors the SDK's `Settings.disableAutoMode` key exactly: it's a
  // single-literal "flag" rather than a boolean — presence of the string
  // `"disable"` turns Auto mode off; absent (or any other value) leaves it
  // available. Claude Code 2.1.207 made Auto mode available without the
  // `CLAUDE_CODE_ENABLE_AUTO_MODE` opt-in on Bedrock/Vertex/Foundry and
  // shipped this settings escape hatch alongside it; it also stopped
  // reading auto-mode config from the repo-local `.claude/settings.local.json`
  // in favor of `~/.claude/settings.json` only. Both `Session.setPermissionMode`
  // (server-side enforcement) and the `useDisableAutoMode` client hook (hides
  // "Auto" from the ModeSelector / Shift+Tab cycle) read this via
  // `readSettings("user", cwd)` — the "user" scope only, matching upstream.
  disableAutoMode?: "disable";
  // SDK 0.3.312 — whether the user has accepted the Auto mode opt-in dialog
  // (the sibling of `skipDangerousModePermissionPrompt`). Claudius has no
  // opt-in dialog of its own; this is a plain settings toggle so the value
  // an upstream CLI wrote stays visible/editable.
  skipAutoPermissionPrompt?: boolean;
  // SDK 0.3.312 — whether plan mode uses Auto mode semantics when Auto mode
  // is available (SDK default: true).
  useAutoModeDuringPlan?: boolean;
  // SDK 0.3.219 — advisory size guideline for "ultracode" (Dynamic
  // Workflows): how large a fan-out the model's own Workflow tool should
  // aim for when it plans a run. Mirrors the SDK's `Settings.workflowSizeGuideline`
  // exactly. Read at session start in `session.ts` and forwarded to the SDK's
  // flag layer alongside `advisorModel`/`includeCoAuthoredBy`; surfaced in
  // the Settings page catalog as an enum field next to `advisorModel` and
  // `fastMode` (Model & behavior).
  workflowSizeGuideline?: WorkflowSizeGuideline;
  // Cross-session SendMessage receive policy (Claude Code 2.1.224 —
  // "cross-session SendMessage for agent-to-agent communication"). Governs
  // how inbound peer messages — a `SendMessage` fired from ANOTHER of the
  // same user's sessions (SDK subkind `peer-send-message`) — are handled by
  // this session:
  //   • `"accept"` — deliver them; Claude may act on them.
  //   • `"hold"`   — park them for your review without letting Claude act.
  //   • `"refuse"` — opt this session out of inbound peer messages entirely.
  // Mirrors the SDK's `Settings.crossSessionInbound` key exactly. Absent =
  // the SDK's "mode parity" default (auto-deliver only when the sending
  // session's permission-mode class matches this one). Read at session start
  // in `session.ts` and forwarded to the SDK's flag layer alongside
  // `advisorModel`/`includeCoAuthoredBy`/`workflowSizeGuideline`; surfaced in
  // the Settings page catalog under "Collaboration". The delivered peer turn
  // is itself rendered with a "From <name>" badge (see `extractPeerOrigin` in
  // `lib/client/use-session.ts`).
  crossSessionInbound?: CrossSessionInbound;
  // Claude Code 2.1.234 — "Continue automatically at usage limit". When true,
  // a session that hits the claude.ai usage limit resumes on its own once the
  // limit resets, instead of staying stopped. Mirrors the SDK's
  // `Settings.autoContinueAtUsageLimit` key exactly; written to settings.json
  // (the engine reads + honors it), and surfaced in the Settings catalog and
  // the RateLimitHitPanel's "Continuing automatically at HH:MM" line.
  autoContinueAtUsageLimit?: boolean;
  // Claude Code 2.1.267 — caps the effort level; an /effort or /model pick
  // above it is clamped. Mirrors the SDK's `Settings.maxEffortLevel`. Surfaced
  // in the Settings catalog, and the model picker hides tiers above it
  // (`capEffortLevels`).
  maxEffortLevel?: "low" | "medium" | "high" | "xhigh" | "max";
  // SDK 0.3.340 — `Settings.lockedEffortLevel`: a managed setting for an effort
  // level people can't change (it applies instead of /effort, --effort,
  // CLAUDE_CODE_EFFORT_LEVEL, effortLevel and skill/agent effort). The engine
  // enforces it; surfaced as a Settings catalog row only.
  lockedEffortLevel?: "low" | "medium" | "high" | "xhigh";
  // SDK 0.3.341 — `Settings.customHeadersHelper`: a command that prints HTTP
  // headers as JSON, added to model requests (and, from managed settings, to
  // requests to a Claude apps gateway). The engine runs it; catalog row only.
  customHeadersHelper?: string;
  // Claude Code 2.1.232 — "/config rows: Dialog expiry". SDK settings key the
  // bundled `claude` binary reads from `~/.claude/settings.json` (the same file
  // the Settings page catalog edits), so surfacing it as a catalog row is all
  // Claudius needs — there's no per-session SDK forwarding to add.
  //
  // `dialogExpiry`: max time a permission/user dialog forwarded to a remote
  // client stays parked awaiting an answer, and how long a HELD cross-session
  // message awaits approval, before either resolves to its safe no-action
  // default (cancelled / dropped-with-denial). Defaults to 5m; "never" disables
  // the deadline. Local-only permission prompts are unaffected. The
  // CLAUDE_CODE_USER_DIALOG_TIMEOUT_MS env var, when set, overrides this. Read
  // from trusted sources only (never a checked-in repo settings file).
  dialogExpiry?: "60s" | "5m" | "10m" | "never";
  // SDK 0.3.245 — prompt-cache TTL. Neither key appears in the upstream
  // prose changelog for the 0.3.241 → 0.3.245 window; both were found by
  // diffing `sdk.d.ts` (see `scripts/sdk-update/prompt.md`, "The third
  // failure mode"). The bundled `claude` binary reads them straight from
  // `~/.claude/settings.json` — the same file this module writes — so
  // surfacing them as catalog rows is all Claudius needs; there is no
  // per-session SDK forwarding to add.
  //
  // `promptCacheTtl`: TTL for the main conversation (interactive, -p and
  // SDK turns, plus the helpers that run inline with it). Unset =
  // automatic: 1 hour on a Claude subscription within its usage limits,
  // 5 minutes on an API key, Bedrock, Vertex or Foundry. 1-hour cache
  // writes bill at a higher rate but stay warm across longer breaks.
  // `CLAUDE_CODE_PROMPT_CACHE_TTL` takes precedence over this.
  promptCacheTtl?: PromptCacheTtl;
  // `subagentPromptCacheTtl`: TTL for everything OUTSIDE the main
  // conversation — subagents, workflows, background and helper requests.
  // Unset = automatic (5 minutes unless `ENABLE_PROMPT_CACHING_1H=1`).
  // `CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL` takes precedence over this.
  subagentPromptCacheTtl?: PromptCacheTtl;
  // SDK 0.3.246 — set to false to stop syncing plugins enabled on
  // claude.ai. Mirrors the SDK's `Settings.syncClaudeAiPlugins` key
  // exactly: "only false is honored" (the feature is enabled server-side
  // for the account; setting true doesn't turn it on early), and it's
  // read directly by the bundled `claude` binary from this same
  // `~/.claude/settings.json` — so surfacing it as a catalog row is all
  // Claudius needs; there is no per-session SDK forwarding to add. See
  // the sibling `syncClaudeAiSkills` key just below.
  syncClaudeAiPlugins?: boolean;
  // Claude Code 2.1.275 — set to false to stop syncing skills enabled on
  // claude.ai into terminal sessions signed in with that account. Same
  // config-passthrough shape as `syncClaudeAiPlugins` immediately above
  // (only `false` is honored; the bundled `claude` binary reads this key
  // straight from this same `~/.claude/settings.json`, so there's no
  // per-session SDK forwarding to add here either) — was the tracked
  // follow-up from the 0.3.246 run notes, now surfaced.
  syncClaudeAiSkills?: boolean;
  // SDK 0.3.292 — set to false to stop Claude Code compacting a long
  // conversation while the session is idle. Mirrors `Settings.idleCompaction`
  // (SDK 0.3.314: "Defaults to true", i.e. false is the opt-out).
  // Config-passthrough: read by the bundled binary from
  // `~/.claude/settings.json`; the catalog row is all Claudius needs.
  idleCompaction?: boolean;
  // Claude Code 2.1.238 — set to "readline" to make Ctrl+W in the CLI's own
  // prompt delete back to the previous whitespace, as in Bash; the default
  // ("classic") is unchanged. Config-passthrough only: it's read by the
  // bundled `claude` binary straight from this same `~/.claude/settings.json`,
  // not by Claudius's own browser composer — browsers reserve Ctrl+W to close
  // the tab and refuse to let page JavaScript intercept/preventDefault it, so
  // there's no browser-side behavior to build here. Surfacing it as a
  // catalog row (same treatment as `defaultShell`, `promptCacheTtl`) is all
  // Claudius needs.
  //
  // DEPRECATED as of SDK 0.3.261 / Claude Code 2.1.261 (doc-only change —
  // the field itself wasn't removed): the CLI's word-editing keys now
  // always follow Bash/readline conventions regardless of this value. Kept
  // here — and in `SDK_SETTINGS_CATALOG` — only so a pre-existing value in
  // a hand-edited settings.json stays visible/editable; see that catalog
  // entry's `desc` for the user-facing deprecation notice.
  keybindingFlavor?: "classic" | "readline";
  // Claude Code 2.1.243 — "Added a modelPicker setting: curate the /model
  // picker with an ordered, labeled list of models (any id spelling,
  // including Vertex/Bedrock ids), appended to or replacing the built-in
  // lineup." Read at request time by `lib/server/model-picker-curation.ts`
  // and applied to the model lists `/api/models` and
  // `/api/sessions/[id]/model` already return — see that module for the
  // curation logic. SDK shape: `options` are added after the built-in
  // lineup; `replaceBuiltInOptions: true` shows only the Default row and
  // `options`. CC 2.1.345 — the SDK's `{options, replaceBuiltInOptions}`
  // shape replaced Claudius's old `{mode, entries}` one (still read as a
  // fallback), which is why an `opusplan` option never showed.
  modelPicker?: ModelPickerSettings;
  // Claude Code 2.1.243 — "Added modelPricing managed setting so an
  // organization's contracted per-model rates and discount multiplier are
  // used for /cost, the status line, and telemetry cost figures instead of
  // list price." Read by `lib/server/cost-aggregate.ts` via
  // `lib/server/model-pricing-override.ts` and applied to the Cost page's
  // computed spend — see that module for scoping notes (not applied to the
  // StatusLine's live per-turn estimate, which reconciles to the SDK's own
  // authoritative `total_cost_usd`).
  modelPricing?: ModelPricingSettings;
  // CC 2.1.246 — Auto mode classifier configuration. See `AutoModeConfig`.
  autoMode?: AutoModeConfig;
  // CC 2.1.280 — VS Code's Slash commands dialog added per-skill source,
  // token estimate and an on/off toggle (typed `/skills`). Claudius already
  // has a `/skills` overlay (`components/overlays/SkillsOverlay.tsx`); this
  // is the settings-side half of the toggle. Mirrors the SDK's
  // `Settings.skillOverrides` key exactly (`sdk.d.ts` ~L6650): keyed by
  // skill name, "on" (or the key absent) shows it normally, "name-only"
  // lists it without its description, "user-invocable-only" hides it from
  // the model but keeps the explicit `/name` invocation, "off" hides it
  // entirely. Same treatment as `feedbackDrafts` above — this is a
  // filesystem-settings key the engine reads natively (via the SDK's
  // default `settingSources`, which include project scope), so writing it
  // through `writeSettings("project", ...)` is all Claudius needs; there's
  // no per-session `Options` field to forward separately. Claudius's own UI
  // only exercises the "on"/"off" pair (the simplest reading of upstream's
  // "on/off state, with a click to change the state"); "name-only" and
  // "user-invocable-only" are accepted on read (so a hand-edited value
  // round-trips instead of being clobbered) but not offered as a toggle
  // target — see the run-notes Risks section for the rejected 4-state UI.
  // Like every filesystem-settings key, the SDK reads this at session
  // start — toggling mid-session takes effect on the *next* session start,
  // not the current turn. The overlay surfaces that in its own copy rather
  // than here, since it's a UI-facing caveat, not a settings-shape one.
  skillOverrides?: Record<string, "on" | "name-only" | "user-invocable-only" | "off">;
  // Claude Code 2.1.247 — the model-drafted `SendFeedback` tool. When
  // something goes wrong in a session, Claude can draft a feedback report
  // for the user to review and send from `/feedback`; this setting controls
  // how loudly that's surfaced: "notify" (default/absent) shows a one-line
  // notice when a draft is queued, "quiet" shows only the footer counter,
  // "off" disables the tool entirely so drafts are never queued. Mirrors the
  // SDK's `Settings.feedbackDrafts` key exactly. Same treatment as
  // `keybindingFlavor` / `syncClaudeAiPlugins` / `promptCacheTtl`: the tool
  // itself and its queueing behavior are entirely engine-side, and the
  // engine reads this key directly from this same `~/.claude/settings.json`
  // — surfacing it as a catalog row (Settings → Storage & sessions, next to
  // the sibling `feedbackSurveyRate`) is all Claudius needs; there is no
  // per-session SDK forwarding to add. The drafted tool call itself renders
  // with a dedicated "Feedback draft" label in the transcript (see
  // `ToolCall.tsx`'s `SendFeedback` special-case) instead of the generic
  // tool-call JSON dump.
  // SDK 0.3.347 — deprecated upstream: the `SendFeedback` tool is gone and
  // the key is now a no-op that still loads. Kept so existing files round-trip.
  feedbackDrafts?: "notify" | "quiet" | "off";
  // SDK 0.3.257 — clock format / time zone. Honored in Claudius's browser UI
  // (CC 2.1.257 / F4): resolved by `lib/shared/time-format.ts` and applied to
  // the message-bubble timestamps and the StatusLine turn-end clock, as well
  // as by the bundled `claude` binary's TUI. A strftime `timeFormat` pattern
  // applies only in the CLI (the browser falls back to the locale hour cycle),
  // but `timeZone` is honored regardless. Surfaced as catalog rows; see
  // `SDK_SETTINGS_CATALOG` in `app/settings/page.tsx`.
  timeFormat?: "auto" | "12-hour" | "24-hour" | "24-hour-utc" | string;
  timeZone?: string;
  // SDK 0.3.261 — how many characters of a successful Bash/PowerShell
  // command's output Claude receives inline (default 30000; the SDK clamps
  // to 4000-128000). Same treatment as `keybindingFlavor`: config-
  // passthrough only, read by the bundled `claude` binary straight from
  // this settings file when it truncates a tool result before it ever
  // reaches Claudius over the control protocol — there's no browser-side
  // truncation to mirror. Surfacing it as a catalog row (Settings →
  // Storage & sessions) is all Claudius needs; see `SDK_SETTINGS_CATALOG`
  // in `app/settings/page.tsx`.
  bashOutputMaxChars?: number;
  // SDK 0.3.261 — same treatment, for the TaskOutput tool's per-call
  // inline character budget on a background task's output (default 32000,
  // same 4000-128000 clamp). SDK 0.3.277: the TaskOutput tool was removed
  // upstream and this key is now a documented no-op — kept as passthrough
  // only (see the catalog row's `desc` in app/settings/page.tsx).
  taskOutputMaxChars?: number;
  // SDK 0.3.283 — max width (in terminal columns, min 40) of the prose in
  // Claude's responses; tables and code blocks keep full width. Honored in
  // Claudius's browser UI (CC 2.1.282 / F3 — the column count maps to `ch` via
  // `--prose-max-width`; see `lib/client/prose-width.ts`) as well as by the
  // bundled `claude` binary's TUI. Unset uses the full chat-column width.
  // Surfaced as a catalog row (Settings → Display); see `SDK_SETTINGS_CATALOG`
  // in `app/settings/page.tsx`.
  maxProseWidth?: number;
  // Catch-all for keys we don't yet know about — we never strip them.
  [key: string]: unknown;
};

/**
 * The SDK's `Settings.modelPicker` shape (Claude Code 2.1.243) —
 * `{options: [{model, label?, description?, behavesAs?}],
 * replaceBuiltInOptions?}`. CC 2.1.345: defined in
 * `lib/shared/model-picker-settings.ts` (the Settings page's editor reads it
 * too); it also carries the legacy `{mode, entries}` fields as a read-only
 * fallback for files written by older Claudius builds.
 */
export type { ModelPickerSettings } from "@/lib/shared/model-picker-settings";

/**
 * The SDK's `Settings.modelPricing` shape (Claude Code 2.1.243). Claude
 * Code 2.1.271 extended `discountMultiplier` to also accept values above 1
 * (up to 10x) for marked-up internal chargeback rates — see
 * `MODEL_PRICING_MULTIPLIER_MAX` in `lib/shared/cost-pricing.ts` and the
 * clamp in `lib/server/model-pricing-override.ts#applyModelPricing`.
 */
export type ModelPricingSettings = {
  // CC 2.1.271 — the SDK's real keys (`sdk.d.ts` `Settings.modelPricing`).
  multiplier?: number;
  overrides?: Record<
    string,
    {
      input: number;
      output: number;
      cacheRead: number;
      // SDK 0.3.334 — separate 5m / 1h cache-write rates; legacy `cacheWrite` prices whichever is unset.
      cacheWrite5m?: number;
      cacheWrite1h?: number;
      cacheWrite?: number;
      longPrompt?: {
        input: number;
        output: number;
        cacheRead: number;
        abovePromptTokens: number;
        cacheWrite5m: number;
        cacheWrite1h: number;
      };
    }
  >;
  // Legacy Claudius keys, still read for back-compat (see
  // `lib/server/model-pricing-override.ts`).
  discountMultiplier?: number;
  rates?: Record<
    string,
    {
      input?: number;
      output?: number;
      cacheRead?: number;
      cacheWrite5m?: number;
      cacheWrite1h?: number;
    }
  >;
};

/** The SDK's `Settings.workflowSizeGuideline` literal union (0.3.219). */
export type WorkflowSizeGuideline = "unrestricted" | "small" | "medium" | "large";

/** The SDK's `Settings.crossSessionInbound` literal union (Claude Code 2.1.224). */
export type CrossSessionInbound = "accept" | "hold" | "refuse";

/**
 * The SDK's `Settings.promptCacheTtl` / `Settings.subagentPromptCacheTtl`
 * literal union (SDK 0.3.245). Shared by both keys — they take the same
 * two values and differ only in which requests they apply to.
 */
export type PromptCacheTtl = "5m" | "1h";

/** Runtime-checkable mirror of `WorkflowSizeGuideline`, for validating hand-edited settings.json values before forwarding them to the SDK. */
export const WORKFLOW_SIZE_GUIDELINE_VALUES: readonly WorkflowSizeGuideline[] = [
  "unrestricted",
  "small",
  "medium",
  "large",
];

/** Type guard: is `v` one of the SDK's four `workflowSizeGuideline` literals? */
export function isWorkflowSizeGuideline(v: unknown): v is WorkflowSizeGuideline {
  return (
    typeof v === "string" && (WORKFLOW_SIZE_GUIDELINE_VALUES as readonly string[]).includes(v)
  );
}

/** Runtime-checkable mirror of `CrossSessionInbound`, for validating hand-edited settings.json values before forwarding them to the SDK. */
export const CROSS_SESSION_INBOUND_VALUES: readonly CrossSessionInbound[] = [
  "accept",
  "hold",
  "refuse",
];

/** Type guard: is `v` one of the SDK's three `crossSessionInbound` literals? */
export function isCrossSessionInbound(v: unknown): v is CrossSessionInbound {
  return (
    typeof v === "string" && (CROSS_SESSION_INBOUND_VALUES as readonly string[]).includes(v)
  );
}

/** The SDK's four `skillOverrides[name]` literals (CC 2.1.280 / `sdk.d.ts` ~L6650). */
export const SKILL_OVERRIDE_VALUES = [
  "on",
  "name-only",
  "user-invocable-only",
  "off",
] as const;
export type SkillOverrideValue = (typeof SKILL_OVERRIDE_VALUES)[number];

/** Type guard: is `v` one of the SDK's four `skillOverrides[name]` literals? */
export function isSkillOverrideValue(v: unknown): v is SkillOverrideValue {
  return typeof v === "string" && (SKILL_OVERRIDE_VALUES as readonly string[]).includes(v);
}

/**
 * Monotonic suffix for `writeSettings`'s temp files. `Date.now()` alone is not
 * enough: two writes landing in the same millisecond inside this process would
 * pick the same temp name and interleave into it, reintroducing exactly the
 * torn write the rename is there to prevent.
 */
let writeSeq = 0;

export function pathFor(scope: SettingsScope, projectCwd: string): string {
  // assertWithin acts as the path-injection barrier on the projectCwd →
  // fs.* flow. The relative segment is always a constant string, so this
  // is effectively a "stays inside the workspace's .claude dir" guard.
  if (scope === "user") return assertWithin(join(homedir(), ".claude"), "settings.json");
  if (scope === "project") return assertWithin(projectCwd, join(".claude", "settings.json"));
  return assertWithin(projectCwd, join(".claude", "settings.local.json"));
}

/**
 * CC 2.1.295 parity — thrown by `readSettings` when the file exists but isn't
 * valid JSON. Typed so callers (the Plugins API) can tell "your settings file
 * doesn't load" apart from an I/O failure and warn instead of 500-ing.
 * `reason` is sanitized (no echoed file content) and safe to send to the
 * browser. Extends `SyntaxError` so existing callers see the same error kind
 * `JSON.parse` used to throw.
 */
export class SettingsParseError extends SyntaxError {
  readonly path: string;
  readonly reason: string;
  constructor(path: string, reason: string) {
    super(`${path} doesn't load: ${reason}`);
    this.name = "SettingsParseError";
    this.path = path;
    this.reason = reason;
  }
}

export async function readSettings(scope: SettingsScope, projectCwd: string): Promise<ClaudeSettings> {
  const path = pathFor(scope, projectCwd);
  let buf: string;
  try {
    buf = await fs.readFile(path, "utf8");
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return {};
    throw err;
  }
  // CC 2.1.331 — "Fixed switching models failing with 'Settings file is not
  // valid JSON' when settings.json is empty or starts with a byte order
  // mark". The engine strips a leading U+FEFF and reads an empty file as no
  // settings; Claudius refused both, so a model pick didn't persist and every
  // save to the scope was a 422. Writes never emit a BOM.
  if (buf.charCodeAt(0) === 0xfeff) buf = buf.slice(1);
  if (buf.trim() === "") return {};
  // Rethrow (never fall back to `{}`) so a malformed file is never
  // overwritten by a write that started from an empty object.
  try {
    return JSON.parse(buf) as ClaudeSettings;
  } catch (err) {
    throw new SettingsParseError(
      path,
      sanitizeJsonParseReason(err instanceof Error ? err.message : String(err)),
    );
  }
}

/**
 * CC 2.1.326 — turn a failed `readSettings` / `writeSettings` into the JSON
 * error a settings route returns, naming the file (see
 * `settingsSaveFailedMessage`). A file that doesn't load is the user's to fix
 * (422); any other failure, such as a read-only file or folder, is a 500.
 */
export function settingsSaveFailure(scope: SettingsScope, projectCwd: string, err: unknown): { status: number; error: string } {
  if (err instanceof SettingsParseError) {
    return { status: 422, error: settingsSaveFailedMessage(err.path, { parseReason: err.reason }) };
  }
  const code = typeof (err as NodeJS.ErrnoException | null)?.code === "string" ? (err as NodeJS.ErrnoException).code : undefined;
  return { status: 500, error: settingsSaveFailedMessage(pathFor(scope, projectCwd), { code }) };
}

/**
 * CC 2.1.330 parity — "Fixed changes to user settings being lost when several
 * Claude Code processes saved them at the same time". Every Claudius writer is
 * a read → change → write with awaits in between, so two saves landing close
 * together (two quick toggles, a `/settings` save while a session persists a
 * `/model` pick, two tabs) each read the same old file and the later write
 * dropped the earlier change. Serialize each file's read-modify-write.
 *
 * Re-entrant: a writer that already holds a file's lock (`updatePermissionRuleList`
 * → `updatePermissions`, an MCP upsert → `writeSettings`) runs straight through
 * instead of queueing behind itself. Kept on `globalThis` so every route bundle
 * shares one queue per file. In-process only: it can't stop an engine process
 * from writing between our read and write — the same limit the 2.1.318 MCP
 * lock states.
 */
declare global {
  var __claudiusSettingsFileChains: Map<string, Promise<unknown>> | undefined;
  var __claudiusSettingsLockHeld: AsyncLocalStorage<ReadonlySet<string>> | undefined;
}
const settingsFileChains = (globalThis.__claudiusSettingsFileChains ??= new Map<string, Promise<unknown>>());
const settingsLockHeld = (globalThis.__claudiusSettingsLockHeld ??= new AsyncLocalStorage<ReadonlySet<string>>());

/** Run `fn` holding `file`'s settings lock (re-entrant; see above). */
export function withSettingsFileLock<T>(file: string, fn: () => Promise<T>): Promise<T> {
  const held = settingsLockHeld.getStore();
  if (held?.has(file)) return fn();
  const holding = new Set(held ?? []);
  holding.add(file);
  const runLocked = () => settingsLockHeld.run(holding, fn);
  const prev = settingsFileChains.get(file) ?? Promise.resolve();
  const run = prev.then(runLocked, runLocked);
  const tail = run.then(
    () => {},
    () => {},
  );
  settingsFileChains.set(file, tail);
  void tail.then(() => {
    if (settingsFileChains.get(file) === tail) settingsFileChains.delete(file);
  });
  return run;
}

/** Run a read-modify-write of one scope's settings file under its lock. */
export function withSettingsLock<T>(scope: SettingsScope, projectCwd: string, fn: () => Promise<T>): Promise<T> {
  return withSettingsFileLock(pathFor(scope, projectCwd), fn);
}

export async function writeSettings(
  scope: SettingsScope,
  projectCwd: string,
  next: ClaudeSettings,
): Promise<void> {
  const path = pathFor(scope, projectCwd);
  const dir = dirname(path);
  await fs.mkdir(dir, { recursive: true });
  const body = JSON.stringify(next, null, 2) + "\n";
  // `lstat`, not `stat` — we need to know whether the destination is itself a
  // symlink before deciding how to write it.
  const st = await fs.lstat(path).catch(() => null);
  if (st?.isSymbolicLink()) {
    // `~/.claude/settings.json` symlinked into a dotfiles repo is a common
    // setup, and `rename` would replace the link with a regular file —
    // quietly severing it, so the user's dotfiles stop tracking their
    // settings. Write through the link instead. That gives up atomicity for
    // this one case, but it's the behavior these users already had, and a
    // broken symlink is far worse than the rare torn read.
    await fs.writeFile(path, body, "utf8");
    return;
  }
  // Write to a sibling temp file and rename into place instead of writing
  // `path` directly. `fs.writeFile` truncates the target before writing its
  // content, so a concurrent readSettings() racing a writeSettings() call
  // (e.g. two API requests landing close together) could observe a
  // zero-byte or partially-written file and throw `SyntaxError: Unexpected
  // end of JSON input` out of JSON.parse. `rename` is atomic on the same
  // filesystem, so readers only ever see the old complete file or the new
  // complete file, never a torn write.
  //
  // The temp name goes back through `assertWithin` rather than being built by
  // string concatenation off `path`: concatenating onto a sanitized path
  // produces a fresh value that CodeQL no longer considers sanitized, and
  // `js/path-injection` fires on the writeFile/rename sinks below. The
  // relative segment here is entirely constant-shaped (basename + pid +
  // counter), so this is the same "stays inside the .claude dir" guard
  // `pathFor` applies.
  const tmpPath = assertWithin(dir, `.${basename(path)}.tmp-${process.pid}-${writeSeq++}`);
  // Preserve the mode of an existing settings.json — rename replaces the
  // inode, so without this a user who chmod'd the file (it can hold
  // `apiKeyHelper` and `env` secrets) would silently get default 0644 back.
  const mode = st ? st.mode & 0o777 : undefined;
  try {
    // Pretty-print with 2 spaces, matches Claude Code conventions.
    await fs.writeFile(tmpPath, body, "utf8");
    if (mode !== undefined) await fs.chmod(tmpPath, mode);
    await fs.rename(tmpPath, path);
  } catch (err) {
    // Don't leave a stray temp file behind in the user's .claude dir if the
    // write or the rename failed.
    await fs.rm(tmpPath, { force: true }).catch(() => {});
    throw err;
  }
}

export async function updatePermissions(
  scope: SettingsScope,
  projectCwd: string,
  patch: Partial<PermissionRules>,
): Promise<ClaudeSettings> {
  return withSettingsLock(scope, projectCwd, async () => {
    const current = await readSettings(scope, projectCwd);
    const next: ClaudeSettings = {
      ...current,
      permissions: {
        ...(current.permissions ?? {}),
        ...patch,
      },
    };
    await writeSettings(scope, projectCwd, next);
    return next;
  });
}

/**
 * CC 2.1.323 — add/remove rules on one list against a fresh read, so a rule
 * added to the file by hand after the /permissions page loaded isn't dropped
 * (the page used to send its whole cached list).
 */
export async function updatePermissionRuleList(
  scope: SettingsScope,
  projectCwd: string,
  kind: "allow" | "ask" | "deny",
  delta: { add?: string[]; remove?: string[] },
): Promise<ClaudeSettings> {
  // The read and the write must share one hold of the lock (re-entrant).
  return withSettingsLock(scope, projectCwd, async () => {
    const current = await readSettings(scope, projectCwd);
    const list = applyRuleDelta(current.permissions?.[kind], delta);
    return updatePermissions(scope, projectCwd, { [kind]: list });
  });
}

/**
 * Patch the Auto mode classifier config (CC 2.1.246). Unlike
 * `updatePermissions`, the scope is hardcoded to `"user"` — upstream reads
 * `autoMode` only from `~/.claude/settings.json`, never project or
 * project-local scope (see `AutoModeConfig`'s doc comment), so there's no
 * caller-supplied scope to accept.
 */
export async function updateAutoMode(
  projectCwd: string,
  patch: Partial<AutoModeConfig>,
): Promise<ClaudeSettings> {
  return withSettingsLock("user", projectCwd, async () => {
    const current = await readSettings("user", projectCwd);
    const next: ClaudeSettings = {
      ...current,
      autoMode: {
        ...(current.autoMode ?? {}),
        ...patch,
      },
    };
    await writeSettings("user", projectCwd, next);
    return next;
  });
}

/**
 * CC 2.1.212 — `claude auto-mode reset`: restore the default auto-mode config
 * by DELETING the `autoMode` key from user settings (not writing an empty
 * object, which would still override the engine defaults). A no-op when the
 * key was never set.
 */
export async function resetAutoMode(projectCwd: string): Promise<ClaudeSettings> {
  return withSettingsLock("user", projectCwd, async () => {
    const current = await readSettings("user", projectCwd);
    if (current.autoMode === undefined) return current;
    const next: ClaudeSettings = { ...current };
    delete next.autoMode;
    await writeSettings("user", projectCwd, next);
    return next;
  });
}

/**
 * Patch a single skill's `skillOverrides` entry (CC 2.1.280 parity). Scoped
 * to `"project"` — same rationale as `enabledPlugins`: this is a
 * team-visible "which skills are on for this workspace" decision, not a
 * personal preference, so it lives in `.claude/settings.json` (checked in),
 * not `~/.claude/settings.json` or the untracked `.local.json`. Setting a
 * name to `"on"` deletes its entry instead of storing a redundant `"on"`
 * value — `skillOverrides` absent-for-a-name already means on, per the
 * SDK's own contract, so this keeps the file minimal (only actual
 * overrides recorded) the same way a "restore default" action would.
 */
export async function updateSkillOverride(
  projectCwd: string,
  name: string,
  value: SkillOverrideValue,
): Promise<ClaudeSettings> {
  return withSettingsLock("project", projectCwd, async () => {
    const current = await readSettings("project", projectCwd);
    const overrides = { ...(current.skillOverrides ?? {}) };
    if (value === "on") delete overrides[name];
    else overrides[name] = value;
    const next: ClaudeSettings = {
      ...current,
      ...(Object.keys(overrides).length > 0 ? { skillOverrides: overrides } : { skillOverrides: undefined }),
    };
    if (next.skillOverrides === undefined) delete next.skillOverrides;
    await writeSettings("project", projectCwd, next);
    return next;
  });
}
