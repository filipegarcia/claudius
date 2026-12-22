/**
 * Single source of truth for the "Advisor" feature surface — the fixed
 * option list (Opus 5.5 / Opus 4.8 / Sonnet 5 / none, plus Fable 5 for orgs
 * with access) and the verbatim copy
 * Claude Code's CLI shows in its advisor picker. Imported by both the
 * SessionCard's ModelPicker (per-session pick) and the global Settings page
 * (persisted default in settings.json), so the two surfaces can't drift.
 *
 * Mechanism: the SDK exposes `Settings.advisorModel` (see
 * `node_modules/@anthropic-ai/claude-agent-sdk/sdk.d.ts`) — a model id the
 * SDK uses for its server-side advisor escalation. The runtime accepts any
 * model id, but the product surface intentionally narrows the UI to a short
 * fixed list (Opus 5.5 — recommended — Opus 4.8, Sonnet 5, or "No advisor",
 * plus Fable 5 for orgs with access). We don't derive this list from
 * `supportedModels()` — it's a fixed product choice, not an enumeration of
 * everything the SDK could route to.
 *
 * SDK 0.3.197 bump: the SDK's own `Options.model` / prompt-hook / agent-hook
 * doc examples replaced every `claude-sonnet-4-6` with `claude-sonnet-5`
 * (`sdk.d.ts`), and the `xhigh` effort-tier doc gained "Sonnet 5" alongside
 * Fable 5 / Opus 4.7+. That's the SDK's canonical "current Sonnet" id
 * moving forward, so the product-blessed advisor value tracks it here.
 */

/**
 * Model id corresponding to "Opus 5.5" in the picker — the recommended
 * advisor. Opus 5.5 (the default Opus until CC 2.1.354 moved most plans to
 * Opus 5.6) is a non-Fable advisor the API accepts for every main model up
 * to Opus 5.5 itself; Sonnet 5.5
 * and Opus 5.5 main models refuse the Opus 4.8 and Sonnet 5 advisors (see
 * `advisorPairingRejected`), so recommending Opus 4.8 left those sessions
 * with no valid recommended choice.
 */
export const ADVISOR_OPUS_55_VALUE = "claude-opus-5-5";
/** Model id corresponding to "Opus 4.8" in the picker. */
export const ADVISOR_OPUS_VALUE = "claude-opus-4-8";
/** Model id corresponding to "Sonnet 5" in the picker. */
export const ADVISOR_SONNET_VALUE = "claude-sonnet-5";
/**
 * Model id corresponding to "Fable 5" in the picker. Claude Code 2.1.232
 * re-offers Fable 5 as an advisor option, but *only for orgs that have
 * access to it* — so unlike Opus/Sonnet this row is conditional: it's shown
 * only when the org's `supportedModels()` advertises a Fable model (see
 * `hasFableModel` / `advisorOptions`). The runtime accepts any advisor id;
 * the gating is a product-surface choice mirroring the CLI.
 */
export const ADVISOR_FABLE_VALUE = "claude-fable-5";

export type AdvisorChoice =
  | typeof ADVISOR_OPUS_55_VALUE
  | typeof ADVISOR_OPUS_VALUE
  | typeof ADVISOR_SONNET_VALUE
  | typeof ADVISOR_FABLE_VALUE
  | null;

export type AdvisorOption = {
  /** The persisted `advisorModel` value. `null` clears the setting (no advisor). */
  value: AdvisorChoice;
  /** Short label shown in the radio/picker row, e.g. "Opus 4.8". */
  label: string;
  /** Whether this is the option Claude Code marks recommended in its TUI. */
  recommended?: boolean;
};

/**
 * Row order:
 *   1. Opus 5.5 (recommended)
 *   2. Opus 4.8
 *   3. Sonnet 5
 *   4. No advisor
 *
 * Keep this ordering stable — both the SessionCard picker and the Settings
 * page iterate this array directly to render their radio rows.
 */
export const ADVISOR_OPTIONS: AdvisorOption[] = [
  { value: ADVISOR_OPUS_55_VALUE, label: "Opus 5.5", recommended: true },
  { value: ADVISOR_OPUS_VALUE, label: "Opus 4.8" },
  { value: ADVISOR_SONNET_VALUE, label: "Sonnet 5" },
  { value: null, label: "No advisor" },
];

