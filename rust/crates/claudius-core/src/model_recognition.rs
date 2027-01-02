//! `lib/shared/model-recognition.ts` (CC 2.1.316, CC 2.1.323): the warning
//! for a `/model <id>` switch to an id Claude Code doesn't recognize, whose
//! context window auto-compact then assumes (1M since CC 2.1.323, 200K while
//! `CLAUDE_CODE_DISABLE_1M_CONTEXT` is set). The engine only warns from its
//! own terminal `/model`; Claudius runs `/model <id>` itself, so the server
//! decides with these helpers and rides the text on the `model_changed`
//! broadcast and the `POST /api/sessions/:id/model` reply
//! (`Session::set_model`, U21c1).
//!
//! "Recognized" is deliberately generous, as in the TS: a model alias, a
//! `supportedModels()` row (`value` or `resolvedModel`), a key or value of
//! the merged `settings.modelOverrides`, or a Claude family id of any version
//! whose family token starts the id or follows a provider-wrapper boundary
//! (`.` `/` `:` `@`). Only ids outside all of those warn.
//!
//! [`warning_for_cwd`] is `Session.unrecognizedModelWarningFor`
//! (lib/server/session.ts): the process env under each settings layer's
//! `env` block, and the layers (user < project < local) merged shallowly,
//! both with JS object semantics ([`JsObject`]: an assigned `__proto__`
//! becomes the object's prototype, whose keys the gates read too).
//!
//! JS semantics mirrored: `trim` (U+FEFF, not U+0085), `toLowerCase`,
//! regexes without the `u` flag (`\d`, `\b` and `/i` are ASCII), `Number()`
//! for the numeric gates, `toFixed` for the window, and the `TypeError`s a
//! malformed catalog row or a `null` settings file throws ([`Thrown`]).

use std::sync::LazyLock;

use claudius_agent::js;
use regex::Regex;
use serde_json::{Map, Value};

use crate::model_id::{ends_with_one_m_tag, strip_one_m_tag};
use crate::settings::{self, Scope};

/// `UNKNOWN_MODEL_WINDOW_DOCS_URL`: the docs anchor the engine links (`fIo`
/// in the 2.1.316 bundle), which the notice puts behind
/// [`UNKNOWN_MODEL_WINDOW_LINK_TEXT`].
pub const UNKNOWN_MODEL_WINDOW_DOCS_URL: &str = "https://code.claude.com/docs/en/model-config#correct-the-window-for-a-gateway-or-custom-model-id";

/// `UNKNOWN_MODEL_WINDOW_LINK_TEXT`: the warning's words the notice links.
pub const UNKNOWN_MODEL_WINDOW_LINK_TEXT: &str = "set the window";

/// `UNKNOWN_MODEL_ASSUMED_WINDOW`: what auto-compact assumes for an id it
/// doesn't know (CC 2.1.323 raised it from 200K).
pub const UNKNOWN_MODEL_ASSUMED_WINDOW: f64 = 1_000_000.0;

/// `UNKNOWN_MODEL_ASSUMED_WINDOW_NO_1M`: the same while
/// `CLAUDE_CODE_DISABLE_1M_CONTEXT` is set.
pub const UNKNOWN_MODEL_ASSUMED_WINDOW_NO_1M: f64 = 200_000.0;

/// What the TS throws on the way to the warning (a `TypeError`): `setModel`
/// rejects, so its route answers Next's empty 500. The text approximates
/// V8's message, for the log only.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("TypeError: {0}")]
pub struct Thrown(pub &'static str);

/// A plain JS object as `{ ...process.env }` and `Object.assign` build it:
/// its own properties, and the object an assigned `__proto__` made its
/// prototype, whose keys a property read finds when the object lacks them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JsObject {
    own: Map<String, Value>,
    proto: Proto,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Proto {
    /// `Object.prototype`, or an array (whose only keys are indices and
    /// `length`, none of which the gates read). Either way the `__proto__`
    /// setter is on the chain.
    #[default]
    Object,
    /// `null`: no setter on the chain.
    Null,
    /// An object from JSON (its own prototype `Object.prototype`).
    Json(Map<String, Value>),
}

impl JsObject {
    /// An object whose own properties are `own` (a parsed JSON object, or
    /// the process env).
    pub fn from_map(own: Map<String, Value>) -> JsObject {
        JsObject {
            own,
            proto: Proto::Object,
        }
    }

    /// `{ ...env }` of string pairs: `process.env`'s copy.
    pub fn from_env<K, V>(env: impl IntoIterator<Item = (K, V)>) -> JsObject
    where
        K: Into<String>,
        V: Into<String>,
    {
        JsObject::from_map(
            env.into_iter()
                .map(|(k, v)| (k.into(), Value::String(v.into())))
                .collect(),
        )
    }

    /// `{ ...process.env }` of this process (names and values that aren't
    /// UTF-8 read lossily).
    pub fn process_env() -> JsObject {
        JsObject::from_env(std::env::vars_os().map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        }))
    }

    /// `obj[key]`: the own property, else the prototype's (a JSON object's
    /// own keys; `Object.prototype` has none of the keys read here).
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.own.get(key).or(match &self.proto {
            Proto::Json(m) => m.get(key),
            Proto::Object | Proto::Null => None,
        })
    }

    /// `obj[key] = value` ([[Set]]). `__proto__` that isn't an own key and
    /// reaches `Object.prototype`'s setter makes an object (or `null`) the
    /// prototype and ignores anything else; when the chain holds a
    /// `__proto__` data property instead (a prototype from JSON with that
    /// key) or ends in `null`, it is an own key like any other.
    pub fn set(&mut self, key: &str, value: Value) {
        if key == "__proto__" && !self.own.contains_key(key) {
            let setter = match &self.proto {
                Proto::Object => true,
                Proto::Json(m) => !m.contains_key(key),
                Proto::Null => false,
            };
            if setter {
                match value {
                    Value::Object(m) => self.proto = Proto::Json(m),
                    Value::Array(_) => self.proto = Proto::Object,
                    Value::Null => self.proto = Proto::Null,
                    _ => {}
                }
                return;
            }
        }
        self.own.insert(key.to_owned(), value);
    }

    /// `Object.assign(obj, source)` for a source spread from JSON: its keys
    /// in JS order (array indices first).
    pub fn assign(&mut self, source: &Map<String, Value>) {
        for (k, v) in js::own_keys_order(source) {
            self.set(k, v.clone());
        }
    }
}

