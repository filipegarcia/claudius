//! The Release notes route (U14e): claudius-release-notes'
//! [`ReleaseNotesScreen`] as the content area on `/release-notes`, once
//! [`Shell::set_release_notes_data`] gave it data (the route draws its
//! placeholder without). The screen is made on the first frame, for this
//! build's version (the rail's, [`crate::ui::VERSION_DISPLAY`]), and told
//! each frame whether the route shows it (leaving the route unmounts the
//! page); its links run here: app routes through the shell's history,
//! GitHub and the Claude Code changelog in the browser. "Open What's new"
//! has no window to open yet (U14e1).

use std::sync::Arc;

use claudius_release_notes::{ReleaseNotesData, ReleaseNotesEvent, ReleaseNotesScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::Route;
use crate::shell::Shell;

/// The shell's Release notes page: its data, then its screen.
#[derive(Default)]
pub(crate) struct ReleaseNotesSlot {
    data: Option<Arc<dyn ReleaseNotesData>>,
    screen: Option<(Entity<ReleaseNotesScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Release notes page on `/release-notes`, over `data` (the
    /// screen is made on the next render).
    pub fn set_release_notes_data(
        &mut self,
        data: Arc<dyn ReleaseNotesData>,
        cx: &mut Context<Self>,
    ) {
        self.release_notes = ReleaseNotesSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Release notes page's screen, once made.
    pub fn release_notes_screen(&self) -> Option<Entity<ReleaseNotesScreen>> {
        self.release_notes.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Makes the screen if it's due and tells it the route (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.release_notes.data.clone() else {
        return;
    };
    let screen = match &shell.release_notes.screen {
        Some((s, _)) => s.clone(),
        None => {
            let screen = cx.new(|cx| ReleaseNotesScreen::new(data, crate::ui::VERSION_DISPLAY, cx));
            let sub = cx.subscribe(
                &screen,
                |this: &mut Shell, _, ev: &ReleaseNotesEvent, cx| match ev {
                    ReleaseNotesEvent::Navigate(url) => this.open_url(url, cx),
                    ReleaseNotesEvent::External(url) => cx.open_url(url),
                    // The post-update "What's new" window isn't native yet.
                    ReleaseNotesEvent::OpenWhatsNew => {}
                },
            );
            shell.release_notes.screen = Some((screen.clone(), sub));
            screen
        }
    };
    let shown = matches!(shell.state().route(), Route::ReleaseNotes);
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(shown, theme, cx));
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