/**
 * The optional "Fable 5" row. Kept out of the base `ADVISOR_OPTIONS` so
 * that surfaces which can't verify org access keep the base rows only. Surfaces with an
 * authoritative model list splice this in via `advisorOptions(true)`.
 */
export const ADVISOR_FABLE_OPTION: AdvisorOption = {
  value: ADVISOR_FABLE_VALUE,
  label: "Fable 5",
};

/**
 * Every advisor value the pickers may legitimately write back — the
 * product-blessed choices plus Fable. The advisor POST route uses this to
 * allowlist an incoming pick. Fable is always accepted at the write layer
 * (the runtime tolerates any advisor id, and gating access at write-time
 * would need a live `supportedModels()` probe); the *UI* is what withholds
 * the Fable row from orgs without access.
 */
export const ADVISOR_PICKABLE_VALUES: ReadonlyArray<AdvisorChoice> = [
  ADVISOR_OPUS_55_VALUE,
  ADVISOR_OPUS_VALUE,
  ADVISOR_SONNET_VALUE,
  ADVISOR_FABLE_VALUE,
  null,
];

/**
 * The advisor options to render, given whether the org has Fable access.
 * When `includeFable` is true the Fable row is inserted just before the
 * terminal "No advisor" row (most-capable escalation target listed after
 * the Opus/Sonnet rows, before "off"). When false the list is the base
 * rows — identical to `ADVISOR_OPTIONS`.
 */
export function advisorOptions(includeFable: boolean): AdvisorOption[] {
  if (!includeFable) return ADVISOR_OPTIONS;
  return [...ADVISOR_OPTIONS.slice(0, -1), ADVISOR_FABLE_OPTION, ADVISOR_OPTIONS[ADVISOR_OPTIONS.length - 1]];
}

/**
 * Minimal shape of a `supportedModels()` entry we need to detect Fable
 * access without importing the SDK's `ModelInfo` into shared code.
 */
type ModelLike = { value?: string | null; resolvedModel?: string | null };

/**
 * `true` when the given `supportedModels()` list advertises a Fable model —
 * i.e. the org has access to Fable and it may be offered as an advisor.
 * Matches both the bare `"fable"` alias and any `claude-fable-*` wire id, on
 * either the row's `value` or its `resolvedModel`.
 */
export function hasFableModel(models: ReadonlyArray<ModelLike> | null | undefined): boolean {
  if (!Array.isArray(models)) return false;
  const isFable = (raw: string | null | undefined): boolean => {
    if (typeof raw !== "string" || raw.length === 0) return false;
    const id = raw.toLowerCase();
    return id === "fable" || id.startsWith("claude-fable") || id.startsWith("fable-");
  };
  return models.some((m) => isFable(m?.value) || isFable(m?.resolvedModel));
}

/** Verbatim copy from the Claude Code CLI's advisor picker. */
export const ADVISOR_COPY = {
  header: "Advisor (experimental)",
  paragraph:
    "When Claude needs stronger judgment — a complex decision, an ambiguous failure, a problem it's circling without progress — it escalates to the advisor model for guidance, then resumes. The advisor runs server-side and uses additional tokens.",
  recommended:
    "Recommended setup: Sonnet as the main model with Opus as the advisor. For certain workloads this gives near-Opus performance with reduced token usage.",
  learnMoreLabel: "Learn more",
  learnMoreUrl: "https://claude.com/blog/the-advisor-strategy",
  /**
   * Clarifier shown inside the SessionCard's picker. The advisor is a
   * connection-level setting (one value in `~/.claude/settings.json`
   * applies across every session), so picking here both *applies to the
   * current turn* via the SDK's flag layer AND *persists globally* — same
   * as editing it in the main Settings page. This wording matches the
   * Claude Code CLI's mental model and avoids implying a per-session
   * override that doesn't exist as a separate concept here.
   */
  perSessionNote:
    "Applies to this session immediately and persists as the global default — same value as Settings → Model & behavior.",
} as const;

/**
 * Strict normalization into one of our known `AdvisorChoice` values
 * — `null` for anything else. Used at the *POST* layer to constrain what
 * the picker writes back over the wire: even if the user is currently on
 * a custom advisor id, clicking a radio row sends a clean product-blessed
 * value, never an alias. For *display* / row-highlight, use
 * `advisorFamily` instead (it's tolerant of aliases and older ids).
 */