/// `unknownModelAssumedWindow(env)`.
pub fn unknown_model_assumed_window(env: &JsObject) -> f64 {
    if env_on(env.get("CLAUDE_CODE_DISABLE_1M_CONTEXT")) {
        UNKNOWN_MODEL_ASSUMED_WINDOW_NO_1M
    } else {
        UNKNOWN_MODEL_ASSUMED_WINDOW
    }
}

/// `MODEL_ALIASES`.
const MODEL_ALIASES: [&str; 8] = [
    "default", "opus", "sonnet", "haiku", "fable", "mythos", "best", "opusplan",
];

// Fixed patterns, never built from input. Without the `u` flag a JS `\d`
// and `\b` are ASCII; each is anchored at the start of the id or at a
// provider-wrapper boundary (`.` `/` `:` `@`).

/// `CLAUDE_FAMILY_VERSION`, `/(?:^|[./:@])claude-(?:opus|sonnet|haiku|fable|mythos)-\d/`.
static CLAUDE_FAMILY_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[./:@])claude-(?:opus|sonnet|haiku|fable|mythos)-[0-9]")
        .expect("CLAUDE_FAMILY_VERSION compiles")
});

/// `BARE_FAMILY_VERSION`, `/(?:^|[./:@])(?:opus|sonnet|haiku|fable|mythos)-\d/`.
static BARE_FAMILY_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[./:@])(?:opus|sonnet|haiku|fable|mythos)-[0-9]")
        .expect("BARE_FAMILY_VERSION compiles")
});

/// `LEGACY_CLAUDE`,
/// `/(?:^|[./:@])claude-(?:\d+(?:[-.]\d+)?-(?:opus|sonnet|haiku)\b|instant\b|[12](?:\.\d)?$)/`.
static LEGACY_CLAUDE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:^|[./:@])claude-(?:[0-9]+(?:[-.][0-9]+)?-(?:opus|sonnet|haiku)(?-u:\b)|instant(?-u:\b)|[12](?:\.[0-9])?$)",
    )
    .expect("LEGACY_CLAUDE compiles")
});

/// `sameId(a, bare)`.
fn same_id(a: &str, bare: &str) -> bool {
    strip_one_m_tag(a).to_lowercase() == bare
}

/// `models?.some((m) => sameId(m.value, bare) || (!!m.resolvedModel &&
/// sameId(m.resolvedModel, bare)))`. A list that isn't an array, a row
/// that isn't an object with a string `value`, or a truthy `resolvedModel`
/// that isn't a string throws once the scan reaches it.
fn catalog_lists(models: Option<&Value>, bare: &str) -> Result<bool, Thrown> {
    let rows = match models {
        None | Some(Value::Null) => return Ok(false),
        Some(Value::Array(rows)) => rows,
        Some(_) => return Err(Thrown("models?.some is not a function")),
    };
    for m in rows {
        let value = match m {
            Value::Null => return Err(Thrown("Cannot read properties of null (reading 'value')")),
            Value::Object(row) => row.get("value"),
            _ => None,
        };
        let Some(Value::String(value)) = value else {
            return Err(Thrown("model.trim is not a function"));
        };
        if same_id(value, bare) {
            return Ok(true);
        }
        match m.get("resolvedModel") {
            Some(r) if js::truthy(r) => {
                let Value::String(r) = r else {
                    return Err(Thrown("model.trim is not a function"));
                };
                if same_id(r, bare) {
                    return Ok(true);
                }
            }
            _ => {}
        }
    }
    Ok(false)
}

