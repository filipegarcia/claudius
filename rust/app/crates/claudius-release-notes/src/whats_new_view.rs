//! [`WhatsNewView`]: the floating "What's new" window
//! (`components/updater/WhatsNewWindow.tsx`, U14e1), rendered in
//! `claudius_overlays::Overlay` (`width = 520`, `backdrop = false`,
//! `draggable = true`).
//!
//! Accessibility: the panel is a non-modal `Dialog` named `"What's new"`
//! (from `Overlay`), with `pressable` controls for Close, each release's
//! Diff link, "See releases on GitHub" (when unavailable), "All release
//! notes" (`Role::Link`), and "Got it" (`Role::Button`). Escape closes via
//! `Overlay`'s `Dismiss` action.

use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role};
use claudius_gpui_theme::ThemeName;
use claudius_overlays::Overlay;
use claudius_overlays::frame::FrameProps;
use claudius_overlays::view::frame::Handler;
use claudius_overlays::view::style::Colors as OverlayColors;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, EventEmitter, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _, Styled, Window, div,
    px,
};

use crate::data::ReleaseNotesData;
use crate::notes::GITHUB_RELEASES_URL;
use crate::page;
use crate::view::{Colors, a, h, release_note_section, spinning_icon, tagged, text_px};
use crate::whats_new::{self, WhatsNewState, WhatsNewStatus};

/// What [`WhatsNewView`] asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhatsNewEvent {
    /// Dismissed via "Got it", the header's Close button, or Escape.
    Close,
    /// "All release notes" (`href="/release-notes"`): host navigates and closes.
    Navigate(String),
    /// External link in the browser (GitHub releases or a release's Diff).
    External(String),
}

/// The floating "What's new" overlay view.
pub struct WhatsNewView {
    state: WhatsNewState,
    theme: ThemeName,
    /// Current version (`"0.3.327.0"` or `"v0.3.327.0"`).
    current: String,
    /// `formatReleaseDate` (tests pin a timezone).
    date: fn(&str) -> String,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl EventEmitter<WhatsNewEvent> for WhatsNewView {}

impl WhatsNewView {
    /// Opens manually ("Open What's new", rail version label, Help → What's
    /// New): starts loading, fetches `data.release_notes()`, and transitions to
    /// the most recent [`whats_new::RECENT_LIMIT`] user-facing releases (or
    /// unavailable on error).
    pub fn open_recent(
        data: Arc<dyn ReleaseNotesData>,
        current: impl Into<String>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        let current = current.into();
        let fut = data.release_notes();
        cx.spawn(async move |this, cx| {
            let notes = fut.await.ok();
            let _ = this.update(cx, |this, cx| {
                this.state.finish_recent(notes.as_deref(), &this.current);
                cx.notify();
            });
        })
        .detach();
        Self::with_state(WhatsNewState::loading(), current, theme, cx)
    }

    /// Opens directly with a prepared [`WhatsNewState`] (auto-open after an
    /// update, unavailable fallback when no data source is set, or tests).
    pub fn with_state(
        state: WhatsNewState,
        current: impl Into<String>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        WhatsNewView {
            state,
            theme,
            current: current.into(),
            date: page::format_release_date,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// Focus handle tracked by the overlay frame (so Escape dismisses).
    pub fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Current window state.
    pub fn state(&self) -> &WhatsNewState {
        &self.state
    }

    /// Syncs the overlay's theme with the host's.
    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    /// Overrides release date formatting (tests pin a timezone).
    pub fn set_date_format(&mut self, f: fn(&str) -> String) {
        self.date = f;
    }
}

impl Render for WhatsNewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Colors::of(self.theme);
        let muted = h(c.muted);
        let accent = h(c.accent);
        let current_tag = whats_new::current_tag(&self.current);
        let vh = f32::from(window.viewport_size().height);

        let entity_close = cx.entity().downgrade();
        let on_close: Handler = Rc::new(move |_, cx| {
            let _ = entity_close.update(cx, |_, cx| cx.emit(WhatsNewEvent::Close));
        });

        let mut body = tagged("whats-new-window")
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.));

