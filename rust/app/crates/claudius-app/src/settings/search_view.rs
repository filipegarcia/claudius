//! The page's header with the "Search settings" box (page.tsx:265), and the
//! "Filtered by …" banner (page.tsx:356). The box filters as it's typed in;
//! its × and the banner's "Clear filter" empty it. Raw JSON mode hides the
//! box (page.tsx:269); the header's buttons are `raw_view`'s.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Div, FontWeight, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use claudius_a11y::{A11yExt as _, Pressable as _, Role, scroll};

use super::SettingsScreen;
use crate::ui::Colors;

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
        self.query = query.to_owned();
        cx.notify();
    }

    /// `setQuery("")`: the × and "Clear filter".
    fn clear_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_query("", window, cx);
    }

    /// "Settings", "loading…" and the read error, then the search box with
    /// its × while it holds text (a spacer in Raw JSON mode), then Refresh,
    /// the mode toggle and Save (page.tsx:254-326).
    pub(super) fn header(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let mut search = div()
            .debug_selector(|| "settings-search".into())
            .relative()
            .flex_1()
            .max_w(px(448.))
            .flex()
            .items_center();
        if let Some((input, _)) = &self.search {
            search = search.child(
                div()
                    .flex_1()
                    // page.tsx:280-285: `aria-label="Search settings"`.
                    .child(scroll::field(
                        Input::new(input)
                            .aria_label("Search settings")
                            .text_size(px(12.))
                            .h(px(26.)),
                    )),
            );
        }
        if !self.query.is_empty() {
            search = search.child(
                div()
                    .id("settings-search-clear")
                    // page.tsx:288-296.
                    .pressable(Role::Button, "Clear search", c.accent)
                    .debug_selector(|| "settings-search-clear".into())
                    .absolute()
                    .right(px(6.))
                    .px(px(4.))
                    .text_size(px(12.))
                    .text_color(c.muted)
                    .cursor_pointer()
                    .child("×")
                    .on_click(cx.listener(|this, _, window, cx| this.clear_query(window, cx)))
                    .a11y(),
            );
        }
        // As tall as the search box, so the header keeps its height in Raw
        // JSON mode (the React header is `h-9` either way).
        let middle = div()
            .flex_1()
            .min_h(px(26.))
            .flex()
            .justify_center()
            .px(px(12.));
        div()
            .flex()
            .items_center()
            .gap(px(12.))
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
