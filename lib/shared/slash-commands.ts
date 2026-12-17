// Canonical registry of Claude Code slash commands. Keep entries in sync with the
// Claude Code feature inventory; this is the single source of truth for the picker,
// the help modal, and which commands the web app intercepts vs. forwards to the SDK.

export type SlashHandler =
  // Handled in the web app — the SDK never sees the input. (Exception: entries
  // flagged `forwardsArgsToSdk`, e.g. `/fast`, forward their args form — and
  // the bare form when no picker claims it — to the SDK.)
  | "native"
  // Forwarded to the SDK as plain user input — Claude Code interprets the slash command.
  | "sdk"
  // Surfaced for awareness only; either tied to terminal-only flows or hosted services.
  | "external";

export type SlashCategory =
  | "session"
  | "permissions"
  | "tools"
  | "memory"
  | "model"
  | "ui"
  | "cost"
  | "auth"
  | "platform"
  | "integrations"
  | "info"
  | "skill"
  | "experimental";

export type SlashCommand = {
  id: string;
  /** Primary trigger (without slash). */
  name: string;
  /** Aliases — also without slash. */
  aliases?: string[];
  description: string;
  category: SlashCategory;
  handler: SlashHandler;
  /** Free-text "argument hint" appended after the command in the picker. */
  argsHint?: string;
  /**
   * A `native` command whose input can still reach the SDK as a slash
   * command (CC 2.1.299: `/fast on|off` is forwarded verbatim; only a bare
   * `/fast` that a picker claims stays client-side). Lets the transcript
   * filters treat its on-disk user records like an `sdk` command's.
   */
  forwardsArgsToSdk?: boolean;
};

// Categories sorted in a useful display order:
const CATEGORY_ORDER: SlashCategory[] = [
  "session",
  "permissions",
  "tools",
  "memory",
  "model",
  "ui",
  "cost",
  "skill",
  "info",
  "auth",
  "integrations",
  "platform",
  "experimental",
];

export const CATEGORY_LABELS: Record<SlashCategory, string> = {
  session: "Session",
  permissions: "Permissions",
  tools: "Tools",
  memory: "Memory & context",
  model: "Model",
  ui: "Interface",
  cost: "Cost & usage",
  skill: "Skills",
  info: "Info",
  auth: "Auth",
  integrations: "Integrations",
  platform: "Platform",
  experimental: "Experimental",
};

