import { describe, expect, test } from "vitest";
import { installedPluginRefs } from "@/lib/shared/plugin-install-state";

// CC 2.1.349 parity — a plugin merely enabled in a project's settings is not
// installed any more; the Plugins page must still offer Install for it.
const scope = (enabledPlugins: Record<string, unknown>) => ({ enabledPlugins });

describe("installedPluginRefs with a live loaded list", () => {
  test("a plugin only enabled in settings, or only org-required, is not installed", () => {
    const refs = installedPluginRefs({
      live: true,
      loaded: [],
      scopes: [scope({ "foo@mkt": true })],
      managedPlugins: { "req@mkt": true },
    });
    expect(refs.has("foo@mkt")).toBe(false);
    expect(refs.has("req@mkt")).toBe(false);
  });

  test("a plugin the engine loaded is installed (source wins over name)", () => {
    const refs = installedPluginRefs({
      live: true,
      loaded: [{ name: "foo", source: "foo@mkt" }, { name: "bare-local" }],
      scopes: [],
    });
    expect([...refs]).toEqual(["foo@mkt"]);
  });

  test("present-but-off plugins count as installed: false, version list, org-disabled, load error", () => {
    const refs = installedPluginRefs({
      live: true,
      loaded: [],
      scopes: [scope({ "off@mkt": false }), scope({ "ver@mkt": ["1.0.0"] })],
      managedPlugins: { "orgoff@mkt": false },
      pluginErrors: [{ plugin: "broken@mkt" }],
    });
    expect([...refs].sort()).toEqual(["broken@mkt", "off@mkt", "orgoff@mkt", "ver@mkt"]);
  });
});

describe("installedPluginRefs without a live list", () => {
  test("keeps the settings-based reading so installed plugins don't all offer Install", () => {
    const refs = installedPluginRefs({
      live: false,
      loaded: [],
      scopes: [scope({ "foo@mkt": true, "off@mkt": false })],
      managedPlugins: { "req@mkt": true },
    });
    expect([...refs].sort()).toEqual(["foo@mkt", "off@mkt", "req@mkt"]);
  });
});
