//! [`TranscriptSearchView`]: in-session transcript find bar
//! (`components/chat/TranscriptSearch.tsx`, U10b2).
//!
//! Renders a compact browser-style find bar above the chat transcript:
//! search input, `N of M matches` counter, Previous / Next match buttons,
//! Match case (`Aa`) toggle, Regex (`.*`) toggle, and Close (`×`) button.
//! Enter / Shift+Enter and Cmd/Ctrl+G / Cmd/Ctrl+Shift+G step matches;
//! Escape closes.

use claudius_a11y::{A11yExt as _, Live, Messages as _, Pressable as _, Role};
use claudius_gpui_theme::motion::spin;
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use super::style::{Colors, a, h, icon, step, tagged, tooltip};
use crate::transcript_search::{PLACEHOLDER, SearchEntry, TranscriptSearchModel};

/// Accessible label of the find input.
pub const INPUT_LABEL: &str = "Find in transcript";

/// Events emitted by [`TranscriptSearchView`] to its host (`Shell`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptSearchEvent {
    /// Close the find bar (Escape or the × button).
    Close,
    /// Scroll to and highlight the matched message in the transcript.
    JumpTo { message_uuid: String },
    /// The query changed (hosts may use this to paginate older matches).
    QueryChanged { query: String },
}

pub struct TranscriptSearchView {
    model: TranscriptSearchModel,
    entries: Vec<SearchEntry>,
    colors: Colors,
    input: Entity<InputState>,
    bar: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<TranscriptSearchEvent> for TranscriptSearchView {}

impl TranscriptSearchView {
    pub fn new(
        entries: Vec<SearchEntry>,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_initial(entries, "", false, theme, window, cx)
    }

