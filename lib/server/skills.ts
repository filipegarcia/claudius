import { promises as fs } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve, sep } from "node:path";
import { visualizeHiddenNameUnicode } from "@/lib/shared/invisible-unicode";
import { ENGINE_NAME_RULE_MESSAGE, isEngineOfferableName } from "@/lib/shared/skill-names";
import { parseFrontmatter } from "./agents";
import { assertWithin } from "./safe-path";
import { writeFileReplacing } from "./write-file-replacing";

/**
 * Skills surface.
 *
 * On disk a skill is a directory containing a `SKILL.md` file with YAML
 * frontmatter (`name`, `description`, sometimes `allowed-tools`) and a
 * markdown body. The SDK loads them per-cwd and per-user; we expose them
 * so the user can browse, edit, create, and delete skills from the web
 * UI — same shape as agents.
 *
 *   user scope    → ~/.claude/skills/<name>/SKILL.md
 *   project scope → <cwd>/.claude/skills/<name>/SKILL.md
 *
 * The web UI exposes the SKILL.md body as a single textarea. Skills with
 * ancillary files (scripts, data) can still be authored via the editor,
 * but creating those side files is a CLI/editor task — this module
 * intentionally only owns SKILL.md.
 */

export type SkillScope = "user" | "project";

export type SkillFile = {
  scope: SkillScope;
  /** Directory name (also used as the skill's identity). */
  name: string;
  /** Absolute path to SKILL.md. */
  path: string;
  frontmatter: Record<string, unknown>;
  body: string;
  raw: string;
  /**
   * CC 2.1.299 parity — "one whose file or folder name has hidden,
   * direction-changing or blank-like characters, < or >, is no longer offered
   * until renamed". True when the folder name fails the engine's rule
   * (`isEngineOfferableName`): the skill is still listed here so it can be
   * found and deleted, but Claude is never offered it.
   */
  notOffered: boolean;
};

/**
 * A skill folder name: letters, marks and digits in any script, plus `_ . -`,
 * and not starting with a dot (so never `.`, `..` or a dotfile, and never a
 * path separator). CC 2.1.290 fixed skills in folders with non-English names
 * not being found; the old ASCII-only `[\w.\-]` rule hid those folders from
 * the Skills page entirely even though the engine loads them. One rule for
 * listing, reading/writing and deleting, so every skill the page lists can
 * also be opened and deleted.
 *
 * CC 2.1.299 — this stays looser than the engine's offerable-name rule on
 * purpose: a folder the engine no longer offers (Hangul filler, variation
 * selector, stray combining mark, …) must still be listable and deletable.
 * Only writes enforce the stricter rule (see `writeSkill`).
 */
const SKILL_DIR_NAME = /^(?!\.)[\p{L}\p{M}\p{N}_.\-]+$/u;

export function isValidSkillDirName(name: string): boolean {
  return SKILL_DIR_NAME.test(name);
}

export function skillsDir(scope: SkillScope, projectCwd: string): string {
  if (scope === "user") return join(homedir(), ".claude", "skills");
  return join(projectCwd, ".claude", "skills");
}

export function skillPath(scope: SkillScope, projectCwd: string, name: string): string {
  if (!isValidSkillDirName(name)) throw new Error("invalid skill name");
  // assertWithin is the path-injection barrier — guarantees the resolved
  // path stays inside the scoped skills directory even if `name` somehow
  // got past the regex (defence-in-depth) and gives CodeQL a recognized
  // sanitizer on the projectCwd → fs.* flow.
  return assertWithin(skillsDir(scope, projectCwd), join(name, "SKILL.md"));
}

export async function listSkills(scope: SkillScope, projectCwd: string): Promise<SkillFile[]> {
  const dir = skillsDir(scope, projectCwd);
  let entries: import("node:fs").Dirent[];
  try {
    entries = await fs.readdir(dir, { withFileTypes: true });
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return [];
    throw err;
  }
  const out: SkillFile[] = [];
  for (const entry of entries) {
    if (!entry.isDirectory()) continue;
    const filename = entry.name;
    if (!isValidSkillDirName(filename)) continue; // skip dotfiles, weird names
    const skillFile = join(dir, filename, "SKILL.md");
    try {
      const raw = await fs.readFile(skillFile, "utf8");
      const parsed = parseFrontmatter(raw);
      out.push({
        scope,
        name: filename,
        path: skillFile,
        frontmatter: parsed.frontmatter,
        body: parsed.body,
        raw,
        notOffered: !isEngineOfferableName(filename),
      });
    } catch {
      // No SKILL.md — directory isn't actually a skill, skip silently.
    }
  }
  out.sort((a, b) => a.name.localeCompare(b.name));
  return out;
}

export async function readSkill(
  scope: SkillScope,
  projectCwd: string,
  name: string,
): Promise<SkillFile | null> {
  const p = skillPath(scope, projectCwd, name);
  try {
    const raw = await fs.readFile(p, "utf8");
    const parsed = parseFrontmatter(raw);
    return {
      scope,
      name,
      path: p,
      frontmatter: parsed.frontmatter,
      body: parsed.body,
      raw,
      notOffered: !isEngineOfferableName(name),
    };
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return null;
    throw err;
  }
}

export async function writeSkill(
  scope: SkillScope,
  projectCwd: string,
  name: string,
  raw: string,
): Promise<void> {
  // CC 2.1.299 parity — the engine won't offer a skill under a name with
  // hidden, direction-changing or blank-like characters, < or >, so don't
  // create one. Checked here rather than in `skillPath`, which `readSkill`
  // shares: an existing such folder must stay readable — and editable — so
  // the Skills page can show it and the user can fix or delete it. Only a
  // folder that doesn't exist yet is refused.
  const p = skillPath(scope, projectCwd, name); // also validates name
  if (!isEngineOfferableName(name)) {
    // Inline path-injection barrier at the fs.stat sink: CodeQL doesn't carry
    // skillPath's assertWithin through the helper return (alert #82), so
    // re-derive the skill folder and re-assert containment right here.
    const base = resolve(skillsDir(scope, projectCwd));
    const skillDir = resolve(base, name);
    if (!skillDir.startsWith(base + sep)) throw new Error("invalid skill name");
    let exists = true;
    try {
      await fs.stat(skillDir);
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code !== "ENOENT") throw err;
      exists = false;
    }
    if (!exists) {
      throw new Error(
        `${visualizeHiddenNameUnicode(name).visualized} is not offered: ${ENGINE_NAME_RULE_MESSAGE}`,
      );
    }
  }
  await fs.mkdir(dirname(p), { recursive: true });
  await writeFileReplacing(p, raw, { within: skillsDir(scope, projectCwd) });
}

/**
 * Removes the entire skill directory, including any ancillary files. The
 * directory IS the skill identity, so half-deleting (just SKILL.md) would
 * leave litter that can't be re-created with the same name.
 */
export async function deleteSkill(
  scope: SkillScope,
  projectCwd: string,
  name: string,
): Promise<boolean> {
  if (!isValidSkillDirName(name)) throw new Error("invalid skill name");
  // Same barrier as `skillPath`, plus a refusal to resolve to the skills
  // directory itself — `rm -r` on that would delete every skill in the scope.
  const base = skillsDir(scope, projectCwd);
  const dir = assertWithin(base, name);
  if (dir === resolve(base)) throw new Error("invalid skill name");
  try {
    await fs.rm(dir, { recursive: true, force: false });
    return true;
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return false;
    throw err;
  }
}