export const SLASH_COMMANDS: SlashCommand[] = [
  // ── Session ──────────────────────────────────────────────────────────
  { id: "clear", name: "clear", aliases: ["reset", "new"], description: "Start a fresh session (clears context).", category: "session", handler: "native" },
  { id: "compact", name: "compact", description: "Compact the conversation to free up context.", category: "session", handler: "sdk", argsHint: "[focus instructions]" },
  { id: "resume", name: "resume", aliases: ["continue"], description: "Open the session picker / resume a session.", category: "session", handler: "native", argsHint: "[id]" },
  { id: "fork", name: "fork", aliases: ["branch"], description: "Fork the current session at the latest message.", category: "session", handler: "native", argsHint: "[name]" },
  { id: "rename", name: "rename", description: "Rename the current session.", category: "session", handler: "native", argsHint: "[title]" },
  { id: "export", name: "export", description: "Download the current session as plain text.", category: "session", handler: "native", argsHint: "[filename]" },
  { id: "rewind", name: "rewind", aliases: ["checkpoint", "undo"], description: "Rewind to a previous user message (use the ↺ buttons).", category: "session", handler: "native" },
  { id: "goal", name: "goal", aliases: ["objective"], description: "Set a goal for this session — shown prominently and tracked until achieved. /goal clear removes it.", category: "session", handler: "native", argsHint: "[goal text | clear]" },
  { id: "exit", name: "exit", aliases: ["quit"], description: "End the current session.", category: "session", handler: "native" },

  // ── Permissions ──────────────────────────────────────────────────────
  { id: "permissions", name: "permissions", aliases: ["allowed-tools"], description: "Manage allow/ask/deny rules across scopes.", category: "permissions", handler: "native" },
  { id: "sandbox", name: "sandbox", description: "Toggle sandbox mode (OS-level filesystem/network isolation).", category: "permissions", handler: "sdk" },

  // ── Tools / agents / hooks / mcp / plugins ───────────────────────────
  { id: "agents", name: "agents", description: "Manage subagent configurations.", category: "tools", handler: "native" },
  { id: "hooks", name: "hooks", description: "View hook configurations.", category: "tools", handler: "native" },
  { id: "mcp", name: "mcp", description: "Manage MCP servers and OAuth.", category: "tools", handler: "native" },
  { id: "plugin", name: "plugin", description: "Manage plugins.", category: "tools", handler: "native" },
  {
    id: "reload-plugins",
    name: "reload-plugins",
    description: "Reload plugins to apply changes.",
    category: "tools",
    handler: "native",
    // SDK 0.3.268 — a reload that would invalidate the prompt cache is held
    // by default; `force` lifts the hold and applies it anyway.
    argsHint: "[force]",
  },
  // SDK-side counterpart — picks up skills added or changed on disk
  // mid-session. Confirmed exposed by `supportedCommands()`.
  { id: "reload-skills", name: "reload-skills", description: "Pick up skills added or changed on disk during this session.", category: "tools", handler: "sdk" },
  { id: "tasks", name: "tasks", aliases: ["bashes"], description: "List and manage background tasks.", category: "tools", handler: "native" },
  { id: "skills", name: "skills", description: "List available skills.", category: "tools", handler: "native" },

  // ── Memory & context ─────────────────────────────────────────────────
  { id: "memory", name: "memory", description: "Edit CLAUDE.md, browse memory, toggle auto-memory.", category: "memory", handler: "native" },
  { id: "context", name: "context", description: "Visualize context window usage.", category: "memory", handler: "native" },
  // CC 2.1.261 parity — "Added /skill-doctor to show which loaded skills go
  // unused and what they cost in context, so you can prune them." Reuses
  // the /context overlay's plumbing: the SDK's getContextUsage() response
  // already carries a per-skill token breakdown (`skills.skillFrontmatter`)
  // that overlay wasn't rendering yet. See ContextOverlay.tsx's "Skills"
  // section. Claudius doesn't attempt the "unused" half — see run-notes.
  { id: "skill-doctor", name: "skill-doctor", description: "Show per-skill context cost, so you can prune what's not worth it.", category: "memory", handler: "native" },
  { id: "init", name: "init", description: "Initialize a CLAUDE.md for this project.", category: "memory", handler: "sdk" },
  { id: "recap", name: "recap", description: "Generate a one-line session summary.", category: "memory", handler: "native" },
  { id: "btw", name: "btw", description: "Side question — ephemeral, no tools, no history.", category: "memory", handler: "sdk", argsHint: "<question>" },

  // ── Model ────────────────────────────────────────────────────────────
  // CC 2.1.299 parity — "a bare /model, /effort or /fast there now opens a
  // picker": with no args, /model, /effort and /fast all open the SessionCard's
  // ModelPicker (which hosts the model list plus the effort and fast rows).
  { id: "model", name: "model", description: "Switch model (e.g. claude-opus-4-7 / claude-sonnet-4-6), or open the picker with no args.", category: "model", handler: "native", argsHint: "[model-id]" },
  // CC 2.1.284 — handled natively (the SDK rejects a forwarded `/effort`), so
  // `/effort <level>` and `/effort ultracode on|off` both work.
  { id: "effort", name: "effort", description: "Set effort level, or toggle ultracode; open the picker with no args.", category: "model", handler: "native", argsHint: "[level] | ultracode on|off" },
  // CC 2.1.299 parity — native so a bare `/fast` can open the picker. Unlike
  // the other native commands, `/fast <args>` (on|off, …) is still forwarded
  // to the SDK verbatim — see `resolveFastCommandArgs` and `handleSend()` in
  // ChatSurface.tsx.
  { id: "fast", name: "fast", description: "Toggle fast mode, or open the picker with no args.", category: "model", handler: "native", argsHint: "[on|off]", forwardsArgsToSdk: true },
  // `/advisor` isn't an SDK-registered slash command (typing it raw would
  // return "/advisor isn't available in this environment.") — so we
  // intercept it natively. No args opens the SessionCard's picker, which
  // already hosts the verbatim "Advisor (experimental)" UI shared with
  // the global Settings page. CC 2.1.260 parity: `/advisor <model>` and
  // `/advisor off` act directly (same `setAdvisorModel` call the picker
  // makes) without opening the picker — see the `runNative()` handler in
  // ChatSurface.tsx. The advisor is configured through the SDK's
  // `Settings.advisorModel`.
  { id: "advisor", name: "advisor", description: "Set the Advisor model (opus/sonnet/fable/off), or open the picker with no args.", category: "model", handler: "native", argsHint: "[model|off]" },

  // ── UI ───────────────────────────────────────────────────────────────
  { id: "settings", name: "settings", aliases: ["config"], description: "Open the settings editor.", category: "ui", handler: "native" },
  { id: "theme", name: "theme", description: "Pick a color theme.", category: "ui", handler: "native" },
  { id: "statusline", name: "statusline", description: "Configure the status line.", category: "ui", handler: "native" },
  { id: "keybindings", name: "keybindings", description: "Edit keybindings.", category: "ui", handler: "native" },
  { id: "color", name: "color", description: "Set prompt accent color.", category: "ui", handler: "native", argsHint: "[color|default]" },
  // CC 2.1.260 parity: was forwarded to the SDK as plain text (which
  // returns "isn't available in this environment." — the CLI's diff panel
  // is a terminal-UI feature, not a query()-level command). Intercepted
  // natively instead, opening DiffOverlay — see the `case "diff"` handler
  // in ChatSurface.tsx and DiffOverlay's doc comment for the shape
  // rationale (full-screen overlay, not a beside-chat split pane).
  { id: "diff", name: "diff", description: "Show uncommitted changes as an overlay.", category: "ui", handler: "native" },
  { id: "focus", name: "focus", description: "Cycle focus mode (off → focus → zen).", category: "ui", handler: "native", argsHint: "[off|focus|zen]" },
  // CC 2.1.269 parity: "Added /output-style [name] to list and switch output
  // styles, including over Remote Control and in cloud and other headless
  // sessions." Claudius already modeled `outputStyle` as a Settings-page
  // dropdown; this command adds the missing live-apply + discoverable-list
  // half — see Session.setOutputStyle / Session.outputStyles in session.ts.
  { id: "output-style", name: "output-style", description: "List or switch the response output style.", category: "ui", handler: "native", argsHint: "[name]" },
  { id: "zen", name: "zen", description: "Toggle Zen mode — hide everything but the chat.", category: "ui", handler: "native" },
  { id: "tui", name: "tui", description: "Switch UI renderer.", category: "ui", handler: "external" },

  // ── Cost & usage ─────────────────────────────────────────────────────
  { id: "cost", name: "cost", description: "Show session cost & usage as an overlay.", category: "cost", handler: "native" },
  { id: "usage", name: "usage", aliases: ["stats"], description: "Open the Usage & account page.", category: "cost", handler: "native" },
  { id: "extra-usage", name: "extra-usage", description: "Configure extra usage for rate-limit recovery.", category: "cost", handler: "sdk" },
  // CC 2.1.284 — "/rate-limit-options" so a usage-limit notice that mentions
  // it points at a findable command. Claudius already has the underlying
  // controls (RateLimitPill's buy-credits CTA, autoRotateOnRateLimit,
  // provider switching) on the Usage page — no separate screen needed.
  { id: "rate-limit-options", name: "rate-limit-options", description: "Show options for handling a usage limit (Usage page).", category: "cost", handler: "native" },

  // ── Auth / providers ─────────────────────────────────────────────────
  { id: "login", name: "login", description: "Sign in to Anthropic.", category: "auth", handler: "native" },
  { id: "logout", name: "logout", description: "Sign out (helper).", category: "auth", handler: "native" },
  { id: "setup-bedrock", name: "setup-bedrock", description: "Configure Amazon Bedrock.", category: "auth", handler: "native" },
  { id: "setup-vertex", name: "setup-vertex", description: "Configure Google Vertex AI.", category: "auth", handler: "native" },

  // ── Integrations ─────────────────────────────────────────────────────
  // /ide stays external (it configures the terminal CLI's IDE bridge —
  // Claudius IS an editor for the workspace and has no equivalent knob).
  // The other four flipped to native: each opens its install / setup page
  // in a new tab so the user gets a real destination instead of "terminal
  // only" gaslight. URLs match the patterns used elsewhere in the
  // codebase or the documented public install endpoints.
  // The CLI's /ide configures its terminal IDE bridge. Claudius IS an
  // editor for the active workspace, so the closest analog is the Files
  // browser. Native handler routes there with a toast.
  { id: "ide", name: "ide", description: "Claudius is the IDE — opens the Files browser.", category: "integrations", handler: "native" },
  { id: "install-github-app", name: "install-github-app", description: "Install Claude GitHub Actions.", category: "integrations", handler: "native" },
  { id: "install-slack-app", name: "install-slack-app", description: "Install Claude Slack app.", category: "integrations", handler: "native" },
  { id: "chrome", name: "chrome", description: "Configure Chrome integration (no-op — Claudius runs in Chromium).", category: "integrations", handler: "native" },
  { id: "web-setup", name: "web-setup", description: "Connect GitHub for web sessions on claude.ai.", category: "integrations", handler: "native" },

  // ── Platform / hosted ────────────────────────────────────────────────
  // All went native. /desktop branches on isElectron (funny no-op vs.
  // download nudge). /mobile, /passes, /stickers, /upgrade, /feedback,
  // /powerup open their canonical page. /teleport, /remote-control,
  // /remote-env explain why they don't apply locally without sending
  // anything to the model. /voice stays external — its native overlay is
  // in flight on a separate branch.
  { id: "desktop", name: "desktop", aliases: ["app"], description: "Open or recommend the Claudius desktop app.", category: "platform", handler: "native" },
  { id: "mobile", name: "mobile", aliases: ["ios", "android"], description: "Open the Claude mobile app page.", category: "platform", handler: "native" },
  // `/passes` is genuinely CLI-only: it's an interactive flow the terminal
  // owns, not an SDK control request, and `supportedCommands()` does not
  // advertise it (confirmed by probing the live SDK). Native handler shows
  // a clear toast — no URL, since there's no public landing page to mint
  // passes from.
  { id: "passes", name: "passes", description: "Share free week with friends (CLI only).", category: "platform", handler: "native" },
  { id: "stickers", name: "stickers", description: "Order Claude Code stickers.", category: "platform", handler: "native" },
  { id: "teleport", name: "teleport", aliases: ["tp"], description: "Pull a web session into the terminal (CLI only).", category: "platform", handler: "native" },
  { id: "remote-control", name: "remote-control", aliases: ["rc"], description: "Enable remote control from claude.ai (CLI only).", category: "platform", handler: "native" },
  { id: "remote-env", name: "remote-env", description: "Configure default remote environment on claude.ai.", category: "platform", handler: "native" },
  { id: "upgrade", name: "upgrade", description: "Open the Claude plan upgrade page.", category: "platform", handler: "native" },
  { id: "voice", name: "voice", description: "Voice dictation mode.", category: "platform", handler: "external" },

  // ── Info / meta ──────────────────────────────────────────────────────
  { id: "help", name: "help", description: "Show all slash commands and shortcuts.", category: "info", handler: "native" },
  { id: "status", name: "status", description: "Show session/account/connectivity status.", category: "info", handler: "native" },
  // CC 2.1.345 — `/release-notes` was renamed `/changelog` (what's new since
  // your last update, searchable); the old name still works as an alias. The
  // id stays `release-notes` so ChatSurface's `runNative` case still matches.
  { id: "release-notes", name: "changelog", aliases: ["release-notes"], description: "What's new since your last update; searchable.", category: "info", handler: "native" },
  { id: "feedback", name: "feedback", aliases: ["bug"], description: "Submit feedback via GitHub Issues.", category: "info", handler: "native" },
  { id: "insights", name: "insights", description: "Generate report on session patterns.", category: "info", handler: "sdk" },
  { id: "team-onboarding", name: "team-onboarding", description: "Generate team onboarding guide.", category: "info", handler: "sdk" },
  // Forwarded to the SDK so the user gets the rich `claude-code` subprocess
  // dump (RSS breakdown, native-memory hints, .heapsnapshot + diagnostics.json
  // on Desktop) instead of a bare Node process-report path. NB: the dump is
  // of the AGENT subprocess, not the Claudius Next server — for a server
  // diagnostic, hit `POST /api/heapdump` directly (left in place on purpose).
  { id: "heapdump", name: "heapdump", description: "Write a heap snapshot + diagnostics report (agent subprocess).", category: "info", handler: "sdk" },
  // CC 2.1.283 parity — `prompt-audit` deep-links into the Doctor page's
  // new "Prompt audit" section (`app/doctor/page.tsx`) instead of just the
  // top of the page. See `ChatSurface.tsx`'s `case "doctor":`.
  { id: "doctor", name: "doctor", aliases: ["checkup"], description: "Full setup checkup — diagnose and fix installation/auth/git/permissions issues.", category: "info", handler: "native", argsHint: "[prompt-audit]" },
  { id: "powerup", name: "powerup", description: "Open the Changelog (Claudius's feature-tour surface).", category: "info", handler: "native" },
  { id: "add-dir", name: "add-dir", description: "Add a working directory to this session.", category: "info", handler: "native", argsHint: "<path>" },
  { id: "worktrees", name: "worktrees", aliases: ["worktree"], description: "Open a chat session in a git worktree.", category: "session", handler: "native" },
  { id: "files", name: "files", description: "Browse files in the active workspace.", category: "session", handler: "native" },

  // ── Skill commands (handled by the SDK as installed skills) ─────────
  { id: "batch", name: "batch", description: "Large-scale changes across the codebase.", category: "skill", handler: "sdk", argsHint: "<instruction>" },
  { id: "claude-api", name: "claude-api", description: "Claude API reference / migration helper.", category: "skill", handler: "sdk" },
  { id: "debug", name: "debug", description: "Enable debug logging and troubleshoot.", category: "skill", handler: "sdk" },
  { id: "fewer-permission-prompts", name: "fewer-permission-prompts", description: "Allowlist common read-only tools.", category: "skill", handler: "sdk" },
  // CC 2.1.248 — `/loop` is SDK-forwarded (not native) so its arguments reach
  // the SDK's `/loop` skill: `/loop <interval> <prompt>`, self-paced dynamic
  // `/loop <prompt>`, and the bare autonomous `/loop` default. Routing it to
  // the Schedule page (as `/schedule` still does) dropped the arguments.
  { id: "loop", name: "loop", description: "Run a prompt or slash command on an interval, or self-paced.", category: "skill", handler: "sdk", argsHint: "[interval] [prompt]" },
  // CC 2.1.332 — the engine stopped calling these "routines" (`/routines`
  // still works). Claudius's `/schedule` opens its own Schedule page, whose
  // durable jobs run locally, so it says "scheduled jobs", not "cloud".
  { id: "schedule", name: "schedule", aliases: ["routines"], description: "Manage scheduled jobs.", category: "skill", handler: "native" },
  // CC 2.1.328 — `/code-review` now reports only bugs and CLAUDE.md
  // violations; `/simplify` owns reuse, simplification and efficiency
  // cleanups. The old copy ("Review files, find issues, apply fixes.") read
  // as the bug hunt it no longer is.
  { id: "simplify", name: "simplify", description: "Clean up changed code: reuse, simplification, efficiency (no bug hunt; use /code-review).", category: "skill", handler: "sdk", argsHint: "[focus]" },
  // CC 2.1.223 — `/review` is now an alias of `/code-review`: it reviews the
  // current branch (or a PR number), takes a severity level, and `ultra` runs
  // the multi-agent cloud review. Old copy ("Review a pull request") was stale.
  // CC 2.1.352 — `--stack` reviews a branch and the branches it is stacked on
  // in one run (findings grouped by branch; with `--comment` each finding
  // goes to its own branch's PR). This row claims the `code-review` alias, so
  // the engine's own argument hint never reaches the picker: keep the hint a
  // short placeholder like the other rows, and name the new flags in the
  // description.
  { id: "review", name: "review", aliases: ["code-review"], description: "Review the current branch, a PR, or a branch stack with --stack, for bugs and CLAUDE.md violations; --comment posts the findings to each PR (alias of /code-review).", category: "skill", handler: "sdk", argsHint: "[level] [target | --stack] [flags] | ultra" },
  { id: "security-review", name: "security-review", description: "Security review of pending changes.", category: "skill", handler: "sdk" },
  // `ultraplan` was removed upstream in Claude Code 2.1.222 — the bundled SDK
  // no longer registers the skill, so surfacing `/ultraplan` here would forward
  // to a command the binary rejects. Dropped for parity (ultrareview stays).
  { id: "ultrareview", name: "ultrareview", description: "Deep multi-agent code review.", category: "skill", handler: "sdk", argsHint: "[PR]" },
  { id: "autofix-pr", name: "autofix-pr", description: "Watch PR and auto-fix CI failures.", category: "skill", handler: "sdk", argsHint: "[prompt]" },
  // Was a stale duplicate of the entry above (same `name: "team-onboarding"`,
  // different id). ALIAS_INDEX is last-wins so it was dead code in the picker.
  // Removed after live-SDK probe confirmed the single SDK entry is enough.

  // ── Experimental / niche ─────────────────────────────────────────────
  { id: "plan", name: "plan", description: "Enter plan mode (read-only planning).", category: "experimental", handler: "native", argsHint: "[description]" },
  { id: "copy", name: "copy", description: "Copy the last response to clipboard.", category: "ui", handler: "native", argsHint: "[N]" },
];