export function normalizeAdvisorChoice(raw: unknown): AdvisorChoice {
  if (raw === ADVISOR_OPUS_55_VALUE) return ADVISOR_OPUS_55_VALUE;
  if (raw === ADVISOR_OPUS_VALUE) return ADVISOR_OPUS_VALUE;
  if (raw === ADVISOR_SONNET_VALUE) return ADVISOR_SONNET_VALUE;
  if (raw === ADVISOR_FABLE_VALUE) return ADVISOR_FABLE_VALUE;
  return null;
}

/**
 * Family-tolerant matcher for radio-row highlighting. Maps any advisor
 * value the user might carry — Claude Code aliases (`"opus"`, `"sonnet"`),
 * older full ids (`"claude-opus-4-7"`), the sentinel from
 * `parseInitSystemMessage` — to the corresponding product-blessed
 * `AdvisorChoice`. Returns `null` only when the value is empty, sentinel-
 * but-unknown-family, or a string from a different family (e.g. Haiku).
 *
 * The picker uses this to mark the right row as "current" when the user's
 * actual `advisorModel` isn't a verbatim match for one of our options.
 * Without it, a user with `advisorModel: "opus"` would see the
 * "advisor: opus" badge on the closed card AND "No advisor" checked
 * inside the picker — the exact contradiction the user reported.
 */
export function advisorFamily(raw: unknown): AdvisorChoice {
  if (typeof raw !== "string" || raw.length === 0) return null;
  // Exact product-blessed ids — the cheapest match.
  if (raw === ADVISOR_OPUS_55_VALUE) return ADVISOR_OPUS_55_VALUE;
  if (raw === ADVISOR_OPUS_VALUE) return ADVISOR_OPUS_VALUE;
  if (raw === ADVISOR_SONNET_VALUE) return ADVISOR_SONNET_VALUE;
  if (raw === ADVISOR_FABLE_VALUE) return ADVISOR_FABLE_VALUE;
  // The sentinel means "advisor is on but we don't know which family" —
  // intentionally returns null so no row gets a stale check; the badge
  // is the surface that should communicate the on-but-unknown state.
  if (raw === ADVISOR_ACTIVE_SENTINEL) return null;
  // Strip the `claude-` prefix once and lowercase so `claude-opus-4-7`,
  // `claude-Opus-4`, `opus`, `OPUS` all collapse to the same family
  // bucket. We test the *raw* family token at the start of the string
  // (an id like `claude-opus-…` has `opus` right after the prefix).
  const lower = raw.toLowerCase().replace(/^claude-/, "");
  // Two Opus rows: Opus 4.x ids map to the Opus 4.8 row; Opus 5+ ids and
  // the bare `opus` alias (which resolves to the newest Opus — Opus 5.6 on
  // most plans since CC 2.1.354) map to the Opus 5.5 row, the pinned
  // product choice.
  if (lower === "opus") return ADVISOR_OPUS_55_VALUE;
  if (lower.startsWith("opus-") || lower.startsWith("opus.")) {
    const major = Number.parseInt(lower.slice(5), 10);
    return Number.isFinite(major) && major <= 4 ? ADVISOR_OPUS_VALUE : ADVISOR_OPUS_55_VALUE;
  }
  if (lower === "sonnet" || lower.startsWith("sonnet-") || lower.startsWith("sonnet.")) {
    return ADVISOR_SONNET_VALUE;
  }
  if (lower === "fable" || lower.startsWith("fable-") || lower.startsWith("fable.")) {
    return ADVISOR_FABLE_VALUE;
  }
  // Different family (haiku, custom plugin id, etc.) — render as "Custom"
  // in the picker rather than misleadingly checking an opus/sonnet row.
  return null;
}

/**
 * `true` when the value is a configured advisor that *isn't* one of the
 * recognized opus/sonnet families. Drives the "Custom: <value>" row in
 * the picker — same shape the global Settings page already uses for
 * hand-edited overrides.
 */
export function isCustomAdvisor(raw: unknown): boolean {
  if (typeof raw !== "string" || raw.length === 0) return false;
  if (raw === ADVISOR_ACTIVE_SENTINEL) return false;
  return advisorFamily(raw) === null;
}

