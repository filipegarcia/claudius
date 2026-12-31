//! The "Other" section's controls (U29b, page.tsx:1505-1712): one row per
//! key the page has no section or catalog field for (`catalog::other_entries`),
//! drawn by the value's type, each with its × (`RemoveBtn`), and the add-key
//! row under them (`AddKeyRow`).

use serde_json::{Map, Value};

use crate::catalog::update_key;

/// What `OtherRow` draws for a value (page.tsx:1556-1610).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// A checkbox with the key beside it.
    Boolean,
    /// A number input.
    Number,
    /// A text input.
    String,
    /// Objects, arrays and `null`: a JSON text box (`JsonRow`).
    Json,
}

impl RowKind {
    pub fn of(value: &Value) -> Self {
        match value {
            Value::Bool(_) => RowKind::Boolean,
            Value::Number(_) => RowKind::Number,
            Value::String(_) => RowKind::String,
            Value::Null | Value::Array(_) | Value::Object(_) => RowKind::Json,
        }
    }
}

/// `NEW_KEY_TYPES` (page.tsx:1667), in the `<select>`'s order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewKeyType {
    String,
    Boolean,
    Number,
    Json,
}

impl NewKeyType {
    pub const ALL: [NewKeyType; 4] = [
        NewKeyType::String,
        NewKeyType::Boolean,
        NewKeyType::Number,
        NewKeyType::Json,
    ];

    /// The `<option>`'s text.
    pub fn label(self) -> &'static str {
        match self {
            NewKeyType::String => "string",
            NewKeyType::Boolean => "boolean",
            NewKeyType::Number => "number",
            NewKeyType::Json => "json",
        }
    }

    /// The new key's first value (`init`, page.tsx:1676).
    pub fn initial(self) -> Value {
        match self {
            NewKeyType::Boolean => Value::Bool(true),
            NewKeyType::Number => Value::from(0),
            NewKeyType::Json => Value::Object(Map::new()),
            NewKeyType::String => Value::String(String::new()),
        }
    }
}

/// `Object.getOwnPropertyNames(Object.prototype)` (node 22, and the
/// browsers): `name in draft` is true for each, so the add row refuses
/// them as duplicates.
pub const OBJECT_PROTOTYPE_KEYS: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

/// The add row's name, as `AddKeyRow` reads it (page.tsx:1673).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewKey {
    /// `name.trim()`.
    pub trimmed: String,
    /// `trimmed in draft`: an own key, or one of `Object.prototype`'s.
    pub duplicate: bool,
}

impl NewKey {
    pub fn of(draft: &Value, name: &str) -> Self {
        let trimmed = claudius_agent::js::trim(name).to_owned();
        let own = draft.as_object().is_some_and(|m| m.contains_key(&trimmed));
        let duplicate = own || OBJECT_PROTOTYPE_KEYS.contains(&trimmed.as_str());
        NewKey { trimmed, duplicate }
    }

    /// "Add key" is enabled (`disabled={!trimmed || duplicate}`, page.tsx:1704).
    pub fn addable(&self) -> bool {
        !self.trimmed.is_empty() && !self.duplicate
    }

    /// The button's title (page.tsx:1705).
    pub fn title(&self) -> Option<&'static str> {
        self.duplicate.then_some("Key already exists")
    }
}

/// `add()` (page.tsx:1674): the draft with the trimmed name set to the
/// type's first value; `None` (nothing happens) when the name is blank or
/// taken.
pub fn add_key(draft: &Value, name: &str, ty: NewKeyType) -> Option<Value> {
    let key = NewKey::of(draft, name);
    if !key.addable() {
        return None;
    }
    update_key(draft, &key.trimmed, Some(ty.initial()))
}

/// A row's ×: `update({ [name]: undefined })` (page.tsx:1556), so the key
/// leaves the draft and the next save unsets it.
pub fn remove_key(draft: &Value, key: &str) -> Option<Value> {
    update_key(draft, key, None)
}

/// The number row's edit (page.tsx:1588): blank text is ignored (a
/// browser's number input reads anything it can't take as `""`), and so is
/// a value that isn't a finite number; else `Number(text)`.
pub fn number_row_value(text: &str) -> Option<Value> {
    if claudius_agent::js::trim(text).is_empty() {
        return None;
    }
    let n = claudius_agent::js::to_number(text);
    n.is_finite().then(|| claudius_core::js_num(n))
}

/// The JSON row's text: `JSON.stringify(value, null, 2)` (page.tsx:1631).
pub fn json_row_text(value: &Value) -> String {
    claudius_core::js_string::stringify_pretty(value)
}

/// The JSON row's edit (page.tsx:1633): `JSON.parse(text)`, or V8's message.
pub fn json_row_value(text: &str) -> Result<Value, String> {
    claudius_core::js_string::parse(text)
}

/// The JSON row's height in lines: `Math.min(10, Math.max(2, lines))`
/// (page.tsx:1648).
pub fn json_row_lines(text: &str) -> usize {
    text.split('\n').count().clamp(2, 10)
}
