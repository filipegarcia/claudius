//! Workspace management (U24): claudius-workspaces-ui's dialogs in the
//! shell, once [`Shell::set_workspaces_data`] gave them data.
//!
//! - The rail's "+ New workspace" tile opens the [`WorkspaceForm`]
//!   (`WorkspaceSwitcher`'s `showForm`); a created workspace reloads the
//!   list and opens `/<id>` (the TS hard-navigates there).
//! - A right-click on a workspace tile opens the [`WorkspaceMenu`] at the
//!   pointer (`WorkspaceSwitcher.tsx:396`); a change reloads the list (a
//!   deleted workspace's pages then go to `/`, as the TS reloads `/`).
//! - `/welcome` (no workspace yet) shows the [`WelcomeScreen`]; its "Open a
//!   workspace" opens the same form, and its sign-in's authorize page opens
//!   where Settings > Link target says (`claudius_context_menu::click_link`:
//!   http, https and mailto only; GPUI's test platform records it).
//! - A tile dragged onto another moves there (`WorkspaceSwitcher`'s
//!   `onDrop`, then `useWorkspaces.reorder`: the rail takes the order at
//!   once, `POST /api/workspaces/reorder`, then the list is re-read).
//!
//! The directory picker's acknowledged TCC categories live in the shell's
//! `localStorage` (`claudius.tcc.ack.v1`), as the browser's.

use std::sync::Arc;

use claudius_gpui_theme::picture::Picture;
use claudius_workspaces_ui::menu::reorder;
use claudius_workspaces_ui::types::{TCC_ACK_STORAGE_KEY, WorkspaceInfo, acked_json, read_acked};
use claudius_workspaces_ui::{
    FormEvent, MenuEvent, WelcomeEvent, WelcomeScreen, WorkspaceForm, WorkspaceMenu, WorkspacesData,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels,
    Point, Render, Styled as _, Subscription, Window, deferred, div,
};
use serde_json::Value;

use crate::data::{Workspace, WorkspaceList};
use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's workspace dialogs: their data, then what's open.
#[derive(Default)]
pub(crate) struct WorkspacesSlot {
    data: Option<Arc<dyn WorkspacesData>>,
    form: Option<(Entity<WorkspaceForm>, Subscription)>,
    menu: Option<(Entity<WorkspaceMenu>, Subscription)>,
    welcome: Option<(Entity<WelcomeScreen>, Subscription)>,
    /// The form and the menus closed while a request of theirs ran: what
    /// follows it is still theirs to do (GF180).
    closed_forms: Vec<(Entity<WorkspaceForm>, Subscription)>,
    closed_menus: Vec<(Entity<WorkspaceMenu>, Subscription)>,
}

impl WorkspacesSlot {
    /// Takes the form off the screen.
    fn close_form(&mut self, cx: &App) {
        if let Some(f) = self.form.take()
            && f.0.read(cx).model().submitting
        {
            self.closed_forms.push(f);
        }
    }

    /// Takes the menu off the screen.
    fn close_menu(&mut self, cx: &App) {
        if let Some(m) = self.menu.take()
            && m.0.read(cx).model().busy
        {
            self.closed_menus.push(m);
        }
    }

    /// `form` is done.
    fn drop_form(&mut self, form: &Entity<WorkspaceForm>) {
        self.closed_forms.retain(|(f, _)| f != form);
        self.form.take_if(|(f, _)| f == form);
    }
}

impl Shell {
    /// Wires the workspace dialogs to `data`.
    pub fn set_workspaces_data(&mut self, data: Arc<dyn WorkspacesData>, cx: &mut Context<Self>) {
        self.workspaces_ui = WorkspacesSlot {
            data: Some(data),
            ..Default::default()
        };
        self.sync_settings(cx);
        cx.notify();
    }

    /// The macOS folders the user let a directory picker read.
    pub(crate) fn acked_folders(&self) -> Vec<String> {
        read_acked(self.store.get(TCC_ACK_STORAGE_KEY))
    }

    pub(crate) fn keep_acked_folders(&mut self, acked: &[String]) {
        self.store.set(TCC_ACK_STORAGE_KEY, &acked_json(acked));
    }

    /// The dialogs' data, once wired: the side nav saves its order through
    /// it too (`update(id, {navOrder})`, U21h3).
    pub(crate) fn workspaces_data(&self) -> Option<Arc<dyn WorkspacesData>> {
        self.workspaces_ui.data.clone()
    }

    /// The open new-workspace form.
    pub fn workspace_form(&self) -> Option<Entity<WorkspaceForm>> {
        self.workspaces_ui.form.as_ref().map(|(f, _)| f.clone())
    }

    /// The open workspace context menu.
    pub fn workspace_menu(&self) -> Option<Entity<WorkspaceMenu>> {
        self.workspaces_ui.menu.as_ref().map(|(m, _)| m.clone())
    }

    /// The welcome page, while `/welcome` is the route.
    pub fn welcome_screen(&self) -> Option<Entity<WelcomeScreen>> {
        self.workspaces_ui.welcome.as_ref().map(|(w, _)| w.clone())
    }

