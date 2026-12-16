import { enabledPluginState } from "./enabled-plugin-value";

/**
 * Which plugin refs (`name@marketplace`) the `/plugins` page treats as
 * installed — i.e. hides the Available list's Install button for.
 *
 * CC 2.1.349 parity. Claude Code stopped auto-loading / auto-downloading a
 * plugin that is merely *enabled* in a project's `enabledPlugins` (when the
 * project declares its marketplace) — you now have to install it. Its VS Code
 * Plugins dialog was fixed at the same time to offer Install for a plugin
 * that is installed only for another project.
 *
 * Claudius had the matching bug: it counted every ref that appeared anywhere
 * — loaded by the engine, *enabled* in any settings scope, or required by the
 * org — as installed. A cloned repo whose `.claude/settings.json` enables a
 * plugin this machine never installed showed a green "installed" pill and no
 * Install button, leaving no way to install it from the UI.
 *
 * Now a ref counts as installed when:
 *   - the engine actually loaded it (the session's `reload_plugins` list), or
 *   - some scope explicitly turns it **off** — a disabled plugin is missing
 *     from the engine's loaded list but is almost always installed, and
 *     offering Install for it would just bounce off "already installed".
 *
 * Merely enabling it, a version list, or an org requirement no longer counts.
 */
export function installedPluginRefs(
  loaded: ReadonlyArray<{ name: string; source?: string }>,
  scopes: ReadonlyArray<{ enabledPlugins: Record<string, unknown> }>,
): Set<string> {
  const out = new Set<string>();
  for (const p of loaded) {
    const id = p.source ?? p.name;
    if (id.includes("@")) out.add(id);
  }
  for (const s of scopes) {
    for (const [id, value] of Object.entries(s.enabledPlugins)) {
      if (id.includes("@") && enabledPluginState(value) === "off") out.add(id);
    }
  }
  return out;
}

/**
 * True when the Installed list should flag a row as "enabled, not installed":
 * a live session reported its loaded plugins, the row is switched on in some
 * scope, yet the engine didn't load it. Without a live session the loaded
 * list is empty for an unrelated reason, so nothing is flagged.
 */
export function isEnabledButNotLoaded(input: {
  hasLiveList: boolean;
  loaded: boolean;
  enabledInAnyScope: number;
}): boolean {
  return input.hasLiveList && !input.loaded && input.enabledInAnyScope > 0;
}