/// `isRecognizedModel(id, models, modelOverrides)`. `None` (a non-string
/// id) and a blank id are recognized: there's nothing to warn about.
pub fn is_recognized_model(
    id: Option<&str>,
    models: Option<&Value>,
    model_overrides: Option<&Value>,
) -> Result<bool, Thrown> {
    let Some(id) = id.filter(|id| !js::trim(id).is_empty()) else {
        return Ok(true);
    };
    let bare = strip_one_m_tag(id).to_lowercase();
    if MODEL_ALIASES.contains(&bare.as_str()) {
        return Ok(true);
    }
    if catalog_lists(models, &bare)? {
        return Ok(true);
    }
    // `modelOverrides && typeof modelOverrides === "object"`: an object or
    // an array (its entries are its indices).
    if let Some(overrides @ (Value::Object(_) | Value::Array(_))) = model_overrides {
        for (from, to) in js::entries(overrides) {
            if same_id(&from, &bare) || to.as_str().is_some_and(|to| same_id(to, &bare)) {
                return Ok(true);
            }
        }
    }
    Ok(CLAUDE_FAMILY_VERSION.is_match(&bare)
        || BARE_FAMILY_VERSION.is_match(&bare)
        || LEGACY_CLAUDE.is_match(&bare))
}

/// `envOn(v)`: a string that trims to `1`, `true`, `yes` or `on` (ASCII
/// case-insensitive).
fn env_on(v: Option<&Value>) -> bool {
    let Some(Value::String(v)) = v else {
        return false;
    };
    let v = js::trim(v);
    ["1", "true", "yes", "on"]
        .iter()
        .any(|on| v.eq_ignore_ascii_case(on))
}

/// `positiveNumber(v)`: a finite number above 0, or a string whose
/// `Number(v.trim())` is.
fn positive_number(v: Option<&Value>) -> bool {
    let n = match v {
        Some(Value::String(s)) => js::to_number(js::trim(s)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        _ => return false,
    };
    n.is_finite() && n > 0.0
}

/// `perModel[model]` for a `modelSettings` that is an object or an array:
/// an own key (an array's by index). What `Object.prototype` answers for a
/// name like `__proto__` or `toString` has no `autoCompactWindow`.
fn own_entry<'a>(per_model: &'a Value, model: &str) -> Option<&'a Value> {
    match per_model {
        Value::Object(m) => m.get(model),
        Value::Array(items) => js::array_index(model).and_then(|i| items.get(i as usize)),
        _ => None,
    }
}

/// `unknownModelWarningSuppressed(model, env, settings)`: the engine's
/// gates. No warning while `CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT`,
/// `DISABLE_AUTO_COMPACT` or `DISABLE_COMPACT` is on, a window is
/// configured (`CLAUDE_CODE_AUTO_COMPACT_WINDOW`, `CLAUDE_CODE_MAX_CONTEXT_TOKENS`,
/// `autoCompactWindow`, `modelSettings.<model>.autoCompactWindow`), or
/// auto-compact is off (`autoCompactEnabled: false`).
pub fn unknown_model_warning_suppressed(
    model: &str,
    env: &JsObject,
    settings: Option<&JsObject>,
) -> bool {
    if env_on(env.get("CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT")) {
        return true;
    }
    if env_on(env.get("DISABLE_AUTO_COMPACT")) || env_on(env.get("DISABLE_COMPACT")) {
        return true;
    }
    if positive_number(env.get("CLAUDE_CODE_AUTO_COMPACT_WINDOW"))
        || positive_number(env.get("CLAUDE_CODE_MAX_CONTEXT_TOKENS"))
    {
        return true;
    }
    let Some(s) = settings else {
        return false;
    };
    if s.get("autoCompactEnabled") == Some(&Value::Bool(false)) {
        return true;
    }
    if positive_number(s.get("autoCompactWindow")) {
        return true;
    }
    let entry = s
        .get("modelSettings")
        .and_then(|per_model| own_entry(per_model, model));
    matches!(entry, Some(Value::Object(e)) if positive_number(e.get("autoCompactWindow")))
}

/// `displayModelId(model)`, the engine's `ef`: only id-safe characters
/// (ASCII letters and digits, `._:/@[]-`), capped at 128 with `…`.
fn display_model_id(model: &str) -> String {
    let cleaned: String = model
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "._:/@[]-".contains(*c))
        .collect();
    if cleaned.is_empty() {
        return "(unrecognized model name)".into();
    }
    // ASCII only, so bytes are UTF-16 units.
    if cleaned.len() > 128 {
        format!("{}\u{2026}", &cleaned[..128])
    } else {
        cleaned
    }
}

