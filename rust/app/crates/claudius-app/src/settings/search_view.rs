//! The page's header with the "Search settings" box (page.tsx:265), and the
//! "Filtered by …" banner (page.tsx:356). The box filters as it's typed in;
//! its × and the banner's "Clear filter" empty it. Raw JSON mode hides the
//! box (page.tsx:269); the header's buttons are `raw_view`'s.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use claudius_a11y::{A11yExt as _, Pressable as _, Role, scroll};

use super::{SettingsScreen, TextBox};
use crate::ui::{Colors, icon, tooltip};

/// The search box (page.tsx:301): `py-1 text-xs` in the UI face, 26 px
/// (U21p13o), with `pl-8` for the icon and `pr-7` for the clear button.
const SEARCH: TextBox = TextBox::SANS_XS_TIGHT;
const PAD_LEFT: f32 = 32.;
const PAD_RIGHT: f32 = 28.;
/// The search icon (page.tsx:296): `h-3.5 w-3.5`, `left-2.5`.
const ICON: f32 = 14.;
const ICON_LEFT: f32 = 10.;
/// The clear button (page.tsx:308): `h-5 w-5`, `right-1.5`, its X `h-3
/// w-3`.
const CLEAR: f32 = 20.;
const CLEAR_RIGHT: f32 = 6.;
const CLEAR_X: f32 = 12.;

impl SettingsScreen {
    /// The search box, made the first time the page draws.
    pub(super) fn ensure_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let sub = cx.subscribe(&input, |this: &mut Self, input, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                let text = input.read(cx).value().to_string();
                if this.query != text {
                    this.apply_boxes(this.active, "", cx);
                    this.query = text;
                    cx.notify();
                }
            }
        });
        self.search = Some((input, sub));
    }

    /// Types `query` into the search box (the tests' and the shots' way in).
    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_search(window, cx);
        if let Some((input, _)) = &self.search {
            input.update(cx, |s, cx| s.set_value(query.to_owned(), window, cx));
        }
        self.apply_boxes(self.active, "", cx);
        self.query = query.to_owned();
        cx.notify();
    }

    /// The search box's editor (the tests' way to read it).
    pub fn search_input(&self) -> Option<Entity<InputState>> {
        self.search.as_ref().map(|(input, _)| input.clone())
    }

    /// `setQuery("")`: the × and "Clear filter".
    fn clear_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_query("", window, cx);
    }

    /// "Settings", "loading…" and the read error, then the search box with
    /// its icon, and its × while it holds text (a spacer in Raw JSON mode),
    /// then Refresh, the mode toggle and Save (page.tsx:254-326).
    pub(super) fn header(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let mut search = div()
            .debug_selector(|| "settings-search".into())
            .relative()
            .flex_1()
            .max_w(px(448.))
            .flex()
            .items_center();
        if let Some((input, _)) = &self.search {
            search = search
                .child(
                    div()
                        .flex_1()
                        // page.tsx:298-302: `aria-label="Search settings"`.
                        // `SEARCH` sizes the box: gpui-component's
                        // `Input::h` is the multi-line height only, so a
                        // single-line box kept its 32 px default.
                        .child(scroll::field(
                            SEARCH
                                .input(input, c)
                                .pl(px(PAD_LEFT))
                                .pr(px(PAD_RIGHT))
                                .aria_label("Search settings"),
                        )),
                )
                // page.tsx:296: `pointer-events-none absolute left-2.5
                // top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--muted)]`.
                // No hitbox, so a press on it reaches the box under it.
                .child(
                    div()
                        .debug_selector(|| "settings-search-icon".into())
                        .absolute()
                        .left(px(ICON_LEFT))
                        .top(px((SEARCH.height() - ICON) / 2.))
                        .size(px(ICON))
                        .child(icon(IconName::Search, ICON, c.muted)),
                );
        }
        if !self.query.is_empty() {
            search = search.child(
                div()
                    .id("settings-search-clear")
                    // page.tsx:304-312: named by its `aria-label`, the
                    // `title` its tooltip.
                    .pressable(Role::Button, "Clear search", c.accent)
                    .debug_selector(|| "settings-search-clear".into())
                    .absolute()
                    .right(px(CLEAR_RIGHT))
                    .top(px((SEARCH.height() - CLEAR) / 2.))
                    .size(px(CLEAR))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .text_color(c.muted)
                    .hover(|s| s.text_color(c.foreground))
                    .cursor_pointer()
                    .tooltip(tooltip("Clear search".to_owned()))
                    // The X takes the button's colour, muted or hovered.
                    .child(Icon::new(IconName::X).size(px(CLEAR_X)))
                    .on_click(cx.listener(|this, _, window, cx| this.clear_query(window, cx)))
                    .a11y(),
            );
        }
        // As tall as the search box, so the header keeps its height in Raw
        // JSON mode (the React header is `h-9` either way).
        let middle = div()
            .flex_1()
            .min_h(px(SEARCH.height()))
            .flex()
            .justify_center()
            .px(px(12.));
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                // page.tsx:318-320.
                div()
                    .id("settings-back-chat")
                    .debug_selector(|| "settings-back-chat".into())
                    .pressable(Role::Link, "Chat", c.accent)
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(super::SettingsEvent::Navigate("/"));
                    }))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(c.muted)
                    .hover(|d| d.text_color(c.foreground))
                    .cursor_pointer()
                    .child(icon(IconName::ArrowLeft, 14., c.muted))
                    .child("Chat")
                    .a11y(),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .children(self.header_status(c))
            .child(if self.show_raw {
                middle
            } else {
                middle.child(search)
            })
            .child(self.header_actions(c, cx))
    }

    /// "Filtered by “q” — other settings are hidden. [Clear filter]".
    pub(super) fn filter_banner(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        div()
            .debug_selector(|| "settings-filter-banner".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(11.))
            .text_color(c.muted)
            .child(
                div()
                    .flex()
                    .child("Filtered by “")
                    .child(
                        div()
                            .text_color(c.foreground)
                            .child(SharedString::from(self.query.clone())),
                    )
                    .child("” — other settings are hidden."),
            )
            .child(
                div()
                    .id("settings-clear-filter")
                    // page.tsx:353-358.
                    .pressable(Role::Button, "Clear filter", c.accent)
                    .debug_selector(|| "settings-clear-filter".into())
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.panel_2)
                    .text_color(c.foreground)
                    .cursor_pointer()
                    .child("Clear filter")
                    .on_click(cx.listener(|this, _, window, cx| this.clear_query(window, cx)))
                    .a11y(),
            )
    }
}
