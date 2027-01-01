//! The Skills route (U13c): claudius-skills' [`SkillsScreen`] as the content
//! area on `/<ws>/skills`, once [`Shell::set_skills_data`] gave it data (the
//! route draws its placeholder without). Each frame the screen is told the
//! route's workspace and its root (`useActiveCwd`): another workspace is a
//! new page, even over the same root, and a new root under the same workspace
//! (its `rootPath` moved by another client, seen at the shell's next list
//! read) keeps the page and runs its `[cwd]` effects again (U21p6i4). `None`
//! elsewhere unmounts the page, as leaving the React route does, and so does
//! a workspace the list doesn't hold while `WorkspaceIdGuard` renders nothing
//! for it (components/nav/WorkspaceRedirects.tsx:183). One the guard keeps
//! once the list drops it (another client's delete, U21p6i6) keeps the page,
//! which then reads the active workspace's root, as `useActiveCwd` follows
//! `activeId` (U21p6b7). Its "Chat" link goes through the shell's router.

use std::sync::Arc;

use claudius_skills::{RouteInfo, SkillsData, SkillsEvent, SkillsScreen};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Skills page: its data, then its screen.
#[derive(Default)]
pub(crate) struct SkillsSlot {
    data: Option<Arc<dyn SkillsData>>,
    screen: Option<(Entity<SkillsScreen>, Subscription)>,
}

impl Shell {
    /// Puts the Skills page on `/<ws>/skills`, over `data`.
    pub fn set_skills_data(&mut self, data: Arc<dyn SkillsData>, cx: &mut Context<Self>) {
        self.skills = SkillsSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Skills page's screen, when the shell has one.
    pub fn skills_screen(&self) -> Option<Entity<SkillsScreen>> {
        self.skills.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// The page's screen, made on its first visit.
fn make(
    shell: &mut Shell,
    data: Arc<dyn SkillsData>,
    cx: &mut Context<Shell>,
) -> Entity<SkillsScreen> {
    let screen = cx.new(|cx| SkillsScreen::new(data, cx));
    let sub = cx.subscribe(
        &screen,
        |this: &mut Shell, _, ev: &SkillsEvent, cx| match ev {
            SkillsEvent::Navigate(url) => this.open_url(url, cx),
        },
    );
    shell.skills.screen = Some((screen.clone(), sub));
    screen
}

/// Tells the screen the route's workspace and its root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let state = shell.state();
    // The route's page over `useActiveCwd()`: on a workspace the list
    // dropped that the guard keeps, the active workspace's root (U21p6b7).
    let route = match state.route() {
        Route::Workspace {
            page: WorkspacePage::Skills,
            ..
        } => state.page_workspace().map(|p| RouteInfo {
            workspace: p.route.to_owned(),
            cwd: p.cwd(),
        }),
        _ => None,
    };
    let screen = match (&shell.skills.screen, &shell.skills.data) {
        (Some((s, _)), _) => s.clone(),
        (None, Some(data)) if shell.on_page(|p| matches!(p, WorkspacePage::Skills)) => {
            make(shell, data.clone(), cx)
        }
        _ => return,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(route, theme, cx));
}

/// The content area on the Skills route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .skills
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}
