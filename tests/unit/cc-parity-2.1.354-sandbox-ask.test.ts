import { describe, expect, test } from "vitest";
import { windowsSandboxPathsCheck, windowsStyleSandboxPaths } from "@/lib/server/doctor-sandbox";

/**
 * CC 2.1.354 — "Added sandbox.filesystem.ask". The 2.1.353 Windows-path
 * doctor warning walked only the `allow` / `deny` rule lists, so a
 * Windows-style path in the new `ask` list went unflagged.
 */
describe("sandbox.filesystem.ask in the Windows-path check", () => {
  test("finds drive-letter and UNC paths in ask entries (string and {path} forms)", () => {
    const settings = {
      sandbox: {
        filesystem: {
          ask: ["C:\\Users\\me\\proj", "/tmp/fine", { path: "D:/data" }, { path: ["\\\\server\\share", "~/ok"] }],
        },
      },
    };
    expect(windowsStyleSandboxPaths(settings)).toEqual(["C:\\Users\\me\\proj", "D:/data", "\\\\server\\share"]);
  });

  test("ask is walked between allow and deny", () => {
    const settings = {
      sandbox: { filesystem: { deny: ["Z:/deny"], ask: ["Y:/ask"], allow: ["X:/allow"] } },
    };
    expect(windowsStyleSandboxPaths(settings)).toEqual(["X:/allow", "Y:/ask", "Z:/deny"]);
  });

  test("an ask-only Windows path produces the doctor row", () => {
    const check = windowsSandboxPathsCheck([
      { file: "/Users/me/.claude/settings.json", settings: { sandbox: { filesystem: { ask: ["E:\\x"] } } } },
    ]);
    expect(check?.id).toBe("sandbox-windows-paths");
    expect(check?.detail).toContain("E:\\x (in /Users/me/.claude/settings.json)");
  });

  test("POSIX ask paths and junk entries are ignored", () => {
    expect(windowsStyleSandboxPaths({ sandbox: { filesystem: { ask: ["/a", "~/b", null, 3, { path: 4 }] } } })).toEqual(
      [],
    );
  });
});
