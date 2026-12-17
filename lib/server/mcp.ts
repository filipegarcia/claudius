import { promises as fs } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { claudeGlobalConfigPath } from "./claude-global-config";
import {
  pathFor,
  readSettings,
  withSettingsFileLock,
  writeSettings,
  type ClaudeSettings,
  type SettingsScope,
} from "./settings";
import { assertWithin } from "./safe-path";
import { stringListSettingValue } from "@/lib/shared/string-list-setting";

export type McpStdioConfig = {
  type?: "stdio";
  command: string;
  args?: string[];
  env?: Record<string, string>;
  alwaysLoad?: boolean;
  /**
   * Claude Code 2.1.287 escape hatch: advertise the bare (pre-2025-11-25)
   * elicitation capability. Set it when a server stopped connecting after
   * the CLI started offering URL elicitation.
   */
  bareElicitationCapability?: boolean;
};

export type McpHttpConfig = {
  type: "http";
  url: string;
  headers?: Record<string, string>;
  alwaysLoad?: boolean;
  /**
   * Claude Code 2.1.287 escape hatch: advertise the bare (pre-2025-11-25)
   * elicitation capability. Set it when a server stopped connecting after
   * the CLI started offering URL elicitation.
   */
  bareElicitationCapability?: boolean;
};

export type McpSseConfig = {
  type: "sse";
  url: string;
  headers?: Record<string, string>;
  alwaysLoad?: boolean;
  /**
   * Claude Code 2.1.287 escape hatch: advertise the bare (pre-2025-11-25)
   * elicitation capability. Set it when a server stopped connecting after
   * the CLI started offering URL elicitation.
   */
  bareElicitationCapability?: boolean;
};

export type McpServerConfig = McpStdioConfig | McpHttpConfig | McpSseConfig;

export type McpScope = "user" | "project" | "local";

export type ConfiguredServer = {
  scope: McpScope;
  name: string;
  config: McpServerConfig;
  /** Hidden leading/trailing whitespace found in this server's config values
   * (CC 2.1.218 parity — a pasted URL/header/env value with a stray space or
   * newline silently breaks the connection with no visual cue). Empty when
   * clean; omitted from the JSON payload only when there's nothing to warn about. */
  warnings?: string[];
  /** CC 2.1.327 — a project (`.mcp.json`) server named in
   * `disabledMcpjsonServers` in any settings file. The engine never starts
   * it, so it's missing from the live status on purpose. */
  rejected?: true;
  /** CC 2.1.352 — a project (`.mcp.json`) server that no settings file
   * approves (not in `enabledMcpjsonServers`, no `enableAllProjectMcpServers`)
   * and that isn't rejected. The engine may hold it back until it's approved,
   * so the /mcp page says how to approve it when a session didn't load it. */
  pendingApproval?: true;
  /** `"claude-json"`: the server comes from `~/.claude.json`, where the
   * `claude` CLI keeps `claude mcp add` servers (user scope at the top
   * level, local scope under `projects[cwd]`). Claudius shows these but
   * never writes that file (the CLI rewrites it constantly), so they are
   * read-only here. Omitted for servers in Claudius's own config files. */
  source?: "claude-json";
  /** CC 2.1.349 parity — mistakes in this entry's shape (missing `type` /
   * `command` / `url`, unknown `type`) that stop the engine from loading it at
   * all. Omitted when the entry is well-formed. */
  configErrors?: string[];
};

/** CC 2.1.349 parity — an MCP config file that couldn't be read as a whole,
 * so none of its servers are listed. `displayPath` is `~`-relative /
 * workspace-relative for the banner. */
export type McpConfigFileError = { displayPath: string; reason: string };

const KNOWN_MCP_TYPES = new Set(["stdio", "http", "sse", "ws"]);

/** Pure — CC 2.1.349 parity ("[VSCode] Fixed the MCP servers dialog giving no
 * reason when a server didn't load because of a mistake in its config, such
 * as a missing `type`"). Returns why the engine would refuse this entry, or
 * an empty list when it is well-formed. */
