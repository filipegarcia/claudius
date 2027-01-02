//! The header's Refresh, "Raw JSON" ⇄ "Form" and Save (U29a,
//! page.tsx:302-326), and the Raw JSON section the toggle swaps in for the
//! form (page.tsx:550).
//!
//! Refresh re-reads the scopes and asks each to re-seed even over an
//! unsaved edit (`forceReseed`): a scope whose file changed drops its draft
//! and its typed Raw JSON; one whose file didn't keeps them. Raw JSON shows
//! the active scope's file as text, seeded with `JSON.stringify(settings,
//! null, 2)` when the scope is (re-)seeded, and typing in it is an unsaved
//! edit of its own: the form's draft is left as it was, and the switch back
//! shows that draft again. Save writes the text in Raw JSON mode (a JSON
//! object, else the refusal under the box) and the draft in Form mode, each
//! as a patch against the scope's baseline (U33).

use claudius_settings::Scope;
use claudius_settings::header;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::{
    AppContext as _, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use claudius_a11y::{A11yExt as _, Pressable as _, Role, scroll, tab_leaves};

use super::{SettingsScreen, card_plain, catalog_view, section_title};
use crate::ui::{Colors, icon};

/// The Raw JSON box's height: `rows={28}` at `leading-5`, `p-3` and the
/// border (as the keybindings page's Raw JSON).
const RAW_HEIGHT: f32 = 28. * 20. + 24. + 2.;

impl SettingsScreen {
    /// Whether Raw JSON shows in place of the form.
    pub fn showing_raw(&self) -> bool {
        self.show_raw
    }

    /// The mode toggle (page.tsx:310): Raw JSON ⇄ Form. Nothing else
    /// changes: the drafts, the typed Raw JSON and the query all stay.
    pub fn toggle_raw(&mut self, cx: &mut Context<Self>) {
        self.apply_boxes(self.active, "", cx);
        self.show_raw = !self.show_raw;
        cx.notify();
    }

    /// Refresh (page.tsx:303): every scope is read again, and each read
    /// that differs from what the page shows re-seeds its scope even over
    /// an unsaved edit.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.apply_boxes(self.active, "", cx);
        self.force_reseed.extend(Scope::ALL);
        self.reload(cx);
        cx.notify();
    }

    /// Puts `text` in the active scope's Raw JSON box, as typing would
    /// (the shots' way in).
    pub fn set_raw_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.active;
        if let Some(input) = self.raw.get(&scope).cloned() {
            input.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
            self.raw_typed(scope, cx);
        }
    }

    /// `scope`'s Raw JSON was typed in (page.tsx:555): an unsaved edit,
    /// which drops a pending Refresh's re-seed and the box's refusal.
    fn raw_typed(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.dirty.insert(scope);
        self.force_reseed.remove(&scope);
        if self.raw_error.as_ref().is_some_and(|(s, _)| *s == scope) {
            self.raw_error = None;
        }
        cx.notify();
    }

    /// Whether a read is in flight (the header's "loading…").
    pub fn loading(&self) -> bool {
        self.reads_in_flight > 0
    }

    /// The header's read error: the last read's failure, until a read
    /// lands.
    pub fn read_error(&self) -> Option<&str> {
        self.read_error.as_deref()
    }

    /// Whether a save is in flight (Save reads "Saving…").
    pub fn saving(&self) -> bool {
        self.saves_in_flight > 0
    }

    /// Whether the header's Save is enabled for the scope showing.
    pub fn can_save(&self) -> bool {
        header::save_enabled(self.is_dirty(self.active), self.saving())
    }

    /// The header's Save (page.tsx:129): the Raw JSON text in Raw JSON mode,
    /// else the draft (the file as read when only Raw JSON was typed in,
    /// which sends nothing and counts as saved).
    pub fn save_active(&mut self, cx: &mut Context<Self>) {
        if !self.can_save() {
            return;
        }
        let scope = self.active;
        if self.show_raw {
            self.save_raw(scope, cx);
            return;
        }
        // Text typed without Enter is part of the draft (GF233).
        self.apply_boxes(scope, "", cx);
        if let Some(next) = self.draft_of(scope) {
            self.save(scope, next, cx);
        }
    }

    /// The advisor field's last probe answer: `(authoritative, fableAccess)`.
    pub fn advisor_access(&self) -> (bool, bool) {
        self.advisor_access
    }

    /// The page is the route showing, or it left. Each visit is a new mount
    /// (GF146): leaving drops the unsaved edits and what the page holds of
    /// its own, and coming back reads the files again. What was read before
    /// goes then too: an edit made over it before the new read landed would
    /// keep it, and Save would write it back over a newer file. While the
    /// page is away the last read stays, for the shell's own readers.
    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.shown != shown {
            self.shown = shown;
            self.start_over();
            if shown {
                self.loaded.clear();
                self.paths.clear();
                for scope in Scope::ALL {
                    self.baselines.forget(scope);
                }
                self.reload(cx);
            }
            cx.notify();
        }
    }

    /// The page's `useState`s at their first values.
    fn start_over(&mut self) {
        self.visit += 1;
        for scope in Scope::ALL {
            self.drop_edit(scope);
        }
        self.active = Scope::User;
        self.show_raw = false;
        self.search = None;
        self.query.clear();
        self.notice = None;
        self.read_error = None;
        self.raw_error = None;
        self.backup_notice = None;
        self.import = Default::default();
        self.import_editor = None;
        self.env_add = None;
        self.select_open = None;
        self.advisor_mounted = false;
        if let Some(scroll) = &self.scroll {
            scroll.set_offset(gpui_kit::point(px(0.), px(0.)));
        }
    }

    /// Makes each read scope's Raw JSON box, from its file, the first time
    /// (and again after a re-seed dropped it). Typing marks the scope dirty
    /// and drops a pending Refresh's re-seed and the box's refusal
    /// (page.tsx:555).
    pub(super) fn ensure_raw_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for scope in Scope::ALL {
            if self.raw.contains_key(&scope) {
                continue;
            }
            let Some(value) = self.saved(scope).cloned() else {
                continue;
            };
            let text = header::raw_text(&value);
            // `spellCheck={false}` (app/settings/page.tsx:597).
            let input = cx.new(|cx| TextareaState::new(window, cx).spellcheck(false));
            input.update(cx, |s, cx| s.set_value(text, window, cx));
            let sub = cx.subscribe(&input, move |this: &mut Self, _, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    this.raw_typed(scope, cx);
                }
            });
            self.raw.insert(scope, input);
            self.raw_subscriptions.insert(scope, sub);
        }
    }

    /// The header's buttons: Refresh, the mode toggle and Save.
    pub(super) fn header_actions(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .px(px(8.))
                .py(px(2.))
                .rounded(px(6.))
                .text_size(px(12.))
        };
        // page.tsx:300-325: Refresh, the mode toggle and Save, named by their text.
        let refresh = button("settings-refresh")
            .pressable(Role::Button, "Refresh", c.accent)
            .border_1()
            .border_color(c.border)
            .bg(c.panel_2)
            .hover(|d| d.bg(c.panel))
            .child(icon(IconName::RefreshCw, 12., c.foreground))
            .child("Refresh")
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
            .a11y();
        let toggle = button("settings-mode-toggle")
            .pressable(
                Role::Button,
                header::mode_toggle_label(self.show_raw),
                c.accent,
            )
            .border_1()
            .border_color(c.border)
            .bg(if self.show_raw { c.panel } else { c.panel_2 })
            .hover(|d| d.bg(c.panel))
            .child(header::mode_toggle_label(self.show_raw))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_raw(cx)))
            .a11y();
        let enabled = self.can_save();
        let save = button("save-draft")
            .bg(c.accent)
            .text_color(Colors::white())
            .child(icon(IconName::Save, 12., Colors::white()))
            .child(header::save_label(self.saving()));
        // `disabled={!dirty || saving}`: marked, out of the Tab order, and a
        // focus it held kept in its place (T07b2d6d). The ring is the
        // foreground: the button is filled with the accent.
        let save = if enabled {
            save.hover(|d| d.opacity(0.9))
        } else {
            save.opacity(0.4).cursor_default()
        };
        let save = save.clickable_or_disabled(
            !enabled,
            Role::Button,
            header::save_label(self.saving()),
            c.foreground,
            cx.listener(|this, _, _, cx| this.save_active(cx)),
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .child(refresh)
            .child(toggle)
            .child(save)
    }

    /// "Raw JSON": the active scope's file as text, and the refusal of the
    /// last Save under it (page.tsx:551).
    pub(super) fn raw_section(&self, c: &Colors) -> Div {
        let scope = self.active;
        let area = self.raw.get(&scope).cloned();
        let error = self.raw_error(scope).map(str::to_owned);
        card_plain(c)
            .debug_selector(|| "settings-raw".into())
            .child(section_title(
                "Raw JSON",
                Some("Direct edit of the settings file."),
                c,
            ))
            .child(scroll::field(
                // Tab and Shift-Tab leave the field, as the `<textarea>`
                // (page.tsx:552, U22i1).
                tab_leaves(div())
                    .debug_selector(|| "settings-raw-textarea".into())
                    .flex()
                    .flex_col()
                    .w_full()
                    .h(px(RAW_HEIGHT))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.panel_2)
                    .font_family(claudius_gpui_theme::fonts::MONO)
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .children(area.map(|t| {
                        Textarea::new(&t)
                            .appearance(false)
                            .h_full()
                            .text_size(px(12.))
                            .line_height(px(20.))
                    })),
            ))
            .children(error.map(|e| {
                div()
                    .debug_selector(|| "settings-raw-error".into())
                    .rounded(px(6.))
                    .border_1()
                    .border_color(catalog_view::tint("red-500", 0.3))
                    .bg(catalog_view::tint("red-500", 0.1))
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(11.))
                    .text_color(Colors::step("red-300"))
                    .child(SharedString::from(e))
            }))
    }

    /// The header's "loading…" and read error (page.tsx:262).
    pub(super) fn header_status(&self, c: &Colors) -> Vec<gpui_kit::AnyElement> {
        let mut out = Vec::new();
        if self.loading() {
            out.push(
                div()
                    .debug_selector(|| "settings-loading".into())
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(c.muted)
                    .child("loading…")
                    .into_any_element(),
            );
        }
        if let Some(error) = self.read_error() {
            out.push(
                div()
                    .debug_selector(|| "settings-read-error".into())
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(Colors::step("red-400"))
                    .child(SharedString::from(error.to_owned()))
                    .into_any_element(),
            );
        }
        out
    }
}
