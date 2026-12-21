import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { mkdtempSync, mkdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { findTranscriptDirProblem, transcriptDirProblemNotice } from "@/lib/server/transcript-dir-check";

/**
 * CC 2.1.354 — a broken link or a file in ~/.claude/projects stopping saves
 * is reported up front and names the entry.
 */
describe("findTranscriptDirProblem", () => {
  let root: string;
  let claude: string;
  let projects: string;
  let project: string;
  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), "tdir-"));
    claude = join(root, ".claude");
    projects = join(claude, "projects");
    project = join(projects, "-Users-me-app");
  });
  afterEach(() => rmSync(root, { recursive: true, force: true }));

  test("missing folders are fine (the engine creates them)", async () => {
    expect(await findTranscriptDirProblem(project, claude)).toBeNull();
    mkdirSync(projects, { recursive: true });
    expect(await findTranscriptDirProblem(project, claude)).toBeNull();
  });

  test("healthy folder and a link to a folder are fine", async () => {
    mkdirSync(project, { recursive: true });
    expect(await findTranscriptDirProblem(project, claude)).toBeNull();
    rmSync(project, { recursive: true });
    const real = join(root, "elsewhere");
    mkdirSync(real);
    symlinkSync(real, project);
    expect(await findTranscriptDirProblem(project, claude)).toBeNull();
  });

  test("a broken link is named", async () => {
    mkdirSync(projects, { recursive: true });
    symlinkSync(join(root, "gone"), project);
    expect(await findTranscriptDirProblem(project, claude)).toEqual({ path: project, kind: "dangling_link" });
  });

  test("a file where projects/ should be is named", async () => {
    mkdirSync(claude, { recursive: true });
    writeFileSync(projects, "oops");
    const p = await findTranscriptDirProblem(project, claude);
    expect(p).toEqual({ path: projects, kind: "not_a_directory" });
    expect(transcriptDirProblemNotice(p!)).toContain(`${projects} is a file, not a folder`);
  });

  test("a link to a file is not a folder", async () => {
    mkdirSync(projects, { recursive: true });
    const f = join(root, "file");
    writeFileSync(f, "x");
    symlinkSync(f, project);
    expect(await findTranscriptDirProblem(project, claude)).toEqual({ path: project, kind: "not_a_directory" });
  });
});
