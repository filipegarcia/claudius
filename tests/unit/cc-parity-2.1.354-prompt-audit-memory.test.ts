import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { findStalePromptPatterns } from "@/lib/shared/prompt-audit";
import { autoMemoryDir } from "@/lib/server/auto-memory";
import { auditWorkspacePrompts } from "@/lib/server/prompt-audit";
import { makeTempHome, type TmpHome } from "./helpers/tmp-home";

/**
 * CC 2.1.354 — "Improved /doctor prompt-audit to check saved memories and
 * find writing-style rules, such as 'sacrifice grammar', that make Claude's
 * writing worse".
 */
describe("writing-style pattern", () => {
  const styles = (text: string) => findStalePromptPatterns(text).filter((m) => m.pattern === "writing-style");

  test.each([
    "Be extremely concise. Sacrifice grammar for the sake of concision.",
    "In reports, sacrifice grammar for brevity.",
    "Prefer sacrificing grammar over length.",
    "It's fine to sacrifice proper grammar in commit messages.",
    "Always sacrifices correct grammar.",
  ])("flags %j", (text) => {
    const m = styles(text);
    expect(m).toHaveLength(1);
    expect(m[0].note).toBe("writing-style rule that makes Claude's writing worse");
  });

  test.each([
    "Don't sacrifice grammar for brevity.",
    "Don\u2019t sacrifice grammar for brevity.",
    "Never sacrifice grammar.",
    "Do not sacrifice grammar.",
    "You must not sacrifice grammar.",
    "Shouldn't sacrifice grammar.",
    "Be concise without sacrificing grammar.",
    "Avoid sacrificing grammar.",
    "Check the grammar and spelling.",
    "We sacrificed some speed for correctness.",
  ])("does not flag %j", (text) => {
    expect(styles(text)).toHaveLength(0);
  });
});

describe("auditWorkspacePrompts — saved memories", () => {
  let tmp: TmpHome;
  let project: string;

  beforeEach(() => {
    tmp = makeTempHome();
    project = mkdtempSync(join(tmpdir(), "claudius-354-audit-project-"));
    const dir = autoMemoryDir(project);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "MEMORY.md"), "- [Style](style.md) — how to write\n");
    writeFileSync(
      join(dir, "style.md"),
      "---\nname: Style\ndescription: how to write\ntype: feedback\n---\n\nBe terse. Sacrifice grammar for concision.\n",
    );
  });

  afterEach(() => {
    tmp.restore();
    rmSync(project, { recursive: true, force: true });
  });

  test("audits memory files as `memory` sources", async () => {
    const report = await auditWorkspacePrompts(project);
    expect(report.hadSources).toBe(true);
    const f = report.findings.filter((x) => x.pattern === "writing-style");
    expect(f).toHaveLength(1);
    expect(f[0].source).toEqual({ kind: "memory", name: "style.md" });
    // Stale-path checks stay CLAUDE.md-only.
    expect(report.stalePaths).toEqual([]);
  });

  test("reads a UTF-16LE memory with its encoding", async () => {
    const body = "---\nname: U16\ndescription: d\ntype: user\n---\n\nYou are a helpful AI assistant.\n";
    writeFileSync(
      join(autoMemoryDir(project), "u16.md"),
      Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(body, "utf16le")]),
    );
    const report = await auditWorkspacePrompts(project);
    expect(report.findings.some((x) => x.source.name === "u16.md" && x.pattern === "legacy-persona")).toBe(true);
  });

  test("skips memories when auto memory is off for the project", async () => {
    mkdirSync(join(project, ".claude"), { recursive: true });
    writeFileSync(join(project, ".claude", "settings.local.json"), JSON.stringify({ autoMemoryEnabled: false }));
    const report = await auditWorkspacePrompts(project);
    expect(report.findings.some((x) => x.source.kind === "memory")).toBe(false);
    expect(report.hadSources).toBe(false);
  });
});

describe("GET /api/doctor — memory findings link to Memory", () => {
  let tmp: TmpHome;
  let project: string;

  beforeEach(() => {
    tmp = makeTempHome();
    project = mkdtempSync(join(tmpdir(), "claudius-354-doctor-project-"));
    const dir = autoMemoryDir(project);
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "style.md"), "---\nname: S\ndescription: d\ntype: feedback\n---\n\nSacrifice grammar.\n");
  });

  afterEach(() => {
    tmp.restore();
    rmSync(project, { recursive: true, force: true });
  });

  test("names writing-style rules and links Review in Memory", async () => {
    const { createWorkspace } = await import("@/lib/server/workspaces-store");
    const { GET } = await import("@/app/api/doctor/route");
    const ws = await createWorkspace({ name: "Mem", rootPath: project });
    const body = (await (await GET()).json()) as {
      checks: Array<{ id: string; status: string; detail?: string; link?: { href: string; label: string } }>;
    };
    const row = body.checks.find((c) => c.id === `prompt-audit:${ws.id}`);
    expect(row?.status).toBe("warn");
    expect(row?.detail).toContain("1 writing-style rule that makes Claude's writing worse");
    expect(row?.detail).not.toContain("stale prompting pattern");
    expect(row?.detail).toContain("memory:style.md");
    expect(row?.link).toEqual({ href: `/${ws.id}/memory`, label: "Review in Memory" });
  }, 30_000);
});