/** What an advisor radio list should render, given the saved value. */
export type AdvisorPickerState = {
  /** The row to mark checked (`null` → "No advisor"). */
  current: AdvisorChoice;
  /** Whether to splice the conditional Fable row in (`advisorOptions`). */
  includeFable: boolean;
  /**
   * Display label of a saved advisor the account can't use ("Fable 5"), or
   * `null` when the saved value is fine. Drives a "isn't available" note.
   */
  unavailable: string | null;
};

/**
 * CC 2.1.295 parity — "Fixed the /advisor dialog showing a checkmark on a
 * saved advisor model that is no longer available; it now opens on
 * \"No advisor\"".
 *
 * Fable is the only conditional advisor row, so it's the only saved value
 * that can stop being available. When an *authoritative* model list (a live
 * session's `supportedModels()`) says the account lacks Fable, a saved
 * `claude-fable-5` no longer force-adds and checks its own row: "No advisor"
 * is checked instead and `unavailable` names the dropped model. Without an
 * authoritative list (probe pending/failed, static fallback) we can't tell,
 * so the saved Fable keeps its row checked — the pre-2.1.295 behaviour.
 *
 * Uses strict `normalizeAdvisorChoice` (not `advisorFamily`), matching the
 * Settings field: aliases there render as a "custom" row. The saved setting
 * itself is never touched — only the rendered state.
 */
export function advisorPickerState(
  advisorModel: unknown,
  { fableAccess, authoritative }: { fableAccess: boolean; authoritative: boolean },
): AdvisorPickerState {
  const current = normalizeAdvisorChoice(advisorModel);
  if (current === ADVISOR_FABLE_VALUE && authoritative && !fableAccess) {
    return { current: null, includeFable: false, unavailable: ADVISOR_FABLE_OPTION.label };
  }
  return {
    current,
    includeFable: fableAccess || current === ADVISOR_FABLE_VALUE,
    unavailable: null,
  };
}

/** Short label suitable for a compact pill / badge (e.g. "opus", "sonnet"). */
export function shortAdvisorLabel(value: AdvisorChoice): string | null {
  if (value === ADVISOR_OPUS_55_VALUE) return "opus 5.5";
  if (value === ADVISOR_OPUS_VALUE) return "opus 4.8";
  if (value === ADVISOR_SONNET_VALUE) return "sonnet";
  if (value === ADVISOR_FABLE_VALUE) return "fable";
  return null;
}

/**
 * Sentinel that use-session.ts writes into the `advisorModel` state when
 * the SDK reports the advisor tool is registered but we don't yet know
 * the actual model id (the init message doesn't carry it). Treated as a
 * "yes, on, but unspecified" signal by the badge — never sent over the
 * wire to the POST endpoint (the picker only emits real model ids).
 */
export const ADVISOR_ACTIVE_SENTINEL = "(active)";

/**
 * Short, human-readable badge text for *any* advisor model value — the
 * known options get the curated label ("opus 5.5" / "sonnet"); the
 * `ADVISOR_ACTIVE_SENTINEL` collapses to "on" (we know it's enabled but
 * not which model); a string we don't recognize (a model alias like
 * `"opus"` itself, an older full id like `"claude-opus-4-7"`, or a
 * hand-edited custom value) gets a best-effort short form: strip the
 * `claude-` prefix, drop a trailing 8-digit date stamp, and truncate to
 * something pill-sized.
 *
 * This is what the SessionCard's badge renders. It is intentionally
 * stricter than `shortAdvisorLabel` (which returns `null` for unknown
 * values) — the user has the advisor on and deserves to see it, even if
 * the exact id wasn't one of the product-blessed options. Returns
 * `null` only when the value is empty / null / not a string.
 */
export function badgeAdvisorLabel(raw: unknown): string | null {
  if (typeof raw !== "string" || raw.length === 0) return null;
  if (raw === ADVISOR_ACTIVE_SENTINEL) return "on";
  if (raw === ADVISOR_OPUS_55_VALUE) return "opus 5.5";
  if (raw === ADVISOR_OPUS_VALUE) return "opus 4.8";
  if (raw === ADVISOR_SONNET_VALUE) return "sonnet";
  if (raw === ADVISOR_FABLE_VALUE) return "fable";
  // Best-effort compact form for any other string: matches the
  // `shortModel()` helper in SessionCard.tsx so the advisor pill reads
  // the same way as the main model row above it.
  const short = raw.replace(/^claude-/, "").replace(/-\d{8}$/, "");
  // Keep the badge from blowing up if someone sets a 60-char custom id.
  return short.length > 16 ? `${short.slice(0, 14)}…` : short;
}