/// `n.toFixed(1)`: the exact value rounded to one place, a tie going to the
/// larger magnitude (`String(n)` from `1e21` up).
pub(crate) fn to_fixed_1(n: f64) -> String {
    let (sign, a) = if n < 0.0 { ("-", -n) } else { ("", n + 0.0) };
    if !a.is_finite() || a >= 1e21 {
        return format!("{sign}{}", js::number_to_string(a));
    }
    // A tie is `a = j / 4` with `j` odd: exact, so round half up by hand.
    // Rust's `{:.1}` rounds the exact value too, but a tie to even.
    let quarters = a * 4.0;
    let body = if quarters.fract() == 0.0 && quarters % 2.0 == 1.0 {
        let tenths = (quarters as u128 * 5).div_ceil(2);
        format!("{}.{}", tenths / 10, tenths % 10)
    } else {
        format!("{a:.1}")
    };
    format!("{sign}{body}")
}

/// `compactTokens(n)`, the engine's compact count (`200000` → `200k`):
/// `+(n / 1e6).toFixed(1)` printed as a JS number.
fn compact_tokens(n: f64) -> String {
    let compact = |scaled: f64, unit: &str| {
        format!(
            "{}{unit}",
            js::number_to_string(js::to_number(&to_fixed_1(scaled)))
        )
    };
    if n >= 1_000_000.0 {
        compact(n / 1_000_000.0, "m")
    } else if n >= 1_000.0 {
        compact(n / 1_000.0, "k")
    } else {
        js::number_to_string(n)
    }
}

/// `unknownModelWarningText(model, window)`: the engine's `i6n` wording,
/// with "Update Claudius" (Claudius bundles the engine) and the docs URL
/// left to the notice's [`UNKNOWN_MODEL_WINDOW_LINK_TEXT`] link.
pub fn unknown_model_warning_text(model: &str, window: f64) -> String {
    format!(
        "Claude Code doesn't recognize the model \"{}\", so it assumes a context window of {} tokens. Update Claudius, or {UNKNOWN_MODEL_WINDOW_LINK_TEXT}.",
        display_model_id(model),
        compact_tokens(window),
    )
}

/// `unknownModelWarning({model, models, env, settings})`: the warning for a
/// `/model <id>` switch, or `None`. A blank id has none; nor does a
/// `[1m]`-tagged one, whose 1M opt-in the engine honours, unless
/// `CLAUDE_CODE_DISABLE_1M_CONTEXT` turns the opt-in off.
pub fn unknown_model_warning(
    model: Option<&str>,
    models: Option<&Value>,
    env: &JsObject,
    settings: Option<&JsObject>,
) -> Result<Option<String>, Thrown> {
    let Some(model) = model.filter(|m| !js::trim(m).is_empty()) else {
        return Ok(None);
    };
    if ends_with_one_m_tag(js::trim(model)) && !env_on(env.get("CLAUDE_CODE_DISABLE_1M_CONTEXT")) {
        return Ok(None);
    }
    let overrides = settings.and_then(|s| s.get("modelOverrides"));
    if is_recognized_model(Some(model), models, overrides)? {
        return Ok(None);
    }
    if unknown_model_warning_suppressed(model, env, settings) {
        return Ok(None);
    }
    Ok(Some(unknown_model_warning_text(
        model,
        unknown_model_assumed_window(env),
    )))
}

/// `Session.unrecognizedModelWarningFor(model, models)` for a session in
/// `cwd`, with `process_env` as `process.env`. Reads the user, project and
/// local settings (one that doesn't read or parse counts as `{}`); each
/// layer's `env` block is `Object.assign`ed over the env and the rest over
/// the merged settings, in that order. A layer that is a literal `null`
/// throws (`const { env, ...rest } = null`).
pub fn warning_for_cwd(
    cwd: &str,
    model: Option<&str>,
    models: Option<&Value>,
    process_env: JsObject,
) -> Result<Option<String>, Thrown> {
    let Some(model) = model.filter(|m| !m.is_empty()) else {
        return Ok(None);
    };
    let (env, merged) = merge_layers(cwd, process_env)?;
    unknown_model_warning(Some(model), models, &env, Some(&merged))
}

/// [`warning_for_cwd`] of the value `setModel` got as it came (U21c1a: the
/// route hands over any JSON value). `if (!model) return null` lets only a
/// truthy one through; a truthy non-string still merges the settings (so a
/// `null` layer throws), then `unknownModelWarning`'s `typeof model !==
/// "string"` answers `null`.
pub fn warning_for_cwd_value(
    cwd: &str,
    model: Option<&Value>,
    models: Option<&Value>,
    process_env: JsObject,
) -> Result<Option<String>, Thrown> {
    match model {
        Some(Value::String(m)) => warning_for_cwd(cwd, Some(m), models, process_env),
        Some(m) if js::truthy(m) => merge_layers(cwd, process_env).map(|_| None),
        _ => Ok(None),
    }
}