const ALIAS_INDEX: Map<string, SlashCommand> = (() => {
  const m = new Map<string, SlashCommand>();
  for (const c of SLASH_COMMANDS) {
    m.set(c.name, c);
    for (const a of c.aliases ?? []) m.set(a, c);
  }
  return m;
})();

export function findSlashCommand(nameOrAlias: string): SlashCommand | undefined {
  return ALIAS_INDEX.get(nameOrAlias);
}

/** Registry primary names, and the alias-only names (never a primary name). */
const REGISTRY_PRIMARY_NAMES: ReadonlySet<string> = new Set(SLASH_COMMANDS.map((c) => c.name));
const REGISTRY_ALIASES: ReadonlySet<string> = new Set(
  SLASH_COMMANDS.flatMap((c) => c.aliases ?? []).filter((a) => !REGISTRY_PRIMARY_NAMES.has(a)),
);

/** Whether the SDK rows named `name` include an unmarked one and no marked one. */
function onlyUnmarkedRowsNamed(name: string, sdkCommands: readonly SdkSlashCommandInfo[]): boolean {
  let hasUnmarked = false;
  for (const c of sdkCommands) {
    if (c?.name !== name) continue;
    if (c.builtin === true) return false;
    hasUnmarked = true;
  }
  return hasUnmarked;
}