/** Result of parsing a typed `/advisor [arg]` command. */
export type AdvisorCommandResult =
  | { action: "open-picker" }
  | { action: "set"; choice: AdvisorChoice }
  | { action: "invalid"; raw: string };

/**
 * Parses the text form of `/advisor` — CC 2.1.260 parity for
 * `/advisor`, `/advisor <model>`, and `/advisor off`, for callers (like
 * headless/Desktop/Remote Control sessions, or Claudius's own chat
 * composer) that type the command instead of clicking the picker.
 *
 * Pure and UI-independent so it's unit-testable without mounting
 * `ChatSurface`: the caller is responsible for actually opening the
 * picker / calling `setAdvisorModel` / showing an error, based on the
 * returned action.
 *
 *   - No argument (empty/whitespace) → `{ action: "open-picker" }`,
 *     matching the pre-2.1.260 Claudius behavior of surfacing the full
 *     picker UI when the user just wants to browse.
 *   - `"off"` (case-insensitive) → `{ action: "set", choice: null }`.
 *   - Anything else is resolved through `normalizeAdvisorChoice` (exact
 *     product-blessed id) and, failing that, `advisorFamily` (tolerant
 *     of aliases like `"opus"`/`"sonnet"`/`"fable"` and older full ids)
 *     → `{ action: "set", choice }` on a match, `{ action: "invalid" }`
 *     otherwise.
 */
export function resolveAdvisorCommandArg(rawArg: string): AdvisorCommandResult {
  const raw = rawArg.trim();
  if (!raw) return { action: "open-picker" };
  if (raw.toLowerCase() === "off") return { action: "set", choice: null };
  const choice = normalizeAdvisorChoice(raw) ?? advisorFamily(raw);
  if (!choice) return { action: "invalid", raw };
  return { action: "set", choice };
}

/**
 * Canonical `claude-<family>-<major>[-<minor>]` id for a model string, or
 * null when it isn't recognisable. Tolerates date suffixes
 * (`claude-opus-4-20250514` → `claude-opus-4`), a `[1m]` suffix, and
 * provider wrapping (`us.anthropic.claude-sonnet-5-5-v1:0`). Bare aliases
 * (`"opus"`, `"sonnet"`) return null — resolve them through
 * `supportedModels()` first.
 */
export function canonicalModelId(raw: string | null | undefined): string | null {
  if (typeof raw !== "string" || !raw) return null;
  const m = /claude-(opus|sonnet|haiku|fable|mythos)-(\d+)(?:[-.](\d)(?!\d))?(?!\d)/.exec(raw.toLowerCase());
  if (!m) return null;
  return m[3] ? `claude-${m[1]}-${m[2]}-${m[3]}` : `claude-${m[1]}-${m[2]}`;
}

// CC 2.1.354 — Opus 5.6 / Sonnet 5.6 are listed wherever Opus 5.5 / Sonnet 5.5
// are: a newer model of the same family advises every executor its
// predecessor does. Without them every row's allow-list missed the 5.6 ids,
// so an Opus 5.5 session with an Opus 5.6 advisor was told "The API won't
// accept Opus 5.6 as an advisor". The Fable/Mythos 5.1+ executors (which
// accept only each other) still refuse them. 5.6 *executor* rows are left
// out until the API's pairing table lists them (unknown executor → no flag).
const GEN5_ADVISORS = [
  "claude-mythos-5-2",
  "claude-fable-5-2",
  "claude-mythos-5-1",
  "claude-fable-5-1",
  "claude-mythos-5",
  "claude-fable-5",
  "claude-opus-5-6",
  "claude-opus-5-5",
  "claude-opus-5",
];

