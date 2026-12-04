/**
 * CC 2.1.337 parity — "Fixed clicking a file path in a reply showing 'File
 * could not be read' after Claude had changed folder".
 *
 * Claudius resolved every relative path in the transcript against the
 * workspace root, even after Claude `cd`-ed into a subfolder (the engine's
 * `CwdChanged` hook → `session.agentCwd`). `index.ts` then opened the root's
 * `index.ts`, or the Files view's "path not found". Relative paths now
 * resolve against Claude's current folder and stay linked only when the
 * result is inside the workspace.
 */
import { describe, expect, test } from "vitest";

import { linkHrefWorkspaceTarget, toWorkspaceRelative } from "@/lib/client/file-paths";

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
