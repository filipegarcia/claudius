//! The plugin options form's rules (U13p1): `PluginOptionsForm`
//! (app/plugins/page.tsx:911) over `lib/shared/plugin-config.ts`'s
//! `readPluginOptions` and `currentOptionValue`.
//!
//! An installed plugin's `userConfig` (the server's `parseUserConfig`
//! output) is a list of options; the active scope's
//! `pluginConfigs[<plugin id>].options` holds the values set so far. Each
//! option draws one control by its type, showing the stored value or else
//! the manifest default, and each edit is one `plugin-config` POST:
//!
//! | Option | Control | Shows | Sends |
//! |---|---|---|---|
//! | `sensitive` (any type) | none: the "sensitive — set via CLI" badge | nothing, the stored value included | never |
//! | `boolean` | checkbox | checked when the value `=== true` | the other state, on the click |
//! | `enum` | select, "(default)" first | the value when it is a string, else "(default)" | the picked option, or a clear for "(default)" (or an empty option), on the pick |
//! | `number` | field | the value when it is a number, else empty | `Number(text)`, or a clear for an empty field, on blur |
//! | anything else (`string`, `array`) | field, placeholder "(default)" | the value when it is a string, else empty | the text, or a clear for an empty field, on blur |
//!
//! The two fields are uncontrolled in the TS (`defaultValue`): they take
//! the value once, when the form mounts, and keep what was typed after
//! that, whatever the server answers; and their `onBlur` sends even when
//! nothing was typed.

use claudius_agent::js;
use serde_json::{Map, Value};

/// The form's heading (page.tsx:935).
pub const OPTIONS_HEADING: &str = "Options";
/// A sensitive option's badge (page.tsx:964; drawn `uppercase`).
pub const SENSITIVE_BADGE: &str = "sensitive \u{2014} set via CLI";
/// The enum select's first option and the text field's placeholder
/// (page.tsx:988, :1013).
pub const DEFAULT_LABEL: &str = "(default)";
/// The array (list) field's placeholder (page.tsx:1140).
pub const ARRAY_PLACEHOLDER: &str = "a, b";
/// The array (list) field's hint (page.tsx:1152).
pub const ARRAY_HINT: &str = "Comma-separated list";
/// `setOption`'s error without one from the hook (page.tsx:930). The hook
/// always has one (`err?.error ?? \`HTTP ${res.status}\``), so nothing
/// reaches it today.
pub const OPTION_ERROR_FALLBACK: &str = "Failed to update plugin option.";

/// `PluginOptionType`, as the form branches on `o.type` (page.tsx:1083-1170):
/// boolean, enum, number, array, or text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionKind {
    Boolean,
    Enum,
    Number,
    /// CC 2.1.334 — comma-separated list (`string[]`).
    Array,
    /// `string` and whatever else.
    Text,
}

/// `PluginConfigOption` (plugin-config.ts:18).
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigOption {
    pub name: String,
    pub kind: OptionKind,
    pub title: Option<String>,
    pub description: Option<String>,
    /// The manifest default (`None`: the key is absent).
    pub default: Option<Value>,
    /// The enum's choices.
    pub options: Vec<String>,
    pub sensitive: bool,
}

impl ConfigOption {
    /// One `userConfig` entry; `None` for one without a string `name`.
    pub fn from_json(v: &Value) -> Option<ConfigOption> {
        let name = v.get("name")?.as_str()?.to_owned();
        let kind = match v.get("type").and_then(Value::as_str) {
            Some("boolean") => OptionKind::Boolean,
            Some("enum") => OptionKind::Enum,
            Some("number") => OptionKind::Number,
            Some("array") => OptionKind::Array,
            _ => OptionKind::Text,
        };
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        Some(ConfigOption {
            name,
            kind,
            title: text("title"),
            description: text("description"),
            default: v.get("default").cloned(),
            // `o.options?.map(...)`.
            options: v
                .get("options")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|o| o.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            // `if (o.sensitive)`.
            sensitive: v.get("sensitive").is_some_and(js::truthy),
        })
    }

