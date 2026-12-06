//! What the Keybindings page reads and shows: the `GET /api/keybindings`
//! answer ([`Loaded`], `lib/server/keybindings.ts`'s `readKeybindings`), a
//! binding as the form edits it ([`Binding`], `Keybinding`), the key warning
//! (`lib/shared/keybinding-keys.ts`'s `keybindingKeyWarning`, CC 2.1.293)
//! and the page's labels.
//!
//! The file is the user's JSON, read as `JSON.parse` reads it: a binding,
//! or the whole file, may be any JSON value. The page reads it as JS does
//! (a missing property is `undefined`, an input shows `String(value)`), and
//! a binding the form edits becomes `{ ...b, ...patch }`.

use claudius_agent::js;
use claudius_core::js_string;
use serde_json::{Map, Value};

/// The header's title.
pub const TITLE: &str = "Keybindings";
/// `!exists` (page.tsx:121).
pub const NO_FILE: &str = "\u{2014} file does not exist yet";
/// `loading` (page.tsx:122).
pub const LOADING: &str = "loading\u{2026}";
/// The toggle's label in the form (page.tsx:128).
pub const RAW_JSON: &str = "Raw JSON";
/// The toggle's label in the raw JSON (page.tsx:128).
pub const FORM: &str = "Form";
pub const ADD: &str = "Add";
pub const SAVE: &str = "Save";
pub const SAVING: &str = "Saving\u{2026}";
/// The empty list's line (page.tsx:164), its middle word bold.
pub const EMPTY: [&str; 3] = ["No bindings yet. Click ", "Add", " to create one."];
/// The remove button's `title`.
pub const REMOVE_TITLE: &str = "Remove";
/// `addBinding`'s new row (page.tsx:99).
pub const NEW_KEY: &str = "ctrl+shift+p";
/// The raw JSON's `rows={28}` (page.tsx:153).
pub const RAW_ROWS: usize = 28;

/// One of a binding's five inputs, in the order the row shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Chord,
    Key,
    Command,
    When,
    Args,
}

impl Field {
    pub const ALL: [Field; 5] = [
        Field::Chord,
        Field::Key,
        Field::Command,
        Field::When,
        Field::Args,
    ];

    /// The property it edits.
    pub fn prop(self) -> &'static str {
        match self {
            Field::Chord => "chord",
            Field::Key => "key",
            Field::Command => "command",
            Field::When => "when",
            Field::Args => "args",
        }
    }

    /// Its `placeholder` (page.tsx:173-224).
    pub fn placeholder(self) -> &'static str {
        match self {
            Field::Chord => "chord (optional)",
            Field::Key => "key (e.g. ctrl+s)",
            Field::Command => "command (e.g. submit, interrupt, /clear)",
            Field::When => "when (optional, e.g. \"input.focused\")",
            Field::Args => "args JSON (optional)",
        }
    }
}

/// A binding as the page holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum Binding {
    /// An entry that isn't a JSON object, as the file has it (until the
    /// form edits it).
    Other(Value),
    /// An object's properties in JS order (`OrdinaryOwnPropertyKeys`);
    /// `None` is a property the form set to `undefined`, which keeps its
    /// place and which `JSON.stringify` leaves out.
    Object(Vec<(String, Option<Value>)>),
}

impl Binding {
    /// A `bindings` entry of the file.
    pub fn from_value(v: &Value) -> Binding {
        match v {
            Value::Object(m) => Binding::Object(
                js::own_keys_order(m)
                    .into_iter()
                    .map(|(k, v)| (k.clone(), Some(v.clone())))
                    .collect(),
            ),
            v => Binding::Other(v.clone()),
        }
    }

    /// `{ key: "ctrl+shift+p", command: "" }` (page.tsx:99).
    pub fn new_row() -> Binding {
        Binding::Object(vec![
            ("key".into(), Some(Value::String(NEW_KEY.into()))),
            ("command".into(), Some(Value::String(String::new()))),
        ])
    }

    /// `b[prop]`: `None` for `undefined` (a missing property, one set to
    /// `undefined`, any property of a non-object entry).
    pub fn get(&self, prop: &str) -> Option<&Value> {
        match self {
            Binding::Other(_) => None,
            Binding::Object(props) => props
                .iter()
                .find(|(k, _)| k == prop)
                .and_then(|(_, v)| v.as_ref()),
        }
    }

    /// `{ ...b, [prop]: value }` (`updateBinding`, page.tsx:87): a known
    /// property keeps its place, a new one goes last; a non-object entry
    /// spreads first (a string its code units, an array its items).
    pub fn patch(&mut self, prop: &str, value: Option<Value>) {
        if let Binding::Other(v) = self {
            let mut m = Map::new();
            js_string::spread_into(&mut m, v);
            *self = Binding::Object(m.into_iter().map(|(k, v)| (k, Some(v))).collect());
        }
        let Binding::Object(props) = self else {
            unreachable!("made an object above")
        };
        match props.iter_mut().find(|(k, _)| k == prop) {
            Some((_, v)) => *v = value,
            None => props.push((prop.to_owned(), value)),
        }
    }

    /// The entry as `JSON.stringify` writes it (an `undefined` property
    /// left out).
    pub fn to_value(&self) -> Value {
        match self {
            Binding::Other(v) => v.clone(),
            Binding::Object(props) => Value::Object(
                props
                    .iter()
                    .filter_map(|(k, v)| v.clone().map(|v| (k.clone(), v)))
                    .collect(),
            ),
        }
    }