/// `unrecognizedModelWarningFor`'s merge: `(env, settings)`, or the throw of
/// a literal `null` layer.
fn merge_layers(cwd: &str, process_env: JsObject) -> Result<(JsObject, JsObject), Thrown> {
    let layers = [Scope::User, Scope::Project, Scope::Local]
        .map(|scope| settings::read_settings_raw(scope, cwd).unwrap_or_default());
    let mut merged = JsObject::default();
    let mut env = process_env;
    for (layer, literal_null) in &layers {
        if *literal_null {
            return Err(Thrown("Cannot destructure 'layer' as it is null."));
        }
        let mut rest = settings::spread(layer);
        let layer_env = rest.shift_remove("env");
        merged.assign(&rest);
        // `layerEnv && typeof layerEnv === "object"`.
        if let Some(layer_env @ (Value::Object(_) | Value::Array(_))) = &layer_env {
            env.assign(&settings::spread(layer_env));
        }
    }
    Ok((env, merged))
}

#[cfg(test)]
mod tests {
    //! The TS unit tests (tests/unit/cc-parity-2.1.316-unknown-model-warning.test.ts),
    //! ported, and a test per rule; the real TS's answers over many more
    //! inputs are replayed in `tests/model_recognition_golden.rs`.
    use serde_json::json;

    use super::*;

    fn catalog() -> Value {
        json!([
            {"value": "sonnet", "resolvedModel": "claude-sonnet-5-5"},
            {"value": "acme-internal-coder"},
        ])
    }

    const TEXT: &str = "Claude Code doesn't recognize the model \"my-gateway-model\", so it assumes a context window of 1m tokens. Update Claudius, or set the window.";

    fn text_no_1m() -> String {
        TEXT.replace("of 1m tokens", "of 200k tokens")
    }

    fn obj(v: Value) -> JsObject {
        JsObject::from_map(v.as_object().unwrap().clone())
    }

    fn recognized(id: &str) -> bool {
        is_recognized_model(Some(id), Some(&catalog()), None).unwrap()
    }

    fn warning(
        model: Option<&str>,
        models: Option<&Value>,
        env: Value,
        settings: Option<Value>,
    ) -> Option<String> {
        let settings = settings.map(obj);
        unknown_model_warning(model, models, &obj(env), settings.as_ref()).unwrap()
    }

    #[test]
    fn recognizes_aliases_catalog_rows_and_claude_family_ids() {
        for id in [
            "opus",
            "opus[1m]",
            "OpusPlan",
            "default",
            "best",
            "fable",
            "claude-opus-4.8",
            "claude-opus-4-8-20260101",
            "us.anthropic.claude-sonnet-5-5-v1:0",
            "anthropic.claude-opus-4-8-v1:0",
            "publishers/anthropic/models/claude-sonnet-5-5",
            "arn:aws:bedrock:us-east-1:123456789012:inference-profile/us.anthropic.claude-opus-4-8-v1:0",
            "claude-opus-4-8@20260101",
            "claude-opus-9-1",
            "claude-mythos-7",
            // The accepted trade-off: a custom id that starts with a family
            // token reads as a future version of it.
            "claude-sonnet-4-finetune",
            "sonnet-5.5",
            "claude-3-5-sonnet-20241022",
            "claude-2.1",
            "acme-internal-coder",
            "claude-sonnet-5-5",
        ] {
            assert!(recognized(id), "{id}");
        }
    }

    #[test]
    fn a_family_token_must_start_the_id_or_follow_a_wrapper_boundary() {
        for id in [
            "my-gateway-model",
            "gpt-x",
            "llama-70b",
            "claude-custom",
            "my-claude-sonnet-4-finetune",
            "foo-claude-opus-5",
            "my-opus-4-x",
            "my-claude-3-5-sonnet",
        ] {
            assert!(!recognized(id), "{id}");
        }
        for (id, want) in [
            ("x.opus-4", true),
            ("x/sonnet-4", true),
            ("x:haiku-4", true),
            ("x@claude-fable-5", true),
            ("x_opus-4", false),
            ("\u{e9}claude-opus-4", false),
        ] {
            assert_eq!(recognized(id), want, "{id}");
        }
    }

    #[test]
    fn regexes_read_ascii_digits_and_word_boundaries() {
        for (id, want) in [
            ("claude-opus-\u{664}", false),
            ("claude-instant", true),
            ("claude-instant_1", false),
            ("claude-instant-1.2", true),
            ("claude-1", true),
            ("claude-1.5", true),
            ("claude-2.10", false),
            ("claude-3", false),
            ("claude-12", false),
            ("claude-3-opus", true),
            ("claude-3-opusx", false),
            ("claude-3-opus\u{e9}", true),
            ("claude-3.5-sonnet", true),
            ("claude-3-5-6-sonnet", false),
            ("CLAUDE-3-5-SONNET", true),
        ] {
            assert_eq!(recognized(id), want, "{id}");
        }
    }