/**
 * CC 2.1.346 (FIX) — "Fixed typing /review or /new running a built-in command
 * instead of your own command of that name". Per the SDK's `SlashCommand`
 * contract, "a typed alias runs a command that has it as its name, when one
 * exists" — so when the user defines `/new`, typing `/new` runs their command,
 * not the built-in `/clear` that `new` aliases.
 *
 * True when `head` is one of the registry's ALIASES (`new`, `reset`, `bug`, …)
 * — not any registry entry's primary name — and the SDK lists an unmarked
 * (non-`builtin`) row with exactly that name and no marked row of it (an older
 * Claude Code listing a name twice runs the marked row). Primary-name
 * collisions are deliberately excluded: bundled skills are unmarked too, so a
 * skill sharing a primary name (`schedule`, `review`) must not steal
 * Claudius's handler — that case stays with {@link userCommandShadowsBuiltin}.
 */
export function userCommandOwnsAlias(
  head: string,
  sdkCommands: readonly SdkSlashCommandInfo[] | undefined,
): boolean {
  if (!sdkCommands || !REGISTRY_ALIASES.has(head)) return false;
  return onlyUnmarkedRowsNamed(head, sdkCommands);
}

/**
 * CC 2.1.246 (FIX) — whether a `/`-prefixed head actually looks like a slash
 * command name, as opposed to `/`-prefixed prose the user means to send to the
 * model: `/--flag`, `/usr/bin/x …`, a leading file path. A command name is an
 * identifier (letters/digits, with `-`, `_`, `:` for plugin/namespaced
 * commands) starting with an alphanumeric. Anything else — a path separator, a
 * leading dash, punctuation — isn't a command, so the caller sends it as text
 * instead of rejecting it with "Unknown command". A command-shaped-but-unknown
 * head (`/lkjasdf`) still passes here and is handled as a typo by the caller.
 */
