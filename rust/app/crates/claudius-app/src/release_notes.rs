//! The Release notes route (U14e) and the post-update "What's new" window
//! (U14e1):
//!
//! - [`ReleaseNotesScreen`] on `/release-notes`, once
//!   [`Shell::set_release_notes_data`] gave it data (the route draws its
//!   placeholder without).
//! - [`WhatsNewView`], the floating non-modal window sharing the same
//!   [`ReleaseNotesData`] instance: auto-opens once after an upgrade (per
//!   `decide_whats_new` over `LocalStore`'s `claudius.whatsNew.lastSeen`),
//!   and opens manually from the rail's version label, Help → What's New
//!   (`app.whatsNew`), or the Release notes page's "Open What's new" button.

use std::sync::Arc;

use claudius_dialog::FocusLoan;
use claudius_release_notes::notes::{SeenVersions, WhatsNewDecision, decide_whats_new};
use claudius_release_notes::{
    ReleaseNotesData, ReleaseNotesEvent, ReleaseNotesScreen, WhatsNewEvent, WhatsNewState,
    WhatsNewView,
};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription, Window};

use crate::route::Route;
use crate::shell::Shell;

/// Current bare version (`CLAUDIUS_VERSION`, e.g. `"0.3.358.0"`).
fn current_version() -> &'static str {
    crate::ui::VERSION_DISPLAY.trim_start_matches('v')
}

/// The shell's Release notes page and floating "What's new" window, sharing one
/// [`ReleaseNotesData`] source.
#[derive(Default)]
pub(crate) struct ReleaseNotesSlot {
    data: Option<Arc<dyn ReleaseNotesData>>,
    screen: Option<(Entity<ReleaseNotesScreen>, Subscription)>,
    whats_new: Option<(Entity<WhatsNewView>, Subscription)>,
    whats_new_loan: Option<FocusLoan>,
    auto_checked: bool,
}

/// Whether the window may open by itself after an update: not in a
/// development build, whose version moves with each fetched tag (the TS's
/// `NODE_ENV !== "production"`).
pub struct WhatsNewByItself(pub bool);

impl gpui_kit::Global for WhatsNewByItself {}

impl Shell {
    /// Puts the Release notes page on `/release-notes`, over `data` (the
    /// screen is made on the next render, and the post-update What's new check
    /// runs once).
    pub fn set_release_notes_data(
        &mut self,
        data: Arc<dyn ReleaseNotesData>,
        cx: &mut Context<Self>,
    ) {
        self.release_notes = ReleaseNotesSlot {
            data: Some(data),
            screen: None,
            whats_new: None,
            whats_new_loan: None,
            auto_checked: false,
        };
        cx.notify();
    }

    /// The Release notes page's screen, once made.
    pub fn release_notes_screen(&self) -> Option<Entity<ReleaseNotesScreen>> {
        self.release_notes.screen.as_ref().map(|(s, _)| s.clone())
    }

    /// The floating "What's new" window, while open.
    pub fn whats_new(&self) -> Option<Entity<WhatsNewView>> {
        self.release_notes
            .whats_new
            .as_ref()
            .map(|(v, _)| v.clone())
    }

    /// Opens the "What's new" window manually (rail version label, Help →
    /// What's New, or "Open What's new" on `/release-notes`). If already open,
    /// focuses it without resetting its state.
    pub fn open_whats_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((view, _)) = &self.release_notes.whats_new {
            let focus = view.read(cx).focus();
            window.focus(&focus, cx);
            return;
        }
        let theme = self.theme;
        let view = match self.release_notes.data.clone() {
            Some(data) => {
                cx.new(|cx| WhatsNewView::open_recent(data, crate::ui::VERSION_DISPLAY, theme, cx))
            }
            None => cx.new(|cx| {
                WhatsNewView::with_state(
                    WhatsNewState::unavailable(),
                    crate::ui::VERSION_DISPLAY,
                    theme,
                    cx,
                )
            }),
        };
        let focus = view.read(cx).focus();
        self.show_whats_new(view, window, cx);
        window.focus(&focus, cx);
    }

    /// An Escape in the window closes "What's new" wherever the focus is,
    /// and goes on (Overlay.tsx's `window` listener). Its own frame's
    /// Escape is the frame's.
    pub(crate) fn escape_whats_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = self
            .whats_new()
            .is_some_and(|v| !v.read(cx).focus().contains_focused(window, cx));
        if own {
            self.close_whats_new(window, cx);
        }
    }

    /// Dismisses the "What's new" window, giving back the focus if it has
    /// it. The version counts as seen from when the window opened by itself,
    /// not from here: one opened by hand may have had no notes (GF24).
    pub fn close_whats_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.release_notes.whats_new.take().is_none() {
            return;
        }
        if let Some(loan) = self.release_notes.whats_new_loan.take() {
            loan.or(self.focus.clone()).give_back(window, cx);
        }
        cx.notify();
    }

    /// Draws the window. It leaves the focus where it is: one that opens by
    /// itself after an update must not take what is being typed (GF639).
    fn show_whats_new(
        &mut self,
        view: Entity<WhatsNewView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let loan = FocusLoan::note(&view.read(cx).focus(), window, cx);
        self.release_notes.whats_new_loan = Some(loan);
        let sub = cx.subscribe_in(
            &view,
            window,
            |this: &mut Shell, _, ev: &WhatsNewEvent, window, cx| match ev {
                WhatsNewEvent::Close => this.close_whats_new(window, cx),
                WhatsNewEvent::Navigate(url) => {
                    let url = url.clone();
                    this.close_whats_new(window, cx);
                    this.open_url(&url, cx);
                }
                WhatsNewEvent::External(url) => {
                    crate::link_target::open(url, cx);
                }
            },
        );
        self.release_notes.whats_new = Some((view, sub));
        cx.notify();
    }
}

