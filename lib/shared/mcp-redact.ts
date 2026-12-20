/**
 * CC 2.1.346 — "Changed `claude mcp get` to hide secret header and
 * environment values, such as Authorization tokens; scripts that read them
 * now get [REDACTED]".
 *
 * Claudius's equivalent of `claude mcp get` is `GET /api/mcp`, which the /mcp
 * page renders as "Raw config". It used to send every configured server's
 * `headers` / `env` verbatim (and the live `mcpServerStatus()` config, which
 * carries the same records), so an `Authorization: Bearer …` token sat in
 * plaintext in the browser and in any script reading the route.
 *
 * Redaction is display-only: nothing in the UI writes a fetched `config`
 * back (the Add form builds a fresh config; Remove / Toggle / Reconnect go
 * by server name), and the engine reads configs from disk, never from this
 * response — so the real values are untouched where they're needed.
 *
 * Scope, matching the CLI line: every *value* under `headers` and `env` is
 * replaced (keys stay, so you can still see which header/variable is set).
 * Not touched:
 * - `headersHelper` — a command whose *output* is the secret; the command
 *   line itself is configuration, like `command` / `args`.
 * - `url`, `command`, `args` — CC doesn't redact them either. A secret
 *   inlined there (`?token=…`, `--api-key …`) is still shown; the fix for
 *   that is to move it into `env` / `headers`.
 */

/** The placeholder, in the CLI's own wording. */
export const MCP_REDACTED = "[REDACTED]";

/** Config fields whose every value is a secret-bearing string. */
const SECRET_RECORD_FIELDS = ["headers", "env"] as const;

function isPlainRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/**
 * Pure — returns a copy of an MCP server config with every `headers` / `env`
 * value replaced by `"[REDACTED]"`. Anything that isn't an object (or a
 * record field that isn't a plain object) passes through unchanged, so it's
 * safe on the SDK's untyped `McpServerStatus.config` (sdk, claudeai-proxy …).
 * Never mutates its input.
 */
export function redactMcpConfigSecrets<T>(config: T): T {
  if (!isPlainRecord(config)) return config;
  let out: Record<string, unknown> | null = null;
  for (const field of SECRET_RECORD_FIELDS) {
    const record = config[field];
    if (!isPlainRecord(record)) continue;
    out ??= { ...config };
    out[field] = Object.fromEntries(Object.keys(record).map((k) => [k, MCP_REDACTED]));
  }
  return (out ?? config) as T;
}

/**
 * Applies `redactMcpConfigSecrets` to the `config` of each entry in a list
 * (`configured[]` or the live `status[]`). Entries without a config, and
 * non-array input, pass through.
 */
export function redactMcpServerList<T>(list: T): T {
  if (!Array.isArray(list)) return list;
  return list.map((entry: unknown) =>
    isPlainRecord(entry) && "config" in entry
      ? { ...entry, config: redactMcpConfigSecrets(entry.config) }
      : entry,
  ) as T;
}