//
// CC 2.1.352 — "Fixed the `/` menu closing when typing a command or skill name
// with accented, Japanese, Chinese, Korean or Cyrillic letters". A skill or
// command named `/обзор`, `/レビュー` or `/café` is still an identifier:
// letters and digits in any script (plus combining marks, for NFD-stored
// names). It used to fail this ASCII-only check, so it was sent to the model
// as prose instead of run. Paths and flags (`/usr/bin`, `/--x`) still fail.
const SLASH_COMMAND_HEAD = /^[\p{L}\p{N}][\p{L}\p{N}\p{M}:_-]*$/u;

/**
 * CC 2.1.352 — the form the slash picker compares names and queries in:
 * NFC-composed, then lowercased. A name read off disk may be NFD (APFS keeps
 * `é` as `e` + U+0301, Hangul and kana as jamo / base + dakuten) while the
 * typed query is NFC, and only the query used to be lowercased, so `/Обзор`
 * or an NFD `/café` matched nothing and the menu closed. Same folding as the
 * CC 2.1.346 file picker (`lib/server/fs-list.ts`).
 */
export function foldSlashText(s: string): string {
  return s.normalize("NFC").toLowerCase();
}

/**
 * CC 2.1.352 — the SDK-listed command name a typed head refers to when the
 * two differ only in Unicode composition (an NFD-stored `café` typed as NFC).
 * Case-sensitive, like the exact membership check dispatch tries first.
 * Returns the listed spelling, or undefined.
 */