/// Makes the screen if it's due, tells it the route (each frame), and runs the
/// one-shot post-update "What's new" check once release notes data is wired.
pub(crate) fn sync(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(data) = shell.release_notes.data.clone() else {
        return;
    };
    if !shell.release_notes.auto_checked {
        shell.release_notes.auto_checked = true;
        let by_itself = cx.try_global::<WhatsNewByItself>().is_none_or(|w| w.0);
        let current = current_version();
        let last_seen = shell.store.whats_new_last_seen();
        match decide_whats_new(last_seen.as_deref(), current) {
            _ if !by_itself => {}
            WhatsNewDecision::FirstRun => {
                shell.store.remember_whats_new_seen(current);
            }
            WhatsNewDecision::Nothing => {}
            WhatsNewDecision::Show { since } => {
                let fut = data.release_notes();
                cx.spawn_in(window, async move |this, cx| {
                    let Ok(notes) = fut.await else {
                        // Notes missing / unreadable: leave last-seen alone
                        // and retry next launch.
                        return;
                    };
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.store.remember_whats_new_seen(current);
                        if this.release_notes.whats_new.is_some() {
                            return;
                        }
                        if let Some(state) = WhatsNewState::for_update(&notes, &since, current) {
                            let theme = this.theme;
                            let view = cx.new(|cx| {
                                WhatsNewView::with_state(
                                    state,
                                    crate::ui::VERSION_DISPLAY,
                                    theme,
                                    cx,
                                )
                            });
                            this.show_whats_new(view, window, cx);
                        }
                    });
                })
                .detach();
            }
        }
    }
    let screen = match &shell.release_notes.screen {
        Some((s, _)) => s.clone(),
        None => {
            let screen = cx.new(|cx| ReleaseNotesScreen::new(data, crate::ui::VERSION_DISPLAY, cx));
            let sub = cx.subscribe_in(
                &screen,
                window,
                |this: &mut Shell, _, ev: &ReleaseNotesEvent, window, cx| match ev {
                    ReleaseNotesEvent::Navigate(url) => this.open_url(url, cx),
                    ReleaseNotesEvent::External(url) => {
                        crate::link_target::open(url, cx);
                    }
                    ReleaseNotesEvent::OpenWhatsNew => this.open_whats_new(window, cx),
                },
            );
            shell.release_notes.screen = Some((screen.clone(), sub));
            screen
        }
    };
    let shown = matches!(shell.state().route(), Route::ReleaseNotes);
    let theme = shell.theme;
    let seen = SeenVersions {
        last_seen: shell.store.whats_new_last_seen(),
        previous_seen: shell.store.whats_new_previous_seen(),
    };
    screen.update(cx, |s, cx| {
        s.set_seen_versions(seen, cx);
        s.sync(shown, theme, cx);
    });
}

/// The content area on the Release notes route, when the shell has the
/// screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .release_notes
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}

/// The floating "What's new" window over the shell, when open (its theme
/// follows the shell's).
pub(crate) fn whats_new_element(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let theme = shell.theme;
    let (view, _) = shell.release_notes.whats_new.as_ref()?;
    view.update(cx, |v, cx| v.set_theme(theme, cx));
    Some(view.clone().into_any_element())
}