export function findConfigShapeErrors(config: unknown): string[] {
  if (!config || typeof config !== "object" || Array.isArray(config)) {
    return ["isn't a JSON object — each server needs { \"command\": … } or { \"type\": \"http\", \"url\": … }"];
  }
  const c = config as Record<string, unknown>;
  const type = c.type;
  const has = (k: string) => typeof c[k] === "string" && (c[k] as string).trim() !== "";
  if (type !== undefined && (typeof type !== "string" || !KNOWN_MCP_TYPES.has(type))) {
    return [`unknown "type" ${JSON.stringify(type)} — use "stdio", "http" or "sse"`];
  }
  if (type === "http" || type === "sse" || type === "ws") {
    return has("url") ? [] : [`missing "url" — a "${type}" server needs the address to connect to`];
  }
  // stdio, explicit or implied by a missing type.
  if (has("command")) return [];
  if (type === undefined && has("url")) {
    return ['missing "type" — a server with a "url" needs "type": "http" (or "sse")'];
  }
  return ['missing "command" — a stdio server needs the program to run'];
}

const HAS_EDGE_WHITESPACE = /^\s|\s$/;

/** Pure — used both by `listConfigured` and its own unit tests. Flags any
 * string in the config (url, command, env/header keys+values) that carries
 * leading or trailing whitespace, which json/yaml editors don't visually
 * distinguish from a clean value. */
export function findConfigWhitespaceWarnings(config: McpServerConfig): string[] {
  const warnings: string[] = [];
  const flag = (label: string, value: string | undefined) => {
    if (value != null && HAS_EDGE_WHITESPACE.test(value)) warnings.push(`${label} has leading/trailing whitespace`);
  };

  if ("url" in config) flag("url", config.url);
  if ("command" in config) flag("command", config.command);

  const record = "env" in config ? config.env : "headers" in config ? config.headers : undefined;
  const recordLabel = "env" in config ? "env" : "header";
  if (record) {
    for (const [key, value] of Object.entries(record)) {
      flag(`${recordLabel} key "${key}"`, key);
      flag(`${recordLabel} value for "${key}"`, value);
    }
  }

  return warnings;
}

export function projectMcpJsonPath(cwd: string): string {
  // assertWithin acts as the path-injection barrier on the cwd → fs.*
  // flow that follows. The relative segment is a constant.
  return assertWithin(cwd, ".mcp.json");
}

export function userMcpJsonPath(): string {
  // Claude Code's CLI also stores per-user MCP servers inside settings.json under `mcpServers`,
  // but the canonical project file is `.mcp.json`. We mirror both.
  return assertWithin(join(homedir(), ".claude"), "mcp.json");
}

async function readJson<T>(p: string): Promise<T | null> {
  try {
    let buf = await fs.readFile(p, "utf8");
    // CC 2.1.334 parity — "Fixed files that start with a UTF-8 byte-order
    // mark being misread: `.mcp.json` …". Node keeps U+FEFF when decoding,
    // and `JSON.parse` rejects it, so a BOM-prefixed file (Windows Notepad)
    // 500'd GET /api/mcp and failed every add/remove into it. Same strip as
    // `readSettings` in settings.ts; our writes emit no BOM.
    if (buf.charCodeAt(0) === 0xfeff) buf = buf.slice(1);
    // CC 2.1.299 parity — "Fixed claude mcp list, claude doctor and /status
    // reporting an empty .mcp.json as invalid". An empty (or whitespace-only)
    // file is a missing file, not a parse error: `JSON.parse("")` throws,
    // which 500'd GET /api/mcp and failed an add into that file. Upserting
    // then writes a fresh, valid `{ mcpServers }` object over it.
    if (!buf.trim()) return null;
    return JSON.parse(buf) as T;
  } catch (err) {
    const e = err as NodeJS.ErrnoException;
    if (e.code === "ENOENT") return null;
    throw err;
  }
}