    /// Creates a find bar seeded with a remembered query and `match_case`
    /// flag (`TranscriptSearch.tsx:35-37, 72-73`, U21p8), immediately
    /// computing matches and selecting the seeded query in the focused input.
    pub fn with_initial(
        entries: Vec<SearchEntry>,
        query: impl Into<String>,
        match_case: bool,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = query.into();
        let model = TranscriptSearchModel::with_options(query.clone(), match_case, false, &entries);
        let input = cx.new(|cx| {
            // `spellCheck={false}` (TranscriptSearch.tsx:275).
            let state = InputState::new(window, cx)
                .placeholder(PLACEHOLDER)
                .spellcheck(false);
            if query.is_empty() {
                state
            } else {
                state.default_value(query.clone())
            }
        });
        let sub = cx.subscribe(
            &input,
            |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    let q = input.read(cx).value().to_string();
                    this.apply_query(q, cx);
                }
                InputEvent::PressEnter { secondary, shift } => {
                    if *shift || *secondary {
                        this.prev(cx);
                    } else {
                        this.next(cx);
                    }
                }
                _ => {}
            },
        );
        let focus = input.focus_handle(cx);
        window.focus(&focus, cx);
        if !query.is_empty() {
            input.update(cx, |s, cx| s.select_all(window, cx));
        }
        Self {
            model,
            entries,
            colors: Colors::of(theme),
            input,
            bar: cx.focus_handle(),
            _subs: vec![sub],
        }
    }

    pub fn model(&self) -> &TranscriptSearchModel {
        &self.model
    }

    /// Current text inside the find input widget.
    pub fn input_value(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// Whether the find input spellchecks (never: `spellCheck={false}`).
    pub fn input_spellcheck(&self, cx: &App) -> bool {
        self.input.read(cx).spellcheck_enabled()
    }

    pub fn colors(&self) -> Colors {
        self.colors
    }

    pub fn focus(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }

    /// The whole bar: its field's focus and its buttons' are in it.
    pub fn bar_focus(&self) -> FocusHandle {
        self.bar.clone()
    }

    /// Re-focuses and selects all text in the input (Cmd/Ctrl+F while open).
    pub fn focus_and_select(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.input.focus_handle(cx);
        window.focus(&focus, cx);
        self.input.update(cx, |s, cx| s.select_all(window, cx));
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        let colors = Colors::of(theme);
        if colors != self.colors {
            self.colors = colors;
            cx.notify();
        }
    }

    /// Replaces the searched entries (e.g. when streaming updates arrive or
    /// older messages load), preserving the current match position.
    pub fn set_entries(&mut self, entries: Vec<SearchEntry>, cx: &mut Context<Self>) {
        if self.entries == entries {
            return;
        }
        self.entries = entries;
        self.model.rescan_preserving_current(&self.entries);
        cx.notify();
    }

    pub fn set_loading_older(&mut self, loading: bool, cx: &mut Context<Self>) {
        if self.model.loading_older() != loading {
            self.model.set_loading_older(loading);
            cx.notify();
        }
    }

    /// Sets the query programmatically (e.g. in tests).
    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |s, cx| s.set_value(query.to_owned(), window, cx));
        self.apply_query(query.to_owned(), cx);
    }

    fn apply_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.model.query() == query {
            return;
        }
        self.model.set_query(query.clone(), &self.entries);
        cx.emit(TranscriptSearchEvent::QueryChanged { query });
        if let Some(uuid) = self.model.current_message_uuid().map(str::to_owned) {
            cx.emit(TranscriptSearchEvent::JumpTo { message_uuid: uuid });
        }
        cx.notify();
    }

    pub fn toggle_match_case(&mut self, cx: &mut Context<Self>) {
        self.model.toggle_match_case(&self.entries);
        if let Some(uuid) = self.model.current_message_uuid().map(str::to_owned) {
            cx.emit(TranscriptSearchEvent::JumpTo { message_uuid: uuid });
        }
        cx.notify();
    }

    pub fn toggle_use_regex(&mut self, cx: &mut Context<Self>) {
        self.model.toggle_use_regex(&self.entries);
        if let Some(uuid) = self.model.current_message_uuid().map(str::to_owned) {
            cx.emit(TranscriptSearchEvent::JumpTo { message_uuid: uuid });
        }
        cx.notify();
    }

    pub fn next(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.model.next_match() {
            let uuid = m.message_uuid.clone();
            cx.emit(TranscriptSearchEvent::JumpTo { message_uuid: uuid });
        }
        cx.notify();
    }

    pub fn prev(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.model.prev_match() {
            let uuid = m.message_uuid.clone();
            cx.emit(TranscriptSearchEvent::JumpTo { message_uuid: uuid });
        }
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(TranscriptSearchEvent::Close);
    }

    fn on_key_down(&mut self, e: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        if key == "escape" && !m.platform && !m.control && !m.alt {
            self.close(cx);
            cx.stop_propagation();
            return;
        }
        if (m.platform || m.control) && !m.alt && key.eq_ignore_ascii_case("g") {
            if m.shift {
                self.prev(cx);
            } else {
                self.next(cx);
            }
            cx.stop_propagation();
        }
    }
}

