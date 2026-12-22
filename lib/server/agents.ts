import { promises as fs } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve, sep } from "node:path";
import { parse as parseYaml } from "yaml";
import { assertWithin } from "./safe-path";
import { writeFileReplacing } from "./write-file-replacing";

export type AgentScope = "user" | "project";

export type AgentFile = {
  scope: AgentScope;
  name: string; // filename without .md
  path: string;
  frontmatter: Record<string, unknown>;
  body: string;
  raw: string;
};

/** CC 2.1.292: agent names allow at most 256 characters. */
export const MAX_AGENT_NAME_LENGTH = 256;

export function agentsDir(scope: AgentScope, projectCwd: string): string {
  if (scope === "user") return join(homedir(), ".claude", "agents");
  return join(projectCwd, ".claude", "agents");
}

export function agentPath(scope: AgentScope, projectCwd: string, name: string): string {
  if (!/^[\w.\-]+$/.test(name)) throw new Error("invalid agent name");
  // assertWithin is the path-injection barrier — guarantees the resolved
  // path stays inside the scoped agents directory even if `name` somehow
  // got past the regex (defence-in-depth) and gives CodeQL a recognized
  // sanitizer on the projectCwd → fs.* flow.
  const dir = agentsDir(scope, projectCwd);
  return assertWithin(dir, `${name}.md`);
}

export async function listAgents(scope: AgentScope, projectCwd: string): Promise<AgentFile[]> {
  const dir = agentsDir(scope, projectCwd);
  let entries: string[];
  try {
    entries = await fs.readdir(dir);
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return [];
    throw err;
  }
  const out: AgentFile[] = [];
  for (const filename of entries) {
    if (!filename.endsWith(".md")) continue;
    const fullPath = join(dir, filename);
    try {
      const raw = await fs.readFile(fullPath, "utf8");
      const parsed = parseFrontmatter(raw);
      out.push({
        scope,
        name: filename.replace(/\.md$/, ""),
        path: fullPath,
        frontmatter: parsed.frontmatter,
        body: parsed.body,
        raw,
      });
    } catch {
      // skip unreadable
    }
  }
  out.sort((a, b) => a.name.localeCompare(b.name));
  return out;
}

export async function readAgent(scope: AgentScope, projectCwd: string, name: string): Promise<AgentFile | null> {
  const p = agentPath(scope, projectCwd, name);
  try {
    const raw = await fs.readFile(p, "utf8");
    const parsed = parseFrontmatter(raw);
    return { scope, name, path: p, frontmatter: parsed.frontmatter, body: parsed.body, raw };
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return null;
    throw err;
  }
}

export async function writeAgent(
  scope: AgentScope,
  projectCwd: string,
  name: string,
  raw: string,
): Promise<void> {
  if (!/^[\w.\-]+$/.test(name)) throw new Error("invalid agent name");
  // CC 2.1.218 parity: ':' is reserved for plugin namespacing (e.g.
  // `plugin-name:agent-name`), so a hand-authored agent may not claim one.
  // The on-disk filename above is already `\w`-restricted (no ':' can reach
  // it), but the frontmatter `name:` field is free-text in the raw textarea
  // and was never checked — validate it too so the two can't diverge.
  const { frontmatter } = parseFrontmatter(raw);
  if (typeof frontmatter.name === "string" && frontmatter.name.includes(":")) {
    throw new Error("agent name cannot contain ':' — reserved for plugin namespacing");
  }
  // CC 2.1.292 parity: agent names are capped at 256 characters; a longer
  // one is rejected (filename and frontmatter `name:` alike).
  if (name.length > MAX_AGENT_NAME_LENGTH) {
    throw new Error(`agent name too long (max ${MAX_AGENT_NAME_LENGTH} characters)`);
  }
  if (typeof frontmatter.name === "string" && frontmatter.name.length > MAX_AGENT_NAME_LENGTH) {
    throw new Error(`agent name too long (max ${MAX_AGENT_NAME_LENGTH} characters)`);
  }
  // Inline path-injection barrier: resolve both sides and assert the
  // child path stays inside the scoped agents directory. CodeQL's
  // js/path-injection query only recognizes the sanitizer when it
  // appears at the fs.* call site itself, not when wrapped in a helper.
  const baseDir = resolve(agentsDir(scope, projectCwd));
  const p = resolve(baseDir, `${name}.md`);
  if (p !== baseDir && !p.startsWith(baseDir + sep)) {
    throw new Error("path escapes base directory");
  }
  await fs.mkdir(dirname(p), { recursive: true });
  await writeFileReplacing(p, raw, { within: baseDir });
}

export async function deleteAgent(scope: AgentScope, projectCwd: string, name: string): Promise<boolean> {
  const p = agentPath(scope, projectCwd, name);
  try {
    await fs.unlink(p);
    return true;
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return false;
    throw err;
  }
}

// ─── frontmatter parser ────────────────────────────────────────────────
//
// Everything between the leading `---` delimiters is the frontmatter (parsed
// as YAML); the rest is the body. Backed by the `yaml` package rather than a
// hand-rolled subset so nested structures round-trip — notably the object
// form of an agent's `mcpServers` (e.g. `mcpServers:\n  srv:\n    command: x`),
// which the previous scalar+flat-list parser could not represent. Scalars,
// flow lists (`[a, b]`), and block lists still parse identically.

const FM_RE = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/;

