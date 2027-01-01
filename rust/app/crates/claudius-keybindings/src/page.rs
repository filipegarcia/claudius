//! [`KeybindingsPage`]: the Keybindings page as a model without GPUI. Each
//! action returns the [`Out`]s to carry out (the requests, a navigation);
//! each reply comes back through its `*_settled` method.
//!
//! - Mounting reads the file; the header says "loading…" until it lands, and
//!   "— file does not exist yet" until a read says it exists. A newer read
//!   drops an older one's answer.
//! - The form shows the file's bindings by context ([`types::Form`]) and
//!   writes back everything else the file holds as it was (GF266).
//! - Nothing is edited or saved until a read landed: a file that can't be
//!   read is never replaced (GF295). One whose JSON the form can't hold only
//!   opens as raw JSON.
//! - Raw JSON is the same text: switching carries what was typed over.
//! - Save sends the form's file, or the raw JSON. A refused or lost write shows
//!   its error; an ok one reads the file again. What was
//!   typed meanwhile stays, unsaved (GF373).
//! - Unsaved text stays over a later read. When the file changed under it,
//!   the page says so before Save replaces it.

use claudius_core::js_string;
use serde_json::Value;

use crate::data::Reply;
use crate::types::{self, Field, Form, Loaded, Row};

/// What the page asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/keybindings`, answered through
    /// [`KeybindingsPage::read_settled`] with this `seq`.
    Read { seq: u64 },
    /// `PUT /api/keybindings {data}`, answered through
    /// [`KeybindingsPage::write_settled`].
    Write { data: Value },
    /// The header's "Chat".
    Navigate(String),
}

/// The page's state (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct KeybindingsPage {
    pub path: String,
    pub exists: bool,
    /// The form, or why the file has none (empty until a read lands).
    pub form: Result<Form, String>,
    pub loading: bool,
    pub error: Option<String>,
    pub dirty: bool,
    pub saving: bool,
    pub show_raw: bool,
    pub raw_draft: String,
    /// The file changed after the unsaved text was typed.
    pub changed: bool,
    /// The last read landed.
    readable: bool,
    /// The file's JSON the text was typed over.
    over: Value,
    /// The raw JSON was typed in since it was filled.
    raw_typed: bool,
    /// Bumped by every edit.
    rev: u64,
    /// The edit and the JSON of the save under way.
    sent: Option<(u64, Value)>,
    read_seq: u64,
}

impl KeybindingsPage {
    /// The page mounted, and its first read.
    pub fn mount() -> (KeybindingsPage, Vec<Out>) {
        let mut page = KeybindingsPage {
            path: String::new(),
            exists: false,
            form: Err(String::new()),
            loading: true,
            error: None,
            dirty: false,
            saving: false,
            show_raw: false,
            raw_draft: String::new(),
            changed: false,
            readable: false,
            over: Value::Null,
            raw_typed: false,
            rev: 0,
            sent: None,
            read_seq: 0,
        };
        let outs = page.refresh();
        (page, outs)
    }

    /// The page again, as it was left with unsaved text: a save's answer is
    /// gone, and the file is read again under the text.
    pub fn resume(&mut self) -> Vec<Out> {
        self.saving = false;
        self.refresh()
    }

    /// Reads the file (the error stays until the read lands).
    pub fn refresh(&mut self) -> Vec<Out> {
        self.loading = true;
        self.read_seq += 1;
        vec![Out::Read { seq: self.read_seq }]
    }

    /// The file's own text again, in place of what was typed.
    pub fn discard(&mut self) -> Vec<Out> {
        self.dirty = false;
        self.refresh()
    }

    /// A read answered; an older one's answer changes nothing.
    pub fn read_settled(&mut self, seq: u64, reply: Result<Loaded, String>) -> Vec<Out> {
        if seq != self.read_seq {
            return Vec::new();
        }
        self.loading = false;
        let d = match reply {
            Ok(d) => d,
            Err(e) => {
                self.readable = false;
                self.error = Some(e);
                return Vec::new();
            }
        };
        self.readable = true;
        self.path = d.path.clone();
        self.exists = d.exists;
        self.error = None;
        // A save left behind may have landed.
        if let Some((rev, sent)) = self.sent.take()
            && sent == d.data
        {
            self.dirty &= rev != self.rev;
            self.over = sent;
        }
        if self.dirty {
            self.changed = self.over != d.data;
            return Vec::new();
        }
        self.changed = false;
        self.raw_typed = false;
        self.raw_draft = d.raw();
        self.form = Form::read(&d.data);
        self.over = d.data;
        Vec::new()
    }

    /// The form's rows.
    pub fn rows(&self) -> &[Row] {
        self.form.as_ref().map_or(&[], |f| &f.rows)
    }

    /// The header's count.
    pub fn total(&self) -> usize {
        self.rows().len()
    }