async function writeJson(p: string, value: unknown): Promise<void> {
  // The directory must contain `p`, which is what assertWithin guarantees
  // upstream in `projectMcpJsonPath` / `userMcpJsonPath`. Re-asserting here
  // gives CodeQL the sanitizer directly at the fs.* call site.
  const dir = dirname(p);
  const target = assertWithin(dir, p);
  await fs.mkdir(dir, { recursive: true });
  const body = JSON.stringify(value, null, 2) + "\n";
  // CC 2.1.319 parity — "Fixed ~/.claude.json, settings and edited files
  // ending up empty or cut off when the disk fills during a save". A plain
  // `fs.writeFile` truncates the target before writing, so ENOSPC (or a kill)
  // mid-write left `.mcp.json` empty or cut off — and the engine then loads
  // no MCP servers. Same tmp + rename shape as `writeSettings`, including the
  // write-through for a symlinked file (rename would sever a dotfiles link).
  const st = await fs.lstat(target).catch(() => null);
  if (st?.isSymbolicLink()) {
    await fs.writeFile(target, body, "utf8");
    return;
  }
  const tmpPath = assertWithin(dir, `.${basename(target)}.tmp-${process.pid}-${writeSeq++}`);
  const mode = st ? st.mode & 0o777 : undefined;
  try {
    await fs.writeFile(tmpPath, body, "utf8");
    if (mode !== undefined) await fs.chmod(tmpPath, mode);
    await fs.rename(tmpPath, target);
  } catch (err) {
    await fs.rm(tmpPath, { force: true }).catch(() => {});
    throw err;
  }
}

/** Per-process counter so concurrent `writeJson` calls never share a temp name. */
let writeSeq = 0;

type McpJsonShape = { mcpServers?: Record<string, McpServerConfig> };

/**
 * CC 2.1.327 parity — "Changed claude mcp add --scope project to stop,
 * instead of overwriting the file, when .mcp.json lists its servers at the
 * top level with no mcpServers key". Adding into such a file used to leave a
 * mixed `{ foo, mcpServers: { new } }`, and `listConfigured` (which reads
 * only `mcpServers`) never showed the hand-written servers. We refuse instead.
 */
export class McpJsonShapeError extends Error {
  constructor() {
    super('.mcp.json lists its servers at the top level. Move them under "mcpServers" first, then add this server.');
    this.name = "McpJsonShapeError";
  }
}

/** Pure — true when `.mcp.json` has no `mcpServers` key but a top-level
 * value looks like a server config (an object with command, url or type). */
export function hasTopLevelServers(json: unknown): boolean {
  if (!json || typeof json !== "object" || Array.isArray(json)) return false;
  if ("mcpServers" in json) return false;
  return Object.values(json).some(
    (v) =>
      v !== null &&
      typeof v === "object" &&
      !Array.isArray(v) &&
      ("command" in v || "url" in v || "type" in v),
  );
}

/**
 * "invalid JSON" plus where, without V8's quoted excerpt of the file — that
 * excerpt can include a header or env secret the /mcp page otherwise redacts
 * (CC 2.1.346).
 */
export function describeJsonSyntaxError(err: SyntaxError): string {
  const where = /at position \d+(?: \(line \d+ column \d+\))?/.exec(err.message)?.[0];
  return where ? `invalid JSON ${where}` : "invalid JSON";
}

/**
 * Read an MCP JSON file for the /mcp list. Unlike `readJson`, a file that
 * doesn't parse (or lists its servers at the top level) is recorded in
 * `fileErrors` and contributes no servers, instead of failing the whole list
 * — CC 2.1.349 parity: one broken `.mcp.json` used to 500 `GET /api/mcp`, so
 * the page dropped every server (including valid user ones) and showed bare
 * parser text that didn't name the file.
 */
async function readMcpJsonForList(
  p: string,
  displayPath: string,
  fileErrors: McpConfigFileError[],
): Promise<McpJsonShape | null> {
  let json: McpJsonShape | null;
  try {
    json = await readJson<McpJsonShape>(p);
  } catch (err) {
    const reason = err instanceof SyntaxError ? describeJsonSyntaxError(err) : err instanceof Error ? err.message : String(err);
    fileErrors.push({ displayPath, reason });
    return null;
  }
  if (json !== null && (typeof json !== "object" || Array.isArray(json))) {
    fileErrors.push({ displayPath, reason: 'the file must be a JSON object with an "mcpServers" key' });
    return null;
  }
  if (hasTopLevelServers(json)) {
    fileErrors.push({ displayPath, reason: 'servers are listed at the top level — move them under "mcpServers"' });
    return null;
  }
  const servers = json?.mcpServers;
  if (servers !== undefined && (servers === null || typeof servers !== "object" || Array.isArray(servers))) {
    fileErrors.push({ displayPath, reason: '"mcpServers" must be an object keyed by server name' });
    return null;
  }
  return json;
}

