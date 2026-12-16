import { describe, expect, test } from "vitest";
import { installedPluginRefs, isEnabledButNotLoaded } from "@/lib/shared/plugin-install-state";

// CC 2.1.349 parity — a plugin merely enabled in a project's settings is not
// installed any more; the Plugins page must still offer Install for it.
describe("installedPluginRefs", () => {
  test("a plugin only enabled in settings is not installed", () => {
    const refs = installedPluginRefs([], [{ enabledPlugins: { "foo@mkt": true } }]);
    expect(refs.has("foo@mkt")).toBe(false);
  });

  test("a plugin the engine loaded is installed (source wins over name)", () => {
    const refs = installedPluginRefs(
      [{ name: "foo", source: "foo@mkt" }, { name: "bare-local" }],
      [],
    );
    expect([...refs]).toEqual(["foo@mkt"]);
  });

  test("an explicitly disabled plugin counts as installed (not loaded, but present)", () => {
    const refs = installedPluginRefs([], [
      { enabledPlugins: { "off@mkt": false } },
      { enabledPlugins: { "ver@mkt": ["1.0.0"] } },
    ]);
    expect(refs.has("off@mkt")).toBe(true);
    // A version list leaves the plugin off but says nothing about install state.
    expect(refs.has("ver@mkt")).toBe(false);
  });
});

describe("isEnabledButNotLoaded", () => {
  test("flags an enabled row the live session didn't load", () => {
    expect(isEnabledButNotLoaded({ hasLiveList: true, loaded: false, enabledInAnyScope: 1 })).toBe(true);
  });
  test("never flags without a live list, when loaded, or when not enabled", () => {
    expect(isEnabledButNotLoaded({ hasLiveList: false, loaded: false, enabledInAnyScope: 1 })).toBe(false);
    expect(isEnabledButNotLoaded({ hasLiveList: true, loaded: true, enabledInAnyScope: 1 })).toBe(false);
    expect(isEnabledButNotLoaded({ hasLiveList: true, loaded: false, enabledInAnyScope: 0 })).toBe(false);
  });
});