impl Render for TranscriptSearchView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let has_matches = self.model.count() > 0;
        let match_case = self.model.match_case();
        let use_regex = self.model.use_regex();
        let status = self.model.status_text();
        let status_color = if self.model.is_error_tone() {
            h(step("red-400"))
        } else {
            h(c.muted)
        };

        let prev_btn = div()
            .id("transcript-find-prev")
            .debug_selector(|| "transcript-find-prev".into())
            .pressable(Role::Button, "Previous match", c.foreground)
            .flex()
            .flex_none()
            .size(px(24.))
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .text_color(h(c.muted))
            .when(has_matches, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(h(c.panel_2)).text_color(h(c.foreground)))
            })
            .when(!has_matches, |d| d.opacity(0.4))
            .tooltip(tooltip("Previous match (Shift+Enter)"))
            .children(icon("ChevronUp", 14., h(c.muted)))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.model.count() > 0 {
                    this.prev(cx);
                }
            }))
            .a11y();

        let next_btn = div()
            .id("transcript-find-next")
            .debug_selector(|| "transcript-find-next".into())
            .pressable(Role::Button, "Next match", c.foreground)
            .flex()
            .flex_none()
            .size(px(24.))
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .text_color(h(c.muted))
            .when(has_matches, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(h(c.panel_2)).text_color(h(c.foreground)))
            })
            .when(!has_matches, |d| d.opacity(0.4))
            .tooltip(tooltip("Next match (Enter)"))
            .children(icon("ChevronDown", 14., h(c.muted)))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.model.count() > 0 {
                    this.next(cx);
                }
            }))
            .a11y();

        let case_btn = div()
            .id("transcript-find-match-case")
            .debug_selector(|| "transcript-find-match-case".into())
            .pressable(Role::Button, "Match case", c.foreground)
            .aria_selected(match_case)
            .flex()
            .flex_none()
            .h(px(24.))
            .px(px(6.))
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .font_family(fonts::MONO)
            .text_size(px(11.))
            .when(match_case, |d| {
                d.bg(a(c.accent, 15.)).text_color(h(c.accent))
            })
            .when(!match_case, |d| {
                d.text_color(h(c.muted))
                    .hover(|s| s.bg(h(c.panel_2)).text_color(h(c.foreground)))
            })
            .tooltip(tooltip("Match case"))
            .child("Aa")
            .on_click(cx.listener(|this, _, _, cx| this.toggle_match_case(cx)))
            .a11y();

        let regex_btn = div()
            .id("transcript-find-regex")
            .debug_selector(|| "transcript-find-regex".into())
            .pressable(Role::Button, "Use regular expression", c.foreground)
            .aria_selected(use_regex)
            .flex()
            .flex_none()
            .h(px(24.))
            .px(px(6.))
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .font_family(fonts::MONO)
            .text_size(px(11.))
            .when(use_regex, |d| {
                d.bg(a(c.accent, 15.)).text_color(h(c.accent))
            })
            .when(!use_regex, |d| {
                d.text_color(h(c.muted))
                    .hover(|s| s.bg(h(c.panel_2)).text_color(h(c.foreground)))
            })
            .tooltip(tooltip("Use regular expression"))
            .child(".*")
            .on_click(cx.listener(|this, _, _, cx| this.toggle_use_regex(cx)))
            .a11y();

        let close_btn = div()
            .id("transcript-find-close")
            .debug_selector(|| "transcript-find-close".into())
            .pressable(Role::Button, "Close find bar", c.foreground)
            .flex()
            .flex_none()
            .size(px(24.))
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .cursor_pointer()
            .text_color(h(c.muted))
            .hover(|s| s.bg(h(c.panel_2)).text_color(h(c.foreground)))
            .tooltip(tooltip("Close (Esc)"))
            .children(icon("X", 14., h(c.muted)))
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
            .a11y();

        tagged("transcript-find")
            .track_focus(&self.bar)
            .w_full()
            .flex_none()
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 95.))
            .px(px(12.))
            .py(px(8.))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(px(768.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .children(icon("Search", 14., h(c.muted)).map(|i| i.flex_none()))
                    .child(
                        div()
                            .debug_selector(|| "transcript-find-input".into())
                            .flex_1()
                            .min_w_0()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(h(c.border))
                            .bg(h(c.panel_2))
                            .px(px(8.))
                            .py(px(3.))
                            .child(
                                Input::new(&self.input)
                                    .appearance(false)
                                    .text_size(px(12.))
                                    .aria_label(INPUT_LABEL),
                            ),
                    )
                    .when(self.model.loading_older(), |d| {
                        d.child(
                            tagged("transcript-find-loading")
                                .id("transcript-find-loading")
                                .role(Role::Image)
                                .aria_label("Loading older messages")
                                .flex_none()
                                .size(px(14.))
                                .children(
                                    icon("Loader2", 14., h(c.muted))
                                        .map(|i| spin(i, "transcript-find-loading-spin")),
                                )
                                .a11y(),
                        )
                    })
                    .child(
                        // `<span aria-live="polite">`.
                        tagged("transcript-find-count")
                            .id("transcript-find-count")
                            .role(Role::Label)
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(status_color)
                            .child(status.clone())
                            .a11y_live(Live::Polite, status),
                    )
                    .child(prev_btn)
                    .child(next_btn)
                    .child(case_btn)
                    .child(regex_btn)
                    .child(close_btn),
            )
    }
}