export async function listConfigured(cwd: string): Promise<ConfiguredServer[]> {
  return (await listConfiguredWithErrors(cwd)).servers;
}

/** `listConfigured` plus the config files that couldn't be read
 * (CC 2.1.349 parity — see `readMcpJsonForList`). */
export async function listConfiguredWithErrors(
  cwd: string,
): Promise<{ servers: ConfiguredServer[]; fileErrors: McpConfigFileError[] }> {
  const out: ConfiguredServer[] = [];
  const fileErrors: McpConfigFileError[] = [];

  // user — settings.json mcpServers + ~/.claude/mcp.json
  const userSettings = await readSettings("user", cwd);
  for (const [name, cfg] of Object.entries(userSettings.mcpServers ?? {})) {
    out.push({ scope: "user", name, config: cfg as McpServerConfig });
  }
  const userJson = await readMcpJsonForList(userMcpJsonPath(), "~/.claude/mcp.json", fileErrors);
  for (const [name, cfg] of Object.entries(userJson?.mcpServers ?? {})) {
    if (out.some((s) => s.scope === "user" && s.name === name)) continue;
    out.push({ scope: "user", name, config: cfg });
  }

  // project — .mcp.json
  const projJson = await readMcpJsonForList(projectMcpJsonPath(cwd), ".mcp.json", fileErrors);
  for (const [name, cfg] of Object.entries(projJson?.mcpServers ?? {})) {
    out.push({ scope: "project", name, config: cfg });
  }

  // local — settings.local.json mcpServers
  const localSettings = await readSettings("local", cwd);
  for (const [name, cfg] of Object.entries(localSettings.mcpServers ?? {})) {
    out.push({ scope: "local", name, config: cfg as McpServerConfig });
  }

  // `claude mcp add` servers from the terminal CLI's `~/.claude.json`.
  // Sessions get them through `bridgedMcpServers`. A name already listed
  // above wins: the page keys rows by name.
  const cli = await readCliMcpServers(claudeGlobalConfigPath(), cwd);
  for (const [scope, servers] of [["user", cli.user], ["local", cli.local]] as const) {
    for (const [name, cfg] of Object.entries(servers)) {
      if (out.some((s) => s.name === name)) continue;
      out.push({ scope, name, config: cfg, source: "claude-json" });
    }
  }

  // CC 2.1.327 — `disabledMcpjsonServers` merges across user / project /
  // local, and a listed `.mcp.json` server is never started by the engine.
  // A project settings.json that doesn't load just contributes nothing here
  // (the /mcp list shouldn't fail over it).
  const projectSettings = await readSettings("project", cwd).catch(() => ({}) as Record<string, unknown>);
  const rejected = new Set<string>();
  // CC 2.1.352 — "Improved /mcp to list a project's .mcp.json servers that
  // are pending approval or were rejected, with what to do about each".
  // Approval is read from every scope (a project-scope approval may not count
  // upstream, but over-reporting "pending" would be the worse mistake).
  const approved = new Set<string>();
  let approveAll = false;
  for (const s of [userSettings, projectSettings, localSettings]) {
    const rec = s as Record<string, unknown>;
    // A plain string counts as a one-item list (CC 2.1.299, as the engine reads it).
    for (const n of stringListSettingValue(rec.disabledMcpjsonServers)) rejected.add(n);
    for (const n of stringListSettingValue(rec.enabledMcpjsonServers)) approved.add(n);
    if (rec.enableAllProjectMcpServers === true) approveAll = true;
  }

  for (const server of out) {
    const configErrors = findConfigShapeErrors(server.config);
    if (configErrors.length > 0) server.configErrors = configErrors;
    // The whitespace scan uses `in` on the config, which throws on a non-object.
    const warnings =
      server.config && typeof server.config === "object" ? findConfigWhitespaceWarnings(server.config) : [];
    if (warnings.length > 0) server.warnings = warnings;
    if (server.scope === "project" && rejected.has(server.name)) server.rejected = true;
    else if (server.scope === "project" && !approveAll && !approved.has(server.name)) server.pendingApproval = true;
  }

  return { servers: out, fileErrors };
}

