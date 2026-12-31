//! CC 2.1.345 / 2.1.34x parity (`lib/shared/model-picker-settings.ts` and
//! `app/settings/page.tsx` `dropBlankModelPickerRows`): normalizes both SDK
//! `{options, replaceBuiltInOptions}` and legacy `{mode, entries}` shapes,
//! keeps legacy empty `mode: "replace"` a no-op, warns in the editor when
//! replace has no non-blank models, and drops blank SDK rows at save time.

use serde_json::{Map, Value};

/// Amber warning shown in the `modelPicker` editor when replace mode has no
/// non-blank models (`app/settings/page.tsx`).
pub const MODEL_PICKER_REPLACE_EMPTY_WARNING: &str =
    "Replace with no models leaves only Default in /model — add a model or switch to Append.";

/// One `modelPicker.options[]` row — mirrors `Settings.modelPicker.options[]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelPickerOption {
    pub model: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub behaves_as: Option<String>,
}

/// The canonical (SDK) shape every reader works from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NormalizedModelPicker {
    pub options: Vec<ModelPickerOption>,
    pub replace_built_in_options: bool,
}

/// Normalize a raw `modelPicker` value (SDK shape, legacy shape, or junk) to
/// the SDK shape. `options` wins when present; otherwise legacy `entries`
/// map to options (`id` → `model`) and `mode: "replace"` →
/// `replace_built_in_options: true` — but only when at least one entry has a
/// non-blank id (a legacy replace with no models was a no-op, not "Default
/// only"). Blank-model rows are kept here so the editor can render them while
/// typing; [`curated_picker_options`] drops them for the model list.
pub fn normalize_model_picker(value: Option<&Value>) -> NormalizedModelPicker {
    let Some(obj) = value.and_then(Value::as_object) else {
        return NormalizedModelPicker::default();
    };
    if let Some(opts) = obj.get("options").and_then(Value::as_array) {
        let options = opts
            .iter()
            .filter_map(|o| {
                let map = o.as_object()?;
                let model = map.get("model")?.as_str()?.to_owned();
                Some(ModelPickerOption {
                    model,
                    label: map.get("label").and_then(Value::as_str).map(str::to_owned),
                    description: map
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    behaves_as: map
                        .get("behavesAs")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                })
            })
            .collect();
        return NormalizedModelPicker {
            options,
            replace_built_in_options: obj.get("replaceBuiltInOptions") == Some(&Value::Bool(true)),
        };
    }
    let options: Vec<ModelPickerOption> = obj
        .get("entries")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| {
                    let map = e.as_object()?;
                    let id = map.get("id")?.as_str()?.to_owned();
                    let label = map
                        .get("label")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    Some(ModelPickerOption {
                        model: id,
                        label,
                        description: None,
                        behaves_as: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let legacy_replace = obj.get("mode").and_then(Value::as_str) == Some("replace")
        && options.iter().any(|o| !o.model.trim().is_empty());
    NormalizedModelPicker {
        options,
        replace_built_in_options: obj.get("replaceBuiltInOptions") == Some(&Value::Bool(true))
            || legacy_replace,
    }
}

/// The options that become model-list rows: blank `model` values dropped.
pub fn curated_picker_options(picker: &NormalizedModelPicker) -> Vec<&ModelPickerOption> {
    picker
        .options
        .iter()
        .filter(|o| !o.model.trim().is_empty())
        .collect()
}

/// Whether a normalized picker has `replace_built_in_options` set with no
/// non-blank models.
pub fn replace_is_empty(picker: &NormalizedModelPicker) -> bool {
    picker.replace_built_in_options && curated_picker_options(picker).is_empty()
}

/// Whether the Settings page `modelPicker` editor should show the empty-replace
/// warning (`replaceIsEmpty`, page.tsx:2065), for either shape.
pub fn is_replace_empty_for_editor(value: Option<&Value>) -> bool {
    replace_is_empty(&normalize_model_picker(value))
}

/// What the `modelPicker` editor edits: the SDK shape, its `options` the rows
/// of [`normalize_model_picker`] in order. A value in that shape keeps every
/// field it has, of a row and of its own; a legacy `{mode, entries}` one is
/// rewritten (`commit`, page.tsx:2069).
pub fn editable(value: Option<&Value>) -> Map<String, Value> {
    if let Some(obj) = value.and_then(Value::as_object)
        && obj.get("options").is_some_and(Value::is_array)
    {
        let mut next = obj.clone();
        if let Some(Value::Array(options)) = next.get_mut("options") {
            options.retain(|o| o.get("model").is_some_and(Value::is_string));
        }
        return next;
    }
    let picker = normalize_model_picker(value);
    let options = picker
        .options
        .into_iter()
        .map(|o| {
            let mut row = Map::new();
            row.insert("model".to_owned(), Value::String(o.model));
            if let Some(label) = o.label {
                row.insert("label".to_owned(), Value::String(label));
            }
            Value::Object(row)
        })
        .collect();
    let mut next = Map::new();
    next.insert("options".to_owned(), Value::Array(options));
    if picker.replace_built_in_options {
        next.insert("replaceBuiltInOptions".to_owned(), Value::Bool(true));
    }
    next
}

fn is_blank_sdk_option(o: &Value) -> bool {
    o.as_object()
        .and_then(|m| m.get("model"))
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim().is_empty())
}

/// Save-time cleanup for the `modelPicker` editor: drop blank rows
/// (`{model: ""}` from "+ Add model" never filled in) so the engine never sees
/// an empty model id. Only touches an SDK-shape `options` array that actually
/// has a blank row; a legacy `{mode, entries}` value is left as-is.
pub fn drop_blank_model_picker_rows(settings: &Value) -> Value {
    let Some(root) = settings.as_object() else {
        return settings.clone();
    };
    let Some(picker) = root.get("modelPicker").and_then(Value::as_object) else {
        return settings.clone();
    };
    let Some(options) = picker.get("options").and_then(Value::as_array) else {
        return settings.clone();
    };
    if !options.iter().any(is_blank_sdk_option) {
        return settings.clone();
    }
    let filtered: Vec<Value> = options
        .iter()
        .filter(|o| !is_blank_sdk_option(o))
        .cloned()
        .collect();
    let mut next: Map<String, Value> = root.clone();
    if filtered.is_empty() && picker.get("replaceBuiltInOptions") != Some(&Value::Bool(true)) {
        next.shift_remove("modelPicker");
    } else {
        let mut next_picker = picker.clone();
        next_picker.insert("options".to_owned(), Value::Array(filtered));
        next.insert("modelPicker".to_owned(), Value::Object(next_picker));
    }
    Value::Object(next)
}