    /// What the page has to say above the form or the raw JSON.
    pub fn notices(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.changed {
            out.push(types::CHANGED.to_owned());
        }
        match &self.form {
            _ if self.show_raw => {}
            Err(why) if !why.is_empty() => out.push(format!("{why} {}", types::RAW_ONLY)),
            Err(_) => {}
            Ok(f) => {
                if f.flat > 0 {
                    out.push(types::FLAT.to_owned());
                }
                if f.dropped > 0 {
                    out.push(types::DROPPED.to_owned());
                }
                if f.others > 0 {
                    out.push(types::others(f.others));
                }
            }
        }
        out
    }

    /// The toggle's label.
    pub fn toggle_label(&self) -> &'static str {
        if self.show_raw {
            types::FORM
        } else {
            types::RAW_JSON
        }
    }

    /// The toggle: what was typed on one side is carried to the other. Raw
    /// JSON that doesn't parse stays, with its error.
    pub fn toggle_raw(&mut self) -> Vec<Out> {
        if self.show_raw {
            if self.raw_typed {
                match js_string::parse(&self.raw_draft) {
                    Ok(v) => self.form = Form::read(&v),
                    Err(e) => {
                        self.error = Some(format!("raw JSON: {e}"));
                        return Vec::new();
                    }
                }
                self.raw_typed = false;
            }
        } else if self.dirty
            && let Ok(form) = &self.form
        {
            match form.data() {
                Ok(v) => self.raw_draft = types::raw(&v),
                Err(e) => {
                    self.error = Some(e);
                    return Vec::new();
                }
            }
        }
        self.error = self.error.take().filter(|_| !self.readable);
        self.show_raw = !self.show_raw;
        Vec::new()
    }

    /// Whether Add and the rows are on.
    pub fn can_add(&self) -> bool {
        !self.show_raw && self.readable && self.form.is_ok()
    }

    fn edited(&mut self) {
        self.dirty = true;
        self.rev += 1;
    }

    pub fn add(&mut self) -> Vec<Out> {
        if self.can_add()
            && let Ok(f) = &mut self.form
        {
            f.add();
            self.edited();
        }
        Vec::new()
    }

    pub fn remove(&mut self, i: usize) -> Vec<Out> {
        if let Ok(f) = &mut self.form
            && i < f.rows.len()
        {
            f.rows.remove(i);
            self.edited();
        }
        Vec::new()
    }

    /// What row `i`'s `field` input shows.
    pub fn text(&self, i: usize, field: Field) -> String {
        self.rows()
            .get(i)
            .map(|r| r.text(field))
            .unwrap_or_default()
    }

    /// Row `i`'s warnings.
    pub fn warnings(&self, i: usize) -> Vec<String> {
        self.rows().get(i).map(Row::warnings).unwrap_or_default()
    }

    /// Typing `text` into row `i`'s `field`.
    pub fn type_text(&mut self, i: usize, field: Field, text: &str) -> Vec<Out> {
        if let Ok(f) = &mut self.form
            && let Some(r) = f.rows.get_mut(i)
            && r.text(field) != text
        {
            r.set(field, text);
            self.edited();
        }
        Vec::new()
    }

    /// Typing in the raw JSON.
    pub fn edit_raw(&mut self, text: &str) -> Vec<Out> {
        if self.raw_draft != text {
            self.raw_draft = text.to_owned();
            self.raw_typed = true;
            self.edited();
        }
        Vec::new()
    }

    /// Whether Save is on: with something to write (a flat list is, as it
    /// stands), over a file that could be read.
    pub fn can_save(&self) -> bool {
        let flat = !self.show_raw && self.form.as_ref().is_ok_and(|f| f.flat > 0);
        (self.dirty || flat) && !self.saving && self.readable
    }

    /// The file, when it has unsaved text.
    pub fn unsaved(&self) -> Option<&str> {
        self.dirty.then_some("keybindings.json")
    }

    /// Save's label.
    pub fn save_label(&self) -> &'static str {
        if self.saving {
            types::SAVING
        } else {
            types::SAVE
        }
    }

    pub fn save(&mut self) -> Vec<Out> {
        if !self.can_save() {
            return Vec::new();
        }
        let data = match &self.form {
            _ if self.show_raw => {
                js_string::parse(&self.raw_draft).map_err(|e| format!("raw JSON: {e}"))
            }
            Ok(f) => f.data(),
            Err(why) => Err(why.clone()),
        };
        match data {
            Ok(data) => {
                self.saving = true;
                self.error = None;
                self.sent = Some((self.rev, data.clone()));
                vec![Out::Write { data }]
            }
            Err(e) => {
                self.error = Some(e);
                Vec::new()
            }
        }
    }

    /// The write answered.
    pub fn write_settled(&mut self, reply: Reply) -> Vec<Out> {
        self.saving = false;
        let why = match reply {
            Reply::Ok => {
                if let Some((rev, data)) = &self.sent {
                    self.dirty = *rev != self.rev;
                    self.over = data.clone();
                }
                return self.refresh();
            }
            Reply::Failed(e) | Reply::Rejected(e) => e,
        };
        self.sent = None;
        self.error = Some(format!("save failed: {why}"));
        Vec::new()
    }

    /// The header's "Chat".
    pub fn chat_link(&mut self) -> Vec<Out> {
        vec![Out::Navigate("/".into())]
    }
}
