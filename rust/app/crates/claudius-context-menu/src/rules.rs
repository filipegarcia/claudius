//! Which items for which click: `buildContextMenuTemplate` in
//! `electron/ipc/context-menu.ts`, without Electron.
//!
//! Pure: a [`Target`] (what was right-clicked) in, the [`Entry`] list out,
//! no clipboard, no window. [`crate::native`] turns the list into the OS
//! menu and runs each item's [`Command`].

use claudius_core::js_string::encode_uri_component;

/// `QUICK_ACTION_TEMPLATES.explain` (`context-menu.ts:41`).
pub const EXPLAIN_TEMPLATE: &str = "Explain this in plain language:\n\n";
/// `QUICK_ACTION_TEMPLATES.summarize` (`context-menu.ts:42`).
pub const SUMMARIZE_TEMPLATE: &str = "Summarize this concisely (bullet points if useful):\n\n";

/// `SELECTION_LABEL_MAX` (`context-menu.ts:117`): the selection preview's
/// cap in the "Start New Chat With" label, in UTF-16 units.
pub const SELECTION_LABEL_MAX: usize = 30;

/// At most this many spelling suggestions (`suggestions.slice(0, 5)`).
pub const MAX_SUGGESTIONS: usize = 5;

/// `ContextMenuParams["editFlags"]`: what the focused field allows. `None`
/// in [`Target::edit_flags`] enables every item (`editFlags?.canCut !==
/// false`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditFlags {
    pub can_cut: bool,
    pub can_copy: bool,
    pub can_paste: bool,
    pub can_select_all: bool,
}

/// `ContextMenuParamsLike` (`context-menu.ts:104-115`): what was clicked.
/// `x` / `y` only fed "Inspect Element", which has no native counterpart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    /// `params.linkURL`: the raw href, `""` off a link.
    pub link_url: String,
    /// `params.selectionText`: the selection, `""` for none.
    pub selection_text: String,
    /// `params.isEditable`.
    pub is_editable: bool,
    /// `params.editFlags`.
    pub edit_flags: Option<EditFlags>,
    /// `params.misspelledWord`: the word under the cursor when the spell
    /// checker flags it, `""` otherwise.
    pub misspelled_word: String,
    /// `params.dictionarySuggestions`.
    pub dictionary_suggestions: Vec<String>,
}

impl Target {
    /// A right-click on a link.
    pub fn link(href: impl Into<String>) -> Self {
        Self {
            link_url: href.into(),
            ..Self::default()
        }
    }

    /// A right-click over selected (read-only) text.
    pub fn selection(text: impl Into<String>) -> Self {
        Self {
            selection_text: text.into(),
            ..Self::default()
        }
    }
}

/// What the host can do beyond the clipboard and the browser. The TS
/// always had a renderer to push to; natively the chat's "new chat with
/// this text" and "append to the composer" plumbing (`chat:new-with-text`,
/// `chat:append-to-composer`) is a follow-up, so their items stay out of
/// the menu until the host says it handles them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Host {
    /// [`Command::StartNewChatWithText`] and
    /// [`Command::AppendToComposer`] have a handler.
    pub chat: bool,
}

/// What an item does (`ContextMenuCallbacks` plus the Electron roles).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// `cb.replaceMisspelling(word)`.
    ReplaceMisspelling(String),
    /// `cb.addToDictionary(word)`.
    AddToDictionary(String),
    /// `cb.openExternal(url)`: the link opener ([`crate::links::open_external`]).
    OpenExternal(String),
    /// `cb.copyText(text)`: the text to the clipboard.
    CopyText(String),
    /// `role: "cut"` (an editable field).
    Cut,
    /// `role: "copy"` in an editable field.
    Copy,
    /// `role: "paste"`.
    Paste,
    /// `role: "selectAll"` in an editable field.
    SelectAll,
    /// `role: "copy"` over read-only text: the selection, as captured.
    CopySelection(String),
    /// `role: "selectAll"` over read-only text.
    SelectAllText,
    /// `cb.startNewChatWithText(text)`.
    StartNewChatWithText(String),
    /// `cb.appendToCurrentComposer(text)`.
    AppendToComposer(String),
}

