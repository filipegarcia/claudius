/**
 * CC 2.1.335 parity — "Added Tab completion for `/model`, `/effort`, `/mcp`,
 * `/advisor`, `/tui` and `/color` arguments; in these … menus, Enter runs what
 * you typed unless you arrow to a row."
 *
 * Claudius's slash picker closes as soon as the command name is followed by a
 * space (`slashTokenBeforeCaret` stops at whitespace), so the argument of a
 * command had no completion at all. This module is the pure half of the
 * argument menu: which command's argument the caret is in, and which values
 * that argument can take. `PromptInput` renders the menu (`SlashArgPicker`).
 *
 * `/mcp` only navigates in Claudius (its args are ignored) and `/tui` is a
 * terminal-only command, so only the four commands whose argument Claudius
 * actually acts on are covered.
 */

import { findSlashCommand } from "./slash-commands";
import { PROMPT_COLOR_NAMES, PROMPT_COLOR_RESET_WORDS } from "./prompt-colors";
import { advisorOptions, hasFableModel } from "./advisor";
import { findModelEntry, isRepickOfCurrentModel } from "./model-id";
import { capEffortLevels, type EffortTier } from "./effort-flags";

export const SLASH_ARG_COMMANDS = ["model", "effort", "advisor", "color"] as const;
export type SlashArgCommand = (typeof SLASH_ARG_COMMANDS)[number];

export type SlashArgToken = {
  /** Canonical command name (an alias resolves to its command). */
  command: SlashArgCommand;
  /** The argument typed so far (may contain spaces, e.g. `ultracode o`). */
  partial: string;
  /** Offset in the text where the argument starts — a pick replaces `text.slice(start, caret)`. */
  start: number;
};

export type SlashArgOption = {
  /** Text inserted as the argument. */
  value: string;
  /** Row label (defaults to the value). */
  label: string;
  description?: string;
  /** The session's current value for this argument (checked in the menu). */
  current?: boolean;
};

/** Shape of a `GET /api/sessions/:id/model` row this module reads. */
export type SlashArgModel = {
  value: string;
  resolvedModel?: string;
  displayName?: string;
  description?: string;
  supportedEffortLevels?: string[];
  supportsEffort?: boolean;
  supportsAdaptiveThinking?: boolean;
};

export type SlashArgContext = {
  /** The session's model catalog, when loaded. */
  models?: readonly SlashArgModel[] | null;
  /** The session's current model id/alias — picks the effort levels it supports. */
  currentModel?: string | null;
  /** The `maxEffortLevel` cap (CC 2.1.267) — `/effort` hides tiers above it. */
  maxEffortLevel?: string;
  /** The session's effort pick (`auto` included), checked in the `/effort` menu. */
  currentEffort?: string | null;
  /** The session's advisor model id (null = no advisor), checked in `/advisor`. */
  currentAdvisor?: string | null;
  /** The prompt colour name (null = theme default), checked in `/color`. */
  currentColor?: string | null;
};

const HEAD_AND_ARG = /^\/([a-zA-Z0-9][a-zA-Z0-9:_-]*)([ \t]+)([^\n]*)$/;

/**
 * The argument of `/model`, `/effort`, `/advisor` or `/color` under the caret,
 * or null. The whole input must be that one command (command mode, like the
 * leading-slash rule for Enter in the command picker): the caret sits after
 * `/<cmd> ` on the first and only line, with nothing but whitespace after it.
 */
export function slashArgTokenBeforeCaret(text: string, caret: number): SlashArgToken | null {
  if (caret < 0 || caret > text.length) return null;
  if (text.slice(caret).trim() !== "") return null;
  const before = text.slice(0, caret);
  const m = HEAD_AND_ARG.exec(before);
  if (!m) return null;
  const cmd = findSlashCommand(m[1].toLowerCase());
  if (!cmd || !(SLASH_ARG_COMMANDS as readonly string[]).includes(cmd.name)) return null;
  return {
    command: cmd.name as SlashArgCommand,
    partial: m[3],
    start: 1 + m[1].length + m[2].length,
  };
}

/** Effort tiers offered when the current model's levels aren't known. */
export const FALLBACK_EFFORT_LEVELS = ["low", "medium", "high", "xhigh", "max"] as const;

function words(s: string): string[] {
  return s.toLowerCase().split(/[\s\-_./:]+/).filter(Boolean);
}

/**
 * Rank 0 = the value or label IS the query (so Tab on a fully typed `sonnet`
 * keeps `sonnet`, not `sonnet[1m]` listed before it), 1 = the value starts
 * with the query, 2 = the label does, 3 = a word of the value/label does (so
 * `op` finds `claude-opus-5-5` and `son` finds "Sonnet 5"), -1 = no match. An
 * empty query matches everything.
 */
function matchRank(opt: SlashArgOption, q: string): number {
  if (!q) return 0;
  const v = opt.value.toLowerCase();
  const l = opt.label.toLowerCase();
  if (v === q || l === q) return 0;
  if (v.startsWith(q)) return 1;
  if (l.startsWith(q)) return 2;
  if ([...words(v), ...words(l)].some((w) => w.startsWith(q))) return 3;
  return -1;
}

function filterOptions(options: SlashArgOption[], partial: string): SlashArgOption[] {
  const q = partial.trim().toLowerCase();
  const seen = new Set<string>();
  const ranked: Array<{ opt: SlashArgOption; rank: number; i: number }> = [];
  options.forEach((opt, i) => {
    if (seen.has(opt.value)) return;
    seen.add(opt.value);
    const rank = matchRank(opt, q);
    if (rank >= 0) ranked.push({ opt, rank, i });
  });
  ranked.sort((a, b) => a.rank - b.rank || a.i - b.i);
  return ranked.map((r) => r.opt);
}

