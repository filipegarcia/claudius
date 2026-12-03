/**
 * CC 2.1.335 parity — "Fixed `claude plugin list` and VS Code's Manage plugins
 * showing the wrong on or off state for a plugin that managed settings decide"
 * + "Added `requiredByOrganization` to `claude plugin list --json`".
 *
 * Claudius's plugins page read `enabledPlugins` from the user / project /
 * local files only. Managed (policy) settings sit above all three and merge
 * `enabledPlugins` key by key, so an org's `true` / `false` for a plugin wins
 * whatever those files say — yet the page showed the file's state and let the
 * user flip a toggle that changed nothing.
 *
 * Pure helpers (no SDK import): the server feeds `resolveSettings().sources`
 * into `managedPluginDecisions`; the page uses `pluginRowState` to derive what
 * a row shows.
 */

import type { PluginSettingsScope } from "./enabled-plugin-value";

/** plugin id → `true` (required by the org) / `false` (disabled by the org). */
export type ManagedPluginDecisions = Record<string, boolean>;

type ResolvedSource = { source?: string; settings?: unknown };

/**
 * The org's decision for each plugin, from `resolveSettings().sources`
 * (low → high precedence). Only `source === "managed"` counts — `flag`
 * (`--settings`) is not organization policy. The highest managed source that
 * sets a key wins — even with a non-boolean value, which shadows lower
 * managed sources. Only exact booleans become a decision: a version list or
 * object entry is not a clean on/off, so it is left to the normal display.
 */
export function managedPluginDecisions(sources: readonly ResolvedSource[] | undefined): ManagedPluginDecisions {
  const out: ManagedPluginDecisions = {};
  if (!Array.isArray(sources)) return out;
  const seen = new Set<string>();
  for (let i = sources.length - 1; i >= 0; i--) {
    const src = sources[i];
    if (src?.source !== "managed") continue;
    const ep = (src.settings as { enabledPlugins?: unknown } | undefined)?.enabledPlugins;
    if (!ep || typeof ep !== "object" || Array.isArray(ep)) continue;
    for (const [id, value] of Object.entries(ep as Record<string, unknown>)) {
      if (seen.has(id)) continue;
      seen.add(id);
      if (value === true || value === false) out[id] = value;
    }
  }
  return out;
}

export const ORG_REQUIRED_LABEL = "Required by organization";
export const ORG_DISABLED_LABEL = "Disabled by organization";

/** Tooltip on the disabled "enabled here" toggle. */
export function orgDecisionTooltip(decision: boolean): string {
  return decision
    ? "Your organization's managed settings require this plugin, so it stays on whatever this scope says."
    : "Your organization's managed settings disable this plugin, so it stays off whatever this scope says.";
}

/** The 409 the toggle route returns for an org-decided plugin. */
export function orgDecisionToggleError(pluginId: string, decision: boolean): string {
  return decision
    ? `${pluginId} is required by your organization's managed settings, so it can't be turned off here. The settings file was not changed.`
    : `${pluginId} is disabled by your organization's managed settings, so it can't be turned on here. The settings file was not changed.`;
}

export type PluginRowState = {
  /** The "enabled here" checkbox. */
  checked: boolean;
  /** True when the org decides — the toggle would do nothing. */
  toggleDisabled: boolean;
  /** Scope pills to draw (green). Hidden when the org turns the plugin off. */
  enabledBadges: PluginSettingsScope[];
  /** Whether the version-list note may show (never when the org decides). */
  allowVersionNote: boolean;
  /** Whether the plugin is effectively on (for "configured but not installed"). */
  effectiveOn: boolean;
  orgBadge: { decision: boolean; label: string; title: string } | null;
};

/** What a plugin row shows, given the file-scope state and the org's decision. */
export function pluginRowState(input: {
  enabledInScope: boolean;
  enabledIn: readonly PluginSettingsScope[];
  orgDecision: boolean | undefined;
}): PluginRowState {
  const { enabledInScope, enabledIn, orgDecision } = input;
  if (orgDecision === undefined) {
    return {
      checked: enabledInScope,
      toggleDisabled: false,
      enabledBadges: [...enabledIn],
      allowVersionNote: true,
      effectiveOn: enabledIn.length > 0,
      orgBadge: null,
    };
  }
  return {
    checked: orgDecision,
    toggleDisabled: true,
    enabledBadges: orgDecision ? [...enabledIn] : [],
    allowVersionNote: false,
    effectiveOn: orgDecision,
    orgBadge: {
      decision: orgDecision,
      label: orgDecision ? ORG_REQUIRED_LABEL : ORG_DISABLED_LABEL,
      title: orgDecisionTooltip(orgDecision),
    },
  };
}
