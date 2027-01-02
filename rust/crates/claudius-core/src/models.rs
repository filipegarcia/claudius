//! The model lists outside a session's own picker:
//! `lib/server/model-picker-curation.ts` (`applyModelPickerCuration`, shared
//! with `GET /api/sessions/:id/model`), the static fallback of
//! `app/api/models/route.ts`, and `app/api/models/probe/route.ts`
//! (`PROBE_CANDIDATES`, `probeOne`). The routes are `claudius-server`'s
//! `models.rs`. Also the SDK's `matchDeniedModels` (0.3.327 `m6`) behind
//! `matchManagedDeniedModels` (`lib/server/managed-model-policy.ts`), which
//! the session picker ORs with the local `deniedModels` check (R14j).
//!
//! The probe's only outside call is the `claude` CLI it spawns per model
//! (the CLI talks to the API), so the CLI binary is the boundary: tests
//! point it at the fake CLI. No HTTPS client is involved.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

use claudius_agent::{Options, Query, js};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::js_string::to_lower;

/// The description of a curated row.
pub const CURATED_DESCRIPTION: &str = "Curated model (modelPicker setting).";

/// One normalized `modelPicker.options[]` row (`lib/shared/model-picker-settings.ts`).
#[derive(Clone, Debug, PartialEq)]
pub struct ModelPickerOption {
    pub model: String,
    pub label: Option<Value>,
    pub description: Option<Value>,
}

/// Canonical (SDK) `modelPicker` shape produced by [`normalize_model_picker`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NormalizedModelPicker {
    pub options: Vec<ModelPickerOption>,
    pub replace_built_in_options: bool,
}

