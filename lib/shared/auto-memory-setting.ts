/**
 * CC 2.1.345 — "Fixed Claude still saving memories in an open conversation
 * after you turn auto-memory off".
 *
 * Claude Code treats `autoMemoryEnabled` as ON unless a settings file says
 * `false`. The /settings toggle used to read the key as `Boolean(value)` (so
 * an absent key showed "off" while memory was actually on) and unchecking
 * deleted the key (so turning it off left memory on).
 *
 * The toggle now writes an explicit boolean either way — `true` is a no-op at
 * User scope but is what lets a Project / Local tab override a lower file's
 * `false` — and reads a tab with no key as the value it inherits from the
 * lower-precedence files (user < project < local), defaulting to on.
 */

export type AutoMemoryScope = "user" | "project" | "local";

/** Lowest to highest precedence. */
const PRECEDENCE: readonly AutoMemoryScope[] = ["user", "project", "local"];

type ScopeSettings = { scope: AutoMemoryScope; settings: object };

/** Whether auto-memory is on for a settings value (absent ⇒ on). */
export function isAutoMemoryOn(value: unknown): boolean {
  return value !== false;
}

/** The `autoMemoryEnabled` value to store for a checked/unchecked toggle. */
export function autoMemoryValueFor(checked: boolean): boolean {
  return checked;
}

/**
 * What the toggle on `scope`'s tab should show: the tab's own (draft) value
 * when it sets one, else the nearest lower-precedence file's value, else on.
 */
export function effectiveAutoMemory(
  scope: AutoMemoryScope,
  scopes: readonly ScopeSettings[],
  draftValue: unknown,
): boolean {
  if (typeof draftValue === "boolean") return draftValue;
  for (let i = PRECEDENCE.indexOf(scope) - 1; i >= 0; i--) {
    const lower = scopes.find((s) => s.scope === PRECEDENCE[i]);
    const v = lower ? (lower.settings as Record<string, unknown>).autoMemoryEnabled : undefined;
    if (typeof v === "boolean") return v;
  }
  return isAutoMemoryOn(draftValue);
}
