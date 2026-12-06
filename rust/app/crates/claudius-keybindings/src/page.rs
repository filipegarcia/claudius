//! [`KeybindingsPage`]: `app/[workspaceId]/keybindings/page.tsx` as a
//! model without GPUI. Each action returns the [`Out`]s to carry out (the
//! requests, a navigation); each reply comes back through its `*_settled`
//! method.
//!
//! The page's rules, as the TS runs them:
//! - mounting reads the file (the effect, page.tsx:23); the header says
//!   "loading…" until it lands, and "— file does not exist yet" until a
//!   read says it exists (`exists` starts `false`);
//! - a read that lands sets the path, `exists`, the bindings (`data.bindings`
//!   when it is an array, else none), the other top-level keys and the raw
//!   JSON draft (`JSON.stringify(data ?? {}, null, 2)`), and clears dirty
//!   and the error; a failed one shows its message and keeps the rest
//!   (page.tsx:30-46). A newer read aborts an older one (its answer is
//!   dropped, page.tsx:22);
//! - the form edits a binding's chord, key, command, when and args; an
//!   empty chord or when is `undefined`, a blank args is `undefined`, an
//!   args that isn't JSON changes nothing (the input snaps back to the
//!   binding's args), and every other edit, Add and Remove make the page
//!   dirty (page.tsx:86-101, :212-218);
//! - "Raw JSON" / "Form" flips between the form and the raw draft without
//!   syncing them; Add is off in the raw JSON; typing in it makes the page
//!   dirty (page.tsx:126, :149);
//! - Save is on when dirty and not saving. It sends the raw draft through
//!   `JSON.parse` (a bad one shows `raw JSON: <message>`) or the form's
//!   `{ ...extras, bindings }`; a refused write shows `save failed:
//!   <status>`, an ok one re-reads (page.tsx:59-84). Neither clears an
//!   earlier error: only a read that lands does.

use serde_json::{Map, Value};

use crate::data::Reply;
use crate::types::{self, Binding, Field, Loaded};

/// What the page asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/keybindings`, answered through
    /// [`KeybindingsPage::read_settled`] with this `seq`.
    Read { seq: u64 },
    /// `PUT /api/keybindings {data}`, answered through
    /// [`KeybindingsPage::write_settled`].
    Write { data: Value },
    /// `<Link href="/">` (the header's "Chat").
    Navigate(String),
}

/// The page's state (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct KeybindingsPage {
    pub path: String,
    pub exists: bool,
    pub bindings: Vec<Binding>,
    /// The file's other top-level keys, written back before `bindings`.
    pub extras: Map<String, Value>,
    /// `useState(true)`.
    pub loading: bool,
    pub error: Option<String>,
    pub dirty: bool,
    pub saving: bool,
    pub show_raw: bool,
    pub raw_draft: String,
    /// The latest read (the effect's `AbortController`).
    read_seq: u64,
}

impl KeybindingsPage {
    /// The page mounted, and its first read.
    pub fn mount() -> (KeybindingsPage, Vec<Out>) {
        let mut page = KeybindingsPage {
            path: String::new(),
            exists: false,
            bindings: Vec::new(),
            extras: Map::new(),
            loading: true,
            error: None,
            dirty: false,
            saving: false,
            show_raw: false,
            raw_draft: String::new(),
            read_seq: 0,
        };
        let outs = page.read();
        (page, outs)
    }

    fn read(&mut self) -> Vec<Out> {
        self.read_seq += 1;
        vec![Out::Read { seq: self.read_seq }]
    }

    /// `refresh()` (page.tsx:54): "loading…" and a new read (the error
    /// stays until it lands).
    pub fn refresh(&mut self) -> Vec<Out> {
        self.loading = true;
        self.read()
    }