    #[test]
    fn a_blank_or_missing_id_is_recognized_after_a_js_trim() {
        assert!(is_recognized_model(None, None, None).unwrap());
        assert!(recognized(""));
        assert!(recognized(" \u{a0}\u{feff}\u{3000}"));
        // U+0085 isn't JS whitespace: an id of its own, and an unknown one.
        assert!(!recognized("\u{85}"));
        assert!(recognized("\u{feff}opus\u{a0}"));
        assert!(!recognized("opus [1m]"));
    }

    #[test]
    fn a_model_overrides_key_or_value_is_recognized() {
        let overrides = json!({"claude-opus-4-8": "arn:aws:bedrock:us-east-1:1:application-inference-profile/abc123"});
        let r =
            |id: &str, o: &Value| is_recognized_model(Some(id), Some(&catalog()), Some(o)).unwrap();
        assert!(r(
            "arn:aws:bedrock:us-east-1:1:application-inference-profile/abc123",
            &overrides
        ));
        assert!(r(
            "ARN:aws:bedrock:us-east-1:1:application-inference-profile/ABC123[1m]",
            &overrides
        ));
        assert!(r("my-gateway-model", &json!({"my-gateway-model": "x"})));
        assert!(!r("my-gateway-model", &overrides));
        assert!(!r("my-gateway-model", &json!("not-a-map")));
        // An array's entries are its indices; a non-string value is skipped.
        assert!(r("my-gateway-model", &json!(["my-gateway-model"])));
        assert!(!r("my-gateway-model", &json!({"x": 5})));
        assert!(r(
            "my-gateway-model",
            &json!({"x": " My-Gateway-Model[1M] "})
        ));
    }

    #[test]
    fn a_catalog_row_is_compared_without_its_tag_and_case() {
        let models = json!([{"value": "Gateway-Big[1m]"}, {"value": "x", "resolvedModel": " Gateway-Res[1M] "}]);
        let r = |id: &str| is_recognized_model(Some(id), Some(&models), None).unwrap();
        assert!(r("gateway-big"));
        assert!(r("GATEWAY-RES[1m]"));
        assert!(!r("gateway"));
    }

    #[test]
    fn a_malformed_catalog_throws_once_the_scan_reaches_it() {
        let r = |id: &str, models: Value| is_recognized_model(Some(id), Some(&models), None);
        for models in [
            json!([{"value": 5}]),
            json!([null]),
            json!(["x"]),
            json!([{}]),
            json!([[]]),
            json!([{"value": "no", "resolvedModel": 5}]),
            json!({}),
            json!("abc"),
            json!(5),
        ] {
            assert!(r("my-gateway-model", models.clone()).is_err(), "{models}");
            // An alias answers before the scan.
            assert_eq!(r("opus", models.clone()), Ok(true), "{models}");
        }
        // A falsy `resolvedModel` is skipped; a match stops the scan.
        assert_eq!(
            r(
                "gpt-x",
                json!([{"value": "no", "resolvedModel": ""}, {"value": "a", "resolvedModel": 0}])
            ),
            Ok(false)
        );
        assert_eq!(r("gpt-x", json!([{"value": "GPT-X"}, null])), Ok(true));
        assert_eq!(r("gpt-x", json!(null)), Ok(false));
    }

    #[test]
    fn verbatim_engine_copy_with_the_id_sanitized() {
        assert_eq!(
            unknown_model_warning_text("my-gateway-model", UNKNOWN_MODEL_ASSUMED_WINDOW),
            TEXT
        );
        let t = |m: &str| unknown_model_warning_text(m, UNKNOWN_MODEL_ASSUMED_WINDOW);
        assert!(t("bad id<script>").contains("the model \"badidscript\""));
        assert!(t("   ").contains("the model \"(unrecognized model name)\""));
        assert!(t(&"x".repeat(200)).contains(&format!("\"{}\u{2026}\"", "x".repeat(128))));
        assert!(t(&"x".repeat(128)).contains(&format!("\"{}\"", "x".repeat(128))));
        assert!(t("\u{e9}\u{1f600}a/b:c@d.e_f-g[1m] \t+!").contains("\"a/b:c@d.e_f-g[1m]\""));
    }

    #[test]
    fn the_window_prints_as_the_engine_compacts_it() {
        for (n, want) in [
            (1_000_000.0, "1m"),
            (200_000.0, "200k"),
            (999.0, "999"),
            (1_000.0, "1k"),
            (1_500.0, "1.5k"),
            (1_250.0, "1.3k"),
            (1_350.0, "1.4k"),
            (1_150_000.0, "1.1m"),
            (1_250_000.0, "1.3m"),
            (2_500_000.0, "2.5m"),
            (999_999.0, "1000k"),
            (1_999_999.0, "2m"),
            (1e27, "1e+21m"),
            (0.5, "0.5"),
            (-5.0, "-5"),
        ] {
            assert_eq!(compact_tokens(n), want, "{n}");
        }
        assert_eq!(to_fixed_1(0.25), "0.3");
        assert_eq!(to_fixed_1(0.35), "0.3");
        assert_eq!(to_fixed_1(-1.25), "-1.3");
    }

