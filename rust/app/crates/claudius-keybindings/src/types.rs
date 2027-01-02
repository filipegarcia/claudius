//! What the Keybindings page reads and shows: the `GET /api/keybindings`
//! answer ([`Loaded`], `lib/server/keybindings.ts`'s `readKeybindings`), the
//! file as the form edits it ([`Form`]), the key warning
//! (`lib/shared/keybinding-keys.ts`'s `keybindingKeyWarning`, CC 2.1.293)
//! and the page's labels.
//!
//! The form writes what Claude Code reads (GF266), `bindings` being blocks of
//! keys by context:
//!
//! ```json
//! {"bindings": [{"context": "Chat", "bindings": {"ctrl+k ctrl+s": "chat:submit"}}]}
//! ```
//!
//! The web page writes a flat list (`{chord, key, command, when, args}`),
//! which Claude Code ignores. It reads here as rows, and the next Save writes
//! it as blocks.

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
/// Over a file that changed while it was edited.
pub const CHANGED: &str =
    "The file has changed since you began editing it. Save replaces it with what you see here.";
pub const READ_AGAIN: &str = "Read the file again";
/// Over a file the form has nothing for.
pub const RAW_ONLY: &str = "Edit it as raw JSON.";
/// Over the web page's flat list.
pub const FLAT: &str = "This file holds a list in an old format, which Claude Code can't read. \
    Check each row's context, then Save writes it in the right one.";
pub const DROPPED: &str =
    "Claude Code has no \"when\" or \"args\" for a binding: Save leaves them out.";
/// Entries of `bindings` that aren't rows.
pub fn others(n: usize) -> String {
    let (what, are) = if n == 1 {
        ("entry", "isn't")
    } else {
        ("entries", "aren't")
    };
    format!("{n} {what} of the file {are} shown here. Save keeps them; Raw JSON shows them.")
}
/// Add's new row (page.tsx:99).
pub const NEW_KEY: &str = "ctrl+shift+p";
/// The raw JSON's `rows={28}` (page.tsx:153).
pub const RAW_ROWS: usize = 28;

/// One of a row's inputs, in the order the row shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Context,
    Key,
    Command,
}

impl Field {
    pub const ALL: [Field; 3] = [Field::Context, Field::Key, Field::Command];

    /// Its name in the test selectors.
    pub fn prop(self) -> &'static str {
        match self {
            Field::Context => "context",
            Field::Key => "key",
            Field::Command => "command",
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Field::Context => "context (e.g. Chat)",
            Field::Key => "key (e.g. ctrl+s, ctrl+k ctrl+s)",
            Field::Command => "action (e.g. chat:submit, command:clear), null to unbind",
        }
    }
}

/// The contexts Claude Code knows.
pub const CONTEXTS: [&str; 30] = [
    "Global",
    "Chat",
    "Autocomplete",
    "Confirmation",
    "HeldMessage",
    "PermissionPrompt",
    "Help",
    "Transcript",
    "HistorySearch",
    "Task",
    "ThemePicker",
    "Settings",
    "Tabs",
    "Attachments",
    "Footer",
    "AbovePrompt",
    "AbovePromptInput",
    "AbovePromptSelect",
    "Pane",
    "PaneField",
    "MessageSelector",
    "DiffDialog",
    "DiffPanel",
    "ModelPicker",
    "EffortSlider",
    "Select",
    "Plugin",
    "Scroll",
    "Agents",
    "VoiceCall",
];

/// A new file's first keys, which point an editor at its schema.
const HEAD: [(&str, &str); 2] = [
    (
        "$schema",
        "https://www.schemastore.org/claude-code-keybindings.json",
    ),
    ("$docs", "https://code.claude.com/docs/en/keybindings"),
];

/// A binding as a row shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub context: String,
    pub key: String,
    /// The action; `null` takes the key's default away. Anything else is the
    /// file's, kept until it is edited.
    pub action: Value,
    /// The entry of the file's `bindings` it came from.
    block: Option<usize>,
    /// Added or typed in here: what Save checks.
    edited: bool,
}

impl Row {
    /// Add's row.
    fn added() -> Row {
        Row {
            context: "Chat".into(),
            key: NEW_KEY.into(),
            action: Value::String(String::new()),
            block: None,
            edited: true,
        }
    }

    pub fn text(&self, field: Field) -> String {
        match (field, &self.action) {
            (Field::Context, _) => self.context.clone(),
            (Field::Key, _) => self.key.clone(),
            (Field::Command, Value::String(s)) => s.clone(),
            (Field::Command, v) => js_string::stringify(v),
        }
    }

