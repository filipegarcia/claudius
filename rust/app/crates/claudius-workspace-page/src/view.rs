//! [`WorkspaceScreen`]: the Workspace settings page on screen over a
//! [`WorkspacePageData`]. The host keeps one, tells it the route's
//! workspace and the app's selected one each frame
//! ([`WorkspaceScreen::sync`]: `None` unmounts it, as leaving the route
//! does, and another workspace's page starts over, as the TS's switch loads
//! a new document; a new page opens its body at the top; a page left with a
//! save or a delete in flight runs it on off screen, as the TS's unmounted
//! `onSave` / `onDelete` do, U21p6b2, until the app selects another
//! workspace, U21p6b3, or the window loads a new document,
//! [`WorkspaceScreen::document_loaded`], U21p6b4), draws it as the content
//! area, and handles its
//! [`PageEvent`]s (the Chat link, the list re-read after a save, the
//! deleted workspace, the TCC acknowledgments to persist). The rules are
//! [`WorkspacePage`]'s; this sends its [`Out`]s and draws (page.tsx:383):
//!
//! - the header: "← Chat", "Workspace", the workspace's name, and the
//!   "Search settings" box with its Clear;
//! - "No active workspace.", or the sections the search shows: Identity
//!   (Name, Root folder with Browse…, the icon via U24's icon section,
//!   Delete workspace), Defaults for new chats (Model, the permission
//!   modes), Commit message prefix (the switch, the pattern and its error,
//!   the template, the test branch and the resulting prefix),
//!   Notifications (the switch, the click behaviour, the kinds), and "No
//!   settings match";
//! - the footer: "Saved.", the error, Save / "Saving…";
//! - over the page: U24's `DirectoryPicker` and `MoveSessionsPrompt`, and
//!   the delete `confirm()` as `claudius-dialog`'s dialog (the browser's
//!   keys: Escape cancels, Enter confirms, Tab cycles).
//!
//! Where GPUI draws differently from the browser: the footer is pinned
//! under the scrolling body (CSS `sticky bottom-0` sits right under short
//! content), no backdrop blur, and the dialogs cover the content area (as
//! the other pages' dialogs), not the rail.
//!
//! Accessibility (U22j): every control is a `claudius-a11y` pressable,
//! reached by Tab in the TS DOM order and pressed by Enter or Space, with
//! the role and name the DOM gives it: the "Chat" Link, the Buttons (Clear
//! search, Browse… with its `title` as the description, Delete workspace,
//! Save, which is disabled and out of the Tab order as `disabled` makes
//! it), the mode and click RadioButtons with their `aria-checked` (U21k2;
//! named by the button's whole text, its label then its description), and
//! the CheckBoxes, each named by its `<label>`'s whole text. The text
//! fields carry their `aria-label` or their label's title. A control or
//! field Tab focuses is scrolled into the body, as a browser scrolls the
//! `overflow-y-auto` body (U22k2d1).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, A11yExtra, FocusScroll as _, Pressable as _, Role, scroll};
use claudius_gpui_theme::picture::Picture;
use claudius_gpui_theme::text_box::TextBox;
use claudius_gpui_theme::{ThemeName, density, fonts, icons};
use claudius_status::modes::MODE_META;
use claudius_theme::{Rgba, color, tailwind};
use claudius_workspaces_ui::form::PendingImage;
use claudius_workspaces_ui::types::shown_in_field;
use claudius_workspaces_ui::view::icon_picker::{IconAction, icon_section_with};
use claudius_workspaces_ui::view::move_sessions::{MoveAnswer, move_sessions_prompt};
use claudius_workspaces_ui::view::{Colors, h, icon_problem, image_of, layer, read_icon};
use claudius_workspaces_ui::{DirectoryPicker, PickerEvent, WorkspacesData};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, ElementId, Entity, EventEmitter,
    FocusHandle, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, Render, ScrollHandle, Stateful, StatefulInteractiveElement as _,
    Styled as _, StyledText, Subscription, TextRun, Window, div, font, point, px,
};
use serde_json::Value;

use claudius_dialog::{FocusLoan, Ids, Look, PageDialog, Spec};

use crate::data::WorkspacePageData;
use crate::page::{
    ActiveWorkspace, Field, MODE_UNSET_DESCRIPTION, MODE_UNSET_LABEL, MoveReply, Out,
    PrefixPreview, WorkspacePage, default_kinds, kind_label, opt_in_kinds,
};

/// What the page asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum PageEvent {
    /// A `<Link href>` (the header's "Chat": `/`).
    Navigate(String),
    /// `refresh()`: a save changed the workspace list, re-read it.
    Refresh,
    /// The workspace was deleted: re-read the list, then `router.push("/")`.
    Deleted,
    /// `persistAcked`: the directory picker's acknowledged TCC categories.
    Acked(Vec<String>),
}

/// What the route shows: the workspace as the list holds it (`None` while
/// the list loads, or once it's gone), its uploaded icon, and the stored
/// TCC acknowledgments for the directory picker.
#[derive(Clone, Default)]
pub struct RouteInfo {
    pub workspace: Option<Value>,
    pub current_image: Option<Picture>,
    pub acked: Vec<String>,
}

/// The page's screen (see the module docs).
pub struct WorkspaceScreen {
    data: Arc<dyn WorkspacePageData>,
    ws: Arc<dyn WorkspacesData>,
    page: WorkspacePage,
    /// Whether the window is at Tailwind's `sm` (640 px) as of this frame.
    sm: bool,
    /// Whether the app shows system notifications on this OS.
    os_notifications: bool,
    theme: ThemeName,
    inputs: HashMap<Field, Entity<InputState>>,
    picker: Option<(Entity<DirectoryPicker>, Subscription)>,
    /// The move prompt's Move button, focused as the prompt opens
    /// (MoveSessionsPrompt.tsx), and the prompt's own focus (GF319).
    move_focus: FocusHandle,
    move_layer: FocusHandle,
    move_loan: Option<FocusLoan>,
    acked: Vec<String>,
    pending_image: Option<Picture>,
    current_image: Option<Picture>,
    scroll: ScrollHandle,
    /// Whether the route showed the page at the last [`Self::sync`].
    on_route: bool,
    /// The open delete `confirm()`.
    dialog: Option<PageDialog>,
    /// Bumped when another workspace's page replaces this one, or when the
    /// route leaves a page with requests out: the requests' replies land on
    /// the page that asked ([`Self::settle`]).
    generation: u64,
    /// The shown page's requests still out.
    out: usize,
    /// The pages the route left with requests out, by generation: each runs
    /// on off screen until its last reply (U21p6b2).
    left: HashMap<u64, Left>,
    _subscriptions: Vec<Subscription>,
}