/// One row of the menu (`MenuItemConstructorOptions`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A clickable (or disabled) item; `command` is `None` for the
    /// disabled "No spelling suggestions" note.
    Item {
        label: String,
        enabled: bool,
        command: Option<Command>,
    },
    /// `{ type: "separator" }`.
    Separator,
    /// `{ label, submenu }`.
    Submenu { label: String, items: Vec<Entry> },
}

impl Entry {
    fn item(label: impl Into<String>, command: Command) -> Self {
        Entry::Item {
            label: label.into(),
            enabled: true,
            command: Some(command),
        }
    }

    fn item_enabled(label: &str, enabled: bool, command: Command) -> Self {
        Entry::Item {
            label: label.to_owned(),
            enabled,
            command: Some(command),
        }
    }

    /// The row's label (`""` for a separator).
    pub fn label(&self) -> &str {
        match self {
            Entry::Item { label, .. } | Entry::Submenu { label, .. } => label,
            Entry::Separator => "",
        }
    }
}

/// `buildContextMenuTemplate(params, cb)` (`context-menu.ts:124-261`):
/// spelling first, then the link, the clipboard, the selection's power
/// moves.
///
/// Native differences: "Reload" and "Inspect Element" are the web view's
/// (`wc.reload()`, `wc.inspectElement`) and have no native counterpart, so
/// they are left out; the separators are then tidied (none leading,
/// trailing or doubled) where the TS relied on the trailing "Inspect
/// Element" to follow its last one.
pub fn build(target: &Target, host: Host) -> Vec<Entry> {
    let mut items = Vec::new();
    // `params.selectionText.trim().length > 0`.
    let has_selection = !js_trim(&target.selection_text).is_empty();
    let is_link = !target.link_url.is_empty();
    let is_editable = target.is_editable;
    let misspelled = target.misspelled_word.as_str();

    // ── Spelling suggestions (editable + misspelt word), `:141-157`.
    if is_editable && !misspelled.is_empty() {
        if target.dictionary_suggestions.is_empty() {
            items.push(Entry::Item {
                label: "No spelling suggestions".to_owned(),
                enabled: false,
                command: None,
            });
        } else {
            for word in target.dictionary_suggestions.iter().take(MAX_SUGGESTIONS) {
                items.push(Entry::item(
                    word.clone(),
                    Command::ReplaceMisspelling(word.clone()),
                ));
            }
        }
        items.push(Entry::item(
            "Add to Dictionary",
            Command::AddToDictionary(misspelled.to_owned()),
        ));
        items.push(Entry::Separator);
    }

    // ── Link items (link target trumps selection), `:160-170`. "Open Link
    // in Browser" only for a link the opener takes (U18c4:
    // `isSafeExternalUrl`, http / https / mailto); any other keeps "Copy
    // Link Address" alone.
    if is_link {
        if crate::links::safe_external_url(&target.link_url) {
            items.push(Entry::item(
                "Open Link in Browser",
                Command::OpenExternal(target.link_url.clone()),
            ));
        }
        items.push(Entry::item(
            "Copy Link Address",
            Command::CopyText(target.link_url.clone()),
        ));
        items.push(Entry::Separator);
    }

    // ── Standard clipboard, `:175-183`.
    if is_editable {
        let f = target.edit_flags;
        let on = |pick: fn(&EditFlags) -> bool| f.as_ref().is_none_or(pick);
        items.push(Entry::item_enabled("Cut", on(|f| f.can_cut), Command::Cut));
        items.push(Entry::item_enabled(
            "Copy",
            on(|f| f.can_copy),
            Command::Copy,
        ));
        items.push(Entry::item_enabled(
            "Paste",
            on(|f| f.can_paste),
            Command::Paste,
        ));
        items.push(Entry::item_enabled(
            "Select All",
            on(|f| f.can_select_all),
            Command::SelectAll,
        ));
    } else if has_selection {
        items.push(Entry::item(
            "Copy",
            Command::CopySelection(target.selection_text.clone()),
        ));
        items.push(Entry::item("Select All", Command::SelectAllText));
    }

    // ── Claudius-specific power moves on selected text, `:190-239`.
    if has_selection {
        let sel = target.selection_text.as_str();
        items.push(Entry::Separator);
        if host.chat {
            items.push(Entry::item(
                format!("Start New Chat With \"{}\"", truncate_preview(sel)),
                Command::StartNewChatWithText(sel.to_owned()),
            ));
            items.push(Entry::item(
                "Append Selection to Current Chat",
                Command::AppendToComposer(sel.to_owned()),
            ));
        }
        items.push(Entry::item(
            "Copy as Quoted Markdown",
            Command::CopyText(to_markdown_quote(sel)),
        ));
        if host.chat {
            items.push(Entry::Submenu {
                label: "Quick Actions".to_owned(),
                items: vec![
                    Entry::item(
                        "Explain This",
                        Command::StartNewChatWithText(format!("{EXPLAIN_TEMPLATE}{sel}")),
                    ),
                    Entry::item(
                        "Summarize This",
                        Command::StartNewChatWithText(format!("{SUMMARIZE_TEMPLATE}{sel}")),
                    ),
                ],
            });
        }
        items.push(Entry::Submenu {
            label: "Search Web For Selection".to_owned(),
            items: vec![
                Entry::item("Google", Command::OpenExternal(google_search_url(sel))),
                Entry::item(
                    "DuckDuckGo",
                    Command::OpenExternal(duckduckgo_search_url(sel)),
                ),
            ],
        });
    }

    tidy_separators(items)
}