// A plain `key: value` line whose value holds a YAML indicator character or
// a `: ` — the engine's trigger for quote-wrapping the value.
const YAML_SPECIAL_VALUE_RE = /[{}[\]*&#!|>%@`]|: /;

function quoteSpecialValues(text: string): string {
  return text
    .split("\n")
    .map((line) => {
      const m = /^([a-zA-Z_-]+):\s+(\S.*)$/.exec(line);
      if (!m) return line;
      const [, key, value] = m;
      if ((value.startsWith('"') && value.endsWith('"')) || (value.startsWith("'") && value.endsWith("'"))) {
        return line;
      }
      if (value.startsWith("[") && value.endsWith("]")) {
        try {
          if (Array.isArray(parseYaml(value))) return line;
        } catch {
          // Not a valid flow list — fall through to quoting.
        }
      }
      if (!YAML_SPECIAL_VALUE_RE.test(value)) return line;
      const escaped = value.replaceAll("\\", "\\\\").replaceAll('"', '\\"');
      return `${key}: "${escaped}"`;
    })
    .join("\n");
}

/**
 * Parse frontmatter YAML the way the engine (bundled `claude`) does: strict
 * YAML first; if that throws, quote-wrap every top-level `key: value` line
 * whose value contains YAML indicator characters or `: ` (so
 * `description: Use this agent when… Examples: <example>Context: …` loads),
 * turn leading tabs into two spaces each, and parse again. Throws only when
 * the rescued text still doesn't parse.
 */
export function parseFrontmatterYaml(text: string): unknown {
  try {
    return parseYaml(text);
  } catch {
    const rescued = quoteSpecialValues(text).replace(/^\t+/gm, (tabs) => "  ".repeat(tabs.length));
    return parseYaml(rescued);
  }
}

export function parseFrontmatter(raw: string): { frontmatter: Record<string, unknown>; body: string } {
  // CC 2.1.239 (G4) — a file saved with a UTF-8 BOM keeps the leading `﻿`
  // after `fs.readFile(…,"utf8")`, so the `^---` delimiter never matches and the
  // frontmatter silently parses as `{}` (agents/skills then show no description/
  // model/badges). Strip a single leading BOM before parsing.
  const text = raw.charCodeAt(0) === 0xfeff ? raw.slice(1) : raw;
  const m = FM_RE.exec(text);
  if (!m) return { frontmatter: {}, body: text };
  let frontmatter: Record<string, unknown> = {};
  try {
    // YAML 1.2 core schema (the `yaml` default): booleans/numbers/null parse
    // to their JS types; ISO date strings stay strings (no YAML-1.1 timestamp
    // coercion), so a `model:`/`description:` that looks date-ish is safe.
    const parsed = parseFrontmatterYaml(m[1]);
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      frontmatter = parsed as Record<string, unknown>;
    }
  } catch {
    // Malformed YAML frontmatter (even after the engine's quoting fallback)
    // falls back to empty — matching the prior parser's tolerance — rather
    // than throwing. The body is still returned so the agent/skill prompt
    // remains editable in the UI.
  }
  return { frontmatter, body: m[2] };
}

/** Claude Code 2.1.340 skips a project/plugin file whose frontmatter is larger. */
export const FRONTMATTER_MAX_BYTES = 64 * 1024;

/**
 * CC 2.1.340 parity — "Changed skills, commands, and agents from a project or
 * plugin to not load if the frontmatter at the top of their file is over
 * 64 KB; /status names the file". The reason for such a file, or null. Size
 * is the frontmatter block's UTF-8 bytes (between the `---` lines, after the
 * BOM, as `frontmatterError` reads it). Callers apply it to project scope
 * only: the engine still loads user-scope files.
 */
export function frontmatterTooLarge(raw: string): string | null {
  const text = raw.charCodeAt(0) === 0xfeff ? raw.slice(1) : raw;
  const m = FM_RE.exec(text);
  if (!m) return null;
  return Buffer.byteLength(m[1], "utf8") > FRONTMATTER_MAX_BYTES
    ? "Frontmatter is over 64 KB, so Claude Code won't load this file"
    : null;
}

/**
 * CC 2.1.327 parity — "/status lists broken agent, skill … files". The
 * reason `parseFrontmatter` above would silently drop a file's frontmatter
 * (so the agent/skill shows up with no description, model or tools), or null
 * when the frontmatter is fine or absent. Same BOM strip, delimiter regex and
 * YAML options as `parseFrontmatter`, so "flagged here" means exactly
 * "parsed as `{}` there". Line numbers count from the top of the file.
 */
export function frontmatterError(raw: string): string | null {
  const text = raw.charCodeAt(0) === 0xfeff ? raw.slice(1) : raw;
  const m = FM_RE.exec(text);
  if (!m) {
    // Opens a frontmatter block but never closes it — the whole file is
    // treated as body, frontmatter included.
    // An empty block (`---` straight after `---`) is fine.
    if (/^---\r?\n---(\r?\n|$)/.test(text)) return null;
    return /^---\r?\n/.test(text) ? "Frontmatter has no closing --- line" : null;
  }
  let parsed: unknown;
  try {
    parsed = parseFrontmatterYaml(m[1]);
  } catch (err) {
    const e = err as Error & { linePos?: Array<{ line: number; col: number }> };
    const first = (e.message ?? String(err)).split("\n")[0].replace(/ at line \d+, column \d+:?\s*$/, "").trim();
    const line = e.linePos?.[0]?.line;
    // +1 for the opening `---` line, which isn't part of the YAML text.
    return typeof line === "number" ? `${first} (line ${line + 1})` : first || "Invalid YAML frontmatter";
  }
  if (parsed == null) return null;
  if (typeof parsed !== "object" || Array.isArray(parsed)) {
    return "Frontmatter is not a list of key: value fields";
  }
  return null;
}