/// A page the route left while a request was out (U21p6b2). The TS's leave
/// is a client-side unmount (a `<Link>`, page.tsx:388, or Back), and an
/// `onSave` (page.tsx:168) or `onDelete` (:313) awaiting a reply runs on
/// after it: its `setState`s are no-ops, but its next requests (the PATCH
/// after a preview with no sessions or a move, :277; the mark-read calls,
/// :286-293; the icon upload, :298), the store's own refreshes
/// (useWorkspaces.ts:213, :222, :257) and `router.push("/")` (:331, the
/// app router's module-level instance) all still run. It runs only while
/// the app stays on its workspace (U21p6b3, [`WorkspaceScreen::sync`]) and
/// on its document (U21p6b4, [`WorkspaceScreen::document_loaded`]).
struct Left {
    /// The page as it was left: its save run and the form that run sends.
    page: WorkspacePage,
    /// Its requests still out.
    out: usize,
}

impl EventEmitter<PageEvent> for WorkspaceScreen {}

impl WorkspaceScreen {
    /// The screen over `data`, showing nothing until [`Self::sync`].
    pub fn new(data: Arc<dyn WorkspacePageData>, cx: &mut Context<Self>) -> Self {
        WorkspaceScreen {
            ws: data.workspaces(),
            data,
            page: WorkspacePage::new(),
            sm: true,
            os_notifications: cfg!(target_os = "macos"),
            theme: ThemeName::Dark,
            inputs: HashMap::new(),
            picker: None,
            move_focus: cx.focus_handle().tab_stop(true),
            move_layer: cx.focus_handle(),
            move_loan: None,
            acked: Vec::new(),
            pending_image: None,
            current_image: None,
            scroll: ScrollHandle::new(),
            on_route: false,
            dialog: None,
            generation: 0,
            out: 0,
            left: HashMap::new(),
            _subscriptions: Vec::new(),
        }
    }

    /// Another OS's answer (tests).
    #[doc(hidden)]
    pub fn set_os_notifications(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.os_notifications = shown;
        cx.notify();
    }

    /// The model (tests).
    pub fn page(&self) -> &WorkspacePage {
        &self.page
    }

    /// How many pages the route left still have a request out (tests).
    pub fn pages_running_off_screen(&self) -> usize {
        self.left.len()
    }

    /// The open directory picker.
    pub fn picker(&self) -> Option<Entity<DirectoryPicker>> {
        self.picker.as_ref().map(|(p, _)| p.clone())
    }

    /// A field's text, as shown (tests).
    pub fn field_value(&self, field: Field, cx: &App) -> Option<String> {
        self.inputs
            .get(&field)
            .map(|i| i.read(cx).value().to_string())
    }

    /// Scrolls the body to `y` px from its top (the screenshots).
    pub fn scroll_to(&mut self, y: f32) {
        self.scroll.set_offset(point(px(0.), px(-y)));
    }