/// No separator first, last, or after another.
pub fn tidy_separators(items: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::with_capacity(items.len());
    for e in items {
        if e == Entry::Separator && out.last().is_none_or(|l| *l == Entry::Separator) {
            continue;
        }
        out.push(e);
    }
    if out.last() == Some(&Entry::Separator) {
        out.pop();
    }
    out
}

/// `toMarkdownQuote(text)` (`context-menu.ts:62-67`): each line (split on
/// `/\r?\n/`) as `> line`, an empty one as a bare `>`.
pub fn to_markdown_quote(text: &str) -> String {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .map(|line| {
            if line.is_empty() {
                ">".to_owned()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `truncatePreview(text)` (`context-menu.ts:266-270`): whitespace runs as
/// one space, trimmed, and over [`SELECTION_LABEL_MAX`] UTF-16 units cut to
/// one less plus `…`.
///
/// Difference: JS's `slice` can cut a surrogate pair in half and keep a
/// lone surrogate; this drops the half pair instead.
pub fn truncate_preview(text: &str) -> String {
    let flat = js_trim(&collapse_js_space(text)).to_owned();
    if flat.encode_utf16().count() <= SELECTION_LABEL_MAX {
        return flat;
    }
    let mut out = String::new();
    let mut units = 0;
    for c in flat.chars() {
        if units + c.len_utf16() > SELECTION_LABEL_MAX - 1 {
            break;
        }
        units += c.len_utf16();
        out.push(c);
    }
    out.push('…');
    out
}

/// `WEB_SEARCH_ENGINES.google(q)` (`context-menu.ts:51`).
pub fn google_search_url(q: &str) -> String {
    format!("https://www.google.com/search?q={}", uri_component(q))
}

/// `WEB_SEARCH_ENGINES.duckduckgo(q)` (`context-menu.ts:52`).
pub fn duckduckgo_search_url(q: &str) -> String {
    format!("https://duckduckgo.com/?q={}", uri_component(q))
}

/// `encodeURIComponent(q)`. A Rust string has no lone surrogate (the one
/// input that throws in JS), so this never fails here.
fn uri_component(q: &str) -> String {
    encode_uri_component(q).unwrap_or_default()
}

/// JS's `\s` and `String.prototype.trim` set: WhiteSpace (incl. U+FEFF and
/// the `Zs` spaces) and LineTerminator. Unlike `char::is_whitespace`, U+0085
/// is not in it.
pub fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{d}'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

/// `s.trim()`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `s.replace(/\s+/g, " ")`.
fn collapse_js_space(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if is_js_space(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}