type CliGlobalConfigShape = {
  mcpServers?: Record<string, McpServerConfig>;
  projects?: Record<string, { mcpServers?: Record<string, McpServerConfig> }>;
};

function serverRecord(value: unknown): Record<string, McpServerConfig> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  const out: Record<string, McpServerConfig> = {};
  for (const [name, cfg] of Object.entries(value as Record<string, unknown>)) {
    if (cfg && typeof cfg === "object" && !Array.isArray(cfg)) out[name] = cfg as McpServerConfig;
  }
  return out;
}

/**
 * The MCP servers a `claude` CLI global config (`.claude.json`) defines for
 * `cwd`: user scope is its top-level `mcpServers`, local scope is
 * `projects[cwd].mcpServers`. A missing, empty or malformed file yields
 * none. Claudius only reads this file: the CLI rewrites it all the time.
 */
export async function readCliMcpServers(
  configPath: string,
  cwd: string,
): Promise<{ user: Record<string, McpServerConfig>; local: Record<string, McpServerConfig> }> {
  let json: CliGlobalConfigShape | null = null;
  try {
    json = await readJson<CliGlobalConfigShape>(configPath);
  } catch {
    json = null;
  }
  const project = json?.projects && typeof json.projects === "object" ? json.projects[cwd] : undefined;
  return { user: serverRecord(json?.mcpServers), local: serverRecord(project?.mcpServers) };
}

async function settingsServers(scope: SettingsScope, cwd: string): Promise<Record<string, McpServerConfig>> {
  let settings: ClaudeSettings;
  try {
    settings = await readSettings(scope, cwd);
  } catch {
    return {};
  }
  return serverRecord(settings.mcpServers);
}

/**
 * The MCP servers a session must hand to the engine itself (the SDK's
 * `mcpServers` option), because the engine would not load them on its own:
 *
 *  - Claudius's "user" and "local" scopes (`mcpServers` in `~/.claude/
 *    settings.json`, `~/.claude/mcp.json` and `.claude/settings.local.json`).
 *    The engine reads `mcpServers` from none of these files.
 *  - The terminal CLI's `~/.claude.json` servers (`claude mcp add`), when
 *    the session runs under an account profile. The profile points
 *    `CLAUDE_CONFIG_DIR` at its own directory, so the engine reads that
 *    directory's `.claude.json` instead.
 *
 * This only fills gaps. A name the engine loads itself (`.mcp.json`, or the
 * user/local servers of the `.claude.json` it reads) is left out, so those
 * keep their own config. Among the rest, local beats user, as in the CLI.
 * `engineConfigDir` is the session's `CLAUDE_CONFIG_DIR`, if it has one.
 */
export async function bridgedMcpServers(
  cwd: string,
  engineConfigDir: string | undefined,
): Promise<Record<string, McpServerConfig>> {
  const homeConfig = claudeGlobalConfigPath();
  const engineConfig = engineConfigDir ? join(engineConfigDir, ".claude.json") : homeConfig;
  const engineReadsHome = resolve(engineConfig) === resolve(homeConfig);

  const loadedByEngine = new Set<string>();
  const engineCli = await readCliMcpServers(engineConfig, cwd);
  for (const name of [...Object.keys(engineCli.user), ...Object.keys(engineCli.local)]) loadedByEngine.add(name);
  let projJson: McpJsonShape | null = null;
  try {
    projJson = await readJson<McpJsonShape>(projectMcpJsonPath(cwd));
  } catch {
    projJson = null;
  }
  for (const name of Object.keys(serverRecord(projJson?.mcpServers))) loadedByEngine.add(name);

  const homeCli = engineReadsHome ? { user: {}, local: {} } : await readCliMcpServers(homeConfig, cwd);
  let userJson: McpJsonShape | null = null;
  try {
    userJson = await readJson<McpJsonShape>(userMcpJsonPath());
  } catch {
    userJson = null;
  }
  // Lowest precedence first; a later source replaces an earlier one's entry.
  // `~/.claude/mcp.json` sits under settings.json, as in `listConfigured`.
  const layers = [
    homeCli.user,
    serverRecord(userJson?.mcpServers),
    await settingsServers("user", cwd),
    homeCli.local,
    await settingsServers("local", cwd),
  ];
  const out: Record<string, McpServerConfig> = {};
  for (const layer of layers) {
    for (const [name, cfg] of Object.entries(layer)) {
      if (!loadedByEngine.has(name)) out[name] = cfg;
    }
  }
  return out;
}

