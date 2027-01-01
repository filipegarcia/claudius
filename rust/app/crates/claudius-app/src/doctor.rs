//! The Doctor route (U14d): claudius-doctor's [`DoctorScreen`] as the
//! content area on `/doctor`, once [`Shell::set_doctor_data`] gave it data
//! (the route draws its placeholder without). The screen is made on the
//! first frame and told each frame whether the route shows it, with its
//! `?section=` (leaving the route unmounts the page, coming back runs the
//! checks again); its links (Chat, a check's "Review in Memory" / "Open
//! Settings") go through the shell's history.

use std::sync::Arc;

use claudius_doctor::{DoctorData, DoctorEvent, DoctorScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::Route;
use crate::shell::Shell;

/// The shell's Doctor page: its data, then its screen.
#[derive(Default)]
pub(crate) struct DoctorSlot {
    data: Option<Arc<dyn DoctorData>>,
    screen: Option<(Entity<DoctorScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Doctor page on `/doctor`, over `data` (the screen is made
    /// on the next render).
    pub fn set_doctor_data(&mut self, data: Arc<dyn DoctorData>, cx: &mut Context<Self>) {
        self.doctor = DoctorSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Doctor page's screen, once made.
    pub fn doctor_screen(&self) -> Option<Entity<DoctorScreen>> {
        self.doctor.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Makes the screen on the page's first visit and tells it the route (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.doctor.data.clone() else {
        return;
    };
    let screen = match &shell.doctor.screen {
        Some((s, _)) => s.clone(),
        None if !shell.at(|r| matches!(r, Route::Doctor { .. })) => return,
        None => {
            let screen = cx.new(|cx| DoctorScreen::new(data, cx));
            let sub = cx.subscribe(
                &screen,
                |this: &mut Shell, _, ev: &DoctorEvent, cx| match ev {
                    DoctorEvent::Navigate(url) => this.open_url(url, cx),
                },
            );
            shell.doctor.screen = Some((screen.clone(), sub));
            screen
        }
    };
    let route = match shell.state().route() {
        Route::Doctor { section } => Some(section.clone()),
        _ => None,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(route, theme, cx));
}

/// The content area on the Doctor route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .doctor
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
