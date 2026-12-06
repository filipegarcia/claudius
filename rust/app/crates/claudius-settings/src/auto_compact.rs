//! The `autoCompactWindow` catalog field (`AutoCompactWindowCatalogField`,
//! page.tsx:2210): the top-level window and the per-model ones under
//! `modelSettings.<model>.autoCompactWindow`, as
//! `lib/shared/auto-compact-window.ts` reads and writes them (CC 2.1.288 /
//! 2.1.304).

use serde_json::{Map, Value};

/// `AUTO_COMPACT_WINDOW_MIN`.
pub const AUTO_COMPACT_WINDOW_MIN: f64 = 100_000.0;
/// `AUTO_COMPACT_WINDOW_MAX`.
pub const AUTO_COMPACT_WINDOW_MAX: f64 = 1_000_000.0;

/// `ParsedAutoCompactWindow`.
#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    /// Empty: the override is deleted.
    Remove,
    /// `"auto"` or a token count.
    Set(Value),
    /// Not a window: the stored value stays.
    Ignore,
}

/// `parseAutoCompactWindowInput(raw, {allowAuto})`: blank removes;
/// `auto` (any case) when allowed; `200k` / `1.5M` (rounded); else
/// `Number(t)` when finite.
pub fn parse_input(raw: &str, allow_auto: bool) -> Parsed {
    let t = claudius_agent::js::trim(raw);
    if t.is_empty() {
        return Parsed::Remove;
    }
    if t.eq_ignore_ascii_case("auto") {
        return if allow_auto {
            Parsed::Set(Value::String("auto".to_owned()))
        } else {
            Parsed::Ignore
        };
    }
    if let Some(n) = suffixed(t) {
        return Parsed::Set(claudius_core::js_num(n));
    }
    let n = claudius_agent::js::to_number(t);
    if n.is_finite() {
        Parsed::Set(claudius_core::js_num(n))
    } else {
        Parsed::Ignore
    }
}

/// `/^(\d+(?:\.\d+)?|\.\d+)\s*([kKmM])$/`, scaled and `Math.round`ed.
fn suffixed(t: &str) -> Option<f64> {
    let scale = match t.chars().last()? {
        'k' | 'K' => 1_000.0,
        'm' | 'M' => 1_000_000.0,
        _ => return None,
    };
    let num = t[..t.len() - 1].trim_end_matches(is_js_space);
    let (int, frac) = match num.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (num, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let ok = match frac {
        None => digits(int),
        Some(f) => digits(f) && (int.is_empty() || digits(int)),
    };
    if !ok {
        return None;
    }
    let n: f64 = num.parse().ok()?;
    Some(js_round(n * scale))
}

/// The regex's `\s`.
fn is_js_space(c: char) -> bool {
    claudius_agent::js::is_whitespace(c)
}

/// `Math.round`: halves go up.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// The note under an input (CC 2.1.304).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warning {
    /// Not a token count.
    Ignored,
    /// Outside the engine's range.
    OutOfRange,
}

/// `autoCompactWindowInputWarning(raw, {allowAuto, perModel})`.
pub fn input_warning(raw: &str, allow_auto: bool, per_model: bool) -> Option<Warning> {
    match parse_input(raw, allow_auto) {
        Parsed::Ignore => Some(Warning::Ignored),
        Parsed::Set(v) if is_out_of_range(Some(&v), per_model) => Some(Warning::OutOfRange),
        _ => None,
    }
}

/// `isAutoCompactWindowOutOfRange(value, {perModel})`: a finite number
/// below the floor, or (top level only) above the ceiling.
pub fn is_out_of_range(value: Option<&Value>, per_model: bool) -> bool {
    value.and_then(Value::as_f64).is_some_and(|v| {
        v.is_finite()
            && (v < AUTO_COMPACT_WINDOW_MIN || (!per_model && v > AUTO_COMPACT_WINDOW_MAX))
    })
}