/// `normalizeModelPicker(value)` (`lib/shared/model-picker-settings.ts`):
/// accepts the SDK's `{options, replaceBuiltInOptions}` shape and the legacy
/// Claudius `{mode, entries}` shape. `options` wins when it is an array.
pub fn normalize_model_picker(value: Option<&Value>) -> NormalizedModelPicker {
    let Some(Value::Object(v)) = value else {
        return NormalizedModelPicker::default();
    };
    let replace_flag = v.get("replaceBuiltInOptions") == Some(&Value::Bool(true));
    if let Some(Value::Array(items)) = v.get("options") {
        let options = items
            .iter()
            .filter_map(|o| {
                let obj = o.as_object()?;
                let model = obj.get("model")?.as_str()?.to_owned();
                Some(ModelPickerOption {
                    model,
                    label: obj.get("label").cloned(),
                    description: obj.get("description").cloned(),
                })
            })
            .collect();
        return NormalizedModelPicker {
            options,
            replace_built_in_options: replace_flag,
        };
    }
    let options: Vec<ModelPickerOption> = v
        .get("entries")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|e| {
                    let obj = e.as_object()?;
                    let id = obj.get("id")?.as_str()?.to_owned();
                    let label = obj.get("label").filter(|l| js::truthy(l)).cloned();
                    Some(ModelPickerOption {
                        model: id,
                        label,
                        description: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let legacy_replace = v.get("mode").and_then(Value::as_str) == Some("replace")
        && options.iter().any(|o| !js::trim(&o.model).is_empty());
    NormalizedModelPicker {
        options,
        replace_built_in_options: replace_flag || legacy_replace,
    }
}

/// `curatedPickerOptions(picker)`: drop blank `model` rows, keeping the rest verbatim.
pub fn curated_picker_options(picker: NormalizedModelPicker) -> Vec<ModelPickerOption> {
    picker
        .options
        .into_iter()
        .filter(|o| !js::trim(&o.model).is_empty())
        .collect()
}

fn trimmed_option_field<'a>(v: Option<&'a Value>, field: &str) -> Result<&'a str, String> {
    match v {
        None | Some(Value::Null) => Ok(""),
        Some(Value::String(s)) => Ok(js::trim(s)),
        Some(_) => Err(format!("o.{field}?.trim is not a function")),
    }
}

/// `applyModelPickerCuration(models, picker)` (CC 2.1.345):
/// reads the SDK `{options, replaceBuiltInOptions}` shape and the legacy
/// `{mode, entries}` shape via [`normalize_model_picker`].
///
/// - `replaceBuiltInOptions: true`: keeps any `value: "default"` row(s),
///   followed by only the curated options in configured order (reusing an
///   existing row's metadata when the model is already in `models`, retitled
///   by `label`/`description` when given).
/// - otherwise (append): appends curated options whose `model` isn't already
///   present in `models` (deduping within `options` too).
pub fn apply_model_picker_curation(
    models: Vec<Value>,
    picker: Option<&Value>,
) -> Result<Vec<Value>, String> {
    let normalized = normalize_model_picker(picker);
    let replace = normalized.replace_built_in_options;
    let options = curated_picker_options(normalized);

    if replace {
        let mut by_value: HashMap<String, Value> = HashMap::new();
        let mut defaults: Vec<Value> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for m in models {
            match &m {
                Value::Null => {
                    return Err("Cannot read properties of null (reading 'value')".into());
                }
                Value::Object(o) => {
                    if let Some(Value::String(v)) = o.get("value") {
                        let is_default = v == "default";
                        by_value.insert(v.clone(), m.clone());
                        if is_default {
                            seen.insert(v.clone());
                            defaults.push(m);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut curated = Vec::with_capacity(options.len());
        for o in options {
            if !seen.insert(o.model.clone()) {
                continue;
            }
            let label = trimmed_option_field(o.label.as_ref(), "label")?;
            let description = trimmed_option_field(o.description.as_ref(), "description")?;
            if let Some(existing) = by_value.get(&o.model) {
                let mut row = existing.clone();
                if let Value::Object(obj) = &mut row {
                    if !label.is_empty() {
                        obj.insert("displayName".into(), json!(label));
                    }
                    if !description.is_empty() {
                        obj.insert("description".into(), json!(description));
                    }
                }
                curated.push(row);
            } else {
                curated.push(json!({
                    "value": o.model,
                    "displayName": if label.is_empty() { o.model.as_str() } else { label },
                    "description": if description.is_empty() { CURATED_DESCRIPTION } else { description },
                }));
            }
        }
        defaults.extend(curated);
        return Ok(defaults);
    }

    if options.is_empty() {
        return Ok(models);
    }
    let mut existing = HashSet::new();
    for m in &models {
        match m {
            Value::Null => return Err("Cannot read properties of null (reading 'value')".into()),
            Value::Object(o) => {
                if let Some(Value::String(v)) = o.get("value") {
                    existing.insert(v.clone());
                }
            }
            _ => {}
        }
    }
    let mut out = models;
    for o in options {
        if !existing.insert(o.model.clone()) {
            continue;
        }
        let label = trimmed_option_field(o.label.as_ref(), "label")?;
        let description = trimmed_option_field(o.description.as_ref(), "description")?;
        out.push(json!({
            "value": o.model,
            "displayName": if label.is_empty() { o.model.as_str() } else { label },
            "description": if description.is_empty() { CURATED_DESCRIPTION } else { description },
        }));
    }
    Ok(out)
}

/// `STATIC_FALLBACK`: the list `GET /api/models` serves when no live
/// session answers `supportedModels()`.
pub fn static_fallback() -> Vec<Value> {
    vec![
        json!({
            "value": "default",
            "displayName": "Default (recommended)",
            "description": "Whichever model the SDK currently advertises as default.",
        }),
        json!({
            "value": "sonnet",
            "displayName": "Sonnet",
            "description": "Latest Sonnet \u{2014} best for everyday tasks.",
        }),
        json!({
            "value": "haiku",
            "displayName": "Haiku",
            "description": "Latest Haiku \u{2014} fastest for quick answers.",
        }),
        json!({
            "value": "opus",
            "displayName": "Opus",
            "description": "Latest Opus \u{2014} deepest reasoning, slower.",
        }),
        json!({
            "value": "fable",
            // CC 2.1.321: the `fable` alias resolves to Fable 5.2.
            "displayName": "Fable 5.2",
            "description": "Most capable for your hardest and longest-running tasks. Uses your limits ~2\u{d7} faster than Opus.",
            "supportsEffort": true,
            "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
            "supportsAdaptiveThinking": true,
        }),
    ]
}

/// `ALWAYS_SHOWN_ALIASES` of `GET /api/sessions/:id/model`: rows the
/// session's picker shows even when the SDK leaves them out.
pub fn always_shown_aliases() -> Vec<Value> {
    vec![json!({
        "value": "fable",
        // CC 2.1.321: the `fable` alias resolves to Fable 5.2.
        "displayName": "Fable 5.2",
        "description": "Most capable for your hardest and longest-running tasks. Uses your limits ~2\u{d7} faster than Opus.",
        "supportsEffort": true,
        "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
        "supportsAdaptiveThinking": true,
    })]
}

/// `(m.<key> ?? "").toLowerCase()` for one row of the list.
fn lower_field(m: &Value, key: &str) -> Result<String, String> {
    let v = match m {
        Value::Null => return Err(format!("Cannot read properties of null (reading '{key}')")),
        Value::Object(o) => o.get(key),
        _ => None,
    };
    match v {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.to_lowercase()),
        Some(_) => Err(format!("(m.{key} ?? \"\").toLowerCase is not a function")),
    }
}

/// `listAlreadyCoversAlias(list, alias)`: a row whose lowercased `value`
/// or `displayName` contains the alias's value. Each row reads both fields
/// before the test, and the scan stops at the first match.
fn list_covers_alias(list: &[Value], alias_value: &str) -> Result<bool, String> {
    let needle = alias_value.to_lowercase();
    for m in list {
        let v = lower_field(m, "value")?;
        let d = lower_field(m, "displayName")?;
        if v.contains(&needle) || d.contains(&needle) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The list `GET /api/sessions/:id/model` answers, from the SDK's
/// `supportedModels()` (`None` is `undefined`): `[...sdkModels]` (an array's
/// items, a string's code points; anything else throws), each
/// [`always_shown_aliases`] row that the managed `deniedModels` policy allows
/// and the list doesn't cover yet, then [`apply_model_picker_curation`].
/// An alias is denied when the SDK's matcher says so
/// ([`match_managed_denied_models`], authoritative for `true` only) or the
/// local check does (`is_model_denied_by_managed`).
/// `Err` is the `TypeError` message the route answers 503 with.
pub fn session_model_list(
    sdk_models: Option<Value>,
    policy: &crate::managed_settings::ManagedModelPolicy,
    picker: Option<&Value>,
) -> Result<Vec<Value>, String> {
    let mut augmented = match sdk_models {
        Some(Value::Array(items)) => items,
        Some(Value::String(s)) => s.chars().map(|c| Value::String(c.into())).collect(),
        _ => return Err("sdkModels is not iterable".into()),
    };
    let aliases = always_shown_aliases();
    let values: Vec<&str> = aliases
        .iter()
        .map(|a| a["value"].as_str().expect("aliases have a value"))
        .collect();
    let sdk_denied = match_managed_denied_models(&values, policy.denied_models.as_deref());
    for (i, alias) in aliases.iter().enumerate() {
        let value = values[i];
        if sdk_denied[i]
            || crate::managed_settings::is_model_denied_by_managed(
                value,
                policy.denied_models.as_deref(),
                policy.available_models_match,
            )
        {
            continue;
        }
        if !list_covers_alias(&augmented, value)? {
            augmented.push(alias.clone());
        }
    }
    apply_model_picker_curation(augmented, picker)
}

/// `matchManagedDeniedModels(models, deniedModels)`: which of `models` the
/// managed `deniedModels` list blocks by the SDK's own entry rules
/// ([`match_denied_models`]). No list, an empty one, or no models is all
/// `false` without asking. The TS also degrades to all `false` when the SDK
/// call throws; the SDK documents that it never does, and the port can't.
pub fn match_managed_denied_models(models: &[&str], denied_models: Option<&[String]>) -> Vec<bool> {
    match denied_models {
        Some(denied) if !denied.is_empty() && !models.is_empty() => {
            match_denied_models(models, denied)
        }
        _ => vec![false; models.len()],
    }
}

// ---- `matchDeniedModels` (SDK 0.3.327 `m6`) ------------------------------------
//
// Only `denied` is ported: Claudius drops `warnings`. Every input here is a
// string, so the SDK's non-string paths (an ignored entry, a `false` model,
// a `models` that isn't a list) can't arise. The SDK's regexes have no `u`
// flag: `\d`, `[a-z]` and `/i` are ASCII-only, so the scans below are
// byte-wise on ASCII and never split a character.

/// `ua`: the families a bare entry names.
const MODEL_FAMILIES: [&str; 4] = ["sonnet", "opus", "haiku", "fable"];

/// `p6`: aliases whose model depends on the release and settings, so an
/// entry naming one blocks nothing (and nor does `default`).
const MODEL_ALIASES: [&str; 9] = [
    "sonnet",
    "opus",
    "haiku",
    "fable",
    "best",
    "sonnet[1m]",
    "opus[1m]",
    "fable[1m]",
    "opusplan",
];

/// `z0`: the cross-region prefixes of an `<prefix>.anthropic.claude-…` id.
const REGION_PREFIXES: [&str; 7] = ["us", "eu", "apac", "jp", "au", "us-gov", "global"];

/// `V3e`: a suffix that is only a speed / `-latest` tag, a date or a
/// version, so it isn't a trailer. A fixed pattern, never built from input.
static PLAIN_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:-fast|-latest)?(?:-v[0-9]{1,3}@[0-9]{8}|[-@][0-9]{8})?(?:-v[0-9]{1,3}(?::[0-9]{1,3})?)?$",
    )
    .expect("PLAIN_SUFFIX compiles")
});

/// `$k`: `s.replace(/\[(1|2)m\]/gi, "")`, one left-to-right pass, so a tag
/// the removal brings together (`[1[1m]m]`) stays.
fn strip_context_tags(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i..].len() >= 4
            && b[i] == b'['
            && matches!(b[i + 1], b'1' | b'2')
            && matches!(b[i + 2], b'm' | b'M')
            && b[i + 3] == b']'
        {
            i += 4;
            continue;
        }
        let c = s[i..].chars().next().expect("i is on a char boundary");
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// A model id as `ns` reads it: what `X3e` and the family test compare.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ModelId {
    family: String,
    major: u8,
    minor: Option<u8>,
    /// What follows the base when it isn't a plain suffix ([`PLAIN_SUFFIX`]).
    trailer: Option<String>,
}

/// `\d{1,2}(?!\d)` at `at`: a run of exactly one or two ASCII digits, as
/// `Number` reads it, and where it ends.
fn short_number(s: &str, at: usize) -> Option<(u8, usize)> {
    let run = s.get(at..)?.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=2).contains(&run) {
        return None;
    }
    Some((s[at..at + run].parse().ok()?, at + run))
}

/// `(?:-(\d{1,2})(?!\d))?` at `at`: the minor version, if there is one, and
/// where the match ends.
fn optional_minor(s: &str, at: usize) -> (Option<u8>, usize) {
    match s[at..]
        .starts_with('-')
        .then(|| short_number(s, at + 1))
        .flatten()
    {
        Some((minor, end)) => (Some(minor), end),
        None => (None, at),
    }
}

/// The length of the run of ASCII lowercase letters at the start of `s`.
fn lowercase_run(s: &str) -> usize {
    s.bytes().take_while(u8::is_ascii_lowercase).count()
}

/// `q3e(t)`: `claude-<family>-<major>[-<minor>]`, else the legacy
/// `claude-<major>[-<minor>]-<family>`, at the start of `t`. Returns
/// `(family, major, minor, base length)`.
fn model_id_base(t: &str) -> Option<(&str, u8, Option<u8>, usize)> {
    const CLAUDE: usize = "claude-".len();
    let rest = t.strip_prefix("claude-")?;
    let family = lowercase_run(rest);
    if family > 0 {
        // `/^claude-([a-z]+)-(\d{1,2})(?!\d)(?:-(\d{1,2})(?!\d))?/`
        if !rest[family..].starts_with('-') {
            return None;
        }
        let (major, end) = short_number(rest, family + 1)?;
        let (minor, end) = optional_minor(rest, end);
        return Some((&rest[..family], major, minor, CLAUDE + end));
    }
    // `/^claude-(\d{1,2})(?!\d)(?:-(\d{1,2})(?!\d))?-([a-z]+)/`
    let (major, end) = short_number(rest, 0)?;
    let (minor, end) = optional_minor(rest, end);
    let after = rest[end..].strip_prefix('-')?;
    let family = lowercase_run(after);
    if family == 0 {
        return None;
    }
    Some((&after[..family], major, minor, CLAUDE + end + 1 + family))
}

/// `/^(?:([a-z-]+)\.)?anthropic\.(claude-.*)$/` on `t` (which holds no line
/// terminator): the region prefix, if any, and the `claude-…` part.
fn split_provider(t: &str) -> Option<(Option<&str>, &str)> {
    const ANTHROPIC: &str = "anthropic.";
    let run = t
        .bytes()
        .take_while(|b| b.is_ascii_lowercase() || *b == b'-')
        .count();
    if run > 0 && t[run..].starts_with('.') {
        let rest = &t[run + 1..];
        if rest.starts_with("anthropic.claude-") {
            return Some((Some(&t[..run]), &rest[ANTHROPIC.len()..]));
        }
    }
    t.starts_with("anthropic.claude-")
        .then(|| (None, &t[ANTHROPIC.len()..]))
}

/// `ns(e)`: a Claude model id (bare, `<region>.anthropic.…`, or after the
/// last `/` of a path), with a trailing `[1m]` / `[2m]` dropped.
fn parse_model_id(e: &str) -> Option<ModelId> {
    let lowered = to_lower(js::trim(e));
    if lowered.is_empty() || lowered.chars().any(js::is_whitespace) {
        return None;
    }
    let mut t = lowered.as_str();
    if t.ends_with("[1m]") || t.ends_with("[2m]") {
        t = &t[..t.len() - 4];
    }
    if let Some(slash) = t.rfind('/') {
        t = &t[slash + 1..];
    }
    if let Some((region, rest)) = split_provider(t) {
        if region.is_some_and(|r| !REGION_PREFIXES.contains(&r)) {
            return None;
        }
        t = rest;
    }
    let (family, major, minor, base) = model_id_base(t)?;
    let suffix = &t[base..];
    if !suffix.is_empty() && !suffix.starts_with(['-', '@']) {
        return None;
    }
    Some(ModelId {
        family: family.to_owned(),
        major,
        minor,
        trailer: (!PLAIN_SUFFIX.is_match(suffix)).then(|| suffix.to_owned()),
    })
}

/// `nE(e).entry`: what one `deniedModels` entry blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DeniedEntry {
    /// A family name: every model of that family.
    Family(&'static str),
    /// A model id: that version in every spelling ([`id_blocks`]).
    Model(ModelId),
    /// Anything else: that exact (normalized) name.
    Literal(String),
}

/// `nE(e)`'s entry; `None` for one that blocks nothing (blank, or an alias
/// whose model depends on the release).
fn denied_entry(e: &str) -> Option<DeniedEntry> {
    let t = to_lower(js::trim(e));
    let n = js::trim(&strip_context_tags(&t)).to_owned();
    if n.is_empty() {
        return None;
    }
    if let Some(&family) = MODEL_FAMILIES.iter().find(|f| **f == n) {
        return Some(DeniedEntry::Family(family));
    }
    if MODEL_ALIASES.contains(&n.as_str()) || n == "default" {
        return None;
    }
    let id = parse_model_id(&n).or_else(|| {
        (!n.starts_with("claude-"))
            .then(|| parse_model_id(&format!("claude-{n}")))
            .flatten()
    });
    Some(match id {
        Some(id) => DeniedEntry::Model(id),
        None => DeniedEntry::Literal(n),
    })
}

/// `Q3e(e, t)`: `word` occurs in `hay` with no ASCII letter or digit on
/// either side.
fn contains_word(hay: &str, word: &str) -> bool {
    let b = hay.as_bytes();
    let mut from = 0;
    while let Some(off) = hay.get(from..).and_then(|h| h.find(word)) {
        let at = from + off;
        let end = at + word.len();
        if (at == 0 || !b[at - 1].is_ascii_alphanumeric())
            && (end == b.len() || !b[end].is_ascii_alphanumeric())
        {
            return true;
        }
        from = at + 1;
    }
    false
}

/// `X3e(entry, model)`: same family and major; the entry's minor, if it has
/// one, against the model's (none is 0); and the entry's trailer, if any, is
/// the model's or a `-` prefix of it.
fn id_blocks(entry: &ModelId, model: &ModelId) -> bool {
    if entry.family != model.family || entry.major != model.major {
        return false;
    }
    if entry.minor.is_some_and(|m| model.minor.unwrap_or(0) != m) {
        return false;
    }
    let Some(trailer) = &entry.trailer else {
        return true;
    };
    let have = model.trailer.as_deref().unwrap_or("");
    have == trailer || have.starts_with(&format!("{trailer}-"))
}

/// `eJe(entry, model, id)`.
fn entry_blocks(entry: &DeniedEntry, model: &str, id: Option<&ModelId>) -> bool {
    match entry {
        DeniedEntry::Literal(value) => model == value,
        DeniedEntry::Family(family) => {
            id.is_some_and(|id| id.family == *family) || contains_word(model, family)
        }
        DeniedEntry::Model(entry) => id.is_some_and(|id| id_blocks(entry, id)),
    }
}

/// `matchDeniedModels(models, deniedModels).denied`: for each model, in
/// order, whether some entry blocks it. A model is JS-trimmed, stripped of
/// its `[1m]` / `[2m]` tags and lower-cased first.
pub fn match_denied_models(models: &[&str], denied_models: &[String]) -> Vec<bool> {
    models
        .iter()
        .map(|model| {
            let model = to_lower(&strip_context_tags(js::trim(model)));
            let id = parse_model_id(&model);
            denied_models.iter().any(|e| {
                denied_entry(e).is_some_and(|entry| entry_blocks(&entry, &model, id.as_ref()))
            })
        })
        .collect()
}

/// One pinned model id the probe checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbeCandidate {
    pub value: &'static str,
    pub display_name: &'static str,
    pub description: &'static str,
}