/**
 * CC 2.1.318 parity — "Fixed `claude mcp add` and `remove` writing the config
 * without its lock". Claudius's add / remove are read-modify-write on one
 * file with no serialization, so two overlapping requests (a double-submit,
 * two tabs) could each read the old file and the second write would drop the
 * first one's server. Serialize them per target file. This is an in-process
 * lock — it can't stop the engine (another process) from writing between our
 * read and write, the same limit the engine states for its own fix.
 */
// CC 2.1.330 — one per-file chain shared with every other settings writer
// (`withSettingsFileLock`), so an MCP add and a /settings save to the same
// settings.json no longer race each other either. Re-entrant, so the
// upsert's own `writeSettings` call inside it doesn't deadlock.
const withFileLock = withSettingsFileLock;

function mcpTargetFile(scope: McpScope, cwd: string): string {
  if (scope === "project") return projectMcpJsonPath(cwd);
  return pathFor(scope === "user" ? "user" : "local", cwd);
}

/**
 * Upsert a server in the chosen scope.
 *  - project → .mcp.json
 *  - user    → settings.json mcpServers
 *  - local   → settings.local.json mcpServers
 */
export async function upsertServer(
  scope: McpScope,
  cwd: string,
  name: string,
  config: McpServerConfig,
): Promise<void> {
  return withFileLock(mcpTargetFile(scope, cwd), () => upsertServerUnlocked(scope, cwd, name, config));
}

async function upsertServerUnlocked(
  scope: McpScope,
  cwd: string,
  name: string,
  config: McpServerConfig,
): Promise<void> {
  if (scope === "project") {
    const path = projectMcpJsonPath(cwd);
    const current = (await readJson<McpJsonShape>(path)) ?? {};
    if (hasTopLevelServers(current)) throw new McpJsonShapeError();
    current.mcpServers = { ...(current.mcpServers ?? {}), [name]: config };
    await writeJson(path, current);
    return;
  }
  const settingsScope = scope === "user" ? "user" : "local";
  const settings = await readSettings(settingsScope, cwd);
  const next = {
    ...settings,
    mcpServers: { ...(settings.mcpServers ?? {}), [name]: config } as Record<string, McpServerConfig>,
  };
  await writeSettings(settingsScope, cwd, next as Parameters<typeof writeSettings>[2]);
}

export async function removeServer(scope: McpScope, cwd: string, name: string): Promise<boolean> {
  return withFileLock(mcpTargetFile(scope, cwd), () => removeServerUnlocked(scope, cwd, name));
}

async function removeServerUnlocked(scope: McpScope, cwd: string, name: string): Promise<boolean> {
  if (scope === "project") {
    const path = projectMcpJsonPath(cwd);
    const current = await readJson<McpJsonShape>(path);
    if (!current?.mcpServers || !(name in current.mcpServers)) return false;
    delete current.mcpServers[name];
    await writeJson(path, current);
    return true;
  }
  const settingsScope = scope === "user" ? "user" : "local";
  const settings = await readSettings(settingsScope, cwd);
  const servers = settings.mcpServers as Record<string, unknown> | undefined;
  if (!servers || !(name in servers)) return false;
  delete servers[name];
  await writeSettings(settingsScope, cwd, settings);
  return true;
}
