/**
 * CC 2.1.285 (G3) — the plugin options form. A plugin's `plugin.json` may
 * declare a `userConfig` schema (named options with type/title/description/
 * default/enum/sensitive); the chosen values persist under
 * `pluginConfigs.<pluginId>.options.<name>` in settings.json
 * (`pluginId` = `plugin@marketplace`). The sibling `.mcpServers` sub-key holds
 * per-MCP-server config and must be preserved across option edits.
 *
 * Sensitive options are NOT written to settings.json (the CLI routes them to
 * secure storage); the form renders them read-only. This module is the pure,
 * testable core: parse the manifest schema, read current values, and apply one
 * option edit while preserving everything else.
 */

export type PluginOptionType = "string" | "boolean" | "number" | "enum" | "array";
export type PluginOptionValue = string | number | boolean | string[];

export type PluginConfigOption = {
  name: string;
  type: PluginOptionType;
  title?: string;
  description?: string;
  default?: PluginOptionValue;
  /** Enum choices (present → `type` is "enum"). */
  options?: string[];
  /** Author-flagged secret — not persisted to settings.json. */
  sensitive?: boolean;
};

function isObject(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}
function str(v: unknown): string | undefined {
  return typeof v === "string" ? v : undefined;
}

/**
 * Parse a plugin manifest's `userConfig` map into a normalized option list.
 * An entry with a string `options` array becomes an `enum`; otherwise the
 * `type` maps to string/boolean/number/array, defaulting to string.
 */
export function parseUserConfig(manifest: unknown): PluginConfigOption[] {
  const uc = isObject(manifest) ? manifest.userConfig : undefined;
  if (!isObject(uc)) return [];
  const out: PluginConfigOption[] = [];
  for (const [name, raw] of Object.entries(uc)) {
    if (!isObject(raw)) continue;
    const enumOptions =
      Array.isArray(raw.options) && raw.options.every((x) => typeof x === "string")
        ? (raw.options as string[])
        : undefined;
    const t = raw.type;
    let type: PluginOptionType;
    if (enumOptions) type = "enum";
    else if (t === "boolean") type = "boolean";
    else if (t === "number" || t === "integer") type = "number";
    else if (t === "array") type = "array";
    else type = "string";
    const def = raw.default;
    out.push({
      name,
      type,
      title: str(raw.title),
      description: str(raw.description),
      default:
        typeof def === "string" || typeof def === "number" || typeof def === "boolean"
          ? def
          : Array.isArray(def) && def.every((x) => typeof x === "string")
            ? (def as string[])
            : undefined,
      options: enumOptions,
      sensitive: raw.sensitive === true,
    });
  }
  return out;
}

/** Current option VALUES for one plugin, from a `pluginConfigs` settings map. */
export function readPluginOptions(
  pluginConfigs: unknown,
  pluginId: string,
): Record<string, PluginOptionValue> {
  const entry = isObject(pluginConfigs) ? pluginConfigs[pluginId] : undefined;
  const opts = isObject(entry) ? entry.options : undefined;
  return isObject(opts) ? (opts as Record<string, PluginOptionValue>) : {};
}

/**
 * The value an option form control shows: the stored value when this plugin's
 * `options` map has one, else the manifest default.
 *
 * CC 2.1.295 parity — "Fixed plugin options named constructor or prototype
 * always reading as their default and never reloading the plugin when
 * edited". `values` is a plain JSON-parsed object, so `name in values` also
 * sees `Object.prototype` keys: an unset `constructor` (or `toString`,
 * `valueOf`, `hasOwnProperty`, …) option resolved to the inherited function
 * instead of its default — a boolean defaulting to true rendered unchecked
 * and a string rendered blank. Own keys only.
 */
export function currentOptionValue(
  values: Record<string, PluginOptionValue>,
  option: Pick<PluginConfigOption, "name" | "default">,
): PluginOptionValue | undefined {
  return Object.hasOwn(values, option.name) ? values[option.name] : option.default;
}

/**
 * CC 2.1.334 parity — "Fixed saving a plugin's options turning an untouched
 * list option into one string". An `array` (list) option is edited as one
 * comma-separated text field. These two helpers are its round trip:
 * `formatArrayOption` renders the current value (stored list or manifest
 * default) as `"a, b"`, and `parseArrayOptionInput` turns the edited text back
 * into a `string[]`. The form compares the field against
 * `formatArrayOption(current)` on blur so an untouched field never writes.
 *
 * Anything that isn't a string array (unset, or a plain string left behind by
 * the old bug) renders as `""`.
 */