const fn candidate(
    value: &'static str,
    display_name: &'static str,
    description: &'static str,
) -> ProbeCandidate {
    ProbeCandidate {
        value,
        display_name,
        description,
    }
}

/// `PROBE_CANDIDATES`, in the order the probe answers.
pub const PROBE_CANDIDATES: [ProbeCandidate; 15] = [
    // CC 2.1.321 made Fable 5.2 the default Fable (1M context).
    candidate(
        "claude-fable-5-2",
        "Fable 5.2",
        "Pinned to Fable 5.2. Most capable; 1M context, full effort tiers + adaptive thinking.",
    ),
    // Fable 5.1, prior generation since 2.1.321, keeps a row for
    // `/model claude-fable-5-1`.
    candidate(
        "claude-fable-5-1",
        "Fable 5.1",
        "Pinned to Fable 5.1 (prior generation). 1M context, full effort tiers + adaptive thinking.",
    ),
    candidate(
        "claude-fable-5",
        "Fable 5",
        "Pinned to Fable 5 (prior generation). Full effort tiers + adaptive thinking.",
    ),
    // CC 2.1.354 made Opus 5.6 the default Opus on most plans and providers
    // (1M context); probing reports unavailable on accounts without access.
    candidate(
        "claude-opus-5-6",
        "Opus 5.6",
        "Pinned to Opus 5.6. Deepest reasoning on complex, long-horizon tasks; 1M context.",
    ),
    // Opus 5.5, prior generation since 2.1.354.
    candidate(
        "claude-opus-5-5",
        "Opus 5.5",
        "Pinned to Opus 5.5 (prior generation). Deepest reasoning on complex, long-horizon tasks; 1M context.",
    ),
    candidate(
        "claude-opus-5",
        "Opus 5",
        "Pinned to Opus 5 (prior generation). Deep reasoning on complex, long-horizon tasks.",
    ),
    candidate(
        "claude-opus-4-8",
        "Opus 4.8",
        "Pinned to Opus 4.8 (prior generation). Deepest reasoning on complex, long-horizon tasks.",
    ),
    candidate("claude-opus-4-7", "Opus 4.7", "Pinned to Opus 4.7."),
    candidate("claude-opus-4-6", "Opus 4.6", "Pinned to Opus 4.6."),
    // CC 2.1.354 made Sonnet 5.6 the default Sonnet (1M context).
    candidate(
        "claude-sonnet-5-6",
        "Sonnet 5.6",
        "Pinned to Sonnet 5.6. Balanced speed and quality; 1M context.",
    ),
    // Sonnet 5.5, prior generation since 2.1.354.
    candidate(
        "claude-sonnet-5-5",
        "Sonnet 5.5",
        "Pinned to Sonnet 5.5 (prior generation). Balanced speed and quality; supports adaptive thinking + xhigh effort.",
    ),
    candidate(
        "claude-sonnet-5",
        "Sonnet 5",
        "Pinned to Sonnet 5 (prior generation). Balanced speed and quality; adaptive thinking + xhigh effort.",
    ),
    candidate(
        "claude-sonnet-4-6",
        "Sonnet 4.6",
        "Pinned to Sonnet 4.6. Balanced speed and quality; supports adaptive thinking.",
    ),
    candidate(
        "claude-haiku-5-5",
        "Haiku 5.5",
        "Pinned to Haiku 5.5. Fastest responses for lightweight tasks; 1M context.",
    ),
    candidate(
        "claude-haiku-4-5",
        "Haiku 4.5",
        "Pinned to Haiku 4.5 (prior generation). Fast responses for lightweight tasks.",
    ),
];

