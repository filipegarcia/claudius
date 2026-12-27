import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, test } from "vitest";

import {
  appendMemoryIndex,
  autoMemoryDir,
  countMemoryIndexLines,
  MEMORY_INDEX_MAX_LINES,
  MEMORY_INDEX_READ_LIMIT_BYTES,
  memoryIndexLimitReason,
  memoryIndexLoadStatus,
} from "@/lib/server/auto-memory";
import { isAutoMemoryEnabledFor } from "@/lib/server/auto-memory-enabled";
import { configFileChecks, listConfigFileProblems, memoryIndexProblem } from "@/lib/server/config-file-problems";
import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.354 — "Added a start-up warning and a /status line when auto
 * memory's MEMORY.md is over its 200-line or 25KB load limit".
 */

function indexLines(n: number): string {
  return Array.from({ length: n }, (_, i) => `- [m${i}](m${i}.md) — note ${i}`).join("\n") + "\n";
}

describe("MEMORY.md load status (CC 2.1.354)", () => {
  let tmp: TmpHome;
  let project: string;

  beforeEach(() => {
    tmp = makeTempHome();
    project = mkdtempSync(join(tmpdir(), "claudius-354-mem-project-"));
  });

  afterEach(() => {
    tmp.restore();
    rmSync(project, { recursive: true, force: true });
  });

  const writeIndex = (text: string | Buffer) => {
    const dir = autoMemoryDir(project);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "MEMORY.md"), text);
  };

  test("limits are 200 lines and 25,000 bytes", () => {
    expect(MEMORY_INDEX_MAX_LINES).toBe(200);
    expect(MEMORY_INDEX_READ_LIMIT_BYTES).toBe(25_000);
  });

  test("counts lines like wc -l", () => {
    expect(countMemoryIndexLines("")).toBe(0);
    expect(countMemoryIndexLines("a")).toBe(1);
    expect(countMemoryIndexLines("a\n")).toBe(1);
    expect(countMemoryIndexLines("a\nb")).toBe(2);
  });

  test("null when there is no MEMORY.md", async () => {
    expect(await memoryIndexLoadStatus(project)).toBeNull();
  });

  test("exactly 200 lines with a trailing newline is not over", async () => {
    writeIndex(indexLines(200));
    const s = await memoryIndexLoadStatus(project);
    expect(s).toMatchObject({ lines: 200, overLines: false, overBytes: false });
    expect(memoryIndexLimitReason(s)).toBeNull();
  });

  test("240 lines is over the line limit and says only the first 200 load", async () => {
    writeIndex(indexLines(240));
    const s = await memoryIndexLoadStatus(project);
    expect(s).toMatchObject({ lines: 240, overLines: true, overBytes: false });
    expect(memoryIndexLimitReason(s)).toMatch(/^MEMORY\.md is 240 lines — only the first 200 load\./);
  });

  test("over 25KB in few lines is over the byte limit", async () => {
    writeIndex(`- [big](big.md) — ${"x".repeat(26_000)}\n`);
    const s = await memoryIndexLoadStatus(project);
    expect(s?.overLines).toBe(false);
    expect(s?.overBytes).toBe(true);
    expect(memoryIndexLimitReason(s)).toMatch(/^MEMORY\.md is 26\.1KB — only the first 25KB load\./);
  });

  test("just over 25,000 bytes never reads as 25KB", async () => {
    const line = "- [a](a.md) — ";
    writeIndex(line + "x".repeat(25_001 - Buffer.byteLength(line)));
    const s = await memoryIndexLoadStatus(project);
    expect(s?.bytes).toBe(25_001);
    expect(memoryIndexLimitReason(s)).toMatch(/^MEMORY\.md is 25\.1KB — only the first 25KB load\./);
  });

  test("frontmatter and HTML comments don't count toward either limit", async () => {
    writeIndex(`---\nnote: hand-edited\n---\n<!--\n${"c\n".repeat(400)}-->\n${indexLines(10)}`);
    const s = await memoryIndexLoadStatus(project);
    expect(s?.overLines).toBe(false);
    expect(s?.overBytes).toBe(false);
    // The comment's own line break is left behind, as the engine measures it.
    expect(s?.lines).toBe(11);
  });

  test("a UTF-16LE index is measured by its text, not its raw bytes", async () => {
    const text = indexLines(150);
    writeIndex(Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(text, "utf16le")]));
    const s = await memoryIndexLoadStatus(project);
    expect(s?.lines).toBe(150);
    expect(s?.bytes).toBe(Buffer.byteLength(text, "utf8"));
  });

  test("append refuses at 25KB but not at 200+ lines", async () => {
    writeIndex(indexLines(260));
    expect(await appendMemoryIndex(project, "more.md", "More", "past the line limit")).toEqual({ ok: true });
    const before = readFileSync(join(autoMemoryDir(project), "MEMORY.md"), "utf8");
    writeIndex(before + `- [pad](pad.md) — ${"x".repeat(25_000 - Buffer.byteLength(before) - 40)}\n`);
    const r = await appendMemoryIndex(project, "over.md", "Over", "pushes it past 25KB");
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.status).toBe(413);
  });
});