    /// The row's label: `o.title ?? o.name` (page.tsx:955).
    pub fn label(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }

    /// The label's second line: `o.description &&` (page.tsx:956).
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref().filter(|d| !d.is_empty())
    }
}

/// An installed plugin's `userConfig`, as the form maps over it.
pub fn parse_options(user_config: &[Value]) -> Vec<ConfigOption> {
    user_config
        .iter()
        .filter_map(ConfigOption::from_json)
        .collect()
}

/// CC 2.1.336 — `isOfferableOption` (plugin-config.ts:171): an enum option
/// with exactly one choice that is also its default is a no-op select and is
/// left out, unless:
/// - the plugin has command hooks (`has_command_hooks`), where a hook script
///   can read the explicitly saved value from settings, or
/// - a value is already saved in `values` that differs from the default (e.g.
///   a choice an older version offered), so it can still be reset here.
pub fn is_offerable_option(
    option: &ConfigOption,
    has_command_hooks: bool,
    values: Option<&Map<String, Value>>,
) -> bool {
    if has_command_hooks {
        return true;
    }
    if option.kind != OptionKind::Enum || option.options.len() != 1 {
        return true;
    }
    let only = &option.options[0];
    if option.default.as_ref().and_then(Value::as_str) != Some(only.as_str()) {
        return true;
    }
    // A value already saved that isn't the default keeps the option, so it can
    // still be reset here.
    let saved = values.and_then(|v| v.get(&option.name));
    match saved {
        Some(v) => v.as_str() != Some(only.as_str()),
        None => false,
    }
}

/// `offerableOptions` (plugin-config.ts:185): filters `options` through
/// [`is_offerable_option`].
pub fn offerable_options(
    options: Vec<ConfigOption>,
    has_command_hooks: bool,
    values: Option<&Map<String, Value>>,
) -> Vec<ConfigOption> {
    options
        .into_iter()
        .filter(|o| is_offerable_option(o, has_command_hooks, values))
        .collect()
}

/// `readPluginOptions(pluginConfigs, pluginId)` (plugin-config.ts:80): the
/// plugin's `options` map, or an empty one.
pub fn read_plugin_options(plugin_configs: &Value, plugin_id: &str) -> Map<String, Value> {
    plugin_configs
        .as_object()
        .and_then(|c| c.get(plugin_id))
        .and_then(Value::as_object)
        .and_then(|e| e.get("options"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// `currentOptionValue(values, option)` (plugin-config.ts:101): the stored
/// value when the map has the option's own key, else the manifest default.
/// CC 2.1.295: own keys only, so an unset `constructor` or `toString`
/// reads its default (a JSON map here has no inherited keys to begin
/// with).
pub fn current_option_value<'a>(
    values: &'a Map<String, Value>,
    option: &'a ConfigOption,
) -> Option<&'a Value> {
    values.get(&option.name).or(option.default.as_ref())
}

/// What one option draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// The badge alone: no control, no value (page.tsx:959-967).
    Sensitive,
    /// `checked={val === true}` (page.tsx:975).
    Checkbox { checked: bool },
    /// The `<select>` (page.tsx:982-994): "(default)" then the choices,
    /// and the one shown.
    Select {
        labels: Vec<String>,
        selected: usize,
    },
    /// The `type="number"` field's first text (page.tsx:1114).
    Number { text: String },
    /// CC 2.1.334 — comma-separated list field's text (page.tsx:1139).
    Array { text: String },
    /// The text field's first text (page.tsx:1160).
    Text { text: String },
}

