/**
 * CC 2.1.345 — "Fixed Claude still saving memories in an open conversation
 * after you turn auto-memory off".
 *
 * Claude Code treats `autoMemoryEnabled` as ON unless a settings file says
 * `false`. The /settings toggle used to read the key as `Boolean(value)` (so
 * an absent key showed "off" while memory was actually on) and unchecking
 * deleted the key (so turning it off left memory on).
 *
 * The toggle reads a tab with no key as the value it inherits from the
 * lower-precedence files (user < project < local), defaulting to on.
 * Unchecking writes `false`. Checking removes the key, unless the tab would
 * otherwise inherit `false` from a lower file — then it writes `true` to
 * override it. That keeps `true` out of User settings, where it does nothing,
 * and out of a checked-in Project file, where it would override teammates'
 * personal `false` for no reason.
 */

export type AutoMemoryScope = "user" | "project" | "local";

/** Lowest to highest precedence. */
const PRECEDENCE: readonly AutoMemoryScope[] = ["user", "project", "local"];

type ScopeSettings = { scope: AutoMemoryScope; settings: object };

/** Whether auto-memory is on for a settings value (absent ⇒ on). */
export function isAutoMemoryOn(value: unknown): boolean {
  return value !== false;
}

/**
 * The `autoMemoryEnabled` value to store for a checked/unchecked toggle, given
 * what the tab would show with no key of its own (`inherited`, i.e.
 * `effectiveAutoMemory(scope, scopes, undefined)`). `undefined` removes the key.
 */
export function autoMemoryValueFor(checked: boolean, inherited: boolean): boolean | undefined {
  if (!checked) return false;
  return inherited ? undefined : true;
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