    /// What `field`'s input shows (page.tsx:172-219): `b.chord ?? ""`,
    /// `b.key` / `b.command` (`undefined` and `null` show nothing), `b.when
    /// ?? ""`, and `b.args == null ? "" : JSON.stringify(b.args)`; any other
    /// value as `String(value)`.
    pub fn text(&self, field: Field) -> String {
        let v = self.get(field.prop());
        match (field, v) {
            (_, None | Some(Value::Null)) => String::new(),
            (Field::Args, Some(v)) => js_string::stringify(v),
            // An object with its own `toString` throws in the TS (the page
            // crashes); it shows nothing here.
            (_, Some(v)) => js_string::to_js_string(v).unwrap_or_default(),
        }
    }

    /// The warnings under the row: the chord's, then the key's
    /// (page.tsx:193). Only a string can get one (a truthy non-string
    /// either never matches or throws in the TS).
    pub fn warnings(&self) -> Vec<String> {
        [Field::Chord, Field::Key]
            .into_iter()
            .filter_map(|f| match self.get(f.prop()) {
                Some(Value::String(s)) => keybinding_key_warning(Some(s)),
                _ => None,
            })
            .collect()
    }
}

/// `keybindingKeyWarning(key)` (keybinding-keys.ts:13): a warning for a key
/// string with whitespace on either side of a `+` between two key names
/// (`/\S\s+\+|\+\s+\S/`), with the key written without it (`key.trim()`,
/// then `/\s*\+\s*/g` to `+`); else `None`. A lone `" "` is the space key
/// and a trailing `"ctrl+ "` names ctrl+space, so neither is flagged.
/// `\s` is JS whitespace ([`js::is_whitespace`]).
pub fn keybinding_key_warning(key: Option<&str>) -> Option<String> {
    let key = key.filter(|k| !k.is_empty())?;
    if !space_next_to_plus(key) {
        return None;
    }
    let suggested = collapse_around_plus(js::trim(key));
    Some(format!(
        "\"{key}\" has a space next to \"+\" \u{2014} write it as \"{suggested}\"."
    ))
}

/// `/\S\s+\+|\+\s+\S/.test(key)`.
fn space_next_to_plus(key: &str) -> bool {
    let c: Vec<char> = key.chars().collect();
    let ws = |ch: char| js::is_whitespace(ch);
    (0..c.len()).filter(|&i| c[i] == '+').any(|plus| {
        // `\S\s+\+`: a run of spaces before the `+`, with a key before it.
        let mut i = plus;
        while i > 0 && ws(c[i - 1]) {
            i -= 1;
        }
        let before = i < plus && i > 0;
        // `\+\s+\S`: a run after it, with a key after it.
        let mut j = plus + 1;
        while j < c.len() && ws(c[j]) {
            j += 1;
        }
        let after = j > plus + 1 && j < c.len();
        before || after
    })
}

/// `.replace(/\s*\+\s*/g, "+")`: every run of whitespace next to a `+` goes.
fn collapse_around_plus(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < c.len() {
        if !js::is_whitespace(c[i]) {
            out.push(c[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < c.len() && js::is_whitespace(c[i]) {
            i += 1;
        }
        let by_plus = (start > 0 && c[start - 1] == '+') || (i < c.len() && c[i] == '+');
        if !by_plus {
            out.extend(&c[start..i]);
        }
    }
    out
}

/// `GET /api/keybindings` as the page reads it (page.tsx:30-41).
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    /// `d.path`, as the path strip shows it (a string, a number's text,
    /// else nothing).
    pub path: String,
    /// `!!d.exists`.
    pub exists: bool,
    /// `d.data` (`null` when missing: the page reads both as `{}`).
    pub data: Value,
}

impl Loaded {
    /// From the answer's JSON. `null` throws reading `d.path` (the error
    /// the page shows); any other non-object reads as nothing.
    pub fn from_json(d: &Value) -> Result<Loaded, String> {
        let Value::Object(m) = d else {
            if d.is_null() {
                return Err("Cannot read properties of null (reading 'path')".into());
            }
            return Ok(Loaded {
                path: String::new(),
                exists: false,
                data: Value::Null,
            });
        };
        let path = match m.get("path") {
            Some(Value::String(s)) => s.clone(),
            Some(v @ Value::Number(_)) => js::to_string(Some(v)),
            _ => String::new(),
        };
        Ok(Loaded {
            path,
            exists: m.get("exists").is_some_and(js::truthy),
            data: m.get("data").cloned().unwrap_or(Value::Null),
        })
    }

    /// `Array.isArray(d.data?.bindings) ? d.data.bindings : []`.
    pub fn bindings(&self) -> Vec<Binding> {
        match self.data.get("bindings") {
            Some(Value::Array(a)) => a.iter().map(Binding::from_value).collect(),
            _ => Vec::new(),
        }
    }

    /// `const { bindings, ...rest } = d.data ?? {}`: the other top-level
    /// keys (an array's indices, a string's code units).
    pub fn extras(&self) -> Map<String, Value> {
        let mut all = Map::new();
        js_string::spread_into(&mut all, &self.data);
        all.into_iter().filter(|(k, _)| k != "bindings").collect()
    }

    /// `JSON.stringify(d.data ?? {}, null, 2)`.
    pub fn raw(&self) -> String {
        match &self.data {
            Value::Null => "{}".into(),
            v => js_string::stringify_pretty(v),
        }
    }
}

/// `{ ...extras, bindings }` (page.tsx:69): the other keys first, then
/// `bindings`.
pub fn form_data(extras: &Map<String, Value>, bindings: &[Binding]) -> Value {
    let mut m: Map<String, Value> = js::own_keys_order(extras)
        .into_iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    m.insert(
        "bindings".into(),
        Value::Array(bindings.iter().map(Binding::to_value).collect()),
    );
    Value::Object(m)
}