    /// The route showed (`Some`) or left (`None`) the page, and `selected`
    /// is the app's selected workspace, on the page or off it (the shell's
    /// `select`: the TS's cookie and `activeId`). Another workspace's page
    /// starts over, as leaving does (U21p6b1); a new page (coming back, or
    /// another workspace's) opens its body at the top. A page left with a
    /// request out runs on off screen (U21p6b2) while `selected` is its
    /// workspace (U21p6b3).
    ///
    /// The TS selects another workspace only on its way to a new document:
    /// `select` (useWorkspaces.ts:157-181) sets `activeId`, then loads one,
    /// for the rail's tile (WorkspaceSwitcher.tsx:443), ⌘⇧] / ⌘⇧[ and
    /// ⌘⌥N (:250, :269), the tile menu's "Workspace settings" (:688) and
    /// the status line (StatusLine.tsx:792); a create selects the new
    /// workspace, then hard-navigates to it (useWorkspaces.ts:201-202,
    /// WorkspaceSwitcher.tsx:636-643); the tile menu's delete of the active
    /// workspace reloads `/` (:691-702). None of the old document's code
    /// runs in the new one, so a left `onSave` / `onDelete` stops there:
    /// no PATCH after its move, no mark-read calls or upload, no `/` after
    /// its delete. Native, each of these moves the shell's selection
    /// (`arrive`), with or without a frame of the page in between, so a
    /// left page of another workspace than `selected` is dropped, right
    /// after the leave that made it; its late replies are then a switched
    /// page's (see [`Self::settle`]). A plain leave keeps `selected`.
    pub fn sync(
        &mut self,
        route: Option<RouteInfo>,
        selected: Option<&str>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) {
        if self.theme != theme {
            self.theme = theme;
            if let Some((p, _)) = &self.picker {
                p.update(cx, |p, cx| p.set_theme(theme, cx));
            }
            cx.notify();
        }
        let Some(route) = route else {
            self.on_route = false;
            // Unmounted: the next visit starts over.
            let page = self.start_over(cx);
            self.leave(page);
            self.keep_left_of(selected);
            return;
        };
        self.keep_left_of(selected);
        let active = route
            .workspace
            .as_ref()
            .and_then(ActiveWorkspace::from_json);
        // Another workspace's page starts over (U21p6b1), as `sync(None)`
        // and a new mount would: the TS's switch loads a new document
        // (`select`, useWorkspaces.ts:157-181), so the search, "Saved.",
        // the error, the move prompt, the sample branch, the picker, the
        // delete confirm and a save in flight are all gone, and the form
        // hydrates afresh. The page is the workspace it was filled for
        // (`hydratedFor`), which a frame while the list loads keeps; the
        // same workspace's re-reads (a save's) keep the page. The new
        // document runs none of the old one's code, so the pages the route
        // left stop too (U21p6b2).
        let other = match (&active, self.page.hydrated_for()) {
            (Some(now), Some(was)) => now.id() != was,
            _ => false,
        };
        if other {
            self.generation += 1;
            self.out = 0;
            self.left.clear();
            self.start_over(cx);
        }
        // A new page's body opens at the top (U21p6b): coming back to the
        // route, as the browser mounts a fresh page (its `overflow-y-auto`
        // body, page.tsx:423, is new DOM), or another workspace's page.
        // The handle outlives the page it scrolled.
        if !self.on_route || other {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        self.on_route = true;
        self.acked = route.acked;
        let changed_image = match (&self.current_image, &route.current_image) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a.image(), b.image()),
            (None, None) => false,
            _ => true,
        };
        if changed_image {
            self.current_image = route.current_image;
            cx.notify();
        }
        if self.page.active != active {
            let id = active.as_ref().map(|a| a.id().to_owned());
            let was = self.page.active.as_ref().map(|a| a.id().to_owned());
            self.page.set_active(active);
            if id != was {
                // A new workspace drops the old one's pending image.
                self.pending_image = None;
            }
            cx.notify();
        }
    }

    /// The page as a new mount has it: the model, its fields, the picker
    /// and the images. The delete confirm closes on the next frame (it
    /// follows the model). Returns the model it replaced.
    fn start_over(&mut self, cx: &mut Context<Self>) -> WorkspacePage {
        let was = std::mem::take(&mut self.page);
        if was != WorkspacePage::new() || !self.inputs.is_empty() {
            self.inputs.clear();
            self._subscriptions.clear();
            self.picker = None;
            self.pending_image = None;
            self.current_image = None;
            cx.notify();
        }
        was
    }

    /// Stops the pages the route left on another workspace than the app's
    /// `selected` one (U21p6b3): the TS loaded a new document on its way
    /// there. Their replies are then a switched page's ([`Self::settle`]).
    fn keep_left_of(&mut self, selected: Option<&str>) {
        self.left.retain(|_, l| l.page.hydrated_for() == selected);
    }

    /// The window loaded a new document (U21p6b4), whichever workspace it
    /// keeps: the TS's hard navigations that don't select another one (a
    /// scheduled-run notification's `location.assign`,
    /// notification-jump.ts:73; a community toast's
    /// `location.href = "/community"`, use-community-notifications.ts:559,
    /// :695; the chat's "Open anyway", use-session.ts:5650; the long-context
    /// panel's Restart, LongContextCreditsPanel.tsx:64). None of the old
    /// document's code runs in the new one, so the page on screen and every
    /// page the route left stop at once: their replies are then a switched
    /// page's ([`Self::settle`]: dropped, with the list re-read for a write
    /// that went through). The next [`Self::sync`] is a new mount, as U21p6b1's
    /// switch is. The shell calls this on those arrivals only: a plain leave
    /// keeps a left page running (U21p6b2).
    pub fn document_loaded(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.out = 0;
        self.left.clear();
        self.on_route = false;
        self.start_over(cx);
    }

    /// The route left `page` (U21p6b2). With a request out, it runs on off
    /// screen ([`Left`]) and the next page gets a generation of its own, so
    /// none of its replies land there.
    fn leave(&mut self, page: WorkspacePage) {
        if self.out == 0 {
            return;
        }
        let out = std::mem::take(&mut self.out);
        self.left.insert(self.generation, Left { page, out });
        self.generation += 1;
    }

    /// A reply to a request the page `generation` made lands on that page
    /// only; returns whether that is the shown page.
    ///
    /// - The shown page takes it, and carries out what it asks for.
    /// - A page the route left (U21p6b2) takes it off screen and goes on
    ///   with its next request, its list re-read or its `Deleted` (the TS's
    ///   `router.push("/")` after a delete): nothing it sets is drawn.
    /// - Once another workspace's page has replaced it, the app has
    ///   selected another workspace since the route left it (U21p6b3), or
    ///   the window has loaded a new document (U21p6b4), the reply is
    ///   dropped: that is a new document in the TS (`select`, a hard
    ///   navigation), where none of the old page's code runs. A write that went through
    ///   still has the list re-read, as the new document reads it afresh
    ///   (and as `update`,
    ///   `remove` and `uploadIcon` refresh it themselves,
    ///   useWorkspaces.ts:213, :222, :257).
    fn settle(
        &mut self,
        generation: u64,
        wrote: bool,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut WorkspacePage) -> Vec<Out>,
    ) -> bool {
        if self.generation == generation {
            self.out = self.out.saturating_sub(1);
            self.act(f, cx);
            return true;
        }
        if let Some(left) = self.left.get_mut(&generation) {
            left.out = left.out.saturating_sub(1);
            let outs = f(&mut left.page);
            self.run(generation, outs, cx);
            if self.left.get(&generation).is_some_and(|l| l.out == 0) {
                self.left.remove(&generation);
            }
        } else if wrote {
            cx.emit(PageEvent::Refresh);
        }
        false
    }

    /// Runs `f` on the model and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut WorkspacePage) -> Vec<Out>, cx: &mut Context<Self>) {
        let outs = f(&mut self.page);
        self.run(self.generation, outs, cx);
        cx.notify();
    }

    /// Carries out the page `g`'s [`Out`]s: the shown page's, or one the
    /// route left. Each request is counted out until its reply settles.
    fn run(&mut self, g: u64, outs: Vec<Out>, cx: &mut Context<Self>) {
        for out in outs {
            if !matches!(out, Out::Refresh | Out::Deleted) {
                if g == self.generation {
                    self.out += 1;
                } else if let Some(left) = self.left.get_mut(&g) {
                    left.out += 1;
                }
            }
            match out {
                Out::Preview { id } => {
                    let fut = self.ws.move_preview(&id);
                    cx.spawn(async move |this, cx| {
                        let r = fut.await;
                        this.update(cx, |this, cx| {
                            this.settle(g, false, cx, |p| p.preview_settled(r));
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Move { id, to } => {
                    let fut = self.data.move_sessions(&id, &to);
                    cx.spawn(async move |this, cx| {
                        let r = fut.await;
                        // The move re-points the root on the server.
                        let wrote = matches!(r, MoveReply::Answered { ok: true, .. });
                        this.update(cx, |this, cx| {
                            this.settle(g, wrote, cx, |p| p.move_settled(r));
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Update { id, patch } => {
                    let fut = self.ws.update(&id, patch);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            this.settle(g, ok, cx, |p| p.update_settled(ok));
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::ReadByKind {
                    workspace_id,
                    kinds,
                } => {
                    // One after the other, as the TS awaits each.
                    let data = self.data.clone();
                    cx.spawn(async move |this, cx| {
                        for k in kinds {
                            data.read_by_kind(&workspace_id, &k).await;
                        }
                        this.update(cx, |this, cx| {
                            this.settle(g, false, cx, |p| p.reads_settled());
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::UploadIcon { id, bytes } => {
                    let fut = self.ws.upload_icon(&id, bytes);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            if this.settle(g, ok, cx, |p| p.upload_settled(ok)) && ok {
                                this.pending_image = None;
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Remove { id } => {
                    let fut = self.ws.remove(&id);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            this.settle(g, ok, cx, |p| p.remove_settled(ok));
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Refresh => cx.emit(PageEvent::Refresh),
                Out::Deleted => cx.emit(PageEvent::Deleted),
            }
        }
    }

    /// Types `text` into a field (as the user would).
    pub fn type_into(
        &mut self,
        field: Field,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_inputs(window, cx);
        if let Some(i) = self.inputs.get(&field) {
            let t = text.to_owned();
            i.update(cx, |s, cx| s.set_value(t, window, cx));
        }
        self.page.set_field(field, text);
        self.sync_inputs(window, cx);
        cx.notify();
    }

    /// Save (a plain click: asks before orphaning sessions).
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.page.save_disabled() {
            return;
        }
        self.act(|p| p.save(None), cx);
    }

    /// The move-sessions prompt's answers.
    pub fn move_answer(&mut self, answer: MoveAnswer, cx: &mut Context<Self>) {
        match answer {
            MoveAnswer::Cancel => {
                self.page.move_cancel();
                cx.notify();
            }
            MoveAnswer::Keep => self.act(WorkspacePage::move_keep, cx),
            MoveAnswer::Move => self.act(WorkspacePage::move_confirm, cx),
        }
    }

    /// Delete workspace: the `confirm()`.
    pub fn delete(&mut self, cx: &mut Context<Self>) {
        self.page.delete();
        cx.notify();
    }

    pub fn delete_answered(&mut self, yes: bool, cx: &mut Context<Self>) {
        self.act(|p| p.delete_answered(yes), cx);
    }

    /// A "Trigger on" checkbox.
    pub fn toggle_kind(&mut self, kind: &str, cx: &mut Context<Self>) {
        let on = !self.page.kind_checked(kind);
        self.page.toggle_kind(kind, on);
        cx.notify();
    }

    /// An image picked (the file dialog's, or a test's).
    pub fn pick_image(&mut self, bytes: Vec<u8>, name: &str, cx: &mut Context<Self>) {
        if let Some(why) = icon_problem(&bytes) {
            return self.refuse_image(why.into(), cx);
        }
        self.page.error = None;
        self.pending_image = image_of(&bytes, cx);
        self.page.pick_image(PendingImage {
            bytes,
            name: name.to_owned(),
        });
        cx.notify();
    }

    /// Browse…: the directory picker at the root as typed.
    pub fn open_picker(&mut self, cx: &mut Context<Self>) {
        self.page.show_picker = true;
        let initial = Some(self.page.root_path.clone()).filter(|r| !r.is_empty());
        let (ws, acked, theme) = (self.ws.clone(), self.acked.clone(), self.theme);
        let picker = cx.new(|cx| DirectoryPicker::new(ws, initial, acked, theme, cx));
        let sub = cx.subscribe(
            &picker,
            |this: &mut Self, _, ev: &PickerEvent, cx| match ev {
                PickerEvent::Pick(p) => {
                    this.picker = None;
                    this.page.pick_root(p);
                    cx.notify();
                }
                PickerEvent::Cancel => {
                    this.picker = None;
                    this.page.show_picker = false;
                    cx.notify();
                }
                PickerEvent::Acked(v) => {
                    this.acked = v.clone();
                    cx.emit(PageEvent::Acked(v.clone()));
                }
            },
        );
        self.picker = Some((picker, sub));
        cx.notify();
    }

    /// The search box's ✕.
    pub fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.page.query.clear();
        cx.notify();
    }

    /// "Choose image…": the platform's open dialog, the file read off the
    /// UI thread.
    fn choose_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The dialog doesn't block the window: a page that replaced this one
        // doesn't take the picture (GF202).
        let asked = self.picks_for();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let (name, read) = cx.background_spawn(async move { read_icon(&path) }).await;
            this.update(cx, |this, cx| {
                if this.picks_for() != asked {
                    return;
                }
                match read {
                    Ok(bytes) => this.pick_image(bytes, &name, cx),
                    Err(why) => this.refuse_image(why, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// The old icon stays (GF320).
    fn refuse_image(&mut self, why: String, cx: &mut Context<Self>) {
        self.page.error = Some(why);
        cx.notify();
    }

    /// The page a picture is chosen for: its workspace and its generation.
    fn picks_for(&self) -> (u64, Option<String>) {
        let id = self.page.hydrated_for().map(str::to_owned);
        (self.generation, id)
    }

    fn on_icon(&mut self, action: IconAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            IconAction::Kind(k) => self.page.icon.kind = k,
            IconAction::Color(col) => self.page.icon.color = col,
            IconAction::ChooseImage => return self.choose_image(window, cx),
            IconAction::RemoveImage => {
                self.page.remove_pending();
                self.pending_image = None;
            }
        }
        cx.notify();
    }

    /// The text fields, made on the first frame (they need the window).
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.inputs.is_empty() {
            return;
        }
        for field in Field::ALL {
            let value = shown_in_field(self.page.field(field));
            let i = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(field.placeholder())
                    .default_value(value)
            });
            let sub = cx.subscribe(&i, move |this: &mut Self, i, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let t = i.read(cx).value().to_string();
                    if shown_in_field(this.page.field(field)) != t {
                        this.page.set_field(field, &t);
                        cx.notify();
                    }
                }
            });
            self._subscriptions.push(sub);
            self.inputs.insert(field, i);
        }
    }

    /// The fields show the model's text (a hydrate, a pick, the letter cut
    /// to two units, a cleared search): controlled inputs.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        for field in Field::ALL {
            let Some(i) = self.inputs.get(&field) else {
                continue;
            };
            let want = shown_in_field(self.page.field(field));
            if i.read(cx).value().as_ref() != want {
                i.update(cx, |s, cx| s.set_value(want, window, cx));
            }
        }
    }
}

// ---- styling helpers --------------------------------------------------------

fn a(c: Rgba, pct: f64) -> Hsla {
    h(color::with_opacity(c, pct))
}

fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

fn tag(d: Div, selector: impl Into<String>) -> Div {
    let s: String = selector.into();
    d.debug_selector(move || s.clone())
}

fn tooltip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(text).build(window, cx)
}

/// Text with `<code className="font-mono">` runs: `(text, mono)`.
fn runs(parts: &[(&str, bool)], color: Hsla) -> StyledText {
    let text: String = parts.iter().map(|p| p.0).collect();
    let runs = parts
        .iter()
        .filter(|p| !p.0.is_empty())
        .map(|&(t, mono)| TextRun {
            len: t.len(),
            font: font(if mono { fonts::MONO } else { fonts::SANS }),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        })
        .collect();
    StyledText::new(text).with_runs(runs)
}

/// A muted hint with code runs.
fn code_hint(parts: &[(&str, bool)], c: &Colors) -> Div {
    div()
        .text_size(px(10.))
        .line_height(px(14.))
        .child(runs(parts, h(c.muted)))
}

/// A field's label: `mb-1 text-[11px] font-medium`.
fn field_label(text: &str) -> Div {
    div()
        .mb(px(4.))
        .text_size(px(11.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .child(text.to_owned())
}

/// The muted hint under a field: `text-[10px] text-[var(--muted)]`.
fn hint(text: impl Into<String>, c: &Colors) -> Div {
    div()
        .text_size(px(10.))
        .line_height(px(14.))
        .text_color(h(c.muted))
        .child(text.into())
}

/// A native checkbox (`mt-0.5`), the accent when checked.
fn checkbox(checked: bool, c: &Colors) -> Div {
    div()
        .mt(px(2.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(13.))
        .rounded(px(3.))
        .border_1()
        .border_color(if checked { h(c.accent) } else { h(c.border) })
        .bg(h(c.panel_2))
        .when(checked, |d| {
            d.bg(h(c.accent))
                .child(icon("Check", 10., h(step("white"))))
        })
}

/// The hints under the two enable checkboxes (page.tsx:725-728, :815-818):
/// drawn, and the end of the checkbox's name.
const PREFIX_ENABLED_HINT: &str = "When the current branch matches the pattern, the empty commit textarea starts with the rendered prefix and the cursor is placed at the end.";
const NOTIFY_ENABLED_HINT: &str = "Requires browser permission. The inbox writes rows even when this is off \u{2014} turning it off only suppresses OS notifications.";
/// The same line where the app can't show notifications (GF11).
const NOTIFY_UNSUPPORTED_HINT: &str = "This app can't show system notifications on Windows and Linux yet. They still arrive in the inbox.";
/// The "Show previews in notifications" row's note (page.tsx:837-841, CC
/// 2.1.353).
pub const NOTIFY_PREVIEWS_HINT: &str = "\u{201c}Long task finished\u{201d} notifications show the session name and the start of Claude's reply. Turn off to show only the session name \u{2014} in OS notifications and the inbox.";

/// A section: its `h2`, its blurb, then the card (page.tsx:434-444).
fn section(id: &str, title: &str, blurb: impl IntoElement, c: &Colors) -> (Div, Div) {
    let head = div()
        .mb(px(12.))
        .child(
            div()
                .text_size(px(16.))
                .line_height(px(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.to_owned()),
        )
        .child(
            div()
                .mt(px(4.))
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(h(c.muted))
                .child(blurb),
        );
    let card = div()
        .rounded(px(8.))
        .border_1()
        .border_color(h(c.border))
        .bg(a(c.panel, 40.))
        .p(px(16.));
    (
        tag(div(), format!("ws-page-section-{id}")).child(head),
        card,
    )
}

/// `ModeRadio` / `ClickRadio` (page.tsx:1007, 1043): a `<button
/// role="radio" aria-checked>` (:1022-1025, :1058-1061), named by its whole
/// text (`name`: the label, then the description).
fn radio(
    id: String,
    label: AnyElement,
    description: &str,
    name: String,
    active: bool,
    c: &Colors,
    on_select: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> A11yExtra<Stateful<Div>> {
    let panel_2 = h(c.panel_2);
    // The checked radio's dot, findable as `<id>-checked`.
    let checked = format!("{id}-checked");
    hit(id)
        .rounded(px(6.))
        .border_1()
        .px(px(12.))
        .py(px(8.))
        .cursor_pointer()
        .when(active, |d| d.border_color(h(c.accent)).bg(a(c.accent, 5.)))
        .when(!active, |d| {
            d.border_color(h(c.border))
                .bg(a(c.panel_2, 40.))
                .hover(move |d| d.bg(panel_2))
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(FontWeight::MEDIUM)
                .child(label)
                .when(active, |d| {
                    d.child(
                        tag(div(), checked)
                            .flex_none()
                            .size(px(6.))
                            .rounded_full()
                            .bg(h(c.accent)),
                    )
                }),
        )
        .child(
            div()
                .mt(px(2.))
                .text_size(px(10.))
                .line_height(px(14.))
                .text_color(h(c.muted))
                .test_text(description.to_owned())
                .child(description.to_owned()),
        )
        .pressable(Role::RadioButton, name, c.accent)
        .toggle(active)
        .on_click(on_select)
        .a11y()
}

/// A plain text field's frame (`rounded-md border bg-[var(--panel-2)]
/// px-2 py-1.5`) around its bare line in `look` (U21p13n), the field named
/// `name` (its `<label>`'s title).
fn input_box(
    selector: String,
    input: Option<&Entity<InputState>>,
    name: Option<&'static str>,
    look: TextBox,
    c: &Colors,
) -> Div {
    tag(div(), selector)
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .px(px(8.))
        .py(px(6.))
        .when(look.mono, |d| d.font_family(fonts::MONO))
        .children(
            input.map(|i| look.bare(Input::new(i).when_some(name, |i, name| i.aria_label(name)))),
        )
}

/// A field's accessible name: its `<label>`'s title (page.tsx:446, :456,
/// :644, :733, :753, :767), the search's `aria-label` (:405). The letter
/// field has no label (:513-517).
fn field_name(field: Field) -> Option<&'static str> {
    match field {
        Field::Search => Some("Search settings"),
        Field::Name => Some("Name"),
        Field::Root => Some("Root folder (absolute path)"),
        Field::Model => Some("Model"),
        Field::Pattern => Some("Branch pattern"),
        Field::Template => Some("Template"),
        Field::Sample => Some("Test against a branch"),
        Field::Letter => None,
    }
}

// ---- the page -----------------------------------------------------------------

impl WorkspaceScreen {
    fn input(&self, field: Field) -> Option<&Entity<InputState>> {
        self.inputs.get(&field)
    }

    /// A field in its frame. Tab's focus scrolls the frame into the body
    /// (U22k2d1).
    fn field_box(&self, field: Field, mono: bool, c: &Colors) -> scroll::FocusField {
        // `px-2 py-1.5 font-mono text-xs` (page.tsx:463), the name's `px-2
        // py-1.5 text-sm` (:451).
        let look = if mono {
            TextBox::XS.mono()
        } else {
            TextBox::SM
        };
        // The root keeps its `data-testid` (page.tsx:459).
        let selector = match field {
            Field::Root => "workspace-root-input".to_owned(),
            _ => format!("ws-page-{}", field.slug()),
        };
        scroll::field(input_box(
            selector,
            self.input(field),
            field_name(field),
            look,
            c,
        ))
    }

    /// The header (page.tsx:387).
    fn header(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let (muted, fg) = (h(c.muted), h(c.foreground));
        let chat = hit("ws-page-chat")
            .flex()
            .items_center()
            .gap(px(4.))
            .text_color(muted)
            .cursor_pointer()
            .hover(move |d| d.text_color(fg))
            .child(icon("ArrowLeft", 14., muted))
            .child("Chat")
            // page.tsx:388-390: `<Link href="/">`, named by its text.
            .pressable(Role::Link, "Chat", c.accent)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PageEvent::Navigate("/".into()))))
            .a11y();
        let active = self.page.active.as_ref();
        let search = active.map(|_| {
            let clear = (!self.page.query.is_empty()).then(|| {
                hit("ws-page-search-clear")
                    .absolute()
                    .right(px(6.))
                    .top(px(3.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(20.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .text_color(muted)
                    .hover(move |d| d.text_color(fg))
                    .child(icon("X", 12., muted))
                    .tooltip(tooltip("Clear search"))
                    // page.tsx:409-412: `aria-label="Clear search"`.
                    .pressable(Role::Button, "Clear search", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.clear_search(cx)))
                    .a11y()
            });
            div().flex_1().px(px(12.)).child(
                div()
                    .relative()
                    .mx_auto()
                    .max_w(px(448.))
                    .child(
                        // `py-1 text-xs` and its border: 26 px, as
                        // the other pages' search boxes. The icon is
                        // `left-2.5` (10 px from the box's edge) and the
                        // text `pl-8` (33 px, U21p13n).
                        tag(div(), "ws-page-search")
                            .flex()
                            .items_center()
                            .w_full()
                            .h(px(26.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(h(c.border))
                            .bg(h(c.panel_2))
                            .pl(px(9.))
                            .pr(px(28.))
                            .gap(px(9.))
                            .child(icon("Search", 14., muted))
                            .child(div().flex_1().min_w_0().children(
                                self.input(Field::Search).map(|i| {
                                    TextBox::XS.bare(
                                        // page.tsx:405.
                                        Input::new(i)
                                            .when_some(field_name(Field::Search), |i, name| {
                                                i.aria_label(name)
                                            }),
                                    )
                                }),
                            )),
                    )
                    .children(clear),
            )
        });
        div()
            .flex()
            .flex_none()
            .h(px(36.))
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .px(px(16.))
            .text_size(px(12.))
            .child(chat)
            .child(div().opacity(0.5).child("\u{b7}"))
            .child(icon("Briefcase", 14., muted))
            .child(div().font_weight(FontWeight::MEDIUM).child("Workspace"))
            .children(active.map(|a| {
                tag(div(), "ws-page-name")
                    .ml(px(8.))
                    .flex_none()
                    .max_w(px(240.))
                    .truncate()
                    .font_family(fonts::MONO)
                    .text_color(muted)
                    .child(a.info.name.clone())
            }))
            .children(search)
    }

    /// Identity (page.tsx:434).
    fn identity(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let (section, card) = section(
            "identity",
            "Identity",
            "Name, root folder, and icon. Renaming or moving the root only affects this Claudius workspace \u{2014} files on disk are untouched. When the root changes you\u{2019}ll be asked whether to bring this workspace\u{2019}s sessions along.",
            c,
        );
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let browse = hit("ws-page-browse")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(panel)
            .px(px(8.))
            .py(px(6.))
            .text_size(px(12.))
            .cursor_pointer()
            .hover(move |d| d.bg(panel_2))
            .child(icon("FolderOpen", 12., h(c.foreground)))
            .child("Browse\u{2026}")
            .tooltip(tooltip("Browse for folder"))
            // page.tsx:465-471: named by its text, the `title` describes it.
            .pressable(Role::Button, "Browse\u{2026}", c.accent)
            .aria_description("Browse for folder")
            .on_click(cx.listener(|this, _, _, cx| this.open_picker(cx)))
            .a11y();
        let this = cx.entity().downgrade();
        let on_icon: claudius_workspaces_ui::view::icon_picker::OnIcon =
            Rc::new(move |action, window, cx| {
                this.update(cx, |this, cx| this.on_icon(action, window, cx))
                    .ok();
            });
        let current = self
            .page
            .icon
            .has_current_image
            .then(|| self.current_image.clone())
            .flatten();
        let icon_part = icon_section_with(
            &self.page.icon,
            self.input(Field::Letter),
            self.pending_image.clone(),
            current,
            c,
            on_icon,
            field_label("Icon"),
            "PNG / JPEG / WebP, \u{2264}\u{a0}2\u{a0}MB",
        );
        let red = step("red-500");
        let delete = hit("ws-page-delete")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(a(red, 30.))
            .bg(a(red, 10.))
            .px(px(12.))
            .py(px(6.))
            .text_size(px(12.))
            .text_color(h(step("red-300")))
            .cursor_pointer()
            .hover(move |d| d.bg(a(red, 20.)))
            .child(icon("Trash2", 12., h(step("red-300"))))
            .child("Delete workspace")
            // page.tsx:619-625.
            .pressable(Role::Button, "Delete workspace", c.accent)
            .on_click(cx.listener(|this, _, _, cx| this.delete(cx)))
            .a11y();
        section.child(
            card.child(
                div()
                    .child(field_label("Name"))
                    .child(self.field_box(Field::Name, false, c)),
            )
            .child(
                div()
                    .mt(px(12.))
                    .child(field_label("Root folder (absolute path)"))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().flex_1().min_w_0().child(self.field_box(Field::Root, true, c)))
                            .child(browse),
                    ),
            )
            .child(div().mt(px(12.)).child(icon_part))
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .border_t_1()
                    .border_color(h(c.border))
                    .pt(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(10.))
                            .line_height(px(14.))
                            .text_color(h(c.muted))
                            .child("Deleting only removes the workspace registration. Sessions and files on disk stay put."),
                    )
                    .child(delete),
            ),
        )
    }

    /// Defaults for new chats (page.tsx:633).
    fn defaults(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let (section, card) = section(
            "defaults",
            "Defaults for new chats",
            "These apply to new sessions started in this workspace. Existing sessions are unaffected. An explicit per-session override (model switcher, mode dropdown) still wins.",
            c,
        );
        let examples = code_hint(
            &[
                ("Examples: ", false),
                ("claude-opus-4-7", true),
                (", ", false),
                ("claude-sonnet-4-6", true),
                (", ", false),
                ("claude-haiku-4-5-20251001", true),
            ],
            c,
        )
        .mt(px(4.));
        let mut modes = div()
            .grid()
            .grid_cols(if self.sm { 2 } else { 1 })
            .gap(px(6.))
            .child(radio(
                "ws-page-mode-unset".into(),
                div()
                    .test_text(MODE_UNSET_LABEL)
                    .child(MODE_UNSET_LABEL)
                    .into_any_element(),
                MODE_UNSET_DESCRIPTION,
                format!("{MODE_UNSET_LABEL} {MODE_UNSET_DESCRIPTION}"),
                self.page.mode.is_empty(),
                c,
                cx.listener(|this, _, _, cx| {
                    this.page.mode.clear();
                    cx.notify();
                }),
            ));
        for m in MODE_META.iter() {
            let tone = match m.tone.step() {
                Some(s) => h(step(s)),
                None => h(c.muted),
            };
            let label = div()
                .flex()
                .items_center()
                .gap(px(6.))
                .test_text(m.label)
                .child(icon(m.icon, 14., tone))
                .child(m.label)
                .into_any_element();
            let mode = m.mode;
            modes = modes.child(radio(
                format!("ws-page-mode-{mode}"),
                label,
                m.description,
                format!("{} {}", m.label, m.description),
                self.page.mode == mode,
                c,
                cx.listener(move |this, _, _, cx| {
                    this.page.mode = mode.to_owned();
                    cx.notify();
                }),
            ));
        }
        section
            .child(
                card.child(
                    div()
                        .child(field_label("Model"))
                        .child(self.field_box(Field::Model, true, c))
                        .child(examples),
                )
                .child(
                    div()
                        .mt(px(16.))
                        .child(field_label("Permission mode").mb(px(8.)))
                        .child(modes),
                ),
            )
            .child(
                hint(
                    "New chats can also read and write this workspace's additional directories. Its MCP servers and auto-memory settings are kept in the workspace JSON but aren't applied to new chats.",
                    c,
                )
                .mt(px(8.)),
            )
    }

    /// Commit message prefix (page.tsx:705).
    fn commit(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let blurb = runs(
            &[
                (
                    "Pre-fill the commit textarea on the Git page with a prefix derived from the current branch name. Use ",
                    false,
                ),
                ("{name}", true),
                (" placeholders in both the pattern and the template.", false),
            ],
            h(c.muted),
        );
        let (section, card) = section("commit", "Commit message prefix", blurb, c);
        let enabled = hit("ws-page-prefix-enabled")
            .flex()
            .items_start()
            .gap(px(8.))
            .cursor_pointer()
            .child(checkbox(self.page.prefix_enabled, c))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Enable for this workspace"),
                    )
                    .child(hint(PREFIX_ENABLED_HINT, c)),
            )
            // page.tsx:716-730: a checkbox in a `<label>`, named by the
            // label's whole text.
            .pressable(
                Role::CheckBox,
                format!("Enable for this workspace {PREFIX_ENABLED_HINT}"),
                c.accent,
            )
            .toggle(self.page.prefix_enabled)
            .on_click(cx.listener(|this, _, _, cx| {
                this.page.prefix_enabled = !this.page.prefix_enabled;
                cx.notify();
            }))
            .a11y();
        let preview = match self.page.prefix_preview() {
            PrefixPreview::Prefix(p) => div().child(p),
            PrefixPreview::NoMatch => div().text_color(h(c.muted)).child(PrefixPreview::NO_MATCH),
            PrefixPreview::Empty => div().text_color(h(c.muted)).child(PrefixPreview::EMPTY),
        };
        section.child(
            card.child(enabled)
                .child(
                    div()
                        .mt(px(16.))
                        .child(field_label("Branch pattern"))
                        .child(self.field_box(Field::Pattern, true, c))
                        .child(
                            code_hint(
                                &[
                                    ("Each ", false),
                                    ("{name}", true),
                                    (" matches one segment; everything else (slashes, dashes) is literal. The last placeholder absorbs the rest of the branch and is optional \u{2014} branches without a trailing description (e.g. ", false),
                                    ("feat/4729", true),
                                    (") still match and render the last placeholder as empty.", false),
                                ],
                                c,
                            )
                            .mt(px(4.)),
                        )
                        .children(self.page.pattern_error().map(|e| {
                            tag(div(), "ws-page-pattern-error")
                                .mt(px(4.))
                                .text_size(px(10.))
                                .text_color(h(step("red-300")))
                                .child(e)
                        })),
                )
                .child(
                    div()
                        .mt(px(12.))
                        .child(field_label("Template"))
                        .child(self.field_box(Field::Template, true, c))
                        .child(
                            code_hint(
                                &[
                                    ("Reference the same placeholders. Trailing whitespace is preserved so you can end with ", false),
                                    ("\" - \"", true),
                                    (".", false),
                                ],
                                c,
                            )
                            .mt(px(4.)),
                        ),
                )
                .child(
                    div()
                        .mt(px(12.))
                        .child(field_label("Test against a branch"))
                        .child(self.field_box(Field::Sample, true, c))
                        .child(hint("Resulting prefix:", c).mt(px(8.)))
                        .child(
                            tag(div(), "ws-page-prefix-preview")
                                .mt(px(4.))
                                .min_h(px(30.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(h(c.border))
                                .bg(h(c.background))
                                .px(px(8.))
                                .py(px(6.))
                                .font_family(fonts::MONO)
                                .text_size(px(12.))
                                .child(preview),
                        ),
                ),
        )
    }

    fn kind_toggle(
        &self,
        kind: &'static str,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> A11yExtra<Stateful<Div>> {
        let checked = self.page.kind_checked(kind);
        let panel_2 = h(c.panel_2);
        hit(format!("ws-page-kind-{kind}"))
            .flex()
            .items_start()
            .gap(px(8.))
            .rounded(px(6.))
            .border_1()
            .px(px(12.))
            .py(px(8.))
            .cursor_pointer()
            .when(checked, |d| d.border_color(h(c.accent)).bg(a(c.accent, 5.)))
            .when(!checked, |d| {
                d.border_color(h(c.border))
                    .bg(a(c.panel_2, 40.))
                    .hover(move |d| d.bg(panel_2))
            })
            .child(checkbox(checked, c))
            .child(div().text_size(px(12.)).child(kind_label(kind)))
            // page.tsx:987-1003: a checkbox in a `<label>`.
            .pressable(Role::CheckBox, kind_label(kind), c.accent)
            .toggle(checked)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_kind(kind, cx)))
            .a11y()
    }

    /// Notifications (page.tsx:793).
    fn notifications(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let (section, card) = section(
            "notify",
            "Notifications",
            "Browser notifications and the in-app inbox surface attention-worthy events from sessions and scheduled jobs in this workspace. Per-session block / snooze is in the session header.",
            c,
        );
        let enabled_hint = if self.os_notifications {
            NOTIFY_ENABLED_HINT
        } else {
            NOTIFY_UNSUPPORTED_HINT
        };
        let enabled = hit("ws-page-notify-enabled")
            .flex()
            .items_start()
            .gap(px(8.))
            .cursor_pointer()
            .child(checkbox(self.page.notify_enabled, c))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Enable notifications for this workspace"),
                    )
                    .child(hint(enabled_hint, c)),
            )
            // page.tsx:804-820: a checkbox in a `<label>`, named by the
            // label's whole text.
            .pressable(
                Role::CheckBox,
                format!("Enable notifications for this workspace {enabled_hint}"),
                c.accent,
            )
            .toggle(self.page.notify_enabled)
            .on_click(cx.listener(|this, _, _, cx| {
                this.page.notify_enabled = !this.page.notify_enabled;
                cx.notify();
            }))
            .a11y();
        // page.tsx:827-844 (CC 2.1.353): "Show previews in notifications",
        // `mt-3`, a checkbox in a `<label>`.
        let previews = hit("notify-show-previews")
            .mt(px(12.))
            .flex()
            .items_start()
            .gap(px(8.))
            .cursor_pointer()
            .child(checkbox(self.page.notify_show_previews, c))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Show previews in notifications"),
                    )
                    .child(hint(NOTIFY_PREVIEWS_HINT, c)),
            )
            .pressable(
                Role::CheckBox,
                format!("Show previews in notifications {NOTIFY_PREVIEWS_HINT}"),
                c.accent,
            )
            .toggle(self.page.notify_show_previews)
            .on_click(cx.listener(|this, _, _, cx| {
                this.page.notify_show_previews = !this.page.notify_show_previews;
                cx.notify();
            }))
            .a11y();
        let click = |value: &'static str, label: &str, desc: &str, cx: &mut Context<Self>| {
            radio(
                format!("ws-page-click-{value}"),
                div().child(label.to_owned()).into_any_element(),
                desc,
                format!("{label} {desc}"),
                self.page.notify_on_click == value,
                c,
                cx.listener(move |this, _, _, cx| {
                    this.page.notify_on_click = value.to_owned();
                    cx.notify();
                }),
            )
        };
        let clicks = div()
            .grid()
            .grid_cols(if self.sm { 2 } else { 1 })
            .gap(px(6.))
            .child(click(
                "jump",
                "Jump to session",
                "Focus the tab and navigate to the originating session or run.",
                cx,
            ))
            .child(click(
                "dismiss",
                "Just notify",
                "Click only dismisses; you'll navigate manually from the inbox.",
                cx,
            ));
        let mut kinds = div()
            .grid()
            .grid_cols(if self.sm { 2 } else { 1 })
            .gap(px(6.));
        for k in default_kinds() {
            kinds = kinds.child(self.kind_toggle(k, c, cx));
        }
        let opt_in = (!opt_in_kinds().is_empty()).then(|| {
            let mut grid = div().grid().grid_cols(if self.sm { 2 } else { 1 }).gap(px(6.));
            for k in opt_in_kinds() {
                grid = grid.child(self.kind_toggle(k, c, cx));
            }
            div()
                .mt(px(16.))
                .border_t_1()
                .border_color(h(c.border))
                .pt(px(12.))
                .child(
                    div()
                        .mb(px(4.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(h(c.muted))
                        .child("Optional \u{2014} off by default"),
                )
                .child(
                    div()
                        .mb(px(8.))
                        .text_size(px(10.))
                        .text_color(a(c.muted, 80.))
                        .child("Most users don't want these. They're noisy and the underlying state is already visible in the chat."),
                )
                .child(grid)
        });
        section.child(
            card.child(enabled)
                .child(previews)
                .child(
                    div()
                        .mt(px(16.))
                        .child(field_label("When a notification is clicked").mb(px(8.)))
                        .child(clicks),
                )
                .child(
                    div()
                        .mt(px(16.))
                        .child(field_label("Trigger on").mb(px(8.)))
                        .child(kinds)
                        .children(opt_in),
                ),
        )
    }

    /// The footer (page.tsx:898).
    fn footer(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let disabled = self.page.save_disabled();
        let save = hit("workspace-save")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .bg(h(c.accent))
            .px(px(12.))
            .py(px(6.))
            .text_size(px(12.))
            .text_color(h(step("white")))
            .when(disabled, |d| d.opacity(0.4))
            .when(!disabled, |d| d.cursor_pointer().hover(|d| d.opacity(0.9)))
            .child(icon("Save", 12., h(step("white"))))
            .child(self.page.save_label())
            // page.tsx:905-912: `disabled={!dirty || saving}` (no tab stop).
            // The ring is the foreground's: the accent's would not show on
            // the accent button.
            .clickable_or_disabled(
                disabled,
                Role::Button,
                self.page.save_label(),
                c.foreground,
                cx.listener(|this, _, _, cx| this.save(cx)),
            );
        div()
            .flex_none()
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.background, 95.))
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(px(672.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(24.))
                    .py(px(12.))
                    .when(self.page.shows_saved(), |d| {
                        d.child(
                            tag(div(), "ws-page-saved")
                                .text_size(px(11.))
                                .text_color(h(step("emerald-400")))
                                .child("Saved."),
                        )
                    })
                    .children(self.page.error.as_ref().map(|e| {
                        tag(div(), "ws-page-error")
                            .min_w_0()
                            .text_size(px(11.))
                            .text_color(h(step("red-300")))
                            .child(e.clone())
                    }))
                    .child(save),
            )
    }

    /// The delete `confirm()` (`claudius-dialog`).
    fn confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        Some(d.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
            this.delete_answered(answer.ok(), cx)
        }))
    }
}

impl Render for WorkspaceScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sm = density::is_sm(window.viewport_size().width);
        self.sync_inputs(window, cx);
        let dialog = self.page.confirm_delete.then(|| {
            Spec::confirm(
                self.page.delete_confirm_text(),
                Ids::page("ws-page", "confirm"),
            )
            .look(Look {
                priority: Some(3),
                form_buttons: true,
                ..Look::default()
            })
        });
        claudius_dialog::sync(&mut self.dialog, dialog, window, cx);
        let c = Colors::of(self.theme);
        let root = tag(div(), "workspace-page")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(h(c.background))
            .text_color(h(c.foreground))
            .font_family(fonts::SANS)
            .child(self.header(&c, cx));
        // `flex-1 overflow-y-auto` (page.tsx:423): a control or field Tab
        // focuses is scrolled into view, as a browser does (U22k2d1).
        let body = div()
            .id("ws-page-scroll")
            .debug_selector(|| "ws-page-scroll".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scroll_focus_into_view(&self.scroll);
        if self.page.active.is_none() {
            return root.child(
                body.child(
                    tag(div(), "ws-page-empty")
                        .mx_auto()
                        .max_w(px(672.))
                        .px(px(24.))
                        .py(px(48.))
                        .text_center()
                        .text_size(px(14.))
                        .text_color(h(c.muted))
                        .child("No active workspace."),
                ),
            );
        }
        let v = self.page.visible();
        let column = div()
            .mx_auto()
            .w_full()
            .max_w(px(672.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .px(px(24.))
            .py(px(24.))
            .when(v.identity, |d| d.child(self.identity(&c, cx)))
            .when(v.defaults, |d| d.child(self.defaults(&c, cx)))
            .when(v.commit, |d| d.child(self.commit(&c, cx)))
            .when(v.notify, |d| d.child(self.notifications(&c, cx)))
            .when(v.no_matches, |d| {
                d.child(
                    tag(div(), "ws-page-no-matches")
                        .py(px(40.))
                        .text_center()
                        .text_size(px(14.))
                        .text_color(h(c.muted))
                        .child(self.page.no_matches_text()),
                )
            });
        let this = cx.entity().downgrade();
        match (self.page.move_prompt.is_some(), self.move_loan.take()) {
            (true, None) => {
                self.move_loan = Some(FocusLoan::note(&self.move_layer, window, cx));
                window.focus(&self.move_focus, cx);
            }
            (true, open) => self.move_loan = open,
            (false, loan) => {
                if let Some(loan) = loan {
                    loan.give_back(window, cx);
                }
            }
        }
        let confirm = self.move_focus.clone();
        let prompt = self.page.move_prompt.clone().map(|p| {
            let on: claudius_workspaces_ui::view::move_sessions::OnMove =
                Rc::new(move |answer, _, cx| {
                    this.update(cx, |this, cx| this.move_answer(answer, cx))
                        .ok();
                });
            layer(move_sessions_prompt(&p, &c, on, Some(&confirm), window, cx))
                .track_focus(&self.move_layer)
        });
        let picker = self.picker.as_ref().map(|(p, _)| layer(p.clone()));
        let confirm = self.confirm(cx);
        root.child(body.child(column))
            .child(self.footer(&c, cx))
            .children(prompt)
            .children(picker)
            .children(confirm)
    }
}