/**
 * Executor (main model) → advisors the API accepts. An advisor must be at
 * least as capable as the executor; anything else is a `400` from the
 * advisor tool. Claude Code 2.1.287 started flagging refused pairs up front
 * instead of silently dropping the advisor — notably Sonnet 5.5 refuses the
 * Opus 4.8 and Sonnet 5 advisors, and Sonnet 5.5 can now advise Opus
 * 4.7/4.8. Source: the Claude API advisor-tool pairing table.
 *
 * CC 2.1.293 added Claude Haiku 5.5: as an executor it takes the same
 * advisors as Sonnet 5 plus itself, and it is a valid advisor for Haiku 4.5,
 * Sonnet 4.6, Sonnet 5 and Opus 4.6 executors. Without its rows, a Haiku 5.5
 * advisor was flagged as refused for those executors, and a Haiku 5.5
 * executor's refused pairs (e.g. an Opus 4.6 advisor) went unflagged.
 *
 * CC 2.1.321 added Claude Fable 5.2 (and its twin Mythos 5.2) as the default
 * Fable. The engine catalog gives both `advisor_rank: 10`, above Fable/Mythos
 * 5.1 (9), so they can advise every executor, and as executors they accept
 * only each other. Without these rows a Fable 5.2 session's refused advisors
 * (Opus 5.5, Fable 5.1, …) went unflagged, and a Fable 5.2 advisor was
 * flagged as refused for every executor.
 */
const ADVISOR_PAIRS: Record<string, readonly string[]> = (() => {
  const upTo46 = [...GEN5_ADVISORS, "claude-opus-4-8", "claude-opus-4-7", "claude-opus-4-6", "claude-sonnet-5-6", "claude-sonnet-5-5", "claude-sonnet-5", "claude-haiku-5-5", "claude-sonnet-4-6"];
  const sonnet5 = [...GEN5_ADVISORS, "claude-opus-4-8", "claude-opus-4-7", "claude-sonnet-5-6", "claude-sonnet-5-5", "claude-sonnet-5", "claude-haiku-5-5"];
  const opus47 = [...GEN5_ADVISORS, "claude-opus-4-8", "claude-opus-4-7", "claude-sonnet-5-6", "claude-sonnet-5-5"];
  const gen5 = GEN5_ADVISORS;
  const gen51 = ["claude-mythos-5-2", "claude-fable-5-2", "claude-mythos-5-1", "claude-fable-5-1"];
  const gen52 = ["claude-mythos-5-2", "claude-fable-5-2"];
  return {
    "claude-haiku-4-5": upTo46,
    "claude-sonnet-4-6": upTo46,
    "claude-sonnet-5": sonnet5,
    "claude-haiku-5-5": sonnet5,
    "claude-opus-4-6": [...GEN5_ADVISORS, "claude-opus-4-8", "claude-opus-4-7", "claude-opus-4-6", "claude-sonnet-5-6", "claude-sonnet-5-5", "claude-sonnet-5", "claude-haiku-5-5"],
    "claude-opus-4-7": opus47,
    "claude-opus-4-8": opus47,
    "claude-opus-5-5": gen5,
    "claude-opus-5": gen5,
    "claude-fable-5": gen5,
    "claude-mythos-5": gen5,
    "claude-fable-5-1": gen51,
    "claude-mythos-5-1": gen51,
    "claude-fable-5-2": gen52,
    "claude-mythos-5-2": gen52,
    "claude-sonnet-5-5": [...GEN5_ADVISORS, "claude-sonnet-5-6", "claude-sonnet-5-5"],
  };
})();

/**
 * `true` when the API is known to refuse `advisor` as the advisor for a
 * session running `executor`. Unknown or unresolved models (aliases, custom
 * ids, models newer than this table) return false — only flag what we know.
 */
export function advisorPairingRejected(
  executor: string | null | undefined,
  advisor: string | null | undefined,
): boolean {
  const exec = canonicalModelId(executor);
  const adv = canonicalModelId(advisor);
  if (!exec || !adv) return false;
  const allowed = ADVISOR_PAIRS[exec];
  if (!allowed) return false;
  return !allowed.includes(adv);
}

/** "claude-sonnet-5-5" → "Sonnet 5.5" for warning copy. */
export function prettyModelName(id: string | null | undefined): string {
  const c = canonicalModelId(id);
  if (!c) return id ?? "";
  const [, family, major, minor] = /^claude-([a-z]+)-(\d+)(?:-(\d))?$/.exec(c) ?? [];
  if (!family) return c;
  return `${family[0].toUpperCase()}${family.slice(1)} ${major}${minor ? `.${minor}` : ""}`;
}