export function findListedSlashCommand(listed: readonly string[], head: string): string | undefined {
  const want = head.normalize("NFC");
  return listed.find((n) => n.normalize("NFC") === want);
}

export function isSlashCommandHead(head: string): boolean {
  return SLASH_COMMAND_HEAD.test(head);
}

/**
 * CC 2.1.336 — "Fixed typed `/mcp__server__prompt` commands going out as plain
 * text in headless sessions while the server was still connecting".
 *
 * Claudius checks a typed command against the session's command list before
 * the engine sees it, and an MCP server's prompts join that list only once the
 * server has connected. While it is still connecting, `/mcp__srv__prompt` was
 * refused as "Unknown command" and the text was lost, so the engine never got
 * the chance to wait for the server. An MCP prompt head is forwarded as a slash
 * command even when it is not listed yet; the engine waits for the server or
 * reports an unknown prompt inline.
 *
 * Shape: `mcp__<server>__<prompt>`, both parts non-empty. Plain string checks,
 * no pattern built from input.
 */
const MCP_PROMPT_PREFIX = "mcp__";

export function isMcpPromptHead(head: string): boolean {
  if (!head.startsWith(MCP_PROMPT_PREFIX) || !SLASH_COMMAND_HEAD.test(head)) return false;
  const rest = head.slice(MCP_PROMPT_PREFIX.length);
  const sep = rest.indexOf("__");
  return sep > 0 && sep + 2 < rest.length;
}

/**
 * CC 2.1.265 — the slash token under the caret for the mid-prompt command
 * picker: the `\S*` after a `/` that is itself preceded by the start of input
 * or whitespace. `before` is the text up to the caret. Returns the token with
 * its leading `/` stripped, or null when no slash token is under the caret.
 * The boundary requirement keeps it from firing inside `https://x` or `a/b`.
 * `PromptInput.insertSlashCommand` splices with the same `(^|\s)\/(\S*)$`
 * pattern — keep the two in sync.
 */
export function slashTokenBeforeCaret(before: string): string | null {
  const m = /(^|\s)\/(\S*)$/.exec(before);
  return m ? m[2] : null;
}

/**
 * CC 2.1.286 — the slash picker matches a command's *description* by word
 * prefix, not a loose letter-subsequence. A subsequence match on the whole
 * description (name+aliases+description joined) surfaced unrelated commands for
 * short queries (e.g. `/co` matching any description with a c…o somewhere).
 * Returns a modest positive score when `filter` prefixes any word of the
 * description, else 0 — kept below the name/alias scores so a name match still
 * ranks first. Pure, for unit tests.
 */
export function descriptionWordPrefixScore(filter: string, description: string): number {
  if (!filter) return 0;
  const f = foldSlashText(filter);
  // CC 2.1.352 — split on non-letters in any script, not `[^a-z0-9]`, which
  // turned every accented, Cyrillic or CJK word into a separator.
  for (const word of foldSlashText(description).split(/[^\p{L}\p{N}\p{M}]+/u)) {
    if (word && word.startsWith(f)) return 10;
  }
  return 0;
}

/**
 * The built-in *dialog* commands this precedence rule covers: Claudius renders
 * each as a native overlay/dialog, and Claude Code renders each as a built-in
 * dialog too. These are the names 2.1.287 is about (`/usage` and its `/cost`
 * `/stats` aliases, `/context`).
 *
 * Deliberately NOT every native command: the SDK marks user commands by the
 * *absence* of `builtin` — but bundled skills, plugins and MCP commands are
 * also unmarked, so a blanket "any unmarked SDK row of this name" rule would
 * let a coincidental skill named `schedule`/`goal`/`review` hijack Claudius's
 * own native handler. Scoping to the built-in dialogs keeps the fix to exactly
 * the commands the audit names.
 */
const SHADOWABLE_BUILTIN_DIALOGS = new Set(["usage", "cost", "stats", "context"]);

/**
 * CC 2.1.287 (FIX) — a user/project/plugin command that shares a name with a
 * built-in *dialog* (`/usage`, `/context`, `/cost`, `/stats`) must run the
 * user's command, not open Claudius's native dialog. The SDK's
 * `supportedCommands()` marks its own commands `builtin: true` (SDK 0.3.277)
 * and leaves user/project/plugin/MCP commands unmarked; when it lists an
 * unmarked command of one of these names, the user has defined their own, so
 * the caller forwards to the SDK instead of dispatching the native handler.
 */
export function userCommandShadowsBuiltin(
  head: string,
  sdkCommands: SdkSlashCommandInfo[] | undefined,
): boolean {
  if (!sdkCommands || !SHADOWABLE_BUILTIN_DIALOGS.has(head)) return false;
  // Per the SDK `builtin` contract: when a marked (built-in) row of this name
  // exists, `/name` runs THAT one — so an unmarked row only wins (and we should
  // forward) when NO marked row shares the name, i.e. the user's command has
  // fully replaced the built-in. Forwarding while a marked row still exists
  // would just surface the built-in as CLI output, never the user's command.
  const rows = sdkCommands.filter((c) => c?.name === head);
  const hasUnmarked = rows.some((c) => c.builtin !== true);
  const hasMarked = rows.some((c) => c.builtin === true);
  return hasUnmarked && !hasMarked;
}