/// `readPerModelAutoCompact(modelSettings)`: each model entry that holds an
/// `autoCompactWindow`, in JS key order.
pub fn read_per_model(model_settings: Option<&Value>) -> Vec<(String, Value)> {
    let Some(Value::Object(map)) = model_settings else {
        return Vec::new();
    };
    claudius_agent::js::own_keys_order(map)
        .into_iter()
        .filter_map(|(model, v)| {
            let w = v.as_object()?.get("autoCompactWindow")?;
            Some((model.clone(), w.clone()))
        })
        .collect()
}

/// `setModelAutoCompactWindow(modelSettings, model, value)`: sets or
/// removes one model's window, dropping a model left empty, and the whole
/// map (`None`) when it ends up empty.
pub fn set_model_window(
    model_settings: Option<&Value>,
    model: &str,
    value: Option<Value>,
) -> Option<Value> {
    let mut next: Map<String, Value> = model_settings
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut entry: Map<String, Value> = next
        .get(model)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    match value {
        Some(v) => {
            entry.insert("autoCompactWindow".to_owned(), v);
        }
        None => {
            entry.shift_remove("autoCompactWindow");
        }
    }
    if entry.is_empty() {
        next.shift_remove(model);
    } else {
        next.insert(model.to_owned(), Value::Object(entry));
    }
    (!next.is_empty()).then_some(Value::Object(next))
}

/// `n.toLocaleString()` (en-US) for a whole number: `100,000`.
pub fn locale_int(n: f64) -> String {
    let s = claudius_agent::js::number_to_string(n.trunc().abs());
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0.0 { format!("-{out}") } else { out }
}

/// The field's description (page.tsx:2265).
pub fn description() -> String {
    format!(
        "Auto-compact window size, in tokens ({}–{}; k and M suffixes work, e.g. 200k). The top-level value applies to every model without its own window below.",
        locale_int(AUTO_COMPACT_WINDOW_MIN),
        locale_int(AUTO_COMPACT_WINDOW_MAX)
    )
}

/// `AutoCompactWindowWarning`'s text (page.tsx:2451). `current` is what the
/// form holds for an "ignored" note: a number, `auto`, or `default`.
pub fn warning_text(kind: Warning, current: Option<&Value>, per_model: bool) -> String {
    let (min, max) = (
        locale_int(AUTO_COMPACT_WINDOW_MIN),
        locale_int(AUTO_COMPACT_WINDOW_MAX),
    );
    match kind {
        Warning::Ignored => {
            let stays = match current {
                None => String::new(),
                Some(Value::String(s)) if s == "default" => {
                    " — the window stays at the default".to_owned()
                }
                Some(Value::Number(n)) => format!(
                    " — the window stays {}",
                    locale_number(n.as_f64().unwrap_or(0.0))
                ),
                Some(other) => format!(
                    " — the window stays {}",
                    claudius_agent::js::to_string(Some(other))
                ),
            };
            let mut out = format!(
                "Not a token count, so it's ignored{stays}. Use a number like 200000, 200k or 1M."
            );
            if is_out_of_range(current, per_model) {
                out.push_str(&if per_model {
                    format!(" That value is below {min} — the engine may reject it.")
                } else {
                    format!(" That value is outside {min}–{max} — the engine may reject it.")
                });
            }
            out
        }
        Warning::OutOfRange => {
            if per_model {
                format!("Below {min} — the engine may reject it.")
            } else {
                format!("Outside {min}–{max} — the engine may reject it.")
            }
        }
    }
}

/// `n.toLocaleString()` (en-US): grouped, at most three decimals.
fn locale_number(n: f64) -> String {
    if n.fract() == 0.0 {
        return locale_int(n);
    }
    let rounded = (n * 1000.0).round() / 1000.0;
    let text = claudius_agent::js::number_to_string(rounded.abs());
    let (int, frac) = text.split_once('.').unwrap_or((&text, ""));
    let grouped = locale_int(int.parse::<f64>().unwrap_or(0.0));
    let sign = if n < 0.0 { "-" } else { "" };
    if frac.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{frac}")
    }
}