    /// "+ New workspace" (and the welcome page's "Open a workspace").
    pub fn open_new_workspace(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.workspaces_ui.data.clone() else {
            return;
        };
        self.workspaces_ui.close_menu(cx);
        self.workspaces_ui.close_form(cx);
        let acked = read_acked(self.store.get(TCC_ACK_STORAGE_KEY));
        let theme = self.theme;
        let form = cx.new(|cx| WorkspaceForm::new(data, None, acked, theme, cx));
        let sub = cx.subscribe(
            &form,
            |this: &mut Shell, form, ev: &FormEvent, cx| match ev {
                FormEvent::Created(ws) => {
                    this.workspaces_ui.drop_form(&form);
                    let id = ws.get("id").and_then(Value::as_str).map(str::to_owned);
                    this.reload_workspaces_then(id.map(|id| format!("/{id}")), cx);
                }
                FormEvent::Saved(_) => {
                    this.workspaces_ui.drop_form(&form);
                    this.reload_workspaces_then(None, cx);
                }
                FormEvent::Cancel => {
                    this.workspaces_ui.close_form(cx);
                    cx.notify();
                }
                // The request failed: a closed form is back with the error.
                FormEvent::Failed => {
                    let slot = &mut this.workspaces_ui;
                    if let Some(at) = slot.closed_forms.iter().position(|(f, _)| *f == form) {
                        let closed = slot.closed_forms.remove(at);
                        if slot.form.is_none() {
                            slot.form = Some(closed);
                        }
                        cx.notify();
                    }
                }
                FormEvent::Acked(v) => this.store.set(TCC_ACK_STORAGE_KEY, &acked_json(v)),
            },
        );
        self.workspaces_ui.form = Some((form, sub));
        cx.notify();
    }

    /// A workspace tile's right-click at the window point `pos`.
    pub fn open_workspace_menu(&mut self, id: &str, pos: (f32, f32), cx: &mut Context<Self>) {
        let Some(data) = self.workspaces_ui.data.clone() else {
            return;
        };
        let Some(ws) = self
            .state
            .workspaces()
            .iter()
            .find(|w| w.id == id)
            .and_then(|w| serde_json::to_value(w).ok())
            .and_then(|v| WorkspaceInfo::from_json(&v))
        else {
            return;
        };
        let active = self.state.active_workspace().map(|w| w.id.as_str()) == Some(id);
        let theme = self.theme;
        // `counts[menuWorkspace.id] ?? 0` (U15a): "Clear N notifications".
        let unread = crate::notifications::unread_count(self, id, cx);
        self.workspaces_ui.close_menu(cx);
        let menu = cx.new(|cx| WorkspaceMenu::new(data, ws, pos, active, unread, theme, cx));
        let sub = cx.subscribe(
            &menu,
            |this: &mut Shell, menu, ev: &MenuEvent, cx| match ev {
                MenuEvent::Close => {
                    let slot = &mut this.workspaces_ui;
                    if slot.menu.as_ref().is_some_and(|(m, _)| *m == menu) {
                        slot.close_menu(cx);
                    } else {
                        slot.closed_menus.retain(|(m, _)| *m != menu);
                    }
                    cx.notify();
                }
                MenuEvent::Changed => this.reload_workspaces_then(None, cx),
                // `onDelete` (WorkspaceSwitcher.tsx:691-703): the active
                // workspace's delete loads `/` (`window.location.href`), which
                // R1 sends to the new active one's chat; another's leaves the
                // route alone. The list re-read doesn't move the route itself:
                // the guard keeps the id it has seen (U21p6i6).
                // Gone to another since: the user stays there.
                MenuEvent::Deleted { id, was_active } => {
                    let shown = this.state.active_workspace().is_some_and(|w| w.id == *id);
                    let home = (*was_active && shown).then(|| "/".to_owned());
                    this.reload_workspaces_then(home, cx)
                }
                MenuEvent::OpenSettings(id) => {
                    let route = Route::page(id, WorkspacePage::Workspace);
                    this.update_state(cx, |s| s.navigate(route));
                }
                MenuEvent::ClearNotifications(id) => this.clear_notifications(id, cx),
            },
        );
        self.workspaces_ui.menu = Some((menu, sub));
        cx.notify();
    }

    /// Takes the workspace menu off the screen; a request it sent goes on.
    pub(crate) fn close_workspace_menu(&mut self, cx: &mut Context<Self>) {
        if self.workspaces_ui.menu.is_some() {
            self.workspaces_ui.close_menu(cx);
            cx.notify();
        }
    }