    #[test]
    fn no_gates_no_suppression() {
        let m = "my-gateway-model";
        assert!(!unknown_model_warning_suppressed(
            m,
            &obj(json!({})),
            Some(&obj(json!({})))
        ));
        assert!(!unknown_model_warning_suppressed(
            m,
            &obj(json!({"CLAUDE_CODE_MAX_CONTEXT_TOKENS": "0"})),
            Some(&obj(json!({"autoCompactEnabled": true}))),
        ));
        assert!(!unknown_model_warning_suppressed(m, &obj(json!({})), None));
    }

    #[test]
    fn each_gate_suppresses() {
        let m = "my-gateway-model";
        for (env, settings) in [
            (
                json!({"CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT": "1"}),
                json!({}),
            ),
            (
                json!({"CLAUDE_CODE_AUTO_COMPACT_WINDOW": "500000"}),
                json!({}),
            ),
            (
                json!({"CLAUDE_CODE_MAX_CONTEXT_TOKENS": "400000"}),
                json!({}),
            ),
            (json!({"DISABLE_AUTO_COMPACT": "true"}), json!({})),
            (json!({"DISABLE_COMPACT": "1"}), json!({})),
            (json!({}), json!({"autoCompactEnabled": false})),
            (json!({}), json!({"autoCompactWindow": 300000})),
            (
                json!({}),
                json!({"modelSettings": {"my-gateway-model": {"autoCompactWindow": 128000}}}),
            ),
        ] {
            assert!(
                unknown_model_warning_suppressed(
                    m,
                    &obj(env.clone()),
                    Some(&obj(settings.clone()))
                ),
                "{env} {settings}"
            );
        }
        assert!(!unknown_model_warning_suppressed(
            m,
            &obj(json!({})),
            Some(&obj(
                json!({"modelSettings": {"other-model": {"autoCompactWindow": 128000}}})
            )),
        ));
    }

    #[test]
    fn env_switches_and_numbers_read_as_js_reads_them() {
        let on = |v: Value| env_on(Some(&v));
        for v in ["1", "TRUE", " yes ", "On", "\u{a0}true\u{feff}"] {
            assert!(on(json!(v)), "{v}");
        }
        for v in [
            json!("0"),
            json!("no"),
            json!(""),
            json!("2"),
            json!("\u{85}true"),
            json!(1),
            json!(true),
            json!(null),
        ] {
            assert!(!on(v.clone()), "{v}");
        }
        let pos = |v: Value| positive_number(Some(&v));
        for v in [
            json!("500000"),
            json!(" 0x10 "),
            json!("1e3"),
            json!(".5"),
            json!("5."),
            json!(5),
            json!(0.5),
        ] {
            assert!(pos(v.clone()), "{v}");
        }
        for v in [
            json!("0"),
            json!("-1"),
            json!("abc"),
            json!(""),
            json!("Infinity"),
            json!("1_000"),
            json!(0),
            json!(-5),
            json!(true),
            json!(null),
            json!([1]),
        ] {
            assert!(!pos(v.clone()), "{v}");
        }
        assert!(!positive_number(None));
    }

    #[test]
    fn a_per_model_window_is_an_own_key_of_the_raw_id() {
        let s = |settings: Value, m: &str| {
            unknown_model_warning_suppressed(m, &obj(json!({})), Some(&obj(settings)))
        };
        assert!(s(json!({"modelSettings": [{"autoCompactWindow": 5}]}), "0"));
        assert!(!s(
            json!({"modelSettings": [{"autoCompactWindow": 5}]}),
            "00"
        ));
        assert!(!s(json!({"modelSettings": {"m": [1]}}), "m"));
        assert!(!s(json!({"modelSettings": {"m": 5}}), "m"));
        assert!(s(
            json!({"modelSettings": {"m": {"autoCompactWindow": "7"}}}),
            "m"
        ));
        assert!(!s(json!({"modelSettings": "m"}), "m"));
        assert!(!s(
            json!({"modelSettings": {"x": {"autoCompactWindow": 5}}}),
            "__proto__"
        ));
        assert!(s(
            json!({"modelSettings": {"m[1m]": {"autoCompactWindow": 5}}}),
            "m[1m]"
        ));
        assert!(!s(json!({"autoCompactEnabled": "false"}), "m"));
        assert!(!s(json!({"autoCompactEnabled": 0}), "m"));
    }