        if let Some(since_text) = self.state.since_label() {
            body = body.child(
                tagged("whats-new-since")
                    .map(text_px(12., 16.))
                    .text_color(muted)
                    .child(since_text),
            );
        }

        match self.state.status {
            WhatsNewStatus::Loading => {
                body = body.child(
                    tagged("whats-new-loading")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .map(text_px(12., 16.))
                        .text_color(muted)
                        .child(spinning_icon("Loader2", 14., muted, "whats-new-spinner"))
                        .child("Loading release notes\u{2026}"),
                );
            }
            WhatsNewStatus::Unavailable => {
                body = body.child(
                    tagged("whats-new-unavailable")
                        .flex()
                        .flex_wrap()
                        .gap_x(px(4.))
                        .map(text_px(12., 16.))
                        .text_color(muted)
                        .child("This build doesn't include release notes.")
                        .child(
                            div()
                                .id("whats-new-github")
                                .debug_selector(|| "whats-new-github".into())
                                .pressable(Role::Link, "See releases on GitHub", c.accent)
                                .text_color(accent)
                                .cursor_pointer()
                                .hover(|s| s.underline())
                                .child("See releases on GitHub")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(WhatsNewEvent::External(GITHUB_RELEASES_URL.into()));
                                }))
                                .a11y(),
                        ),
                );
            }
            WhatsNewStatus::Ready if self.state.releases.is_empty() => {
                body = body.child(
                    tagged("whats-new-empty")
                        .map(text_px(12., 16.))
                        .text_color(muted)
                        .child("No user-facing changes recorded yet."),
                );
            }
            WhatsNewStatus::Ready => {}
        }

        if !self.state.releases.is_empty() {
            let mut list = div()
                .id("whats-new-releases")
                .debug_selector(|| "whats-new-releases".into())
                .flex()
                .flex_col()
                .gap(px(20.))
                .max_h(px((vh * 0.55).max(160.)))
                .overflow_y_scroll()
                .scroll_focus_into_view(&self.scroll)
                .pr(px(8.));
            for note in &self.state.releases {
                let is_current = page::is_current(note, &current_tag);
                let entity_diff = cx.entity().downgrade();
                list = list.child(release_note_section(
                    note,
                    is_current,
                    false,
                    self.date,
                    "whats-new-",
                    &c,
                    move |url, _, cx| {
                        let _ = entity_diff.update(cx, |_, cx| {
                            cx.emit(WhatsNewEvent::External(url));
                        });
                    },
                ));
            }
            body = body.child(list);
        }

        if let Some(note) = self.state.maintenance_note() {
            body = body.child(
                tagged("whats-new-maintenance")
                    .map(text_px(11., 16.))
                    .text_color(muted)
                    .child(note),
            );
        }

        let hover_got_it = a(c.accent, 25.);
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .pt(px(12.))
            .child(
                div()
                    .id("whats-new-all")
                    .debug_selector(|| "whats-new-all".into())
                    .pressable(Role::Link, "Full changelog", c.accent)
                    .map(text_px(12., 16.))
                    .text_color(accent)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child("Full changelog")
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(WhatsNewEvent::Navigate("/release-notes".into()));
                    }))
                    .a11y(),
            )
            .child(
                div()
                    .id("whats-new-dismiss")
                    .debug_selector(|| "whats-new-dismiss".into())
                    .pressable(Role::Button, "Got it", c.accent)
                    .rounded(px(4.))
                    .border_1()
                    .border_color(a(c.accent, 40.))
                    .bg(a(c.accent, 15.))
                    .px(px(12.))
                    .py(px(6.))
                    .map(text_px(12., 16.))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_got_it))
                    .child("Got it")
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(WhatsNewEvent::Close);
                    }))
                    .a11y(),
            );
        body = body.child(footer);

        let props = FrameProps {
            width: 520.,
            backdrop: false,
            draggable: true,
            ..FrameProps::default()
        };
        Overlay::new("whats-new", props, OverlayColors::of(self.theme), on_close)
            .title("What's new")
            .subtitle(whats_new::subtitle(&self.current))
            .track_focus(&self.focus)
            .child(body)
            .render(window, cx)
    }
}