describe("memory problem in the config-file list (CC 2.1.354)", () => {
  let tmp: TmpHome;
  let project: string;
  const env = {};

  beforeEach(() => {
    tmp = makeTempHome();
    project = mkdtempSync(join(tmpdir(), "claudius-354-mem-project-"));
    const dir = autoMemoryDir(project);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "MEMORY.md"), indexLines(240));
  });

  afterEach(() => {
    tmp.restore();
    rmSync(project, { recursive: true, force: true });
  });

  const ws = () => ({ id: "ws1", name: "Proj", rootPath: project });

  test("one memory problem per project workspace, linking to its Memory page", async () => {
    const problems = await listConfigFileProblems([ws()], { env });
    const mem = problems.filter((p) => p.kind === "memory");
    expect(mem).toHaveLength(1);
    expect(mem[0]).toMatchObject({
      kind: "memory",
      scope: "project",
      name: "MEMORY.md",
      path: join(autoMemoryDir(project), "MEMORY.md"),
      workspace: { id: "ws1", name: "Proj" },
      projectRoot: project,
    });
    expect(mem[0].reason).toContain("MEMORY.md is 240 lines — only the first 200 load");

    const checks = configFileChecks(problems);
    const row = checks.find((c) => c.id === "config-file:memory:ws1");
    expect(row).toMatchObject({
      label: "MEMORY.md over its load limit — Proj",
      status: "warn",
      link: { href: "/ws1/memory", label: "Open Memory" },
      category: "config-files",
    });
    // Doesn't mislabel itself as a broken agent/skill, nor hide their ok row.
    expect(checks.some((c) => c.id === "config-file:agents-skills" && c.status === "ok")).toBe(true);
  });

  test("only: memory returns just the memory problem", async () => {
    const problems = await listConfigFileProblems([ws()], { env, only: "memory" });
    expect(problems.map((p) => p.kind)).toEqual(["memory"]);
  });

  test("skipped for a customization workspace", async () => {
    expect(await memoryIndexProblem({ ...ws(), kind: "customization" }, env)).toBeNull();
  });

  test("skipped when project settings turn auto memory off", async () => {
    mkdirSync(join(project, ".claude"), { recursive: true });
    writeFileSync(join(project, ".claude", "settings.json"), JSON.stringify({ autoMemoryEnabled: false }));
    expect(await isAutoMemoryEnabledFor(project, env)).toBe(false);
    expect(await memoryIndexProblem(ws(), env)).toBeNull();
  });

  test("a local true overrides a project false", async () => {
    mkdirSync(join(project, ".claude"), { recursive: true });
    writeFileSync(join(project, ".claude", "settings.json"), JSON.stringify({ autoMemoryEnabled: false }));
    writeFileSync(join(project, ".claude", "settings.local.json"), JSON.stringify({ autoMemoryEnabled: true }));
    expect(await isAutoMemoryEnabledFor(project, env)).toBe(true);
  });

  test("skipped when autoMemoryDirectory moves memory elsewhere (the default MEMORY.md isn't loaded)", async () => {
    mkdirSync(join(project, ".claude"), { recursive: true });
    writeFileSync(join(project, ".claude", "settings.local.json"), JSON.stringify({ autoMemoryDirectory: "/tmp/elsewhere" }));
    expect(await isAutoMemoryEnabledFor(project, env)).toBe(true);
    expect(await memoryIndexProblem(ws(), env)).toBeNull();
  });

  test("a project-scope autoMemoryDirectory is ignored, as the engine ignores it", async () => {
    mkdirSync(join(project, ".claude"), { recursive: true });
    writeFileSync(join(project, ".claude", "settings.json"), JSON.stringify({ autoMemoryDirectory: "/tmp/elsewhere" }));
    expect(await memoryIndexProblem(ws(), env)).not.toBeNull();
  });

  test("skipped when CLAUDE_CODE_DISABLE_AUTO_MEMORY is set", async () => {
    const off = { CLAUDE_CODE_DISABLE_AUTO_MEMORY: "1" };
    expect(await isAutoMemoryEnabledFor(project, off)).toBe(false);
    expect(await memoryIndexProblem(ws(), off)).toBeNull();
    expect(await isAutoMemoryEnabledFor(project, { CLAUDE_CODE_DISABLE_AUTO_MEMORY: "0" })).toBe(true);
  });

  test("GET /api/doctor/files?kind=memory names the workspace's problem", async () => {
    const { createWorkspace } = await import("@/lib/server/workspaces-store");
    const { GET } = await import("@/app/api/doctor/files/route");
    const created = await createWorkspace({ name: "Proj", rootPath: project });
    const res = await GET(new Request(`http://x/api/doctor/files?workspaceId=${created.id}&kind=memory`));
    const body = (await res.json()) as { problems: Array<{ kind: string; reason: string }> };
    expect(body.problems.map((p) => p.kind)).toEqual(["memory"]);
    expect(body.problems[0].reason).toContain("240 lines");
  });
});
