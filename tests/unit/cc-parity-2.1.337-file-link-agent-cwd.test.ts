/**
 * CC 2.1.337 parity — "Fixed clicking a file path in a reply showing 'File
 * could not be read' after Claude had changed folder".
 *
 * Claudius resolved every relative path in the transcript against the
 * workspace root, even after Claude `cd`-ed into a subfolder (the engine's
 * `CwdChanged` hook). `index.ts` then opened the root's `index.ts`, or the
 * Files view's "path not found". Relative paths now resolve against the
 * folder Claude was in when each message arrived, and stay linked only when
 * the result is inside the workspace.
 */
import { describe, expect, test } from "vitest";

import { linkHrefWorkspaceTarget, toWorkspaceRelative } from "@/lib/client/file-paths";
import { addCwdMarker, linkCwdByMessage } from "@/lib/client/link-cwd";

const ROOT = "/repo";

describe("toWorkspaceRelative with Claude's current folder", () => {
  test("a relative path resolves against the subfolder Claude moved into", () => {
    expect(toWorkspaceRelative("index.ts", ROOT, "/repo/packages/web")).toBe("packages/web/index.ts");
    expect(toWorkspaceRelative("./src/app.tsx", ROOT, "/repo/packages/web")).toBe("packages/web/src/app.tsx");
  });

  test("`..` climbs within the workspace, but not out of it", () => {
    expect(toWorkspaceRelative("../shared/x.ts", ROOT, "/repo/packages/web")).toBe("packages/shared/x.ts");
    expect(toWorkspaceRelative("../../README.md", ROOT, "/repo/packages/web")).toBe("README.md");
    expect(toWorkspaceRelative("../../../etc/passwd", ROOT, "/repo/packages/web")).toBeNull();
  });

  test("absolute paths are unaffected by the current folder", () => {
    expect(toWorkspaceRelative("/repo/lib/a.ts", ROOT, "/repo/packages/web")).toBe("lib/a.ts");
    expect(toWorkspaceRelative("/elsewhere/a.ts", ROOT, "/repo/packages/web")).toBeNull();
  });

  test("a current folder outside the workspace leaves relative paths unlinked", () => {
    // e.g. a fork worktree under ~/.claude — the Files view can't open it, and
    // the root's same-named file would be the wrong one.
    expect(toWorkspaceRelative("index.ts", ROOT, "/home/me/.claude/fork-worktrees/x")).toBeNull();
  });

  test("no current folder, or the root itself, keeps the old behaviour", () => {
    expect(toWorkspaceRelative("src/a.ts", ROOT)).toBe("src/a.ts");
    expect(toWorkspaceRelative("src/a.ts", ROOT, null)).toBe("src/a.ts");
    expect(toWorkspaceRelative("src/a.ts", ROOT, "/repo")).toBe("src/a.ts");
    expect(toWorkspaceRelative("src/a.ts", ROOT, "/repo/")).toBe("src/a.ts");
    expect(toWorkspaceRelative("../x.ts", ROOT, "/repo")).toBeNull();
  });

  test("Windows drive roots compare case-insensitively", () => {
    expect(toWorkspaceRelative("a.ts", "C:/Repo", "c:/repo/pkg")).toBe("pkg/a.ts");
    expect(toWorkspaceRelative("a.ts", "C:/Repo", "c:/repo")).toBe("a.ts");
  });
});

describe("linkHrefWorkspaceTarget with Claude's current folder", () => {
  test("a markdown link keeps its line and resolves against the subfolder", () => {
    expect(linkHrefWorkspaceTarget("src/main.ts:42", ROOT, "/repo/packages/web")).toEqual({
      path: "packages/web/src/main.ts",
      line: 42,
    });
  });
});

describe("each message keeps the folder it was written in", () => {
  // Fixed in review: one live folder for the whole transcript re-pointed
  // every earlier reply's links after each `cd`.
  test("messages before a cd keep the root; messages after it get the new folder", () => {
    const map = linkCwdByMessage(["u1", "a1", "u2", "a2", "a3"], [{ afterUuid: "a1", cwd: "/repo/pkg" }]);
    expect(map.get("u1")).toBeNull();
    expect(map.get("a1")).toBeNull();
    expect(map.get("u2")).toBe("/repo/pkg");
    expect(map.get("a3")).toBe("/repo/pkg");
  });

  test("a later cd back to the root only affects what follows it", () => {
    const map = linkCwdByMessage(
      ["a1", "a2", "a3"],
      [
        { afterUuid: "a1", cwd: "/repo/pkg" },
        { afterUuid: "a2", cwd: "/repo" },
      ],
    );
    expect(map.get("a1")).toBeNull();
    expect(map.get("a2")).toBe("/repo/pkg");
    expect(map.get("a3")).toBe("/repo");
  });

  test("a cd anchored before the loaded window applies from its start", () => {
    const map = linkCwdByMessage(["a5", "a6"], [{ afterUuid: "a1", cwd: "/repo/pkg" }]);
    expect(map.get("a5")).toBe("/repo/pkg");
  });

  test("no markers → nothing overridden", () => {
    expect(linkCwdByMessage(["a1"], []).size).toBe(0);
  });

  test("addCwdMarker skips a replayed duplicate", () => {
    const one = addCwdMarker([], { afterUuid: "a1", cwd: "/repo/pkg" });
    expect(addCwdMarker(one, { afterUuid: "a1", cwd: "/repo/pkg" })).toBe(one);
    expect(addCwdMarker(one, { afterUuid: "a2", cwd: "/repo" })).toHaveLength(2);
  });
});