    pub fn set(&mut self, field: Field, text: &str) {
        self.edited = true;
        match field {
            Field::Context => self.context = text.to_owned(),
            Field::Key => self.key = text.to_owned(),
            Field::Command if text == "null" => self.action = Value::Null,
            Field::Command => self.action = Value::String(text.to_owned()),
        }
    }

    /// What Claude Code would make of it, when that isn't what it says.
    pub fn warnings(&self) -> Vec<String> {
        let mut out: Vec<String> = keybinding_key_warning(Some(&self.key))
            .into_iter()
            .collect();
        if !self.context.is_empty() && !CONTEXTS.contains(&self.context.as_str()) {
            out.push(format!(
                "Claude Code has no context \"{}\", such as Chat or Global.",
                self.context
            ));
        }
        match &self.action {
            Value::Null => {}
            Value::String(s) if s.is_empty() || s.contains(':') => {}
            _ => out.push(format!(
                "{} isn't an action, such as chat:submit or command:clear.",
                js_string::stringify(&self.action)
            )),
        }
        out
    }
}

/// An entry of `bindings`, by what the form does with it.
enum Entry<'a> {
    /// `{context, bindings: {key: action}}`.
    Block(&'a str, &'a Map<String, Value>),
    /// `{chord?, key, command, when?, args?}`: what the web page writes, which
    /// Claude Code can't read.
    Flat(Row),
    /// Kept as it is.
    Other,
}

fn entry(i: usize, v: &Value) -> Entry<'_> {
    if let (Some(Value::String(context)), Some(Value::Object(keys))) =
        (v.get("context"), v.get("bindings"))
    {
        return Entry::Block(context, keys);
    }
    let text = |k: &str| v.get(k).and_then(Value::as_str);
    let (None, Some(key), Some(command)) = (v.get("bindings"), text("key"), text("command")) else {
        return Entry::Other;
    };
    // A space names the key here, and parts two strokes there.
    let stroke = |s: &str| {
        if s == " " {
            "space".into()
        } else {
            s.to_owned()
        }
    };
    let action = match command.strip_prefix('/') {
        Some(name) => format!("command:{name}"),
        None => command.to_owned(),
    };
    let context = match text("context") {
        Some(c) => c.to_owned(),
        None => context_of(&action).to_owned(),
    };
    Entry::Flat(Row {
        context,
        key: match text("chord").filter(|c| !c.is_empty()) {
            Some(chord) => format!("{} {}", stroke(chord), stroke(key)),
            None => stroke(key),
        },
        action: Value::String(action),
        block: Some(i),
        edited: true,
    })
}

/// The context an action's name belongs to, for a binding that has none.
fn context_of(action: &str) -> &'static str {
    match action.split(':').next().unwrap_or_default() {
        "app" => "Global",
        "history" if action == "history:search" => "Global",
        "autocomplete" => "Autocomplete",
        "confirm" | "permission" => "Confirmation",
        "heldMessage" => "HeldMessage",
        "permissionPrompt" => "PermissionPrompt",
        "help" => "Help",
        "transcript" => "Transcript",
        "historySearch" => "HistorySearch",
        "task" => "Task",
        "theme" => "ThemePicker",
        "settings" => "Settings",
        "tabs" => "Tabs",
        "attachments" => "Attachments",
        "footer" => "Footer",
        "abovePrompt" => "AbovePrompt",
        "pane" => "Pane",
        "diff" => "DiffDialog",
        "modelPicker" => "ModelPicker",
        "effortSlider" => "EffortSlider",
        "select" => "Select",
        "plugin" => "Plugin",
        "scroll" | "selection" => "Scroll",
        "agents" => "Agents",
        _ => "Chat",
    }
}

/// The file as the form edits it: its rows, over everything else it holds,
/// which [`Form::data`] writes back as it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub rows: Vec<Row>,
    /// The file's other top-level keys.
    extras: Map<String, Value>,
    /// The file's `bindings`.
    blocks: Vec<Value>,
    /// Its `$schema` and `$docs` are still to be written.
    new: bool,
    /// Entries in the web page's flat format.
    pub flat: usize,
    /// Of those, the ones with a `when` or `args`, which have no equivalent.
    pub dropped: usize,
    /// Entries the form can't show.
    pub others: usize,
}

