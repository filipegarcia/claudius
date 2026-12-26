/**
 * What the Settings page's save does once `settings.save` resolves `true`,
 * and what a workspace switch drops. Kept apart from `app/settings/page.tsx`
 * so the rules can be unit tested.
 *
 * The page keeps one draft, one baseline and one `dirty` flag, all for the
 * scope tab showing. A save `await`s a PUT, so by the time it lands the user
 * may have:
 *
 *  - edited the draft or typed in Raw JSON (U21p13e). The landed save is
 *    still the next patch's baseline, but the newer edit hasn't been saved:
 *    clearing `dirty` let the read-back re-seed over it, and the edit was
 *    lost.
 *  - switched scope tabs (U21p13j). The page's one baseline and `dirty` then
 *    belong to the other tab, so an edit there read as saved and its next
 *    save diffed against the first tab's file.
 *  - switched workspaces during a Project or Local save (U21p13g). That
 *    file is the old workspace's; the one showing is another.
 *
 * So the save records what it started from, and the page compares that with
 * what it holds when the save lands.
 */

import type { SettingsScope } from "@/lib/server/settings";

/** What the page held when a save started, and again when it landed. */
export type SettingsSaveState = {
  /** The scope tab showing. */
  scope: SettingsScope;
  /** The workspace the page reads (`useActiveCwd()`). */
  cwd: string | null;
  /**
   * The Form's draft. Compared by identity: each edit makes a new object
   * (`update`), and so does each re-seed.
   */
  draft: object;
  /** The Raw JSON box's text. */
  rawDraft: string;
};

/**
 * What a save that landed applies to the page. `baseline`: the document it
 * wrote is the next patch's baseline. `clean`: clear `dirty`.
 *
 * Both need the saved file to be the one showing: the same scope tab, and for
 * Project or Local the same workspace (the user file is the same one from
 * every workspace). `clean` also needs the draft and the Raw JSON text to be
 * the ones that were saved, so an edit made while the save was in flight
 * stays an unsaved edit.
 */
export function settingsSaveLanding(
  started: SettingsSaveState,
  now: SettingsSaveState,
): { baseline: boolean; clean: boolean } {
  const sameFile =
    now.scope === started.scope && (started.scope === "user" || now.cwd === started.cwd);
  if (!sameFile) return { baseline: false, clean: false };
  return { baseline: true, clean: now.draft === started.draft && now.rawDraft === started.rawDraft };
}

/**
 * Whether a workspace switch re-seeds the page from the scope's file
 * (U21p13g): the Project and Local files are the workspace's, so an unsaved
 * edit there belongs to the workspace left. The user file is the same one
 * from every workspace, so its edit stays.
 */
export function workspaceSwitchReseeds(scope: SettingsScope): boolean {
  return scope !== "user";
}