/// `PROBE_TIMEOUT_MS`: each probe's budget, spawn included.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// The one prompt each probe sends.
pub const PROBE_PROMPT: &str = "Reply with exactly: ok";

/// `probeOne`'s `query()` options: one turn, no transcript, the `default`
/// permission mode, and the advisor pinned to the probed model. No `cwd`
/// or `env`, so the CLI runs in this process's cwd and env, like the SDK's.
pub fn probe_options(model: &str, claude_bin: Option<PathBuf>) -> Options {
    Options {
        model: Some(model.to_owned()),
        max_turns: Some(1.0),
        persist_session: Some(false),
        permission_mode: Some("default".into()),
        settings: Some(js::stringify(
            &json!({"advisorModel": model, "disableAllHooks": true}),
        )),
        path_to_claude_code_executable: claude_bin,
        ..crate::commit_message::by_itself()
    }
}

/// What one SDK message decides, if anything: `(ok, error)`.
///
/// The first `assistant` message is `ok` unless its `error` is truthy. A
/// `result` with a truthy `is_error` fails with its `error` (unless
/// nullish), else `api_error_<status>` for a truthy `api_error_status`,
/// else its `subtype` (unless nullish), else `unknown_error`. Any other
/// `result` is `ok` when its `subtype` is falsy or `"success"`, and fails
/// with that `subtype` otherwise. Every other message is passed over.
pub fn probe_verdict(e: &Value) -> Option<(bool, Option<Value>)> {
    let present = |k: &str| e.get(k).filter(|v| !v.is_null());
    match e.get("type").and_then(Value::as_str) {
        Some("assistant") => match e.get("error").filter(|v| js::truthy(v)) {
            Some(error) => Some((false, Some(error.clone()))),
            None => Some((true, None)),
        },
        Some("result") => {
            if e.get("is_error").is_some_and(js::truthy) {
                let error = match present("error") {
                    Some(v) => v.clone(),
                    None => match e.get("api_error_status").filter(|v| js::truthy(v)) {
                        Some(status) => {
                            Value::String(format!("api_error_{}", js::to_string(Some(status))))
                        }
                        None => present("subtype")
                            .cloned()
                            .unwrap_or_else(|| json!("unknown_error")),
                    },
                };
                return Some((false, Some(error)));
            }
            let subtype = e.get("subtype");
            let ok = !subtype.is_some_and(js::truthy)
                || subtype.and_then(Value::as_str) == Some("success");
            Some((ok, (!ok).then(|| subtype.cloned()).flatten()))
        }
        _ => None,
    }
}

