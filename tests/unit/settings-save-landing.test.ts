import { describe, expect, test } from "vitest";

import {
  settingsSaveLanding,
  workspaceSwitchReseeds,
  type SettingsSaveState,
} from "@/lib/shared/settings-save-landing";

/**
 * The Settings page's save once its PUT lands (U21p13e, U21p13j, U21p13g):
 * what it applies depends on what the page holds by then.
 */
const W1 = "/Users/me/project";
const W2 = "/Users/me/other";

const start = (over: Partial<SettingsSaveState> = {}): SettingsSaveState => ({
  scope: "user",
  cwd: W1,
  draft: { model: "opus" },
  rawDraft: '{\n  "model": "sonnet"\n}',
  ...over,
});

describe("settingsSaveLanding", () => {
  test("nothing changed meanwhile: the save is the baseline and the page is clean", () => {
    const started = start();
    expect(settingsSaveLanding(started, { ...started })).toEqual({ baseline: true, clean: true });
  });

  test("U21p13e: an edit made while the save was in flight stays unsaved", () => {
    const started = start();
    // `update` makes a new draft object, even for the same keys and values.
    const edited = { ...started, draft: { ...started.draft } };
    expect(settingsSaveLanding(started, edited)).toEqual({ baseline: true, clean: false });
  });

  test("U21p13e: Raw JSON typed while the save was in flight stays unsaved", () => {
    const started = start();
    const typed = { ...started, rawDraft: '{\n  "model": "haiku"\n}' };
    expect(settingsSaveLanding(started, typed)).toEqual({ baseline: true, clean: false });
  });

  test("U21p13j: a scope-tab switch leaves the tab shown alone", () => {
    const started = start();
    for (const scope of ["project", "local"] as const) {
      expect(settingsSaveLanding(started, { ...started, scope })).toEqual({ baseline: false, clean: false });
    }
    // Back on the saved tab: the save is its baseline again, but the
    // switch re-seeded the draft, so `dirty` is left to the edits since.
    const back = { ...started, draft: {} };
    expect(settingsSaveLanding(started, back)).toEqual({ baseline: true, clean: false });
  });

  test("U21p13g: a Project or Local save that lands after a workspace switch applies nothing", () => {
    for (const scope of ["project", "local"] as const) {
      const started = start({ scope });
      expect(settingsSaveLanding(started, { ...started, cwd: W2 })).toEqual({ baseline: false, clean: false });
    }
  });

  test("the user file is the same one from every workspace", () => {
    const started = start({ scope: "user" });
    expect(settingsSaveLanding(started, { ...started, cwd: W2 })).toEqual({ baseline: true, clean: true });
  });
});

describe("workspaceSwitchReseeds", () => {
  test("U21p13g: a workspace switch drops the Project and Local edits, not the User one", () => {
    expect(workspaceSwitchReseeds("project")).toBe(true);
    expect(workspaceSwitchReseeds("local")).toBe(true);
    expect(workspaceSwitchReseeds("user")).toBe(false);
  });
});
