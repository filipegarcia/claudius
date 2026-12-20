import { describe, expect, test } from "vitest";
import {
  managedPluginDecisions,
  ORG_DISABLED_LABEL,
  ORG_REQUIRED_LABEL,
  orgDecisionToggleError,
  pluginRowState,
} from "@/lib/shared/managed-plugins";

/**
 * CC 2.1.335 — "Fixed `claude plugin list` and VS Code's Manage plugins
 * showing the wrong on or off state for a plugin that managed settings
 * decide". The plugins page now reads managed `enabledPlugins` (via
 * `resolveSettings().sources`, low → high precedence) and locks the row.
 */

describe("managedPluginDecisions", () => {
  test("only managed sources count; user/project/local/flag are ignored", () => {
    expect(
      managedPluginDecisions([
        { source: "userSettings", settings: { enabledPlugins: { "a@m": true } } },
        { source: "projectSettings", settings: { enabledPlugins: { "b@m": false } } },
        { source: "localSettings", settings: { enabledPlugins: { "c@m": true } } },
        { source: "flag", settings: { enabledPlugins: { "d@m": true } } },
        { source: "managed", settings: { enabledPlugins: { "e@m": true, "f@m": false } } },
      ]),
    ).toEqual({ "e@m": true, "f@m": false });
  });

  test("a higher managed source wins over a lower one", () => {
    expect(
      managedPluginDecisions([
        { source: "managed", settings: { enabledPlugins: { "a@m": true, "b@m": true } } },
        { source: "managed", settings: { enabledPlugins: { "a@m": false } } },
      ]),
    ).toEqual({ "a@m": false, "b@m": true });
  });

  test("version lists and objects are not a clean decision", () => {
    expect(
      managedPluginDecisions([
        { source: "managed", settings: { enabledPlugins: { "a@m": ["1.0.0"], "b@m": {}, "c@m": true } } },
      ]),
    ).toEqual({ "c@m": true });
  });

  test("a higher managed non-boolean entry shadows a lower managed boolean", () => {
    expect(
      managedPluginDecisions([
        { source: "managed", settings: { enabledPlugins: { "a@m": true, "b@m": false } } },
        { source: "managed", settings: { enabledPlugins: { "a@m": ["1.0.0"] } } },
      ]),
    ).toEqual({ "b@m": false });
  });

  test("missing / malformed input yields no decisions", () => {
    expect(managedPluginDecisions(undefined)).toEqual({});
    expect(managedPluginDecisions([])).toEqual({});
    expect(managedPluginDecisions([{ source: "managed" }])).toEqual({});
    expect(managedPluginDecisions([{ source: "managed", settings: { enabledPlugins: ["x"] } }])).toEqual({});
    expect(managedPluginDecisions([{ source: "managed", settings: { enabledPlugins: null } }])).toEqual({});
  });
});

describe("pluginRowState", () => {
  test("no org decision: the file-scope state, unchanged", () => {
    expect(pluginRowState({ enabledInScope: true, enabledIn: ["user"], orgDecision: undefined })).toEqual({
      checked: true,
      toggleDisabled: false,
      enabledBadges: ["user"],
      allowVersionNote: true,
      effectiveOn: true,
      orgBadge: null,
    });
    const off = pluginRowState({ enabledInScope: false, enabledIn: [], orgDecision: undefined });
    expect(off.checked).toBe(false);
    expect(off.effectiveOn).toBe(false);
  });

  test("org requires it: on and locked, even when the scope says off", () => {
    const s = pluginRowState({ enabledInScope: false, enabledIn: [], orgDecision: true });
    expect(s.checked).toBe(true);
    expect(s.toggleDisabled).toBe(true);
    expect(s.effectiveOn).toBe(true);
    expect(s.allowVersionNote).toBe(false);
    expect(s.orgBadge?.label).toBe(ORG_REQUIRED_LABEL);
    expect(s.orgBadge?.decision).toBe(true);
  });

  test("org disables it: off and locked, the scope's green pills hidden", () => {
    const s = pluginRowState({ enabledInScope: true, enabledIn: ["user", "project"], orgDecision: false });
    expect(s.checked).toBe(false);
    expect(s.toggleDisabled).toBe(true);
    expect(s.enabledBadges).toEqual([]);
    expect(s.effectiveOn).toBe(false);
    expect(s.allowVersionNote).toBe(false);
    expect(s.orgBadge?.label).toBe(ORG_DISABLED_LABEL);
    expect(s.orgBadge?.title).toMatch(/managed settings disable/);
  });

  test("the 409 message names the plugin and the direction", () => {
    expect(orgDecisionToggleError("p@m", true)).toMatch(/^p@m is required by your organization's managed settings/);
    expect(orgDecisionToggleError("p@m", false)).toMatch(/^p@m is disabled by your organization's managed settings/);
  });
});
