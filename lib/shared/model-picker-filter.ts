/**
 * CC 2.1.334 parity — "Added a search box to /model when the list has more
 * than 25 models, matching names and model IDs."
 *
 * Curated `modelPicker.options` in append mode and LLM-gateway catalogs can
 * push the picker well past a screenful. Above this many rows the
 * ModelPicker shows a search box; at or below it the list stays as-is.
 */
export const MODEL_SEARCH_THRESHOLD = 25;

/** Whether a list of `count` models gets a search box (strictly more than 25). */
export function needsModelSearch(count: number): boolean {
  return count > MODEL_SEARCH_THRESHOLD;
}

/**
 * Case-insensitive substring match on a row's display name OR its model id —
 * the row's `value`, or for an alias row (`opus`, `sonnet`) the full id it
 * resolves to (`resolvedModel`, e.g. `claude-opus-5-5`). An empty / whitespace-only query returns the input unchanged
 * (same array reference), so callers can filter unconditionally.
 *
 * Plain `includes` — never a RegExp — so a query like `(a+)+$` is literal.
 */
export function filterModels<
  T extends { value: string; displayName?: string | null; resolvedModel?: string | null },
>(
  models: readonly T[],
  query: string,
): readonly T[] {
  const q = query.trim().toLowerCase();
  if (!q) return models;
  return models.filter(
    (m) =>
      (m.displayName ?? "").toLowerCase().includes(q) ||
      m.value.toLowerCase().includes(q) ||
      (m.resolvedModel ?? "").toLowerCase().includes(q),
  );
}
