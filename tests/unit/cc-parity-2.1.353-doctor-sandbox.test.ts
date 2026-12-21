import { describe, expect, test } from "vitest";
import {
  managedSandboxOffCheck,
  sandboxDoctorChecks,
  windowsSandboxPathsCheck,
  windowsStyleSandboxPaths,
} from "@/lib/server/doctor-sandbox";

/**
 * CC 2.1.353 — "Added `claude doctor` warnings on macOS and Linux for
 * Windows-style sandbox paths in your own settings, and for a managed
 * `sandbox.enabled: false` that turns off your own sandbox setting".
 */
describe("windowsStyleSandboxPaths", () => {
  test("finds drive-letter and UNC paths in every filesystem list", () => {
    const settings = {
      sandbox: {
        filesystem: {
          allowWrite: ["C:\\Users\\me\\proj", "/tmp/ok"],
          denyRead: ["D:/secrets"],
          allow: ["~/fine", { path: "\\\\server\\share" }, { path: ["E:\\a", "/b"] }],
          deny: [{ path: "/etc", access: "write" }],
        },
      },
    };
    expect(windowsStyleSandboxPaths(settings)).toEqual([
      "C:\\Users\\me\\proj",
      "D:/secrets",
      "\\\\server\\share",
      "E:\\a",
    ]);
  });

  test("ignores POSIX paths, missing blocks and junk", () => {
    expect(windowsStyleSandboxPaths({ sandbox: { filesystem: { allowWrite: ["/a", "~/b", "./c"] } } })).toEqual([]);
    expect(windowsStyleSandboxPaths({})).toEqual([]);
    expect(windowsStyleSandboxPaths({ sandbox: false })).toEqual([]);
    expect(windowsStyleSandboxPaths({ sandbox: { filesystem: { allow: [null, 3, { path: 4 }] } } })).toEqual([]);
  });
});

describe("windowsSandboxPathsCheck", () => {
  test("names each path and its file", () => {
    const check = windowsSandboxPathsCheck([
      { file: "/Users/me/.claude/settings.json", settings: { sandbox: { filesystem: { allowWrite: ["C:\\work"] } } } },
      { file: "/repo/.claude/settings.json", settings: {} },
    ]);
    expect(check).toMatchObject({ id: "sandbox-windows-paths", status: "warn" });
    expect(check!.detail).toBe(
      "Sandbox paths written for Windows name no folder on this computer: C:\\work (in /Users/me/.claude/settings.json). " +
        "Write them as paths on this computer, such as ~/project or /Users/you/project.",
    );
  });

  test("null when nothing matches", () => {
    expect(windowsSandboxPathsCheck([{ file: "/x", settings: {} }])).toBeNull();
  });
});

describe("managedSandboxOffCheck", () => {
  const files = [
    { file: "/Users/me/.claude/settings.json", settings: { sandbox: { enabled: true } } },
    { file: "/repo/.claude/settings.local.json", settings: { sandbox: { enabled: false } } },
  ];

  test("warns when managed false overrides your own true", () => {
    const check = managedSandboxOffCheck(false, files);
    expect(check).toMatchObject({ id: "sandbox-managed-off", label: "Sandbox", status: "warn" });
    expect(check!.detail).toMatch(
      /^Managed settings turn the sandbox off, so sandbox\.enabled: true in \/Users\/me\/\.claude\/settings\.json has no effect\./,
    );
    expect(check!.detail).toContain("Removing sandbox.enabled from your own settings stops this warning.");
  });

  test("a workspace's own sandbox setting counts too", () => {
    const only = managedSandboxOffCheck(false, [files[1]], ["claudius"]);
    expect(only!.detail).toBe(
      'Managed settings turn the sandbox off, so the sandbox setting of workspace "claudius" has no effect. ' +
        "Your admin can remove sandbox.enabled from managed settings, which leaves the choice to each person. " +
        "Turning the sandbox off in workspace settings stops this warning.",
    );
    const both = managedSandboxOffCheck(false, files, ["a", "b"]);
    expect(both!.detail).toContain(
      'sandbox.enabled: true in /Users/me/.claude/settings.json and the sandbox setting of workspaces "a", "b" have no effect.',
    );
    expect(both!.detail).toContain(
      "Removing sandbox.enabled from your own settings and turning the sandbox off in workspace settings stops this warning.",
    );
    expect(managedSandboxOffCheck(undefined, [], ["claudius"])).toBeNull();
  });

  test("silent unless managed is exactly false and some own file says true", () => {
    expect(managedSandboxOffCheck(undefined, files)).toBeNull();
    expect(managedSandboxOffCheck(true, files)).toBeNull();
    // An invalid managed value isn't "off" (CC 2.1.353 fixed `sandbox: false` misreads).
    expect(managedSandboxOffCheck("false", files)).toBeNull();
    expect(managedSandboxOffCheck(false, [files[1]])).toBeNull();
  });
});

test("sandboxDoctorChecks is skipped on Windows", async () => {
  await expect(sandboxDoctorChecks("win32")).resolves.toEqual([]);
});