/**
 * CC 2.1.299 parity — "a bare /model, /effort or /fast there now opens a
 * picker". `/fast` with no args opens the SessionCard's ModelPicker (which
 * hosts the fast-mode row); any args (`on`, `off`, …) keep the pre-2.1.299
 * behaviour and are forwarded to the SDK as `/fast <args>`. Pure, for unit
 * tests.
 */
export function resolveFastCommandArgs(
  args: string,
): { action: "open-picker" } | { action: "forward"; text: string } {
  const trimmed = args.trim();
  if (!trimmed) return { action: "open-picker" };
  return { action: "forward", text: `/fast ${trimmed}` };
}

export type SlashSuggestion = SlashCommand & {
  source: "registry" | "sdk" | "skill" | "mcp";
  /**
   * SDK 0.3.277 `SlashCommand.builtin` — true when the SDK reports this
   * command as one of Claude Code's own, as opposed to a user/project/
   * plugin/MCP-defined command. Only ever set on `source: "sdk"`/`"skill"`
   * rows (from `richCommands`); the curated static registry doesn't carry
   * this distinction for its own entries.
   */
  builtin?: boolean;
};

/**
 * A live slash command as reported by the SDK's `supportedCommands()` control
 * request — richer than the bare names in the system:init message. Optional
 * input to {@link mergeSuggestions} so SDK/plugin-provided commands can show
 * real descriptions and argument hints instead of generic placeholder text.
 */
export type SdkSlashCommandInfo = {
  name: string;
  description?: string;
  argumentHint?: string;
  aliases?: string[];
  /** SDK 0.3.277 — true when this is one of Claude Code's own built-in commands. */
  builtin?: boolean;
};

/**
 * Merge our curated static registry with what the live SDK reports. Command
 * names come from the system:init `slash_commands` list; when the richer
 * `supportedCommands()` payload is available (`richCommands`), SDK-only
 * entries are upgraded with the SDK's own description + argument hint, and any
 * rich command the init list omitted is still surfaced. SDK-only entries are
 * tagged by source so the picker can surface plugin-bundled commands we don't
 * recognize statically.
 *
 * The curated registry stays the source of truth for commands it defines —
 * notably the `handler` field (native vs. sdk vs. external) that decides
 * whether the web app intercepts a command or forwards it — so a command
 * present in both keeps its registry entry. Exception (CC 2.1.346): a registry
 * ALIAS the user has defined as their own command (see
 * {@link userCommandOwnsAlias}) is surfaced as the user's row instead.
 */
export function mergeSuggestions(
  sdkSlashCommands: string[] | undefined,
  sdkSkills: string[] | undefined,
  richCommands?: SdkSlashCommandInfo[] | undefined,
): SlashSuggestion[] {
  const out: SlashSuggestion[] = [];
  const claimed = new Set<string>();

  for (const cmd of SLASH_COMMANDS) {
    // CC 2.1.346 — an alias the user owns (their own `/new`) no longer belongs
    // to the registry entry: drop it from the row (so `/new` doesn't also rank
    // `/clear` in the picker) and leave the name unclaimed so the user's row
    // is surfaced below.
    const aliases = (cmd.aliases ?? []).filter((a) => !userCommandOwnsAlias(a, richCommands));
    const entry: SlashSuggestion = { ...cmd, source: "registry" };
    if (cmd.aliases && aliases.length !== cmd.aliases.length) {
      if (aliases.length > 0) entry.aliases = aliases;
      else delete entry.aliases;
    }
    out.push(entry);
    claimed.add(cmd.name);
    for (const a of aliases) claimed.add(a);
  }

  const skillSet = new Set(sdkSkills ?? []);
  const richByName = new Map<string, SdkSlashCommandInfo>();
  for (const rc of richCommands ?? []) {
    if (rc && typeof rc.name === "string") richByName.set(rc.name, rc);
  }

  // Union of names from the init list and the rich payload, so neither source
  // alone limits what the picker shows. Dedupe via the `claimed` set as we go.
  const sdkNames = new Set<string>([...(sdkSlashCommands ?? []), ...richByName.keys()]);

  for (const name of sdkNames) {
    if (claimed.has(name)) continue;
    claimed.add(name);
    const rich = richByName.get(name);
    const isSkill = skillSet.has(name);
    out.push({
      id: `sdk:${name}`,
      name,
      description:
        rich?.description?.trim() ||
        (isSkill ? "Skill provided by the SDK." : "Provided by the SDK."),
      category: isSkill ? "skill" : "experimental",
      handler: "sdk",
      source: isSkill ? "skill" : "sdk",
      ...(rich?.argumentHint?.trim() ? { argsHint: rich.argumentHint.trim() } : {}),
      ...(rich?.aliases && rich.aliases.length > 0 ? { aliases: rich.aliases } : {}),
      ...(rich?.builtin ? { builtin: true } : {}),
    });
  }

  // Sort: by category order, then alphabetically.
  const orderIndex = new Map(CATEGORY_ORDER.map((c, i) => [c, i] as const));
  out.sort((a, b) => {
    const ca = orderIndex.get(a.category) ?? 99;
    const cb = orderIndex.get(b.category) ?? 99;
    if (ca !== cb) return ca - cb;
    return a.name.localeCompare(b.name);
  });

  return out;
}