export function formatArrayOption(v: unknown): string {
  return Array.isArray(v) && v.every((x) => typeof x === "string") ? v.join(", ") : "";
}

/**
 * Split comma-separated input into a list: trim each item and drop empty ones.
 * Returns `undefined` when nothing is left, so clearing the field clears the
 * option (back to the manifest default) rather than saving `[]`.
 */
export function parseArrayOptionInput(s: string): string[] | undefined {
  const items = s
    .split(",")
    .map((x) => x.trim())
    .filter((x) => x !== "");
  return items.length > 0 ? items : undefined;
}

/**
 * Set (or, with `value === undefined`, clear) one option for a plugin,
 * preserving every other plugin entry, this plugin's `mcpServers` sub-key and
 * any other fields, and pruning emptied containers. Returns the next
 * `pluginConfigs` map, or `undefined` when it would be empty (so the caller
 * drops the key).
 */
export function setPluginOption(
  pluginConfigs: unknown,
  pluginId: string,
  name: string,
  value: PluginOptionValue | undefined,
): Record<string, unknown> | undefined {
  const base = isObject(pluginConfigs) ? { ...pluginConfigs } : {};
  const entry = isObject(base[pluginId]) ? { ...(base[pluginId] as Record<string, unknown>) } : {};
  const options = isObject(entry.options) ? { ...(entry.options as Record<string, unknown>) } : {};
  if (value === undefined) delete options[name];
  else options[name] = value;
  if (Object.keys(options).length > 0) entry.options = options;
  else delete entry.options;
  if (Object.keys(entry).length > 0) base[pluginId] = entry;
  else delete base[pluginId];
  return Object.keys(base).length > 0 ? base : undefined;
}

/**
 * CC 2.1.336 — "Improved `/plugin` to stop offering Configure options for
 * plugin options whose one choice is already the default, unless the plugin
 * has command hooks".
 *
 * An enum option with exactly one choice that is also its default can only be
 * set to the value it already has, so the form offered a no-op select. It is
 * still offered when the plugin has command hooks: a hook script can read the
 * saved option from settings, so writing it explicitly can matter there.
 */
export function isOfferableOption(
  option: PluginConfigOption,
  ctx: { hasCommandHooks: boolean; values?: Record<string, PluginOptionValue> },
): boolean {
  if (ctx.hasCommandHooks) return true;
  if (option.type !== "enum" || option.options?.length !== 1) return true;
  if (option.default !== option.options[0]) return true;
  // A value already saved that isn't the default (say, a choice an older
  // version offered) keeps the option, so it can still be reset here.
  const saved = ctx.values && Object.hasOwn(ctx.values, option.name) ? ctx.values[option.name] : undefined;
  return saved !== undefined && saved !== option.default;
}

/** The options the Plugins page form should offer (see `isOfferableOption`). */
export function offerableOptions(
  options: readonly PluginConfigOption[] | undefined,
  hasCommandHooks: boolean | undefined,
  values?: Record<string, PluginOptionValue>,
): PluginConfigOption[] {
  return (options ?? []).filter((o) =>
    isOfferableOption(o, { hasCommandHooks: hasCommandHooks === true, values }),
  );
}

const HOOK_WALK_MAX_DEPTH = 6;

/**
 * Whether a hooks config holds at least one `type: "command"` hook. Accepts the
 * `hooks.json` file shape (`{ hooks: { Event: [{ matcher, hooks: [...] }] } }`)
 * as well as an inline manifest `hooks` object, by walking the tree for a hook
 * entry. Depth-capped; anything malformed reads as "no command hooks".
 */
export function hooksHaveCommand(config: unknown, depth = 0): boolean {
  if (depth > HOOK_WALK_MAX_DEPTH || config === null || typeof config !== "object") return false;
  if (Array.isArray(config)) return config.some((c) => hooksHaveCommand(c, depth + 1));
  const o = config as Record<string, unknown>;
  if (o.type === "command" && typeof o.command === "string") return true;
  return Object.values(o).some((v) => hooksHaveCommand(v, depth + 1));
}