/// A probe's answer: the candidate's fields, `ok`, and `error` when set.
pub fn probe_result(c: &ProbeCandidate, ok: bool, error: Option<Value>) -> Value {
    let mut m = Map::new();
    m.insert("value".into(), json!(c.value));
    m.insert("displayName".into(), json!(c.display_name));
    m.insert("description".into(), json!(c.description));
    m.insert("ok".into(), json!(ok));
    if let Some(error) = error {
        m.insert("error".into(), error);
    }
    Value::Object(m)
}

/// `probeOne(candidate)`: a one-turn query on `candidate.value` that ends at
/// the first message [`probe_verdict`] decides on (a stream that ends
/// without one is `ok`). An error is `ok: false` with its message, or
/// `timed out` once `timeout` passes. The query is closed afterwards either
/// way, which stops its CLI, and the probe waits for it to exit, at most 2 s
/// ([`QueryHandle::finish`](claudius_agent::QueryHandle::finish)): the TS
/// `return` out of `for await` awaits the SDK's cleanup, and after the
/// timeout's abort its stream ends then too.
pub async fn probe_one(
    c: &ProbeCandidate,
    claude_bin: Option<PathBuf>,
    timeout: Duration,
) -> Value {
    let mut query: Option<Query> = None;
    let run = async {
        let q = query.insert(
            Query::spawn_prompt(PROBE_PROMPT, probe_options(c.value, claude_bin))
                .await
                .map_err(|e| e.to_string())?,
        );
        while let Some(msg) = q.next().await {
            if let Some(verdict) = probe_verdict(&msg.map_err(|e| e.to_string())?) {
                return Ok(verdict);
            }
        }
        Ok((true, None))
    };
    let outcome = tokio::time::timeout(timeout, run).await;
    if let Some(q) = query {
        q.handle().finish().await;
    }
    match outcome {
        Ok(Ok((ok, error))) => probe_result(c, ok, error),
        Ok(Err(message)) => probe_result(c, false, Some(Value::String(message))),
        Err(_) => probe_result(c, false, Some(json!("timed out"))),
    }
}