/**
 * Whether `filter` (the lowercased text after `/`) is a *confident* match on
 * `cmd` — a prefix of its name, or an exact/prefix match on one of its
 * aliases. Used to gate `SlashCommandPicker`'s Enter-to-select: the
 * component's fuzzy ranking (subsequence matching against the name, aliases,
 * *and description text*) is great for narrowing the visible list, but loose
 * enough that a short typo can still land its top (`hi === 0`) score against
 * a command whose name shares none of the typed letters — not confident
 * enough to silently autocomplete on Enter.
 *
 * Claude Code 2.1.236 parity: "Pressing Enter on a slash-command typo or a
 * command unavailable in this session now reports it instead of running the
 * closest fuzzy match; prefixes and aliases still run." Claudius's picker is
 * an independent implementation (no shared code with the CLI's), but had the
 * identical footgun — see the 2.1.237 run-notes.
 */
/**
 * Unicode *code point* indices in `name` that matched `filter` under the
 * same prefix-then-subsequence rule `SlashCommandPicker`'s fuzzy ranking
 * uses — `null` when `name` itself has no such match (e.g. the visible row
 * only matched via an alias or the description text).
 *
 * CC 2.1.227 parity: "matched characters are bolded instead of recolored."
 * Claudius's picker never recolored matches (it only shades the selected
 * row's background), so the only actionable piece is adding the bolding —
 * this is the pure, unit-testable half of that; `SlashCommandPicker` does
 * the rendering.
 *
 * Indexed by code point (`Array.from`), not UTF-16 code unit (`.split("")`
 * / string indexing) — a surrogate-pair emoji or an NFD-decomposed accented
 * character (base letter + combining mark, common in filenames read off
 * APFS/HFS+, and SDK/plugin command names can come from disk) is more than
 * one UTF-16 unit but exactly one code point. Consuming callers must split
 * `name` the same way (`Array.from(name)`, never `.split("")`) or a match
 * boundary can land inside a surrogate pair / between a base character and
 * its combining mark, breaking the very glyph this feature is about
 * preserving. Caught in adversarial review: the first cut of this used
 * `.split("")` and silently reintroduced that exact regression.
 */
export function fuzzySlashMatchIndices(filter: string, name: string): number[] | null {
  if (!filter) return null;
  // CC 2.1.352 — fold both sides (NFC + lowercase). The indices count code
  // points of the folded name; callers render `name.normalize("NFC")`, which
  // lines up except where lowercasing changes the code-point count (`İ`).
  const hay = Array.from(foldSlashText(name));
  const needle = Array.from(foldSlashText(filter));
  // Contiguous substring match — code-point-wise, so a run only counts if
  // every code point lines up (mirrors fuzzyScore's `hay.indexOf(needle)`
  // fast path, but can't reuse it: indexOf works in UTF-16 units).
  for (let start = 0; start <= hay.length - needle.length; start++) {
    let allMatch = true;
    for (let k = 0; k < needle.length; k++) {
      if (hay[start + k] !== needle[k]) {
        allMatch = false;
        break;
      }
    }
    if (allMatch) return Array.from({ length: needle.length }, (_, k) => start + k);
  }
  // Subsequence match — same fallback fuzzyScore() uses for ranking.
  const indices: number[] = [];
  let n = 0;
  for (let h = 0; h < hay.length && n < needle.length; h++) {
    if (hay[h] === needle[n]) {
      indices.push(h);
      n += 1;
    }
  }
  return n === needle.length ? indices : null;
}

export function isConfidentSlashMatch(
  cmd: Pick<SlashCommand, "name" | "aliases">,
  filter: string,
): boolean {
  if (!filter) return false;
  // CC 2.1.352 — compare folded (NFC + lowercase), like the picker's filter.
  filter = foldSlashText(filter);
  const name = foldSlashText(cmd.name);
  if (name.startsWith(filter)) return true;
  // CC 2.1.265 — a plugin/namespaced command (`plugin:skill`) is also a
  // confident match by its bare name (the part after the last ':'), so typing
  // the skill name without the plugin prefix still gets Enter-to-run.
  if (name.includes(":")) {
    const bare = name.slice(name.lastIndexOf(":") + 1);
    if (bare.startsWith(filter)) return true;
  }
  return (cmd.aliases ?? []).some((a) => foldSlashText(a).startsWith(filter));
}

/**
 * CC 2.1.216 — extract the slash-command NAMES from a `commands_changed`
 * SDK message's `commands` array, dropping anything without a non-empty string
 * name. Shared by the client (live palette update) and the server (keeping the
 * cached init snapshot fresh so a reload / tab switch doesn't revert to the
 * stale list). Pure, for unit tests.
 */
export function commandNamesFromChanged(
  commands: ReadonlyArray<{ name?: unknown }> | undefined,
): string[] {
  return (commands ?? [])
    .map((c) => c?.name)
    .filter((n): n is string => typeof n === "string" && n.length > 0);
}