    /// A tile dropped on `target`'s: `source` moves to its place.
    pub(crate) fn drop_workspace(&mut self, source: &str, target: &str, cx: &mut Context<Self>) {
        let Some(data) = self.workspaces_ui.data.clone() else {
            return;
        };
        let list = self.state.workspaces();
        let ids: Vec<String> = list.iter().map(|w| w.id.clone()).collect();
        let Some(next) = reorder(&ids, source, target) else {
            return;
        };
        // Optimistic, as `useWorkspaces.reorder`, over the same entries
        // (U21p6b12); the re-read below brings the store's own `activeId`
        // back.
        let workspaces = next
            .iter()
            .filter_map(|id| list.iter().find(|w| &w.id == id).cloned())
            .collect();
        let active_id = self.state.active_workspace().map(|w| w.id.clone());
        let effects = self.state.workspaces_edited(WorkspaceList {
            workspaces,
            active_id,
        });
        self.run(effects, cx);
        cx.notify();
        let fut = data.reorder(&next);
        cx.spawn(async move |this, cx| {
            fut.await;
            this.update(cx, |this, cx| this.reload_workspaces_then(None, cx))
                .ok();
        })
        .detach();
    }

    /// Re-reads the workspace list (`refresh()`), then opens `url`.
    pub(crate) fn reload_workspaces_then(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        self.state.begin_workspaces_refresh();
        let sent = self.state.workspaces_read_sent();
        let fut = self.data.workspaces();
        cx.spawn(async move |this, cx| {
            let res = fut.await;
            this.update(cx, |this, cx| {
                if this.workspaces_answered(sent, res, cx)
                    && let Some(url) = url
                {
                    this.document_load(cx);
                    this.open_url(&url, cx);
                }
            })
            .ok();
        })
        .detach();
    }
}

/// A rail tile in flight (`draggingId`): the drop's payload, and the tile
/// drawn under the pointer (the browser's drag image).
#[derive(Clone)]
pub(crate) struct DraggedWorkspace {
    pub(crate) id: String,
    workspace: Workspace,
    image: Option<Picture>,
}

impl DraggedWorkspace {
    pub(crate) fn new(w: &Workspace, image: Option<Picture>) -> Self {
        DraggedWorkspace {
            id: w.id.clone(),
            workspace: w.clone(),
            image,
        }
    }

    /// The tile under the pointer (`on_drag`'s constructor).
    pub(crate) fn view(
        d: &DraggedWorkspace,
        _: Point<Pixels>,
        _: &mut Window,
        cx: &mut App,
    ) -> Entity<DraggedWorkspace> {
        cx.new(|_| d.clone())
    }
}

impl Render for DraggedWorkspace {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().opacity(0.8).child(crate::ui::workspace_icon(
            &self.workspace,
            40.,
            self.image.clone(),
        ))
    }
}

/// Makes the welcome page on `/welcome` (drops it elsewhere) and passes the
/// theme on (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(data) = shell.workspaces_ui.data.clone() else {
        return;
    };
    let theme = shell.theme;
    if *shell.state.route() == Route::Welcome && shell.state.is_listed() {
        if shell.workspaces_ui.welcome.is_none() {
            let w = cx.new(|cx| WelcomeScreen::new(data, theme, cx));
            let sub = cx.subscribe(&w, |this: &mut Shell, _, ev: &WelcomeEvent, cx| match ev {
                WelcomeEvent::CreateWorkspace => this.open_new_workspace(cx),
                WelcomeEvent::Navigate(url) => this.open_url(url, cx),
                // The authorize page, the appeal link: content, so only an
                // http(s) / mailto URL opens (U18c4), where Settings > Link
                // target says.
                WelcomeEvent::External(url) => {
                    claudius_context_menu::click_link(url, cx);
                }
            });
            shell.workspaces_ui.welcome = Some((w, sub));
        }
    } else {
        if let Some((_, sub)) = shell.workspaces_ui.welcome.take() {
            // A sign-in that began still opens its page (GF181).
            sub.detach();
        }
    }
    if let Some((w, _)) = &shell.workspaces_ui.welcome {
        w.update(cx, |w, cx| w.set_theme(theme, cx));
    }
    if let Some((f, _)) = &shell.workspaces_ui.form {
        f.update(cx, |f, cx| f.set_theme(theme, cx));
    }
    let active = shell.state.active_workspace().map(|w| w.id.clone());
    if let Some((m, _)) = &shell.workspaces_ui.menu {
        m.update(cx, |m, cx| {
            m.set_theme(theme, cx);
            m.set_active(active.as_deref(), cx);
        });
    }
}

/// The content area on `/welcome`, once the page is made.
pub(crate) fn welcome_element(shell: &Shell) -> Option<AnyElement> {
    shell
        .workspaces_ui
        .welcome
        .as_ref()
        .map(|(w, _)| w.clone().into_any_element())
}

/// The open form and menu, over the window. The menu is `position: fixed;
/// z-index: 60` (WorkspaceContextMenu.tsx:136): deferred at priority 2, above
/// the `z-50` drawer and modals, under the `z-[70]` minimized plan pill and
/// `z-[200]` quit warning.
pub(crate) fn overlays(shell: &Shell) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if let Some((m, _)) = &shell.workspaces_ui.menu {
        out.push(deferred(m.clone()).with_priority(2).into_any_element());
    }
    if let Some((f, _)) = &shell.workspaces_ui.form {
        out.push(f.clone().into_any_element());
    }
    out
}