impl Form {
    /// The form over the file's JSON, or why there is none: writing one would
    /// replace what the file has.
    pub fn read(data: &Value) -> Result<Form, String> {
        let none = Map::new();
        let map = match data {
            Value::Null => &none,
            Value::Object(m) => m,
            _ => return Err("The file isn't a JSON object.".into()),
        };
        let blocks = match map.get("bindings") {
            None => Vec::new(),
            Some(Value::Array(a)) => a.clone(),
            Some(_) => return Err("The file's \"bindings\" isn't a list.".into()),
        };
        let mut form = Form {
            rows: Vec::new(),
            extras: js::own_keys_order(map)
                .into_iter()
                .filter(|(k, _)| k.as_str() != "bindings")
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            blocks: Vec::new(),
            new: !map.contains_key("bindings"),
            flat: 0,
            dropped: 0,
            others: 0,
        };
        for (i, v) in blocks.iter().enumerate() {
            match entry(i, v) {
                Entry::Block(context, keys) => {
                    form.rows.extend(keys.iter().map(|(key, action)| Row {
                        context: context.to_owned(),
                        key: key.clone(),
                        action: action.clone(),
                        block: Some(i),
                        edited: false,
                    }));
                }
                Entry::Flat(row) => {
                    form.flat += 1;
                    let set = |k| v.get(k).is_some_and(|v| !v.is_null());
                    form.dropped += usize::from(set("when") || set("args"));
                    form.new = true;
                    form.rows.push(row);
                }
                Entry::Other => form.others += 1,
            }
        }
        form.blocks = blocks;
        Ok(form)
    }

    pub fn add(&mut self) {
        self.rows.push(Row::added());
    }

    /// The file to write: each row in its own block, or in the first one with
    /// its context; what the form doesn't show as it was. Refused when a row
    /// isn't filled in, or would silently replace another one.
    pub fn data(&self) -> Result<Value, String> {
        let mut out: Vec<Option<Value>> = Vec::new();
        for (i, v) in self.blocks.iter().enumerate() {
            out.push(match entry(i, v) {
                Entry::Flat(_) => None,
                Entry::Other => Some(v.clone()),
                Entry::Block(_, keys) => {
                    let mut v = v.clone();
                    if !keys.is_empty() {
                        v["bindings"] = Value::Object(Map::new());
                    }
                    Some(v)
                }
            });
        }
        let holds = |v: &Option<Value>, context: &str| {
            v.as_ref().is_some_and(|v| {
                v.get("context").and_then(Value::as_str) == Some(context)
                    && v.get("bindings").is_some_and(Value::is_object)
            })
        };
        for (n, row) in self.rows.iter().enumerate() {
            if row.edited {
                let empty = [
                    (row.context.is_empty(), "context"),
                    (row.key.is_empty(), "key"),
                    (row.action == "", "action"),
                ];
                if let Some((_, what)) = empty.into_iter().find(|(e, _)| *e) {
                    return Err(format!("Row {} has no {what}.", n + 1));
                }
            }
            let twin = |r: &Row| r.context == row.context && r.key == row.key;
            if row.edited && self.rows.iter().filter(|r| twin(r)).count() > 1 {
                let (key, context) = (&row.key, &row.context);
                return Err(format!("\"{key}\" is bound twice in {context}."));
            }
            let own = row.block.filter(|i| holds(&out[*i], &row.context));
            let at = own.or_else(|| out.iter().position(|v| holds(v, &row.context)));
            let at = at.unwrap_or_else(|| {
                let mut block = Map::new();
                block.insert("context".into(), row.context.clone().into());
                block.insert("bindings".into(), Value::Object(Map::new()));
                out.push(Some(Value::Object(block)));
                out.len() - 1
            });
            if let Some(v) = out[at].as_mut() {
                v["bindings"][row.key.as_str()] = row.action.clone();
            }
        }
        // A block its last row left goes, unless it holds something else.
        let left = |i: usize, v: &Value| {
            let had = self.blocks.get(i).is_some_and(|b| b != v);
            let empty = |v: &Value| v["bindings"].as_object().is_some_and(Map::is_empty);
            had && empty(v) && v.as_object().is_some_and(|m| m.len() == 2)
        };
        let list = (out.into_iter().enumerate())
            .filter_map(|(i, v)| v.filter(|v| !left(i, v)))
            .collect();
        let mut file = Map::new();
        for (k, v) in HEAD.into_iter().filter(|_| self.new) {
            let v = self.extras.get(k).cloned().unwrap_or_else(|| v.into());
            file.insert(k.into(), v);
        }
        for (k, v) in &self.extras {
            file.entry(k.clone()).or_insert_with(|| v.clone());
        }
        file.insert("bindings".into(), Value::Array(list));
        Ok(Value::Object(file))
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

    /// `JSON.stringify(d.data ?? {}, null, 2)`.
    pub fn raw(&self) -> String {
        raw(&self.data)
    }
}

/// A file's JSON as the raw view shows it.
pub fn raw(data: &Value) -> String {
    match data {
        Value::Null => "{}".into(),
        v => js_string::stringify_pretty(v),
    }
}
