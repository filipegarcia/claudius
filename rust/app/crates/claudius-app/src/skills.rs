//! The Skills route (U13c): claudius-skills' [`SkillsScreen`] as the
//! content area on `/<ws>/skills`, once [`Shell::set_skills_data`] gave it
//! data (the route draws its placeholder without). Each frame the screen
//! is told the route's workspace root (`None` elsewhere, which unmounts
//! the page, as leaving the React route does); its "Chat" link goes
//! through the shell's router.

use std::sync::Arc;

use claudius_skills::{SkillsData, SkillsEvent, SkillsScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Skills page: its screen, once it has data.
#[derive(Default)]
pub(crate) struct SkillsSlot {
    screen: Option<(Entity<SkillsScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Skills page on `/<ws>/skills`, over `data`.
    pub fn set_skills_data(&mut self, data: Arc<dyn SkillsData>, cx: &mut Context<Self>) {
        let screen = cx.new(|cx| SkillsScreen::new(data, cx));
        let sub = cx.subscribe(
            &screen,
            |this: &mut Shell, _, ev: &SkillsEvent, cx| match ev {
                SkillsEvent::Navigate(url) => this.open_url(url, cx),
            },
        );
        self.skills = SkillsSlot {
            screen: Some((screen, sub)),
        };
        cx.notify();
    }

    /// The Skills page's screen, when the shell has one.
    pub fn skills_screen(&self) -> Option<Entity<SkillsScreen>> {
        self.skills.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Tells the screen the route's workspace root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(screen) = shell.skills_screen() else {
        return;
    };
    let state = shell.state();
    let cwd = match state.route() {
        Route::Workspace {
            id,
            page: WorkspacePage::Skills,
        } => state
            .workspaces()
            .iter()
            .find(|w| &w.id == id)
            .map(|w| w.root_path.clone()),
        _ => None,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(cwd, theme, cx));
}

/// The content area on the Skills route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .skills
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
