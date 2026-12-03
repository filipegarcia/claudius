import { describe, expect, test } from "vitest";
import { settingOverriddenBy } from "@/lib/shared/setting-override";

/**
 * CC 2.1.335 — `disableWindowsBashCommandSplit` is "Only honored from managed
 * settings; ignored in user, project, local and --settings sources"
 * (sdk.d.ts). Like `forceLoginGatewayUrl`, no settings file overrides another
 * for it, so /settings must not say "overridden by Project/Local".
 */

const PATHS = {
  user: "/home/u/.claude/settings.json",
  project: "/repo/.claude/settings.json",
  local: "/repo/.claude/settings.local.json",
};

function scopes(user: object, project: object, local: object) {
  return [
    { scope: "user" as const, path: PATHS.user, settings: user },
    { scope: "project" as const, path: PATHS.project, settings: project },
    { scope: "local" as const, path: PATHS.local, settings: local },
  ];
}

describe("managed-only setting keys", () => {
  test.each(["forceLoginGatewayUrl", "disableWindowsBashCommandSplit"])(
    "%s is never reported as overridden by a settings file",
    (key) => {
      const value = key === "forceLoginGatewayUrl" ? "https://gw.example.com" : true;
      expect(settingOverriddenBy(key, "user", scopes({}, { [key]: value }, {}))).toBeNull();
      expect(settingOverriddenBy(key, "user", scopes({}, {}, { [key]: value }))).toBeNull();
      expect(settingOverriddenBy(key, "project", scopes({}, {}, { [key]: value }))).toBeNull();
    },
  );

  test("an ordinary sibling key in the same section still reports its override", () => {
    expect(settingOverriddenBy("defaultShell", "user", scopes({}, { defaultShell: "powershell" }, {}))).toEqual({
      scope: "project",
      path: PATHS.project,
    });
  });
});
