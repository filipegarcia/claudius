//! "Other" (U29b, page.tsx:838 and 1505-1712): every key of the scope's
//! draft that no section or catalog field owns, one row per key drawn by
//! its value's type (a checkbox, a number box, a text box, or a JSON text
//! box for objects, arrays and `null`), each with its ×, and the add-key
//! row under them.
//!
//! The number and text boxes apply as the page's other text boxes do
//! (`apply_box`); the JSON box applies each change that parses and shows
//! `JSON.parse`'s message for one that doesn't, keeping the last value
//! that parsed (`JsonRow`). The × removes the key from the draft, so the
//! next Save unsets it. The add row takes a name and a type: "Add key" (or
//! Enter in the name box) sets the trimmed name to the type's first value,
//! unless the name is blank or already taken (an own key, or one of
//! `Object.prototype`'s, as `in` reads it), then empties the box and goes
//! back to "string".

use std::collections::HashSet;
use std::collections::hash_map::Entry;

use claudius_gpui_theme::resize::{self, Heights};
use claudius_settings::Scope;
use claudius_settings::catalog::{self, update_key};
use claudius_settings::other::{self, NewKey, NewKeyType, RowKind};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, MouseButton, MouseDownEvent,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};
use serde_json::Value;

use claudius_a11y::{A11yExt as _, Pressable as _, Role, scroll, tab_leaves};

use super::{
    EditKind, SettingsScreen, TextBox, TextEditor, card_plain, catalog_view, field, section_title,
};
use crate::ui::{Colors, tooltip};

/// The section's subtitle (page.tsx:841).
const SUBTITLE: &str = "Every other key in this file, editable. Booleans become toggles, scalars become inputs, and objects/arrays get a JSON editor.";

/// The add row's name box, among the scope's editors.
pub(super) const NEW_KEY: &str = "other-new:name";

/// A number or text row's box, among the scope's editors.
fn row_key(key: &str) -> String {
    format!("other:{key}")
}

/// A JSON row's text box and the last change's parse error (`JsonRow`).
pub(crate) struct JsonRow {
    state: Entity<TextareaState>,
    error: Option<String>,
    height: Heights,
    _subscription: Subscription,
}

impl SettingsScreen {
    /// The JSON row's parse error for `key` of `scope`, while it shows.
    pub fn other_json_error(&self, scope: Scope, key: &str) -> Option<&str> {
        self.json_rows
            .get(&(scope, key.to_owned()))
            .and_then(|r| r.error.as_deref())
    }

    /// The add row's type for `scope`.
    pub fn new_key_type(&self, scope: Scope) -> NewKeyType {
        self.new_key_types
            .get(&scope)
            .copied()
            .unwrap_or(NewKeyType::String)
    }

