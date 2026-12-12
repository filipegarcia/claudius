/**
 * CC 2.1.345 — "Fixed Claude still saving memories in an open conversation
 * after you turn auto-memory off".
 *
 * Claude Code treats `autoMemoryEnabled` as ON unless a settings file says
 * `false`. The /settings toggle used to read the key as `Boolean(value)` (so
 * an absent key showed "off" while memory was actually on) and unchecking
 * deleted the key (so turning it off left memory on). The toggle now reads
 * absent as on and writes an explicit `false` when turned off; turning it
 * back on drops the key so the default applies again.
 */

/** Whether auto-memory is on for a settings value (absent ⇒ on). */
export function isAutoMemoryOn(value: unknown): boolean {
  return value !== false;
}

/** The `autoMemoryEnabled` value to store for a checked/unchecked toggle. */
export function autoMemoryValueFor(checked: boolean): false | undefined {
  return checked ? undefined : false;
}
