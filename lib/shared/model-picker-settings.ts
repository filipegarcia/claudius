/**
 * The `modelPicker` setting's shape, plus a normalizer shared by the server
 * curation (`lib/server/model-picker-curation.ts`) and the Settings page's
 * catalog editor (`app/settings/page.tsx`).
 *
 * CC 2.1.345 — "Fixed an opusplan row from the modelPicker setting not
 * showing in /model". Claudius's own model of this setting had drifted from
 * the SDK's: it read `{mode, entries: [{id, label}]}`, while the SDK's
 * `Settings.modelPicker` (sdk.d.ts) is `{options: [{model, label?,
 * description?, behavesAs?}], replaceBuiltInOptions?}`. A real setting like
 * `{options: [{model: "opusplan"}], replaceBuiltInOptions: true}` therefore
 * passed through curation untouched and the opusplan row never showed. The
 * SDK shape is now canonical; the legacy `{mode, entries}` shape is still
 * READ (so settings files written by older Claudius builds keep working)
 * but never written.
 */

/** One `modelPicker.options[]` row — mirrors the SDK's `Settings.modelPicker.options[]`. */
export type ModelPickerOption = {
  /** Alias ("opus", "opusplan"), Anthropic id, or provider-format id — taken verbatim. */
  model: string;
  /** Row title. Defaults to the model name. */
  label?: string;
  /** Row subtitle. Defaults to a generic description. */
  description?: string;
  /** Known model id whose client-side handling applies to an unknown model. Passed through untouched. */
  behavesAs?: string;
};

/**
 * The SDK's `Settings.modelPicker` shape, plus the legacy Claudius-only
 * `{mode, entries}` fields kept as a read-only fallback.
 */
export type ModelPickerSettings = {
  options?: ModelPickerOption[];
  /** When true, the picker shows only the Default row and `options`; otherwise `options` follow the built-in lineup. */
  replaceBuiltInOptions?: boolean;
  /** @deprecated Legacy Claudius shape (pre-CC 2.1.345 fix) — read-only fallback, never written. */
  mode?: "append" | "replace";
  /** @deprecated Legacy Claudius shape (pre-CC 2.1.345 fix) — read-only fallback, never written. */
  entries?: { id: string; label?: string }[];
};

/** The canonical (SDK) shape every reader works from. */
export type NormalizedModelPicker = {
  options: ModelPickerOption[];
  replaceBuiltInOptions: boolean;
};

/**
 * Normalize a raw `modelPicker` value (SDK shape, legacy shape, or junk) to
 * the SDK shape. `options` wins when present; otherwise legacy `entries`
 * map to options (`id` → `model`) and `mode: "replace"` →
 * `replaceBuiltInOptions: true` — but only when at least one entry has a
 * non-blank id (a legacy replace with no models was a no-op, not "Default
 * only"). Non-object rows are dropped; blank-model
 * rows are KEPT here (the editor needs them while the user is typing) —
 * {@link curatedPickerOptions} drops them for the model list.
 */
export function normalizeModelPicker(value: unknown): NormalizedModelPicker {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    return { options: [], replaceBuiltInOptions: false };
  }
  const v = value as ModelPickerSettings;
  if (Array.isArray(v.options)) {
    return {
      options: v.options.filter(
        (o): o is ModelPickerOption => Boolean(o) && typeof o === "object" && typeof o.model === "string",
      ),
      replaceBuiltInOptions: v.replaceBuiltInOptions === true,
    };
  }
  const entries = Array.isArray(v.entries) ? v.entries : [];
  const options = entries
    .filter((e) => Boolean(e) && typeof e === "object" && typeof e.id === "string")
    .map((e) => (e.label ? { model: e.id, label: e.label } : { model: e.id }));
  // The old editor saved `{mode: "replace"}` as soon as the mode was picked,
  // before any row was added, and the old curation treated a replace with no
  // (non-blank) entries as a no-op. Honor that: a legacy replace only
  // replaces the built-in lineup when it names at least one model.
  const legacyReplace =
    v.mode === "replace" && options.some((o) => o.model.trim().length > 0);
  return {
    options,
    replaceBuiltInOptions: v.replaceBuiltInOptions === true || legacyReplace,
  };
}

/** The options that become model-list rows: blank `model` values dropped (the rest stay verbatim). */
export function curatedPickerOptions(picker: NormalizedModelPicker): ModelPickerOption[] {
  return picker.options.filter((o) => o.model.trim().length > 0);
}