    /// A read answered (page.tsx:30-50). An aborted one (`seq` isn't the
    /// latest) changes nothing.
    pub fn read_settled(&mut self, seq: u64, reply: Result<Loaded, String>) -> Vec<Out> {
        if seq != self.read_seq {
            return Vec::new();
        }
        match reply {
            Ok(d) => {
                self.path = d.path.clone();
                self.exists = d.exists;
                self.bindings = d.bindings();
                self.extras = d.extras();
                self.raw_draft = d.raw();
                self.dirty = false;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
        Vec::new()
    }

    /// The header's count (`bindings.length`).
    pub fn total(&self) -> usize {
        self.bindings.len()
    }

    /// The toggle's label (page.tsx:128).
    pub fn toggle_label(&self) -> &'static str {
        if self.show_raw {
            types::FORM
        } else {
            types::RAW_JSON
        }
    }

    /// The toggle (page.tsx:126): the form and the raw draft stay as they
    /// are.
    pub fn toggle_raw(&mut self) -> Vec<Out> {
        self.show_raw = !self.show_raw;
        Vec::new()
    }

    /// Add's `disabled={showRaw}`.
    pub fn can_add(&self) -> bool {
        !self.show_raw
    }

    /// `addBinding` (page.tsx:98).
    pub fn add(&mut self) -> Vec<Out> {
        if self.can_add() {
            self.bindings.push(Binding::new_row());
            self.dirty = true;
        }
        Vec::new()
    }

    /// `removeBinding(i)` (page.tsx:93).
    pub fn remove(&mut self, i: usize) -> Vec<Out> {
        if i < self.bindings.len() {
            self.bindings.remove(i);
        }
        self.dirty = true;
        Vec::new()
    }

    /// What row `i`'s `field` input shows.
    pub fn text(&self, i: usize, field: Field) -> String {
        self.bindings
            .get(i)
            .map(|b| b.text(field))
            .unwrap_or_default()
    }

    /// Row `i`'s key warnings.
    pub fn warnings(&self, i: usize) -> Vec<String> {
        self.bindings
            .get(i)
            .map(Binding::warnings)
            .unwrap_or_default()
    }

    /// Typing `text` into row `i`'s `field` (the inputs' `onChange`,
    /// page.tsx:174-218).
    pub fn type_text(&mut self, i: usize, field: Field, text: &str) -> Vec<Out> {
        let value = match field {
            // `e.target.value || undefined`.
            Field::Chord | Field::When => {
                (!text.is_empty()).then(|| Value::String(text.to_owned()))
            }
            Field::Key | Field::Command => Some(Value::String(text.to_owned())),
            Field::Args => {
                if claudius_agent::js::trim(text).is_empty() {
                    None
                } else {
                    match claudius_core::js_string::parse(text) {
                        Ok(v) => Some(v),
                        // "keep as-is, user is mid-typing".
                        Err(_) => return Vec::new(),
                    }
                }
            }
        };
        if let Some(b) = self.bindings.get_mut(i) {
            b.patch(field.prop(), value);
        }
        self.dirty = true;
        Vec::new()
    }

    /// The raw JSON's `onChange` (page.tsx:156).
    pub fn edit_raw(&mut self, text: &str) -> Vec<Out> {
        self.raw_draft = text.to_owned();
        self.dirty = true;
        Vec::new()
    }

    /// Save's `disabled={!dirty || saving}` (page.tsx:139).
    pub fn can_save(&self) -> bool {
        self.dirty && !self.saving
    }

    /// Save's label.
    pub fn save_label(&self) -> &'static str {
        if self.saving {
            types::SAVING
        } else {
            types::SAVE
        }
    }

    /// The file the form would write: `{ ...extras, bindings }`.
    pub fn form_data(&self) -> Value {
        types::form_data(&self.extras, &self.bindings)
    }

    /// `onSave` (page.tsx:59).
    pub fn save(&mut self) -> Vec<Out> {
        if !self.can_save() {
            return Vec::new();
        }
        let data = if self.show_raw {
            match claudius_core::js_string::parse(&self.raw_draft) {
                Ok(v) => v,
                Err(e) => {
                    // `return` in the `try`: `finally` clears saving.
                    self.error = Some(format!("raw JSON: {e}"));
                    return Vec::new();
                }
            }
        } else {
            self.form_data()
        };
        self.saving = true;
        vec![Out::Write { data }]
    }

    /// The `PUT` answered (page.tsx:76-83): ok re-reads; a refusal shows
    /// its status; a rejected fetch (uncaught in the TS) only ends the
    /// save, as `finally` does.
    pub fn write_settled(&mut self, reply: Reply) -> Vec<Out> {
        self.saving = false;
        match reply {
            Reply::Ok => self.refresh(),
            Reply::Failed(status) => {
                self.error = Some(format!("save failed: {status}"));
                Vec::new()
            }
            Reply::Rejected(_) => Vec::new(),
        }
    }

    /// The header's "Chat" (`<Link href="/">`).
    pub fn chat_link(&mut self) -> Vec<Out> {
        vec![Out::Navigate("/".into())]
    }
}