/// The control of `option` over the scope's `values`.
pub fn control(option: &ConfigOption, values: &Map<String, Value>) -> Control {
    if option.sensitive {
        return Control::Sensitive;
    }
    let val = current_option_value(values, option);
    match option.kind {
        OptionKind::Boolean => Control::Checkbox {
            checked: val == Some(&Value::Bool(true)),
        },
        OptionKind::Enum => {
            // `value={typeof val === "string" ? val : ""}`: the first
            // `<option>` with that value; with none, the browser shows the
            // first one.
            let want = val.and_then(Value::as_str).unwrap_or("");
            let values = select_values(option);
            let selected = values.iter().position(|v| v == want).unwrap_or(0);
            let mut labels = vec![DEFAULT_LABEL.to_owned()];
            labels.extend(option.options.iter().cloned());
            Control::Select { labels, selected }
        }
        OptionKind::Number => Control::Number {
            // `typeof val === "number" ? val : ""`, as the field shows it.
            text: match val {
                Some(Value::Number(n)) => js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
                _ => String::new(),
            },
        },
        OptionKind::Array => Control::Array {
            text: format_array_option(val),
        },
        OptionKind::Text => Control::Text {
            text: val.and_then(Value::as_str).unwrap_or("").to_owned(),
        },
    }
}

/// `formatArrayOption(v)` (plugin-config.ts:119): renders a `string[]` as
/// `"a, b"`; anything else (unset, non-string items, plain string) is `""`.
pub fn format_array_option(v: Option<&Value>) -> String {
    match v {
        Some(Value::Array(items)) if items.iter().all(Value::is_string) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

/// `parseArrayOptionInput(s)` (plugin-config.ts:128): splits comma-separated
/// input, trims each item, drops empty ones; `None` when nothing is left.
pub fn parse_array_option_input(s: &str) -> Option<Value> {
    let items: Vec<Value> = s
        .split(',')
        .map(js::trim)
        .filter(|x| !x.is_empty())
        .map(|x| Value::String(x.to_owned()))
        .collect();
    (!items.is_empty()).then_some(Value::Array(items))
}

/// The `<option>`s' values: `""` for "(default)", then each choice.
pub fn select_values(option: &ConfigOption) -> Vec<String> {
    let mut out = vec![String::new()];
    out.extend(option.options.iter().cloned());
    out
}

/// The select's `onChange` (page.tsx:985): `e.target.value || undefined`
/// of the option at `index`. `None` clears the option.
pub fn select_value(option: &ConfigOption, index: usize) -> Option<Value> {
    select_values(option)
        .get(index)
        .filter(|v| !v.is_empty())
        .map(|v| Value::String(v.clone()))
}

/// The text field's `onBlur` (page.tsx:1014): the text, or a clear for an
/// empty field.
pub fn text_value(text: &str) -> Option<Value> {
    (!text.is_empty()).then(|| Value::String(text.to_owned()))
}

/// Whether `s` is the HTML Standard's "valid floating-point number": an
/// optional `-`, digits and / or a `.` with digits after it, an optional
/// exponent. No `+`, no spaces, no `1.`.
pub fn is_valid_float(s: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let s = s.strip_prefix('-').unwrap_or(s);
    let (mantissa, exponent) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    };
    if let Some(e) = exponent {
        let e = e
            .strip_prefix('-')
            .or_else(|| e.strip_prefix('+'))
            .unwrap_or(e);
        if !digits(e) {
            return false;
        }
    }
    match mantissa.split_once('.') {
        Some((int, frac)) => (int.is_empty() || digits(int)) && digits(frac),
        None => digits(mantissa),
    }
}

/// The number field's `onBlur` (page.tsx:1002): `e.target.value === "" ?
/// undefined : Number(e.target.value)`. A `type="number"` input's `value`
/// is `""` unless its text is a valid floating-point number (the HTML
/// Standard's value sanitization), and Chromium reads one too large for a
/// double as no number; so anything else clears the option, as an empty
/// field does.
pub fn number_value(text: &str) -> Option<Value> {
    if !is_valid_float(text) {
        return None;
    }
    let n = js::to_number(text);
    n.is_finite().then(|| claudius_core::js_num(n))
}

/// The checkbox's `onChange` (page.tsx:976): `e.target.checked`, the other
/// state than the one drawn.
pub fn checkbox_value(checked: bool) -> Value {
    Value::Bool(!checked)
}

/// The scope tag beside the heading (page.tsx:936): `(user)`.
pub fn scope_tag(scope: crate::types::Scope) -> String {
    format!("({})", scope.as_str())
}
