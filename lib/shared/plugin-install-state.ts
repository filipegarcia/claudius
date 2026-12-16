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
 * With a live loaded list (`live`), a ref counts as installed when:
 *   - the engine actually loaded it (the session's `reload_plugins` list),
 *   - it is present but switched off — an explicit `false` / version-list
 *     entry in some scope, or disabled by the org — so it's missing from the
 *     loaded list for a reason that isn't "not installed", or
 *   - it failed to load (`pluginErrors`): the load-error card explains it,
 *     and offering Install would contradict that card.
 * Merely enabling it (or the org requiring it) no longer counts.
 *
 * Without a live list (no session yet, session gone, reload failed) nothing
 * is known about install state, so it keeps the old reading — anything a
 * settings scope or the org mentions counts as installed — rather than
 * offering Install for every plugin the user already has.
 */
export function installedPluginRefs(input: {
  live: boolean;
  loaded: ReadonlyArray<{ name: string; source?: string }>;
  scopes: ReadonlyArray<{ enabledPlugins: Record<string, unknown> }>;
  managedPlugins?: Readonly<Record<string, boolean>>;
  pluginErrors?: ReadonlyArray<{ plugin: string }>;
}): Set<string> {
  const out = new Set<string>();
  const add = (id: string) => {
    if (id.includes("@")) out.add(id);
  };
  for (const p of input.loaded) add(p.source ?? p.name);
  for (const s of input.scopes) {
    for (const [id, value] of Object.entries(s.enabledPlugins)) {
      const state = enabledPluginState(value);
      if (!input.live || state !== "on") add(id);
    }
  }
  for (const [id, decision] of Object.entries(input.managedPlugins ?? {})) {
    if (!input.live || decision === false) add(id);
  }
  for (const e of input.pluginErrors ?? []) add(e.plugin);
  return out;
}