    /// Makes the rows' boxes and the add row's name box for `scope`'s draft
    /// (before the frame draws them). A box whose key left the draft, or
    /// whose value is no longer of its kind, goes, so a key added again
    /// starts from its new value (the React rows re-mount).
    pub(super) fn other_editors(
        &mut self,
        scope: Scope,
        draft: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = catalog::other_entries(draft);
        let json: HashSet<String> = rows
            .iter()
            .filter(|(_, v)| RowKind::of(v) == RowKind::Json)
            .map(|(k, _)| k.clone())
            .collect();
        let inputs: HashSet<String> = rows
            .iter()
            .filter(|(_, v)| matches!(RowKind::of(v), RowKind::Number | RowKind::String))
            .map(|(k, _)| row_key(k))
            .collect();
        self.json_rows
            .retain(|(s, k), _| *s != scope || json.contains(k));
        self.editors
            .retain(|(s, k), _| *s != scope || !k.starts_with("other:") || inputs.contains(k));
        for (key, value) in &rows {
            match RowKind::of(value) {
                RowKind::Boolean => {}
                RowKind::Number => {
                    let text = catalog::number_text(Some(value));
                    self.editor_for(scope, &row_key(key), EditKind::Text, &text, window, cx);
                }
                RowKind::String => {
                    let text = value.as_str().unwrap_or_default().to_owned();
                    self.editor_for(scope, &row_key(key), EditKind::Text, &text, window, cx);
                }
                RowKind::Json => self.ensure_json_row(scope, key, value, window, cx),
            }
        }
        if let Entry::Vacant(slot) = self.editors.entry((scope, NEW_KEY.to_owned())) {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("newSettingKey"));
            let sub = cx.subscribe_in(
                &input,
                window,
                move |this: &mut Self, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } => this.add_other_key(scope, window, cx),
                    // "Add key"'s state follows the name as it's typed.
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            );
            slot.insert(TextEditor {
                input,
                seed: None,
                filled: None,
                pending: false,
                _subscription: sub,
            });
        }
    }

    /// A JSON row's box, made from the value the first time it shows.
    fn ensure_json_row(
        &mut self,
        scope: Scope,
        key: &str,
        value: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.json_rows.contains_key(&(scope, key.to_owned())) {
            return;
        }
        let text = other::json_row_text(value);
        // `spellCheck={false}` (app/settings/page.tsx:1764).
        let state = cx.new(|cx| TextareaState::new(window, cx).spellcheck(false));
        state.update(cx, |s, cx| s.set_value(text, window, cx));
        let owned = key.to_owned();
        let sub = cx.subscribe(
            &state,
            move |this: &mut Self, input, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let text = input.read(cx).value().to_string();
                    this.json_row_typed(scope, &owned, &text, cx);
                }
            },
        );
        self.json_rows.insert(
            (scope, key.to_owned()),
            JsonRow {
                state,
                error: None,
                height: Heights::default(),
                _subscription: sub,
            },
        );
    }

    /// A press on a JSON row's resizer at `y`: a drag starts there.
    fn press_other_json_resizer(&mut self, scope: Scope, key: &str, y: f32, default: f32) {
        self.release_other_json_resizer();
        if let Some(row) = self.json_rows.get_mut(&(scope, key.to_owned())) {
            row.height.press(0, y, default);
        }
    }

    /// Follows a `ResizeY` drag on any open JSON row; returns whether its
    /// height changed.
    pub(super) fn drag_other_json_resizer(&mut self, y: f32) -> bool {
        let mut changed = false;
        for row in self.json_rows.values_mut() {
            if row.height.drag(y) {
                changed = true;
            }
        }
        changed
    }

    /// Ends any JSON-row resize drag in flight.
    pub(super) fn release_other_json_resizer(&mut self) {
        for row in self.json_rows.values_mut() {
            row.height.release();
        }
    }

    /// Types `text` into the add row's name box (the shots' way in).
    pub fn set_new_key_name(
        &mut self,
        scope: Scope,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.editors.get(&(scope, NEW_KEY.to_owned())) {
            editor
                .input
                .update(cx, |s, cx| s.set_value(name.to_owned(), window, cx));
            cx.notify();
        }
    }

    /// Types `text` into `key`'s JSON box, as typing would (the shots' way
    /// in).
    pub fn set_other_json(
        &mut self,
        scope: Scope,
        key: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.json_rows.get(&(scope, key.to_owned())) else {
            return;
        };
        row.state
            .update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
        self.json_row_typed(scope, key, text, cx);
    }

    /// A JSON row's text changed (`onText`, page.tsx:1631): a value that
    /// parses goes into the draft and clears the error; one that doesn't
    /// shows the error and leaves the draft alone.
    fn json_row_typed(&mut self, scope: Scope, key: &str, text: &str, cx: &mut Context<Self>) {
        let parsed = other::json_row_value(text);
        if let Some(row) = self.json_rows.get_mut(&(scope, key.to_owned())) {
            row.error = parsed.as_ref().err().cloned();
        }
        match parsed {
            Ok(value) => {
                if let Some(next) = self
                    .draft_of(scope)
                    .and_then(|d| update_key(&d, key, Some(value)))
                {
                    self.edit(scope, next, cx);
                }
            }
            Err(_) => cx.notify(),
        }
    }

    /// Enter in a number or text row (`OtherRow`'s onChange, page.tsx:1586
    /// and :1602): a number row takes a finite number and ignores anything
    /// else; a text row takes the text as typed, `""` included. `false` for
    /// a key that isn't one of these rows.
    pub(super) fn commit_other_text(
        &mut self,
        scope: Scope,
        key: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(name) = key.strip_prefix("other:") else {
            return false;
        };
        let Some(draft) = self.draft_of(scope) else {
            return true;
        };
        let value = match draft.get(name).map(RowKind::of) {
            Some(RowKind::Number) => other::number_row_value(text),
            Some(RowKind::String) => Some(Value::String(text.to_owned())),
            _ => None,
        };
        if let Some(next) = value.and_then(|v| update_key(&draft, name, Some(v))) {
            self.edit(scope, next, cx);
        }
        true
    }

    /// A boolean row's checkbox: `update({ [name]: checked })`.
    fn toggle_other(&mut self, scope: Scope, key: &str, cx: &mut Context<Self>) {
        let Some(draft) = self.draft_of(scope) else {
            return;
        };
        let Some(on) = draft.get(key).and_then(Value::as_bool) else {
            return;
        };
        if let Some(next) = update_key(&draft, key, Some(Value::Bool(!on))) {
            self.edit(scope, next, cx);
        }
    }

    /// A row's ×: the key leaves the draft (page.tsx:1556).
    pub fn remove_other_key(&mut self, scope: Scope, key: &str, cx: &mut Context<Self>) {
        if let Some(next) = self
            .draft_of(scope)
            .and_then(|d| other::remove_key(&d, key))
        {
            self.edit(scope, next, cx);
        }
    }

    /// The add row's name as typed.
    fn new_key_name(&self, scope: Scope, cx: &Context<Self>) -> String {
        self.editors
            .get(&(scope, NEW_KEY.to_owned()))
            .map(|e| e.input.read(cx).value().to_string())
            .unwrap_or_default()
    }

    /// Picks the add row's type.
    pub fn set_new_key_type(&mut self, scope: Scope, ty: NewKeyType, cx: &mut Context<Self>) {
        self.new_key_types.insert(scope, ty);
        cx.notify();
    }

    /// "Add key" (`add`, page.tsx:1674): nothing for a blank or taken
    /// name; else the key with its type's first value, and the row is
    /// emptied and back to "string".
    pub fn add_other_key(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_key_name(scope, cx);
        let ty = self.new_key_type(scope);
        let Some(next) = self
            .draft_of(scope)
            .and_then(|d| other::add_key(&d, &name, ty))
        else {
            return;
        };
        self.edit(scope, next, cx);
        self.new_key_types.remove(&scope);
        if let Some(editor) = self.editors.get(&(scope, NEW_KEY.to_owned())) {
            editor
                .input
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
    }

    /// The section (page.tsx:839): its rows, "No other keys." without any,
    /// and the add row.
    pub(super) fn other_section(
        &self,
        scope: Scope,
        draft: &Value,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows = catalog::other_entries(draft);
        let mut list = div().flex().flex_col().gap(px(8.));
        if rows.is_empty() {
            list = list.child(
                div()
                    .debug_selector(|| "settings-other-empty".into())
                    .text_size(px(11.))
                    .italic()
                    .text_color(c.muted)
                    .child("No other keys."),
            );
        }
        for (key, value) in rows {
            list = list.child(self.other_row(scope, key, &value, c, cx));
        }
        list = list.child(self.add_key_row(scope, draft, c, cx));
        card_plain(c)
            .debug_selector(|| "settings-other".into())
            .child(section_title("Other", Some(SUBTITLE), c))
            .child(list)
    }

    /// One row (`OtherRow`, page.tsx:1547).
    fn other_row(
        &self,
        scope: Scope,
        key: String,
        value: &Value,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let remove = remove_button(scope, &key, c, cx).a11y();
        match RowKind::of(value) {
            RowKind::Boolean => {
                let on = value.as_bool().unwrap_or(false);
                let toggle_key = key.clone();
                let selector = format!("other-toggle-{key}");
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id(SharedString::from(selector.clone()))
                            .debug_selector(move || selector.clone())
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .p(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(c.border)
                            .bg(gpui_kit::Hsla {
                                a: c.panel_2.a * 0.4,
                                ..c.panel_2
                            })
                            .cursor_pointer()
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(14.))
                                    .h(px(14.))
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(c.border)
                                    .bg(if on { c.accent } else { c.panel_2 }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .font_family(claudius_gpui_theme::fonts::MONO)
                                    .text_size(px(12.))
                                    .child(SharedString::from(key)),
                            )
                            // page.tsx:1561-1571: a checkbox in a `<label>`, named by the key.
                            .pressable(Role::CheckBox, toggle_key.clone(), c.accent)
                            .toggle(on)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_other(scope, &toggle_key, cx);
                            }))
                            .a11y(),
                    )
                    .child(remove)
            }
            RowKind::Number | RowKind::String => {
                let selector = format!("other-input-{key}");
                let input = self
                    .editors
                    .get(&(scope, row_key(&key)))
                    .map(|e| e.input.clone());
                let control = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(scroll::field(
                        div()
                            .debug_selector(move || selector.clone())
                            .flex_1()
                            .min_w_0()
                            // page.tsx:1577-1606: named by its `Field`'s `<label>`, the key.
                            .children(
                                input
                                    .map(|i| TextBox::MONO_XS.input(&i, c).aria_label(key.clone())),
                            ),
                    ))
                    .child(remove);
                field(&key, control, c)
            }
            RowKind::Json => {
                let selector = format!("other-json-{key}");
                let resize_selector = format!("other-json-{key}-resize");
                let error_selector = format!("other-json-error-{key}");
                let row = self.json_rows.get(&(scope, key.clone()));
                let state = row.map(|r| r.state.clone());
                let error = row.and_then(|r| r.error.clone());
                // `rows={Math.min(10, Math.max(2, lines))}` at `leading-5`,
                // `p-2` and the border.
                let lines = state
                    .as_ref()
                    .map_or(2, |s| other::json_row_lines(&s.read(cx).value()));
                let default_height = lines as f32 * 20. + 16. + 2.;
                let height = row.map_or(default_height, |r| r.height.height(0, default_height));
                let resize_key = key.clone();
                let control = div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(scroll::field(
                                // Tab and Shift-Tab leave the field, as the
                                // `<textarea>` (page.tsx:1646, U22i1).
                                // `resize-y` (page.tsx:1651, U14c5d): the
                                // browser's corner drags the box's height.
                                tab_leaves(div())
                                    .debug_selector(move || selector.clone())
                                    .relative()
                                    .flex()
                                    .flex_col()
                                    .w_full()
                                    .h(px(height))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(c.border)
                                    .bg(c.panel_2)
                                    .font_family(claudius_gpui_theme::fonts::MONO)
                                    .text_size(px(11.))
                                    .line_height(px(20.))
                                    // page.tsx:1643-1661: named by its `Field`'s `<label>`, the key.
                                    .children(state.map(|t| {
                                        Textarea::new(&t)
                                            .aria_label(key.clone())
                                            .appearance(false)
                                            .small()
                                            .h_full()
                                            .text_size(px(11.))
                                            .line_height(px(20.))
                                    }))
                                    .child(resize::resizer(resize_selector).on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, e: &MouseDownEvent, _, _| {
                                            this.press_other_json_resizer(
                                                scope,
                                                &resize_key,
                                                f32::from(e.position.y),
                                                default_height,
                                            );
                                        }),
                                    )),
                            ))
                            .children(error.map(|e| {
                                div()
                                    .debug_selector(move || error_selector.clone())
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(catalog_view::tint("red-500", 0.3))
                                    .bg(catalog_view::tint("red-500", 0.1))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .text_size(px(11.))
                                    .text_color(Colors::step("red-300"))
                                    .child(SharedString::from(e))
                            })),
                    )
                    .child(remove);
                field(&key, control, c)
            }
        }
    }

    /// The add row (`AddKeyRow`, page.tsx:1669): the name, the type and
    /// "Add key", disabled for a blank or taken name ("Key already exists").
    fn add_key_row(&self, scope: Scope, draft: &Value, c: &Colors, cx: &mut Context<Self>) -> Div {
        let name = self.new_key_name(scope, cx);
        let check = NewKey::of(draft, &name);
        let ty = self.new_key_type(scope);
        let input = self
            .editors
            .get(&(scope, NEW_KEY.to_owned()))
            .map(|e| e.input.clone());
        // The type `<select>` (page.tsx:1692): `other-new-type`, its options
        // `other-new-type-<type>`; no `w-full`, `px-2 py-1 text-[11px]`.
        let spec = claudius_select::Spec::new(
            claudius_select::Ids::new("other-new-type").options("other-new-type"),
            NewKeyType::ALL.map(NewKeyType::label),
            NewKeyType::ALL.iter().position(|t| *t == ty),
        )
        .look(super::select_view::small_look(8.));
        let types =
            div()
                .flex_none()
                .child(self.page_select(scope, spec, cx, move |this, i, cx| {
                    if let Some(t) = NewKeyType::ALL.get(i).copied() {
                        this.set_new_key_type(scope, t, cx);
                    }
                }));
        let mut add = div()
            .id("other-add-key")
            .debug_selector(|| "other-add-key".into())
            .flex_none()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(c.accent)
            .text_color(Colors::white())
            .text_size(px(11.))
            .child("Add key");
        if let Some(title) = check.title() {
            add = add.tooltip(tooltip(title.to_owned()));
        }
        // page.tsx:1703-1711: `disabled` until the key can be added; the `title`
        // ("Key already exists") is the description. The ring is the
        // foreground: the button is filled with the accent.
        if let Some(title) = check.title() {
            add = add.aria_description(title);
        }
        let disabled = !check.addable();
        let add = if disabled {
            add.opacity(0.4)
        } else {
            add.hover(|d| d.opacity(0.9))
        };
        let add = add.clickable_or_disabled(
            disabled,
            Role::Button,
            "Add key",
            c.foreground,
            cx.listener(move |this, _, window, cx| {
                this.add_other_key(scope, window, cx);
            }),
        );
        div()
            .debug_selector(|| "other-add-row".into())
            .mt(px(4.))
            .pt(px(8.))
            .border_t_1()
            .border_color(c.border)
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(scroll::field(
                div()
                    .debug_selector(|| "other-new-key".into())
                    .flex_1()
                    .min_w(px(160.))
                    // page.tsx:1805.
                    .children(input.map(|i| TextBox::MONO_11.input(&i, c))),
            ))
            .child(types)
            .child(add)
    }
}

/// A row's × (`RemoveBtn`, page.tsx:1531): "Remove key".
fn remove_button(
    scope: Scope,
    key: &str,
    c: &Colors,
    cx: &mut Context<SettingsScreen>,
) -> Stateful<Div> {
    let selector = format!("other-remove-{key}");
    let owned = key.to_owned();
    div()
        .id(SharedString::from(selector.clone()))
        // page.tsx:1535-1544: named by its `title`.
        .pressable(Role::Button, "Remove key", c.accent)
        .debug_selector(move || selector.clone())
        .flex_none()
        .p(px(4.))
        .rounded(px(4.))
        .tooltip(tooltip("Remove key".to_owned()))
        // page.tsx:1694; the X takes the button's colour.
        .text_color(c.muted)
        .hover(|s| s.bg(c.panel).text_color(Colors::step("red-400")))
        .child(Icon::new(IconName::X).size(px(12.)))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.remove_other_key(scope, &owned, cx);
        }))
}