/// The probe route's `results`: every candidate at once, in candidate
/// order. A probe that panics is `probe threw unexpectedly`, like a
/// rejected `probeOne` in `Promise.allSettled`.
pub async fn probe_all(claude_bin: Option<PathBuf>) -> Vec<Value> {
    let tasks: Vec<_> = PROBE_CANDIDATES
        .iter()
        .map(|c| tokio::spawn(probe_one(c, claude_bin.clone(), PROBE_TIMEOUT)))
        .collect();
    let mut results = Vec::with_capacity(tasks.len());
    for (c, task) in PROBE_CANDIDATES.iter().zip(tasks) {
        results.push(
            task.await.unwrap_or_else(|_| {
                probe_result(c, false, Some(json!("probe threw unexpectedly")))
            }),
        );
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::managed_settings::ManagedModelPolicy;

    /// CC 2.1.283 (E13): a managed `deniedModels` entry hides the
    /// always-shown alias. Without a policy the alias is appended unless the
    /// SDK list already covers it.
    #[test]
    fn always_shown_alias_respects_managed_denied_models() {
        let sdk = json!([{"value": "default", "displayName": "Default"}]);
        let open = ManagedModelPolicy {
            denied_models: None,
            available_models_match: "prefix",
            did_not_load: vec![],
        };
        let values = |v: Vec<Value>| -> Vec<String> {
            v.iter()
                .map(|m| m["value"].as_str().unwrap().to_owned())
                .collect()
        };
        let list = |sdk: &Value, policy: &ManagedModelPolicy| {
            values(session_model_list(Some(sdk.clone()), policy, None).unwrap())
        };
        assert_eq!(list(&sdk, &open), ["default", "fable"]);
        // R14j: the SDK's matcher (a `[1m]` / `[2m]` tag anywhere is
        // ignored) is OR'd with the local check, which knows no tags.
        for denied in [
            "fable",
            " FABLE ",
            "claude-fable",
            "fable[1m]",
            "FABLE[2M]",
            "fa[1m]ble",
            "claude-fable-5",
        ] {
            let policy = ManagedModelPolicy {
                denied_models: Some(vec![denied.into()]),
                available_models_match: "exact",
                did_not_load: vec![],
            };
            let want: &[&str] = if denied.starts_with("claude-") {
                &["default", "fable"]
            } else {
                &["default"]
            };
            assert_eq!(list(&sdk, &policy), want, "deniedModels [{denied:?}]");
        }
        let covered = json!([{"value": "claude-fable-5-1", "displayName": "Fable 5.1"}]);
        assert_eq!(list(&covered, &open), ["claude-fable-5-1"]);
        let by_name = json!([{"value": "x", "displayName": "My FABLE"}]);
        assert_eq!(list(&by_name, &open), ["x"]);
        // A row read before the match throws; one after it is never read.
        let bad = json!([{"value": "fable"}, {"value": 5}]);
        assert_eq!(
            session_model_list(Some(bad.clone()), &open, None),
            Ok(bad.as_array().unwrap().clone())
        );
        let bad = json!([{"value": "fable", "displayName": 5}]);
        assert_eq!(
            session_model_list(Some(bad), &open, None),
            Err("(m.displayName ?? \"\").toLowerCase is not a function".into())
        );
        let bad = json!([{"value": "x", "displayName": 5}, {"value": "fable"}]);
        assert_eq!(
            session_model_list(Some(bad), &open, None),
            Err("(m.displayName ?? \"\").toLowerCase is not a function".into())
        );
        assert_eq!(
            session_model_list(None, &open, None),
            Err("sdkModels is not iterable".into())
        );
    }

    /// tests/unit/managed-model-policy-0.3.323.test.ts, third case:
    /// `matchManagedDeniedModels` maps the matcher's answer per model (a mock
    /// gives `[true, false]` there; the real rules give the same here) and
    /// is all `false` without a list. Its rejected-call case has no
    /// counterpart: the SDK's matcher never throws, and this one can't.
    #[test]
    fn managed_denied_models_map_the_matcher() {
        let a = vec!["a".to_owned()];
        assert_eq!(
            match_managed_denied_models(&["a", "b"], Some(&a)),
            [true, false]
        );
        assert_eq!(match_managed_denied_models(&["a"], None), [false]);
        assert_eq!(
            match_managed_denied_models(&["a", "b"], Some(&[])),
            [false, false]
        );
        assert!(match_managed_denied_models(&[], Some(&a)).is_empty());
    }

    /// The SDK matcher's entry rules (`nE` / `eJe`), one example each.
    /// `tests/managed_model_policy_golden.rs` replays the breadth.
    #[test]
    fn denied_model_entry_rules() {
        let m = |model: &str, entry: &str| match_denied_models(&[model], &[entry.to_owned()])[0];
        // A family blocks its ids and any name holding it as a word.
        assert!(m("claude-3-opus-20240229", "Opus[1m]"));
        assert!(m("my-opus-proxy", "opus"));
        assert!(!m("opusplan", "opus"));
        // Blank entries and release-dependent aliases block nothing, even
        // one that a tag's removal puts together.
        for e in ["", " [2M] ", "best", "default", "opusplan", "opus[1[1m]m]"] {
            assert!(!m("opus", e) && !m("best", e) && !m("default", e), "{e:?}");
        }
        // A model id blocks that version in every spelling. A missing minor
        // is 0 on the model's side and "any" on the entry's.
        assert!(m("us.anthropic.claude-opus-4-1-20250805-v1:0", "opus-4-1"));
        assert!(m("claude-opus-4-20250514", "claude-opus-4-0"));
        assert!(!m("claude-opus-4-1", "claude-opus-4-0"));
        assert!(m("claude-opus-4-1", "claude-opus-4"));
        assert!(m("claude-3-5-sonnet-20241022", "3-5-sonnet"));
        assert!(!m("xx.anthropic.claude-opus-4", "claude-opus-4"));
        // A trailer matches whole or up to a `-`.
        assert!(m("claude-opus-4-5-thinking-x", "claude-opus-4-5-thinking"));
        assert!(!m("claude-opus-4-5-thinkingx", "claude-opus-4-5-thinking"));
        // Anything else is that exact name, trimmed and lower-cased.
        assert!(m("claude-opus-4.5", " Claude-Opus-4.5 "));
        assert!(!m("claude-opus-4-5", "claude-opus-4.5"));
        assert!(!m("my-proxy-model-2", "my-proxy-model"));
    }

    /// tests/unit/managed-model-policy-0.3.323.test.ts, first two cases:
    /// `didNotLoad` rides beside the policy and warns; without unloaded kinds
    /// it's `false` (empty here) and nothing is logged.
    #[test]
    fn did_not_load_rides_the_policy_and_warns() {
        let source: Map<String, Value> =
            serde_json::from_value(json!({"deniedModels": ["opus"]})).unwrap();
        let policy = ManagedModelPolicy {
            did_not_load: vec!["profile"],
            ..crate::managed_settings::model_policy_from(Some(&source))
        };
        assert_eq!(policy.denied_models, Some(vec!["opus".to_owned()]));
        assert_eq!(
            policy.did_not_load_warning().as_deref(),
            Some(
                "[managed-model-policy] machine policy source(s) did not load (profile); \
                 managed deniedModels may be incomplete"
            )
        );
        let two = ManagedModelPolicy {
            did_not_load: vec!["registry", "file"],
            ..policy.clone()
        };
        assert!(
            two.did_not_load_warning()
                .unwrap()
                .contains(" did not load (registry, file); ")
        );
        let clean = crate::managed_settings::model_policy_from(None);
        assert!(clean.did_not_load.is_empty());
        assert_eq!(clean.did_not_load_warning(), None);
    }

    #[test]
    fn verdicts_follow_probe_one() {
        let v = |m: Value| probe_verdict(&m);
        assert_eq!(v(json!({"type": "system"})), None);
        assert_eq!(v(json!(5)), None);
        assert_eq!(v(json!({"type": "assistant"})), Some((true, None)));
        assert_eq!(
            v(json!({"type": "assistant", "error": "x"})),
            Some((false, Some(json!("x"))))
        );
        assert_eq!(
            v(json!({"type": "result", "is_error": true, "subtype": null})),
            Some((false, Some(json!("unknown_error"))))
        );
        assert_eq!(
            v(
                json!({"type": "result", "is_error": true, "error": null, "api_error_status": 0, "subtype": ""})
            ),
            Some((false, Some(json!(""))))
        );
        assert_eq!(
            v(json!({"type": "result", "subtype": "success"})),
            Some((true, None))
        );
        assert_eq!(
            v(json!({"type": "result", "subtype": "error_max_turns"})),
            Some((false, Some(json!("error_max_turns"))))
        );
    }

    /// A spawn that fails settles as that error, without waiting out the
    /// timeout.
    #[tokio::test]
    async fn a_missing_binary_fails_at_once() {
        let started = std::time::Instant::now();
        let got = probe_one(
            &PROBE_CANDIDATES[0],
            Some("/nonexistent/claudius-models-unit/claude".into()),
            Duration::from_secs(30),
        )
        .await;
        assert_eq!(got["ok"], false);
        assert!(
            got["error"].as_str().unwrap().contains("not found at"),
            "{got}"
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn model_picker_curation_sdk_shape_and_legacy_fallback() {
        let base = vec![
            json!({"value": "default", "displayName": "Default", "description": "Default desc"}),
            json!({"value": "sonnet", "displayName": "Sonnet", "description": "Sonnet desc", "supportsEffort": true}),
            json!({"value": "opus", "displayName": "Opus", "description": "Opus desc"}),
        ];

        // CC 2.1.345: SDK shape with replaceBuiltInOptions keeps default + curated options
        // and reuses existing row metadata (e.g. supportsEffort) while allowing label/description override.
        let picker = json!({
            "options": [
                {"model": "opusplan", "label": "Opus Plan", "description": "Plan with Opus"},
                {"model": "sonnet", "label": "My Sonnet"},
                {"model": "opusplan"}
            ],
            "replaceBuiltInOptions": true
        });
        let got = apply_model_picker_curation(base.clone(), Some(&picker)).unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[0]["value"], "default");
        assert_eq!(got[1]["value"], "opusplan");
        assert_eq!(got[1]["displayName"], "Opus Plan");
        assert_eq!(got[1]["description"], "Plan with Opus");
        assert_eq!(got[2]["value"], "sonnet");
        assert_eq!(got[2]["displayName"], "My Sonnet");
        assert_eq!(got[2]["description"], "Sonnet desc");
        assert_eq!(got[2]["supportsEffort"], true);

        // SDK shape append mode: skips models already present and dedupes curated options.
        let append_picker = json!({
            "options": [
                {"model": "sonnet", "label": "Ignored"},
                {"model": "opusplan"},
                {"model": "opusplan", "label": "Dup"}
            ]
        });
        let got = apply_model_picker_curation(base.clone(), Some(&append_picker)).unwrap();
        assert_eq!(got.len(), 4);
        assert_eq!(got[3]["value"], "opusplan");
        assert_eq!(got[3]["displayName"], "opusplan");
        assert_eq!(got[3]["description"], CURATED_DESCRIPTION);

        // Legacy {mode: "replace", entries: [...]} still works and keeps Default.
        let legacy_replace = json!({
            "mode": "replace",
            "entries": [{"id": "opusplan", "label": "Legacy Opus Plan"}]
        });
        let got = apply_model_picker_curation(base.clone(), Some(&legacy_replace)).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0]["value"], "default");
        assert_eq!(got[1]["value"], "opusplan");
        assert_eq!(got[1]["displayName"], "Legacy Opus Plan");

        // Legacy {mode: "replace"} with no usable entries is a no-op.
        let legacy_empty = json!({"mode": "replace", "entries": [{"id": "   "}]});
        let got = apply_model_picker_curation(base.clone(), Some(&legacy_empty)).unwrap();
        assert_eq!(got.len(), 3);
    }
}
