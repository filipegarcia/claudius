/**
 * `/model` picker curation — Claude Code 2.1.243: "Added modelPicker
 * setting: curate the /model picker with an ordered, labeled list of
 * models (any id spelling, including Vertex/Bedrock ids), appended to or
 * replacing the built-in lineup."
 *
 * Claudius already has its own model list surfaces (`ModelPicker.tsx`,
 * `/api/models`, `/api/sessions/[id]/model`) built on the SDK's
 * `supportedModels()` (plus a couple of always-shown aliases). This module
 * is a pure post-process applied to whatever list those routes already
 * built, so curation composes with the existing augmentation logic instead
 * of replacing it.
 */
import type { ModelPickerSettings } from "./settings";
import { curatedPickerOptions, normalizeModelPicker } from "@/lib/shared/model-picker-settings";

/** Mirror of the SDK's `ModelInfo` shape — kept minimal, matches the routes' local type. */
export type CuratedModelInfo = {
  value: string;
  displayName: string;
  description: string;
  resolvedModel?: string;
  supportsEffort?: boolean;
  supportedEffortLevels?: Array<"low" | "medium" | "high" | "xhigh" | "max">;
  supportsAdaptiveThinking?: boolean;
  supportsFastMode?: boolean;
  supportsAutoMode?: boolean;
};

/** Subtitle for a curated row that sets no `description` of its own. */
export const CURATED_MODEL_DESCRIPTION = "Curated model (modelPicker setting).";

/**
 * Apply `modelPicker` curation to a model list.
 *
 * Reads the SDK's `{options, replaceBuiltInOptions}` shape (CC 2.1.345 —
 * Claudius used to read only its own `{mode, entries}` shape, so a real
 * `{options: [{model: "opusplan"}], replaceBuiltInOptions: true}` passed
 * through untouched and the opusplan row never showed). The legacy shape is
 * still honored via `normalizeModelPicker`.
 *
 *   - `replaceBuiltInOptions: true` — the Default row (`value: "default"`,
 *     the synthetic first row the engine and `/api/models`' static fallback
 *     both list), if the input has one, followed by ONLY the curated
 *     options in configured order. An option whose model already has a row
 *     reuses that row (so a live session's SDK metadata — effort levels,
 *     `resolvedModel` — survives), retitled by the option's label /
 *     description when given.
 *   - otherwise (append) — the original list with curated options
 *     appended, skipping any curated model already present (exact `value`
 *     match) so a curated row can't shadow a richer SDK entry.
 *
 * Unset settings (or append with no usable options) return `models`
 * unchanged. Nothing here filters aliases, so `opusplan` / `best` rows are
 * kept verbatim.
 */
export function applyModelPickerCuration(
  models: CuratedModelInfo[],
  picker: ModelPickerSettings | undefined,
): CuratedModelInfo[] {
  const normalized = normalizeModelPicker(picker);
  const options = curatedPickerOptions(normalized);

  if (normalized.replaceBuiltInOptions) {
    const byValue = new Map(models.map((m) => [m.value, m]));
    const defaults = models.filter((m) => m.value === "default");
    const seen = new Set(defaults.map((m) => m.value));
    const curated: CuratedModelInfo[] = [];
    for (const o of options) {
      if (seen.has(o.model)) continue;
      seen.add(o.model);
      const label = o.label?.trim();
      const description = o.description?.trim();
      const existing = byValue.get(o.model);
      curated.push(
        existing
          ? {
              ...existing,
              ...(label ? { displayName: label } : {}),
              ...(description ? { description } : {}),
            }
          : {
              value: o.model,
              displayName: label || o.model,
              description: description || CURATED_MODEL_DESCRIPTION,
            },
      );
    }
    return [...defaults, ...curated];
  }

  if (options.length === 0) return models;
  const existing = new Set(models.map((m) => m.value));
  const appended: CuratedModelInfo[] = [];
  for (const o of options) {
    if (existing.has(o.model)) continue;
    existing.add(o.model);
    appended.push({
      value: o.model,
      displayName: o.label?.trim() || o.model,
      description: o.description?.trim() || CURATED_MODEL_DESCRIPTION,
    });
  }
  return [...models, ...appended];
}