const EFFORT_TIERS = new Set<string>(FALLBACK_EFFORT_LEVELS);
function isEffortTier(l: string): l is EffortTier {
  return EFFORT_TIERS.has(l);
}

/**
 * The `/effort` rows, gated the way the ModelPicker's effort row is
 * (`components/panels/widgets/ModelPicker.tsx`): nothing for a model that
 * doesn't support effort (or lists no levels), `auto` only when the model can
 * think adaptively, tiers capped by `maxEffortLevel` (`capEffortLevels`), and
 * ultracode only on an xhigh-capable model (the uncapped levels — ultracode
 * is a toggle, not a tier). While the catalog hasn't loaded or doesn't list
 * the current model, the standard tiers stand in (still capped).
 */
function effortOptions(ctx: SlashArgContext): SlashArgOption[] {
  const entry = ctx.models ? findModelEntry(ctx.models, ctx.currentModel) : null;
  let levels: EffortTier[];
  let auto = true;
  if (entry) {
    levels = (entry.supportedEffortLevels ?? []).filter(isEffortTier);
    if (!entry.supportsEffort || levels.length === 0) return [];
    auto = entry.supportsAdaptiveThinking !== false;
  } else {
    levels = [...FALLBACK_EFFORT_LEVELS];
  }
  const ultracode = levels.includes("xhigh");
  const rows: SlashArgOption[] = capEffortLevels(levels, ctx.maxEffortLevel).map((l) => ({ value: l, label: l }));
  if (auto) rows.push({ value: "auto", label: "auto", description: "Let the model pick (clears the override)" });
  if (ultracode) {
    rows.push(
      { value: "ultracode on", label: "ultracode on", description: "Turn ultracode on" },
      { value: "ultracode off", label: "ultracode off", description: "Turn ultracode off" },
    );
  }
  const current = ctx.currentEffort;
  return current ? rows.map((r) => (r.value === current ? { ...r, current: true } : r)) : rows;
}

function advisorArgOptions(ctx: SlashArgContext): SlashArgOption[] {
  // The same product-blessed rows the advisor picker shows (Fable only when
  // the catalog advertises it); each value is an id `resolveAdvisorCommandArg`
  // accepts. "No advisor" is the `off` row.
  const rows: SlashArgOption[] = [];
  for (const o of advisorOptions(hasFableModel(ctx.models ?? null))) {
    if (o.value === null) continue;
    rows.push({ value: o.value, label: o.label, description: o.recommended ? "Recommended" : undefined });
  }
  rows.push({ value: "off", label: "off", description: "No advisor" });
  if (ctx.currentAdvisor === undefined) return rows;
  const current = ctx.currentAdvisor ?? "off";
  return rows.map((r) => (r.value === current ? { ...r, current: true } : r));
}

/**
 * The palette plus ONE reset row: the five reset words all do the same thing,
 * so the row reads `default` — or, once the query prefixes another reset word
 * (`re`, `of`, `cl`, `n`), that word, so the typed word still completes.
 */
function colorOptions(ctx: SlashArgContext, partial: string): SlashArgOption[] {
  const q = partial.trim().toLowerCase();
  const reset = (q && PROMPT_COLOR_RESET_WORDS.find((w) => w.startsWith(q))) || "default";
  const rows: SlashArgOption[] = [
    ...PROMPT_COLOR_NAMES.map((c) => ({ value: c, label: c })),
    { value: reset, label: reset, description: "Reset to the theme default" },
  ];
  if (ctx.currentColor === undefined) return rows;
  const current = ctx.currentColor ?? reset;
  return rows.map((r) => (r.value === current ? { ...r, current: true } : r));
}

function modelOptions(ctx: SlashArgContext): SlashArgOption[] {
  // The row the current model resolves to — by identity, so a `[1m]`-tagged
  // current model checks one row (same rule as the ModelPicker).
  const active = findModelEntry(ctx.models ?? null, ctx.currentModel);
  return (ctx.models ?? [])
    .filter((m) => typeof m.value === "string" && m.value)
    .map((m) => ({
      // CC 2.1.354 — "Fixed /model replacing a saved alias such as `opus[1m]`
      // … when you pressed Enter on its row". An `opus[1m]` session checks
      // the `opus` row; Enter on it re-submits the saved spelling instead of
      // overwriting it with the plain alias (same rule as the ModelPicker).
      value:
        m === active && ctx.currentModel && isRepickOfCurrentModel(m.value, ctx.currentModel)
          ? ctx.currentModel
          : m.value,
      label: m.displayName || m.value,
      description: m.description || undefined,
      ...(m === active ? { current: true } : {}),
    }));
}

/**
 * The values `command`'s argument can take, filtered by the typed `partial`
 * (prefix of the value, the label, or one of their words). Pure.
 */
export function slashArgOptions(
  command: SlashArgCommand,
  partial: string,
  ctx: SlashArgContext = {},
): SlashArgOption[] {
  switch (command) {
    case "color":
      return filterOptions(colorOptions(ctx, partial), partial);
    case "effort":
      return filterOptions(effortOptions(ctx), partial);
    case "advisor":
      return filterOptions(advisorArgOptions(ctx), partial);
    case "model":
      return filterOptions(modelOptions(ctx), partial);
  }
}

/** Whether this command's options come from the session's model catalog. */
export function slashArgNeedsModels(command: SlashArgCommand): boolean {
  return command === "model" || command === "effort" || command === "advisor";
}

/** The composer text after picking `value` for the argument token. */
export function applySlashArg(text: string, token: SlashArgToken, value: string): string {
  return text.slice(0, token.start) + value;
}