    #[test]
    fn warns_only_for_an_unrecognized_id_with_no_gate() {
        let c = catalog();
        assert_eq!(
            warning(Some("my-gateway-model"), Some(&c), json!({}), None).as_deref(),
            Some(TEXT)
        );
        assert_eq!(
            warning(Some("claude-opus-9-1"), Some(&c), json!({}), None),
            None
        );
        assert_eq!(
            warning(Some("acme-internal-coder"), Some(&c), json!({}), None),
            None
        );
        assert_eq!(
            warning(
                Some("my-gateway-model"),
                None,
                json!({"CLAUDE_CODE_DISABLE_UNKNOWN_MODEL_WINDOW_ENFORCEMENT": "1"}),
                None
            ),
            None
        );
        assert_eq!(
            warning(
                Some("my-gateway-model"),
                None,
                json!({}),
                Some(json!({"autoCompactEnabled": false}))
            ),
            None
        );
        assert_eq!(
            warning(
                Some("my-gateway-model"),
                None,
                json!({}),
                Some(json!({"modelOverrides": {"claude-opus-4-8": "my-gateway-model"}}))
            ),
            None
        );
    }

    #[test]
    fn disable_1m_context_keeps_the_200k_window() {
        let c = catalog();
        for v in ["1", "true"] {
            assert_eq!(
                warning(
                    Some("my-gateway-model"),
                    Some(&c),
                    json!({"CLAUDE_CODE_DISABLE_1M_CONTEXT": v}),
                    None
                ),
                Some(text_no_1m())
            );
        }
        assert_eq!(
            warning(
                Some("my-gateway-model"),
                Some(&c),
                json!({"CLAUDE_CODE_DISABLE_1M_CONTEXT": "0"}),
                None
            )
            .as_deref(),
            Some(TEXT)
        );
        // With 1M off the engine stops honouring the [1m] opt-in.
        let w = warning(
            Some("my-gateway-model[1m]"),
            None,
            json!({"CLAUDE_CODE_DISABLE_1M_CONTEXT": "1"}),
            None,
        );
        assert!(
            w.unwrap()
                .contains("assumes a context window of 200k tokens")
        );
    }

    #[test]
    fn skips_one_m_tagged_and_blank_ids() {
        assert_eq!(
            warning(Some("my-gateway-model[1m]"), None, json!({}), None),
            None
        );
        assert_eq!(
            warning(Some(" my-gateway-model[1M]\u{a0}"), None, json!({}), None),
            None
        );
        assert_eq!(warning(Some(""), None, json!({}), None), None);
        assert_eq!(warning(Some(" \u{feff}"), None, json!({}), None), None);
        assert_eq!(warning(None, None, json!({}), None), None);
        // The tag must end the id.
        assert!(warning(Some("my-gateway-model[1m]x"), None, json!({}), None).is_some());
    }

    #[test]
    fn a_thrown_scan_surfaces_only_once_it_is_reached() {
        let bad = json!([null]);
        let w = |m: &str, env: Value| unknown_model_warning(Some(m), Some(&bad), &obj(env), None);
        assert!(w("my-gateway-model", json!({})).is_err());
        // A tagged id returns before the scan; a family id answers before
        // the catalog only if it's an alias.
        assert_eq!(w("my-gateway-model[1m]", json!({})), Ok(None));
        assert!(w("claude-opus-4-8", json!({})).is_err());
        assert_eq!(w("opus", json!({})), Ok(None));
    }

    #[test]
    fn a_js_object_reads_through_an_assigned_prototype() {
        let mut o = JsObject::default();
        o.assign(
            json!({"__proto__": {"autoCompactEnabled": false}})
                .as_object()
                .unwrap(),
        );
        assert_eq!(o.get("autoCompactEnabled"), Some(&json!(false)));
        assert_eq!(o.get("__proto__"), None);
        // An own key wins over the prototype's.
        o.set("autoCompactEnabled", json!(true));
        assert_eq!(o.get("autoCompactEnabled"), Some(&json!(true)));
        // A primitive is ignored; an array is a prototype with no such keys.
        let mut o = JsObject::default();
        o.set("__proto__", json!({"a": 1}));
        o.set("__proto__", json!(5));
        assert_eq!(o.get("a"), Some(&json!(1)));
        o.set("__proto__", json!([1]));
        assert_eq!(o.get("a"), None);
        o.set("__proto__", json!({"a": 2}));
        assert_eq!(o.get("a"), Some(&json!(2)));
        // A `null` prototype has no setter: the next one is an own key.
        let mut o = JsObject::default();
        o.set("__proto__", json!(null));
        o.set("__proto__", json!({"a": 1}));
        assert_eq!(
            (o.get("a"), o.get("__proto__")),
            (None, Some(&json!({"a": 1})))
        );
        // Nor does a prototype holding a `__proto__` data key.
        let mut o = JsObject::default();
        o.set("__proto__", json!({"__proto__": 5, "a": 1}));
        o.set("__proto__", json!({"a": 2}));
        assert_eq!(
            (o.get("a"), o.get("__proto__")),
            (Some(&json!(1)), Some(&json!({"a": 2})))
        );
        // An own `__proto__` (an env var of that name) is overwritten.
        let mut o = JsObject::from_env([("__proto__", "x")]);
        o.set("__proto__", json!({"a": 1}));
        assert_eq!(
            (o.get("a"), o.get("__proto__")),
            (None, Some(&json!({"a": 1})))
        );
    }
}
