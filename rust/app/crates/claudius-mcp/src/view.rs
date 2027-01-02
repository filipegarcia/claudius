//! [`McpScreen`]: the MCP page on screen over an [`McpData`]. The host
//! keeps one and tells it the workspace and its root whenever the route
//! shows the page ([`McpScreen::sync`]: `None` unmounts it, as leaving the
//! route does, so coming back reads everything again; another workspace
//! mounts a new page, even over the same root; the same workspace over a
//! new root keeps its page and runs its `[cwd]` effects again, U21p6i4);
//! the page's rules are [`McpPage`]'s, and this carries out its [`Out`]s
//! and draws its state.
//!
//! Where GPUI draws differently from the browser:
//! - the form's two `<select>`s are `claudius-select`'s (U37a): the list
//!   drops down in the window, with Chromium's keys on macOS (Enter on the
//!   closed select submits the form);
//! - `confirm()` is `claudius-dialog`'s dialog over the page (the
//!   browser's keys: Escape cancels, Enter confirms, Tab cycles).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use claudius_gpui_theme::clamp::collapse_white_space;
use claudius_gpui_theme::density::{self, stack_below_sm};
use claudius_gpui_theme::part::Part;
use claudius_gpui_theme::resize::{self, Heights, ResizeY};
use claudius_gpui_theme::selectable::{SelectableTabText, selectable};
use claudius_gpui_theme::text_box::{self, TextBox};
use claudius_gpui_theme::tracking::{TRACKING_WIDE, Tracked, tracked};
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, DragMoveEvent, ElementId, Entity, EventEmitter,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Render, SharedString, Stateful, StatefulInteractiveElement as _, Styled,
    Subscription, Window, div, px,
};

use claudius_a11y::{
    A11yExt as _, FocusScroll as _, Live, Message, Messages as _, Pressable as _, Role, scroll,
    tab_leaves,
};
use claudius_dialog::{Ids, PageDialog, Spec};
use claudius_select::{self as select, Answer, PageSelect};

use crate::data::McpData;
use crate::form::{Texts, Transport};
use crate::page::{McpPage, Out, SignIn, SignInStep};
use crate::types::{self, Row, Scope, Tone};

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum McpEvent {
    /// `<Link href>` (the header's "Chat").
    Navigate(String),
    /// `<a href target="_blank">` (a claude.ai connector's "Remove on
    /// claude.ai").
    External(String),
    /// A sign-in's page, for the system's browser whatever the link setting:
    /// the user's own sign-ins are there.
    SignIn(String),
}

/// The form's `<select>`s (page.tsx:460, :471).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormSelect {
    Scope,
    Transport,
}

impl FormSelect {
    /// The trigger's selector; its options are `<it>-<value>`
    /// (`mcp-form-scope-user`, the chips' ids from before).
    /// The `Field` label that names the `<select>` (page.tsx:459, :470).
    fn label(self) -> &'static str {
        match self {
            FormSelect::Scope => "Scope",
            FormSelect::Transport => "Transport",
        }
    }

    fn id(self) -> &'static str {
        match self {
            FormSelect::Scope => "mcp-form-scope",
            FormSelect::Transport => "mcp-form-transport",
        }
    }
}

/// The form's text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Command,
    Args,
    Url,
    Headers,
    Env,
}

struct Inputs {
    form: u64,
    name: Entity<InputState>,
    command: Entity<InputState>,
    args: Entity<InputState>,
    url: Entity<InputState>,
    headers: Entity<TextareaState>,
    env: Entity<TextareaState>,
    /// The `<textarea>`'s `resize-y` height (U14c5b), and whether it is
    /// Env's (stdio) or Headers' (http and sse share one: page.tsx's
    /// `transport === "stdio" ? .. : ..`, :509, :529). A switch between the
    /// two mounts a new `<textarea>`, which starts over.
    area: (bool, Heights),
    _subscriptions: Vec<Subscription>,
}

/// The form's `<textarea>` until a drag of its corner (page.tsx:509, :529,
/// `rows={2}`): two `text-xs` lines of 16 px, `py-1.5` and a 1 px border.
/// Tailwind's preflight makes it `resize: vertical`.
pub const AREA_PX: f32 = 2. * 16. + 2. * 6. + 2.;

/// What the route shows: the workspace in its URL, and that workspace's
/// `rootPath` (`useActiveCwd`, the cwd the page reads). The workspace keys
/// the page; a new root under it runs the page's `[cwd]` code again
/// (U21p6i4).
#[derive(Clone, Debug, PartialEq)]
pub struct RouteInfo {
    pub workspace: String,
    pub cwd: String,
}

struct Mounted {
    /// The workspace the page was mounted for. Its root is the page's
    /// `cwd`, which follows the workspace's (U21p6i4).
    workspace: String,
    page: McpPage,
    /// Bumped on each mount: a reply or timer of an earlier mount is
    /// dropped (React's unmount).
    generation: u64,
}

/// See the module docs.
pub struct McpScreen {
    data: Arc<dyn McpData>,
    /// Whether the window is at Tailwind's `sm` (640 px) as of this frame.
    sm: bool,
    theme: ThemeName,
    mounted: Option<Mounted>,
    generation: u64,
    /// [`McpPage::rows`], until the page changes.
    rows: RefCell<Option<Rc<Vec<Row>>>>,
    /// The servers' rows.
    list: Part<McpScreen>,
    inputs: Option<Inputs>,
    /// The box for the address a sign-in ended on, and which sign-in's.
    callback: Option<(u64, Entity<InputState>, Subscription)>,
    /// The remove `confirm()`, while the page has one.
    dialog: Option<PageDialog>,
    /// The form's scope and transport selects, while it shows.
    scope_select: Option<PageSelect>,
    transport_select: Option<PageSelect>,
    /// The select whose list is open (the browser's state, not the page's).
    select_open: Option<FormSelect>,
}

impl EventEmitter<McpEvent> for McpScreen {}

impl McpScreen {
    pub fn new(data: Arc<dyn McpData>, cx: &mut Context<Self>) -> Self {
        McpScreen {
            data,
            sm: true,
            theme: ThemeName::DEFAULT,
            mounted: None,
            generation: 0,
            rows: RefCell::default(),
            list: Part::new(Self::draw_list, cx),
            inputs: None,
            callback: None,
            dialog: None,
            scope_select: None,
            transport_select: None,
            select_open: None,
        }
    }

    /// The route's workspace and its root (`None` off the page): mounts the
    /// page for a new workspace, unmounts it off the route; the same
    /// workspace again keeps the page.
    ///
    /// A mount is a new page, as the browser's: another workspace's page
    /// is a new document in the TS (`select`, useWorkspaces.ts:157-181),
    /// even when the two share a root, which `createWorkspace` allows
    /// (workspaces-store.ts:385-413); and coming back to the route is a new
    /// React page.
    ///
    /// The same workspace over a new root (another client's save, another
    /// window's move) keeps the page, as the TS's stays mounted once
    /// `useWorkspaces`' re-read lands (useWorkspaces.ts:119-136;
    /// `WorkspaceIdGuard` keeps a known id's children,
    /// WorkspaceRedirects.tsx:150-152, :183): only its `[cwd]` effects run
    /// again ([`McpPage::set_cwd`], U21p6i4). The rows, the form and its
    /// fields, the confirm and the writes in flight stay.
    pub fn sync(&mut self, route: Option<RouteInfo>, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.changed(cx);
        }
        match route {
            None => {
                if self.mounted.take().is_some() {
                    self.inputs = None;
                    self.changed(cx);
                }
            }
            Some(route) => {
                if let Some(m) = self
                    .mounted
                    .as_mut()
                    .filter(|m| m.workspace == route.workspace)
                {
                    let outs = m.page.set_cwd(&route.cwd);
                    if !outs.is_empty() {
                        self.run(outs, cx);
                        self.changed(cx);
                    }
                    return;
                }
                self.generation += 1;
                let (page, outs) = McpPage::mount(&route.cwd);
                self.mounted = Some(Mounted {
                    workspace: route.workspace,
                    page,
                    generation: self.generation,
                });
                self.inputs = None;
                self.run(outs, cx);
                self.changed(cx);
            }
        }
    }

    /// The mounted page.
    pub fn page(&self) -> Option<&McpPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// The form's textarea height: [`AREA_PX`] until a drag of its corner
    /// (U14c5b).
    pub fn area_height(&self) -> f32 {
        self.inputs
            .as_ref()
            .map_or(AREA_PX, |i| i.area.1.height(0, AREA_PX))
    }

    /// The form's textarea (Env or Headers, as the transport has it), for
    /// tests.
    pub fn area_editor(&self) -> Option<&Entity<TextareaState>> {
        let i = self.inputs.as_ref()?;
        Some(match self.page()?.form.transport {
            Transport::Stdio => &i.env,
            _ => &i.headers,
        })
    }

    /// A press on the textarea's resizer at `y`: a drag starts there.
    fn press_area_resizer(&mut self, y: f32) {
        if let Some(i) = self.inputs.as_mut() {
            i.area.1.press(0, y, AREA_PX);
        }
    }

    /// A switch to or from stdio draws the other `<textarea>`: a new one,
    /// at its own height.
    fn forget_unmounted_area(&mut self) {
        let Some(stdio) = self.page().map(|p| p.form.transport == Transport::Stdio) else {
            return;
        };
        if let Some(i) = self.inputs.as_mut()
            && i.area.0 != stdio
        {
            i.area = (stdio, Heights::default());
        }
    }

    /// Runs `f` on the page and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut McpPage) -> Vec<Out>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let outs = f(&mut m.page);
        self.run(outs, cx);
        self.changed(cx);
    }

    /// The page and its list changed.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.rows.take();
        self.list.changed(cx);
        cx.notify();
    }

    /// The servers, merged and sorted once for each change.
    fn rows(&self, p: &McpPage) -> Rc<Vec<Row>> {
        let mut rows = self.rows.borrow_mut();
        rows.get_or_insert_with(|| Rc::new(p.rows())).clone()
    }

    fn draw_list(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = Colors::of(self.theme);
        // A part's root isn't stretched: without its width a long name would
        // widen the list (GF907).
        let mut list = div().w_full().flex().flex_col().gap(px(8.));
        if let Some(m) = &self.mounted {
            for row in self.rows(&m.page).iter() {
                list = list.child(self.row(&m.page, row, &c, cx));
            }
        }
        list.into_any_element()
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        // Applies `f` to the page when the reply belongs to this mount.
        fn back(
            this: &mut McpScreen,
            generation: u64,
            cx: &mut Context<McpScreen>,
            f: impl FnOnce(&mut McpPage) -> Vec<Out>,
        ) {
            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                this.act(f, cx);
            }
        }
        for out in outs {
            let data = self.data.clone();
            match out {
                Out::Sessions { generation: g } => {
                    let fut = data.sessions();
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.sessions_settled(g, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::List {
                    generation: g,
                    cwd,
                    session,
                } => {
                    let fut = data.list(&cwd, session.as_deref());
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| {
                                p.list_settled(g, reply);
                                Vec::new()
                            })
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Upsert {
                    form,
                    scope,
                    cwd,
                    name,
                    config,
                } => {
                    let fut = data.upsert(scope, &cwd, &name, &config);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.upsert_settled(form, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Remove { scope, cwd, name } => {
                    let fut = data.remove(&scope, &cwd, &name);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| {
                                p.remove_settled(&scope, &name, reply)
                            })
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Reconnect { name, session } => {
                    let fut = data.reconnect(&name, &session);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.reconnect_settled(&name, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::ReconnectAll { names, session } => {
                    // `Promise.all`, each failure recorded for its row (CC 2.1.330).
                    let futs: Vec<_> = names
                        .iter()
                        .map(|n| {
                            let name = n.clone();
                            let fut = data.reconnect(n, &session);
                            async move { (name, fut.await) }
                        })
                        .collect();
                    cx.spawn(async move |this, cx| {
                        let results = futures::future::join_all(futs).await;
                        let mut errors = std::collections::HashMap::new();
                        for (name, res) in results {
                            if let Err(err) = res {
                                errors.insert(name, err);
                            }
                        }
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.reconnect_all_settled(errors))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Toggle {
                    name,
                    session,
                    enabled,
                } => {
                    let fut = data.toggle(&name, &session, enabled);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.toggle_settled(ok))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::SignIn { id, name, session } => {
                    let fut = data.sign_in(&name, &session);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.sign_in_settled(id, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::OpenSignIn(url) => cx.emit(McpEvent::SignIn(url)),
                Out::CheckSignIn { id } => {
                    cx.spawn(async move |this, cx| {
                        let wait = Duration::from_millis(crate::page::SIGN_IN_CHECK_MS);
                        cx.background_executor().timer(wait).await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.check_sign_in(id))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::RefreshIn { ms } => {
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(ms))
                            .await;
                        this.update(cx, |this, cx| back(this, generation, cx, McpPage::refresh))
                            .ok();
                    })
                    .detach();
                }
                Out::Navigate(url) if url.starts_with("https://") => {
                    cx.emit(McpEvent::External(url))
                }
                Out::Navigate(url) => cx.emit(McpEvent::Navigate(url)),
            }
        }
    }

    /// The form's fields as typed (empty when the form isn't shown).
    pub fn texts(&self, cx: &App) -> Texts {
        let Some(i) = &self.inputs else {
            return Texts::default();
        };
        Texts {
            name: i.name.read(cx).value().to_string(),
            command: i.command.read(cx).value().to_string(),
            args: i.args.read(cx).value().to_string(),
            url: i.url.read(cx).value().to_string(),
            headers: i.headers.read(cx).value().to_string(),
            env: i.env.read(cx).value().to_string(),
        }
    }

    /// Save: the form's checks, then the request.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        let texts = self.texts(cx);
        self.act(|p| p.submit(&texts), cx);
    }

    /// A form select's answer: its list opened or closed, an option picked
    /// (the `<select>`'s `onChange`, `setScope` / `setTransport`; the list
    /// closes), or Enter on the closed select (the `<form>`'s implicit
    /// submission: Save).
    pub fn select_answer(&mut self, which: FormSelect, answer: Answer, cx: &mut Context<Self>) {
        match answer {
            Answer::Open => {
                self.select_open = Some(which);
                cx.notify();
            }
            Answer::Close => {
                if self.select_open == Some(which) {
                    self.select_open = None;
                }
                cx.notify();
            }
            Answer::Pick(i) => {
                if self.select_open == Some(which) {
                    self.select_open = None;
                }
                match which {
                    FormSelect::Scope => {
                        if let Some(scope) = Scope::FORM_ORDER.get(i).copied() {
                            self.act(
                                |p| {
                                    p.set_scope(scope);
                                    Vec::new()
                                },
                                cx,
                            );
                        }
                    }
                    FormSelect::Transport => {
                        if let Some(t) = Transport::ALL.get(i).copied() {
                            self.act(
                                |p| {
                                    p.set_transport(t);
                                    Vec::new()
                                },
                                cx,
                            );
                        }
                    }
                }
                cx.notify();
            }
            Answer::Submit => self.submit(cx),
        }
    }

    /// The form select whose list is open.
    pub fn select_open(&self) -> Option<FormSelect> {
        self.select_open
    }

    /// Focus a form select's trigger (the tests and the screenshots).
    pub fn focus_select(&self, which: FormSelect, window: &mut Window, cx: &mut App) {
        let select = match which {
            FormSelect::Scope => self.scope_select.as_ref(),
            FormSelect::Transport => self.transport_select.as_ref(),
        };
        if let Some(s) = select {
            s.focus(window, cx);
        }
    }

    /// The form's selects follow the page: shown with the form, closed
    /// and dropped with it.
    fn sync_selects(&mut self, cx: &mut Context<Self>) {
        let form = self
            .page()
            .filter(|p| p.show_add)
            .map(|p| (p.form.scope, p.form.transport));
        if form.is_none() {
            self.select_open = None;
        }
        let open = self.select_open;
        // All three are `px-2 py-1.5 text-xs` in the TS, and Chromium
        // draws the selects 32 px tall beside the 30 px Name field, their
        // text 13 px in against its 9 (U21p13n).
        let look = select::Look {
            height: Some(TextBox::XS.pad(8., 6.).select_height()),
            ..select::Look::default()
        };
        let spec = |which: FormSelect, labels: Vec<&'static str>, keys: Vec<&'static str>, at| {
            select::Spec::new(select::Ids::new(which.id()).options(which.id()), labels, at)
                .keys(keys)
                .label(which.label())
                .open(open == Some(which))
                .look(look)
                .line_height(TextBox::XS.line)
                .text_inset(text_box::SELECT_INNER_X)
        };
        let scope = form.map(|(s, _)| {
            spec(
                FormSelect::Scope,
                Scope::FORM_ORDER.iter().map(|s| s.option_label()).collect(),
                Scope::FORM_ORDER.iter().map(|s| s.as_str()).collect(),
                Scope::FORM_ORDER.iter().position(|x| *x == s),
            )
        });
        let transport = form.map(|(_, t)| {
            spec(
                FormSelect::Transport,
                Transport::ALL.iter().map(|t| t.as_str()).collect(),
                Transport::ALL.iter().map(|t| t.as_str()).collect(),
                Transport::ALL.iter().position(|x| *x == t),
            )
        });
        select::sync(&mut self.scope_select, scope, cx);
        select::sync(&mut self.transport_select, transport, cx);
    }

    /// A form `<select>`: `claudius-select`'s trigger and, when open, its
    /// list.
    fn form_select(&self, which: FormSelect, cx: &mut Context<Self>) -> AnyElement {
        let select = match which {
            FormSelect::Scope => self.scope_select.as_ref(),
            FormSelect::Transport => self.transport_select.as_ref(),
        };
        match select {
            Some(s) => s.render(self.theme, cx, move |this: &mut Self, a, _, cx| {
                this.select_answer(which, a, cx)
            }),
            None => div().into_any_element(),
        }
    }

    /// Types `text` into a field of the shown form (for the screenshots).
    pub fn fill(&mut self, field: Field, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        let Some(i) = &self.inputs else {
            return;
        };
        let text = text.to_owned();
        match field {
            Field::Name => i.name.update(cx, |s, cx| s.set_value(text, window, cx)),
            Field::Command => i.command.update(cx, |s, cx| s.set_value(text, window, cx)),
            Field::Args => i.args.update(cx, |s, cx| s.set_value(text, window, cx)),
            Field::Url => i.url.update(cx, |s, cx| s.set_value(text, window, cx)),
            Field::Headers => i.headers.update(cx, |s, cx| s.set_value(text, window, cx)),
            Field::Env => i.env.update(cx, |s, cx| s.set_value(text, window, cx)),
        }
    }

    /// The box for the address a sign-in ended on (GF505): a new one for each
    /// sign-in, gone with it.
    fn ensure_callback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.page().and_then(McpPage::sign_in_box) else {
            self.callback = None;
            return;
        };
        if self.callback.as_ref().is_some_and(|(of, ..)| *of == id) {
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("http://localhost:…/callback?code=…")
        });
        let sub = cx.subscribe(&input, |this: &mut Self, _, ev: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.send_callback(cx);
            }
        });
        self.callback = Some((id, input, sub));
    }

    /// The address box, for tests.
    pub fn callback_input(&self) -> Option<&Entity<InputState>> {
        self.callback.as_ref().map(|(_, input, _)| input)
    }

    /// Sends the address in the box, and keeps no copy.
    fn send_callback(&mut self, cx: &mut Context<Self>) {
        let Some(typed) = self.callback_input().map(|i| i.read(cx).value()) else {
            return;
        };
        let typed = typed.trim();
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let mount = m.generation;
        if let Some((id, name, session)) = m.page.finish_sign_in(typed) {
            let fut = self.data.finish_sign_in(&name, &session, typed);
            cx.spawn(async move |this, cx| {
                let reply = fut.await;
                this.update(cx, |this, cx| {
                    if this.mounted.as_ref().map(|m| m.generation) == Some(mount) {
                        this.act(|p| p.finish_settled(id, reply), cx);
                    }
                })
                .ok();
            })
            .detach();
        }
        self.changed(cx);
    }

    /// The form's inputs, made when a form shows (a new form starts
    /// empty) and dropped when it closes.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = self
            .page()
            .filter(|p| p.show_add)
            .map(McpPage::form_generation);
        let Some(form) = form else {
            self.inputs = None;
            return;
        };
        if self.inputs.as_ref().is_some_and(|i| i.form == form) {
            return;
        }
        let line = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let name = line("my-server", window, cx);
        let command = line("/usr/local/bin/my-mcp", window, cx);
        let args = line("--mode=server", window, cx);
        let url = line("https://example.com/mcp", window, cx);
        let headers = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(2)
                .placeholder("{\"Authorization\":\"Bearer …\"}")
        });
        let env = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(2)
                .placeholder("{\"API_KEY\":\"…\"}")
        });
        // Enter in a one-line field submits the form.
        let subscriptions = [&name, &command, &args, &url]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |this: &mut Self, _, ev: &InputEvent, cx| {
                    if let InputEvent::PressEnter { .. } = ev {
                        this.submit(cx);
                    }
                })
            })
            .collect();
        let stdio = self
            .page()
            .is_none_or(|p| p.form.transport == Transport::Stdio);
        self.inputs = Some(Inputs {
            form,
            name,
            command,
            args,
            url,
            headers,
            env,
            area: (stdio, Heights::default()),
            _subscriptions: subscriptions,
        });
    }
}

// ---- colors and small pieces ------------------------------------------------

#[derive(Clone, Copy)]
struct Colors {
    background: Rgba,
    foreground: Rgba,
    panel: Rgba,
    panel_2: Rgba,
    border: Rgba,
    muted: Rgba,
    accent: Rgba,
}

impl Colors {
    fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            background: p.background,
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        }
    }
}

fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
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

/// [`icon`] turning as Tailwind's `animate-spin` (`spin 1s linear
/// infinite`); GPUI stills it under reduced motion, as `globals.css` does.
fn spinning_icon(name: &str, size: f32, color: Hsla, id: &'static str) -> AnyElement {
    match icons::icon(name) {
        Some(i) => {
            claudius_gpui_theme::motion::spin(Icon::new(i).size(px(size)).text_color(color), id)
                .into_any_element()
        }
        None => div().size(px(size)).into_any_element(),
    }
}

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// A text in a row that wraps. Without it a text's least width is its whole
/// line, and it runs past the row (GF602).
fn wraps(text: &'static str) -> Div {
    div().min_w_0().child(text)
}

/// A clickable element with a test selector.
fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

/// `uppercase tracking-wide` (every upper-cased badge and label on the page).
fn upper(s: &str) -> Tracked {
    tracked(s.to_uppercase(), TRACKING_WIDE)
}

/// A bordered button (`rounded-md border px-2 py-0.5`).
fn chip_button(id: impl Into<String>, c: &Colors) -> Stateful<Div> {
    let (panel, panel_2) = (h(c.panel), h(c.panel_2));
    hit(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(panel_2)
        .px(px(8.))
        .py(px(2.))
        .cursor_pointer()
        .hover(move |d| d.bg(panel))
}

/// A colored box (`rounded-md border border-<c>-500/30 bg-<c>-500/10`).
fn tone_box(selector: impl Into<String>, palette: &str, text: String) -> Div {
    let sel: String = selector.into();
    let id = SharedString::from(format!("{sel}-text"));
    div()
        .debug_selector(move || sel.clone())
        .mb(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(a(step(&format!("{palette}-500")), 30.))
        .bg(a(step(&format!("{palette}-500")), 10.))
        .px(px(8.))
        .py(px(4.))
        .text_size(px(11.))
        .text_color(h(step(&format!("{palette}-300"))))
        .child(selectable(id, text))
}

/// A checkbox (`h-3 w-3`, the accent when checked).
fn checkbox(checked: bool, c: &Colors) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(12.))
        .rounded(px(3.))
        .border_1()
        .border_color(if checked { h(c.accent) } else { h(c.muted) })
        .when(checked, |d| {
            d.bg(h(c.accent)).child(icon("Check", 9., h(step("white"))))
        })
}

/// The form's `Field`: an uppercase label over its control.
fn field(label: &str, control: impl IntoElement, c: &Colors) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .mb(px(4.))
                .text_size(px(10.))
                .text_color(h(c.muted))
                .child(upper(label)),
        )
        .child(control)
}

/// An input's frame (`rounded-md border bg-[var(--panel-2)] font-mono text-xs`).
fn input_frame(selector: String, c: &Colors) -> Div {
    div()
        .debug_selector(move || selector.clone())
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .font_family(fonts::MONO)
        .text_size(px(12.))
}

/// The form's checkbox labels (page.tsx:547-549, :559-562).
const ALWAYS_LOAD: &str = "alwaysLoad — load tools immediately at startup (don't defer behind tool search; blocks startup until connected)";
const BARE_ELICITATION: &str = "bareElicitationCapability — only if this server won't connect: skips advertising URL sign-in prompts (MCP 2025-11-25), which some older servers reject";

// ---- the page -----------------------------------------------------------------

impl Render for McpScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        self.ensure_callback(window, cx);
        self.sm = density::is_sm(window.viewport_size().width);
        self.forget_unmounted_area();
        self.sync_selects(cx);
        let confirm = self
            .page()
            .and_then(|p| p.confirm.as_ref())
            .map(|q| Spec::confirm(q.message.clone(), Ids::page("mcp", "confirm")));
        claudius_dialog::sync(&mut self.dialog, confirm, window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("mcp-screen")
            .debug_selector(|| "mcp-screen".into())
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
            // The textarea corner's drag follows the pointer anywhere
            // (U14c5b). GPUI sends it only while the drag is on and drops
            // the drag at the mouse-up; a press left behind is replaced by
            // the next one, the only press there is.
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeY>, _, cx| {
                let y = f32::from(e.event.position.y);
                if let Some(i) = this.inputs.as_mut()
                    && i.area.1.drag(y)
                {
                    cx.notify();
                }
            }));
        let Some(m) = &self.mounted else {
            return root;
        };
        let p = &m.page;
        let rows = self.rows(p);
        let header = self.header(p, rows.len(), &c, cx);
        let mut inner = div()
            .w_full()
            .max_w(px(896.))
            .mx_auto()
            .px(px(24.))
            .py(px(24.));
        if p.show_add {
            inner = inner.child(self.form(p, &c, cx));
        }
        if !p.config_file_errors.is_empty() {
            let mut banner = div()
                .id("mcp-config-file-error")
                .debug_selector(|| "mcp-config-file-error".into())
                .mb(px(12.))
                .rounded(px(6.))
                .border_1()
                .border_color(a(step("red-500"), 30.))
                .bg(a(step("red-500"), 10.))
                .px(px(12.))
                .py(px(8.))
                .text_size(px(12.))
                .text_color(h(step("red-200")))
                .flex()
                .flex_col()
                .gap(px(4.));
            let mut said = Vec::new();
            for e in &p.config_file_errors {
                let text = format!(
                    "{} couldn't be read ({}). The servers in this file aren't loaded until it's fixed.",
                    e.display_path, e.reason
                );
                said.push(text.clone());
                banner = banner.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .child(icon("AlertTriangle", 14., h(step("red-400"))))
                        .child(div().flex_1().min_w_0().child(text)),
                );
            }
            // `role="alert"`.
            inner =
                inner.child(banner.a11y_message(Message::Alert, Live::Assertive, said.join(" ")));
        }
        if p.session_id().is_none() {
            inner = inner.child(
                div()
                    .debug_selector(|| "mcp-no-session".into())
                    .mb(px(12.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("amber-500"), 30.))
                    .bg(a(step("amber-500"), 10.))
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(12.))
                    .text_color(h(step("amber-200")))
                    .child(
                        "Start a chat session to see live connection status, reconnect, and toggle servers.",
                    ),
            );
        }
        if rows.is_empty() {
            inner = inner.child(
                div()
                    .debug_selector(|| "mcp-empty".into())
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel, 40.))
                    .px(px(16.))
                    .py(px(32.))
                    .flex()
                    .justify_center()
                    .text_size(px(14.))
                    .text_color(h(c.muted))
                    .child("No MCP servers configured."),
            );
        } else {
            inner = inner.child(
                div()
                    .debug_selector(|| "mcp-list".into())
                    .child(self.list.by_content(cx)),
            );
        }
        // A control or field Tab focuses is scrolled into view (U22k2a),
        // as a browser does in the TS's `overflow-auto` body.
        let body_scroll = scroll::area_handle("mcp-body-scroll", window, cx);
        let body = div()
            .id("mcp-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scroll_focus_into_view(&body_scroll)
            .child(inner);
        let confirm = self.confirm(cx);
        root.child(header).child(body).children(confirm)
    }
}

impl McpScreen {
    fn header(&self, p: &McpPage, count: usize, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let reconnect_count = p.needs_reconnect_count();
        let reconnect_label = format!("Reconnect all ({reconnect_count})");
        let reconnect_title = format!(
            "Retry every server that failed to connect or needs authentication ({reconnect_count})"
        );
        div()
            .debug_selector(|| "mcp-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(36.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .px(px(16.))
            .text_size(px(12.))
            .child(
                hit("mcp-chat-link")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |d| d.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    // page.tsx:120: a `<Link>` named by its text.
                    .pressable(Role::Link, "Chat", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.chat_link(), cx)))
                    .a11y(),
            )
            .child(div().opacity(0.5).child("·"))
            .child(icon("Network", 14., muted))
            .child(
                // page.tsx:125 is a `<span>`: the page has no `<h1>`, so its
                // title is the level-1 heading (U22i).
                div()
                    .id("mcp-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label("MCP")
                    .font_weight(FontWeight::MEDIUM)
                    .child("MCP")
                    .a11y(),
            )
            .child(
                div()
                    .debug_selector(|| "mcp-count".into())
                    .text_color(muted)
                    .child(format!("({count})")),
            )
            .when(p.loading, |d| {
                d.child(
                    div()
                        .debug_selector(|| "mcp-loading".into())
                        .text_color(muted)
                        .child("loading…"),
                )
            })
            .when_some(p.error.clone(), |d, e| {
                d.child(
                    hit("mcp-error")
                        .min_w_0()
                        .truncate()
                        .tooltip(tooltip(e.clone()))
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            })
            .when_some(p.status_error.clone(), |d, e| {
                let e = format!("live status: {e}");
                d.child(
                    hit("mcp-status-error")
                        .min_w_0()
                        .truncate()
                        .tooltip(tooltip(e.clone()))
                        .text_color(h(step("amber-400")))
                        .child(e),
                )
            })
            .child(div().flex_1())
            .child(
                chip_button("mcp-refresh", c)
                    .child(icon("RefreshCw", 12., fg))
                    .child("Refresh")
                    // page.tsx:130-135.
                    .pressable(Role::Button, "Refresh", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.act(McpPage::refresh, cx)))
                    .a11y(),
            )
            .when(p.shows_reconnect_all(), |d| {
                let busy = p.reconnecting_all;
                d.child(
                    chip_button("mcp-reconnect-all", c)
                        .when(busy, |d| d.opacity(0.4).cursor_default())
                        .tooltip(tooltip(reconnect_title.clone()))
                        .child(if busy {
                            let id = "mcp-reconnect-all-spin";
                            div()
                                .debug_selector(move || id.into())
                                .child(spinning_icon("RefreshCw", 12., fg, id))
                                .into_any_element()
                        } else {
                            icon("RefreshCw", 12., fg)
                        })
                        .child(reconnect_label.clone())
                        // page.tsx:137-153: named by its text, described by
                        // its `title`; `disabled` (no tab stop) while it runs.
                        .aria_description(reconnect_title.clone())
                        .clickable_or_disabled(
                            busy,
                            Role::Button,
                            reconnect_label.clone(),
                            c.accent,
                            cx.listener(|this, _, _, cx| this.act(McpPage::reconnect_all, cx)),
                        ),
                )
            })
            .child(
                hit("mcp-add")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .bg(h(c.accent))
                    .px(px(8.))
                    .py(px(2.))
                    .text_color(h(step("white")))
                    .cursor_pointer()
                    .hover(|d| d.opacity(0.9))
                    .child(icon("Plus", 12., h(step("white"))))
                    .child("Add")
                    // page.tsx:154-159. The foreground ring: the accent's
                    // would not show on the accent button.
                    .pressable(Role::Button, "Add", c.foreground)
                    .on_click(cx.listener(|this, _, _, cx| this.act(McpPage::toggle_add, cx)))
                    .a11y(),
            )
    }

    fn row(&self, p: &McpPage, row: &Row, c: &Colors, cx: &mut Context<Self>) -> Div {
        claudius_a11y::rows::count(1);
        let server = &row.server;
        let status = row.status.as_ref();
        let name = server.name.clone();
        let key = row.key();
        let open = p.is_open(&key);
        let muted = h(c.muted);
        let has_session = p.session_id().is_some();
        let transport = types::transport_tag(&server.config);

        // The button's name is its text content, in order (page.tsx:236-272).
        let mut said = vec![name.clone(), format!("[{transport}]")];
        let mut toggle = hit(format!("mcp-row-{key}"))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .child(icon(
                if open { "ChevronDown" } else { "ChevronRight" },
                14.,
                h(c.foreground),
            ))
            .child(icon("Plug", 14., h(c.accent)))
            // A long name wraps beside the buttons (GF907).
            .child(
                div()
                    .debug_selector({
                        let sel = format!("mcp-row-name-{key}");
                        move || sel.clone()
                    })
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(format!("[{transport}]")),
            );
        if !server.config_errors.is_empty() {
            said.push("config error".into());
            let sel = format!("mcp-config-error-badge-{key}");
            let title = server.config_errors.join("; ");
            toggle = toggle.child(
                div()
                    .id(SharedString::from(sel.clone()))
                    .debug_selector(move || sel.clone())
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("red-500"), 30.))
                    .bg(a(step("red-500"), 10.))
                    .px(px(6.))
                    .py(px(2.))
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(h(step("red-300")))
                    .tooltip(tooltip(title))
                    .child(upper("config error")),
            );
        }
        if let Some(st) = status {
            let (border, bg, fg) = match types::status_tone(&st.status) {
                Some(Tone::Palette(p)) => (
                    a(step(&format!("{p}-500")), 30.),
                    a(step(&format!("{p}-500")), 10.),
                    h(step(&format!("{p}-300"))),
                ),
                Some(Tone::Muted) => (h(c.border), h(c.panel_2), muted),
                // No tone class: the badge's own border (currentColor-less
                // default) on the row.
                None => (h(c.border), gpui_kit::transparent_black(), h(c.foreground)),
            };
            said.push(types::react_text(&st.status));
            let sel = format!("mcp-status-badge-{key}");
            toggle = toggle.child(
                div()
                    .debug_selector(move || sel.clone())
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .px(px(6.))
                    .py(px(2.))
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(fg)
                    .child(upper(&types::react_text(&st.status))),
            );
        }
        let scope_text =
            types::row_scope_label(&server.name, &server.scope, server.source.as_deref());
        if !scope_text.is_empty() {
            said.push(scope_text.to_owned());
        }
        toggle = toggle.child(
            div()
                .ml(px(8.))
                .text_size(px(10.))
                .text_color(muted)
                .child(scope_text.to_owned()),
        );
        if let Some((source, sdk)) = status.and_then(|s| s.source_badge()) {
            let (border, bg, fg) = if sdk {
                (a(c.accent, 30.), a(c.accent, 10.), h(c.accent))
            } else {
                (h(c.border), h(c.panel_2), muted)
            };
            said.push(source.clone());
            let sel = format!("mcp-source-badge-{key}");
            toggle = toggle.child(
                div()
                    .id(SharedString::from(format!("mcp-source-{key}")))
                    .debug_selector(move || sel.clone())
                    .ml(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .px(px(6.))
                    .py(px(2.))
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(fg)
                    .tooltip(tooltip("Where this server's definition came from".into()))
                    .child(upper(&source)),
            );
        }
        let tools = status.map(|s| s.listed_tools()).unwrap_or(&[]);
        if !tools.is_empty() {
            said.push(format!("· {} tools", tools.len()));
            toggle = toggle.child(
                div()
                    .ml(px(8.))
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(format!("· {} tools", tools.len())),
            );
        }
        let toggle_name = key.clone();
        // `aria-expanded` is the native page's own: the TS button has none.
        let toggle = toggle
            .pressable(Role::Button, said.join(" "), c.accent)
            .disclosure(open)
            .on_click(cx.listener(move |this, _, _, cx| {
                let n = toggle_name.clone();
                this.act(
                    move |p| {
                        p.toggle_row(&n);
                        Vec::new()
                    },
                    cx,
                )
            }))
            .a11y();

        let mut buttons = div().flex().flex_none().items_center().gap(px(4.));
        if let Some(st) = status.filter(|_| has_session) {
            if !st.is_disabled() {
                let n = name.clone();
                buttons = buttons.child(
                    chip_button(format!("mcp-reconnect-{key}"), c)
                        .text_size(px(11.))
                        .tooltip(tooltip("Reconnect".into()))
                        .child(icon("RefreshCw", 12., h(c.foreground)))
                        .child("Reconnect")
                        // page.tsx:275-281: its `title` is its text.
                        .pressable(Role::Button, "Reconnect", c.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let n = n.clone();
                            this.act(move |p| p.reconnect(&n), cx)
                        }))
                        .a11y(),
                );
            }
            if st.status_str() == Some("needs-auth") {
                let n = name.clone();
                buttons = buttons.child(
                    chip_button(format!("mcp-sign-in-{key}"), c)
                        .text_size(px(11.))
                        .child(icon("LogIn", 12., h(c.foreground)))
                        .child("Sign in")
                        .pressable(Role::Button, "Sign in", c.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let n = n.clone();
                            this.act(move |p| p.sign_in(&n), cx)
                        }))
                        .a11y(),
                );
            }
            let disabled = st.is_disabled();
            let label = if disabled { "Enable" } else { "Disable" };
            let n = name.clone();
            let (panel, panel_2) = (h(c.panel), h(c.panel_2));
            let amber = step("amber-500");
            let toggle_button = hit(format!("mcp-toggle-{key}"))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .border_1()
                .px(px(8.))
                .py(px(2.))
                .text_size(px(11.))
                .cursor_pointer()
                .tooltip(tooltip(label.into()))
                .map(|d| {
                    if disabled {
                        d.border_color(h(c.border))
                            .bg(panel_2)
                            .hover(move |d| d.bg(panel))
                            .child(icon("Power", 12., h(c.foreground)))
                    } else {
                        d.border_color(a(amber, 30.))
                            .bg(a(amber, 10.))
                            .text_color(h(step("amber-200")))
                            .hover(move |d| d.bg(a(amber, 20.)))
                            .child(icon("Power", 12., h(step("amber-200"))))
                    }
                })
                .child(label)
                // page.tsx:284-297: "Enable" / "Disable", its `title` the
                // same text; no pressed state in the TS.
                .pressable(Role::Button, label, c.accent)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let n = n.clone();
                    this.act(move |p| p.toggle(&n), cx)
                }))
                .a11y();
            buttons = buttons.child(toggle_button);
        }
        if row.editable {
            let red = step("red-500");
            let (scope, n) = (server.scope.clone(), name.clone());
            buttons = buttons.child(
                hit(format!("mcp-remove-{key}"))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(red, 30.))
                    .bg(a(red, 10.))
                    .px(px(8.))
                    .py(px(2.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(a(red, 20.)))
                    .tooltip(tooltip("Remove from config".into()))
                    .child(icon("Trash2", 12., h(step("red-300"))))
                    // page.tsx:442-449: an icon button, named by its `title`.
                    .pressable(Role::Button, "Remove from config", c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let (scope, n) = (scope.clone(), n.clone());
                        this.act(move |p| p.ask_remove(&scope, &n), cx)
                    }))
                    .a11y(),
            );
        } else {
            // CC 2.1.330 — not in a file Claudius edits: say where it's
            // managed instead of a Remove that does nothing.
            let hint = types::mcp_remove_hint(&server.name, &server.scope);
            let sel = format!("mcp-remove-hint-{key}");
            let fg = h(c.foreground);
            if let Some(href) = hint.href {
                buttons = buttons.child(
                    hit(sel)
                        .px(px(4.))
                        .text_size(px(11.))
                        .text_color(muted)
                        .underline()
                        .cursor_pointer()
                        .hover(move |d| d.text_color(fg))
                        .tooltip(tooltip(hint.title.clone()))
                        .child(hint.label)
                        .pressable(Role::Link, hint.label, c.accent)
                        .aria_description(hint.title)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.act(|p| p.navigate(href), cx)),
                        )
                        .a11y(),
                );
            } else {
                buttons = buttons.child(
                    div()
                        .id(SharedString::from(sel.clone()))
                        .debug_selector(move || sel.clone())
                        .px(px(4.))
                        .text_size(px(11.))
                        .text_color(muted)
                        .tooltip(tooltip(hint.title))
                        .child(hint.label),
                );
            }
        }

        let mut item = div()
            .debug_selector({
                let sel = format!("mcp-item-{key}");
                move || sel.clone()
            })
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(16.))
                    .child(toggle)
                    .child(buttons),
            );
        if let Some(err) = p.remove_error(&server.scope, &name) {
            let sel = format!("mcp-remove-error-{key}");
            item = item.child(
                div()
                    .debug_selector(move || sel.clone())
                    .mx(px(12.))
                    .mb(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("red-500"), 30.))
                    .bg(a(step("red-500"), 10.))
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(11.))
                    .text_color(h(step("red-300")))
                    .child(format!("Couldn't remove: {err}")),
            );
        }
        let settings_link = |id: String, cx: &mut Context<Self>| {
            let fg = h(c.foreground);
            hit(id)
                .text_color(muted)
                .underline()
                .cursor_pointer()
                .hover(move |d| d.text_color(fg))
                .child("Settings")
                .pressable(Role::Link, "Settings", c.accent)
                .on_click(
                    cx.listener(|this, _, _, cx| this.act(|p| p.navigate("/settings#mcp"), cx)),
                )
                .a11y()
        };
        let hint = |sel: String| {
            div()
                .debug_selector(move || sel.clone())
                .mt(px(-4.))
                .pr(px(12.))
                .pb(px(8.))
                .pl(px(56.))
                .text_size(px(11.))
                .text_color(muted)
        };
        if let Some(used) = &row.not_used {
            item = item.child(hint(format!("mcp-not-used-{key}")).child(format!(
                "Not used: chats use the server of the same name in {used}."
            )));
        } else if p.has_same_name(&name) {
            item = item.child(
                hint(format!("mcp-used-{key}"))
                    .child("Used in chats, of the servers with this name."),
            );
        }
        if server.rejected && status.is_none() {
            // CC 2.1.327 / 2.1.352 — project server in `disabledMcpjsonServers`.
            let sel = format!("mcp-rejected-hint-{key}");
            item = item.child(
                div()
                    .debug_selector(move || sel.clone())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(3.))
                    .mt(px(-4.))
                    .pr(px(12.))
                    .pb(px(8.))
                    .pl(px(56.))
                    .text_size(px(11.))
                    .text_color(muted)
                    .child("Rejected in")
                    .child(settings_link(format!("mcp-rejected-settings-{key}"), cx))
                    .child(wraps("(disabledMcpjsonServers). To use it, remove its name from that list, then start a new chat.")),
            );
        } else if !server.config_errors.is_empty() && status.is_none() {
            // CC 2.1.349 — malformed entry skipped by engine; do not also show
            // "start a new chat to connect it" (d6a76b0e).
            let sel = format!("mcp-config-error-hint-{key}");
            item = item.child(
                div()
                    .debug_selector(move || sel.clone())
                    .mt(px(-4.))
                    .pr(px(12.))
                    .pb(px(8.))
                    .pl(px(56.))
                    .text_size(px(11.))
                    .text_color(h(step("red-300")))
                    .child(format!("Not loaded — {}.", server.config_errors.join("; "))),
            );
        } else if p.status_loaded() && status.is_none() && row.not_used.is_none() {
            // CC 2.1.327 / 2.1.352 — configured server missing from live session.
            let sel = format!("mcp-not-loaded-hint-{key}");
            let mut hint_row = div()
                .debug_selector(move || sel.clone())
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(3.))
                .mt(px(-4.))
                .pr(px(12.))
                .pb(px(8.))
                .pl(px(56.))
                .text_size(px(11.))
                .text_color(muted);
            if server.pending_approval {
                let pending_sel = format!("mcp-pending-hint-{key}");
                hint_row = hint_row.child(
                    div()
                        .debug_selector(move || pending_sel.clone())
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(3.))
                        .min_w_0()
                        .child(wraps("Not approved in the settings. Chats in Claudius start a project's .mcp.json servers without asking; to keep this one off, add it to disabledMcpjsonServers under MCP in"))
                        .child(settings_link(format!("mcp-pending-settings-{key}"), cx))
                        .child(", then start a new chat."),
                );
            } else {
                hint_row = hint_row.child(wraps(
                    "Not loaded in this session. Start a new chat to connect it.",
                ));
                if server.scope == "project" {
                    hint_row = hint_row
                        .child(wraps("If it still doesn't load, approve it under MCP in"))
                        .child(settings_link(format!("mcp-not-loaded-settings-{key}"), cx))
                        .child(".");
                }
            }
            item = item.child(hint_row);
        }
        if !open {
            return item;
        }
        item.child(self.details(p, row, c, cx))
    }

    /// The expanded row (page.tsx:296).
    fn details(&self, p: &McpPage, row: &Row, c: &Colors, cx: &mut Context<Self>) -> Div {
        let server = &row.server;
        let status = row.status.as_ref();
        let key = row.key();
        let muted = h(c.muted);
        let target = types::target_line(&server.config);
        let mut d = div()
            .debug_selector({
                let sel = format!("mcp-details-{key}");
                move || sel.clone()
            })
            .border_t_1()
            .border_color(h(c.border))
            .px(px(12.))
            .py(px(8.))
            .text_size(px(12.));
        if !target.is_empty() {
            d = d.child(
                div()
                    .debug_selector({
                        let sel = format!("mcp-target-{key}");
                        move || sel.clone()
                    })
                    .mb(px(8.))
                    .font_family(fonts::MONO)
                    .text_size(px(11.))
                    .text_color(muted)
                    .child(selectable(
                        SharedString::from(format!("mcp-target-{key}-text")),
                        types::collapse_whitespace(&target),
                    )),
            );
        }
        if let Some(s) = p.sign_in_to(&key) {
            d = d.child(self.sign_in(s, c, cx));
        }
        if let Some(err) = p.reconnect_attempt(&key).and_then(|r| r.error.as_deref()) {
            d = d.child(tone_box(
                format!("mcp-reconnect-error-{key}"),
                "red",
                format!("Reconnect failed: {err}"),
            ));
        }
        let status_error = status.and_then(|s| s.error_text());
        if let Some(e) = &status_error {
            d = d.child(tone_box("mcp-server-error", "red", e.clone()));
        }
        let outcome = p.reconnect_outcome(&key, status);
        if outcome.still_failing && status_error.is_none() {
            let needs_auth = status.and_then(|s| s.status_str()) == Some("needs-auth");
            d = d.child(tone_box(
                format!("mcp-reconnect-still-failing-{key}"),
                if needs_auth { "amber" } else { "red" },
                if needs_auth {
                    "Still needs sign-in — this server won't connect until you authenticate it."
                        .into()
                } else {
                    "Still failing to connect, and the server gave no reason.".into()
                },
            ));
        }
        if !server.warnings.is_empty() {
            d = d.child(tone_box(
                "mcp-whitespace-warning",
                "amber",
                server.warnings.join("; "),
            ));
        }
        if let Some((info_name, version)) = status.and_then(|s| s.server_info_text()) {
            d = d.child(
                div()
                    .debug_selector(|| "mcp-server-info".into())
                    .mb(px(8.))
                    .flex()
                    .text_size(px(11.))
                    .text_color(muted)
                    .child(div().font_family(fonts::MONO).child(info_name))
                    .child(format!(" v{version}")),
            );
        }
        let raw_open = p.is_raw_open(&key);
        let n = key.clone();
        d = d.child(
            hit(format!("mcp-raw-{key}"))
                .flex()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .text_size(px(10.))
                .text_color(muted)
                .child(if raw_open { "▾" } else { "▸" })
                .child(upper("Raw config"))
                // page.tsx:331-334: a `<summary>`, expanded with its
                // `<details>`.
                .pressable(Role::Button, "Raw config", c.accent)
                .disclosure(raw_open)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let n = n.clone();
                    this.act(
                        move |p| {
                            p.toggle_raw(&n);
                            Vec::new()
                        },
                        cx,
                    )
                }))
                .a11y(),
        );
        if raw_open {
            d = d.child(
                // `overflow-auto`, and no wrap: a long line scrolls sideways
                // (GF618). GPUI counts only the box of the text, so that one
                // is as wide as its longest line.
                div()
                    .id(SharedString::from(format!("mcp-raw-config-{key}")))
                    .debug_selector({
                        let sel = format!("mcp-raw-config-{key}");
                        move || sel.clone()
                    })
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .flex()
                    .items_start()
                    .mt(px(4.))
                    .rounded(px(4.))
                    .bg(h(c.panel_2))
                    .font_family(fonts::MONO)
                    .text_size(px(11.))
                    .child(
                        div()
                            .debug_selector({
                                let sel = format!("mcp-raw-config-{key}-line");
                                move || sel.clone()
                            })
                            .flex_none()
                            .min_w_full()
                            .whitespace_nowrap()
                            .p(px(8.))
                            .child(SelectableTabText::new(
                                SharedString::from(format!("mcp-raw-config-{key}-text")),
                                types::raw_config(&server.config),
                            )),
                    )
                    .a11y()
                    .keyboard_scroll(c.accent),
            );
        }
        let tools = status.map(|s| s.listed_tools()).unwrap_or(&[]);
        if !tools.is_empty() {
            let mut list = div().flex().flex_col().gap(px(4.));
            for t in tools {
                let mut item = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel_2, 40.))
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(11.))
                    .child(icon("Wrench", 12., h(c.accent)))
                    .child(
                        div()
                            .flex_none()
                            .font_family(fonts::MONO)
                            .child(t.name.clone()),
                    );
                if let Some(uri) = t.ui_resource_uri() {
                    let sel = format!("mcp-tool-ui-badge-{}", t.name);
                    item = item.child(
                        div()
                            .id(SharedString::from(sel.clone()))
                            .debug_selector(move || sel.clone())
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(a(c.accent, 30.))
                            .bg(a(c.accent, 10.))
                            .px(px(6.))
                            .py(px(2.))
                            .font_family(fonts::MONO)
                            .text_size(px(10.))
                            .text_color(h(c.accent))
                            .tooltip(tooltip(format!("Ships an MCP Apps UI resource: {uri}")))
                            .child(icon("LayoutPanelTop", 10., h(c.accent)))
                            .child(upper("UI")),
                    );
                }
                if let Some(desc) = t.description_text() {
                    item = item.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(muted)
                            .child(collapse_white_space(&format!("— {desc}"))),
                    );
                }
                list = list.child(item);
            }
            d = d.child(
                div()
                    .debug_selector({
                        let sel = format!("mcp-tools-{key}");
                        move || sel.clone()
                    })
                    .mt(px(8.))
                    .child(
                        div()
                            .mb(px(4.))
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(upper("Tools")),
                    )
                    .child(list),
            );
        }
        d
    }

    /// A sign-in under way (GF505): what to do in the browser, and the box for
    /// the address it ends on. That one is for a browser on another computer
    /// than Claude Code, which its last step can't reach.
    fn sign_in(&self, s: &SignIn, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let mut d = div()
            .debug_selector(|| "mcp-sign-in".into())
            .mb(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(px(11.));
        if let Some(e) = &s.error {
            d = d.child(tone_box(
                "mcp-sign-in-error",
                "red",
                format!("Couldn't sign in: {e}"),
            ));
        }
        match s.step {
            SignInStep::Failed => return d,
            SignInStep::Starting => {
                return d.child(div().text_color(muted).child("Opening the sign-in page…"));
            }
            SignInStep::Waiting | SignInStep::Finishing => {}
        }
        let Some(input) = self.callback_input() else {
            return d;
        };
        let sending = s.step == SignInStep::Finishing;
        d.child(wraps(
            "Finish signing in in your browser; the server connects by itself after that.",
        ))
        .child(field(
            "If the browser ends on a page it can't open, paste that page's address",
            scroll::field(
                input_frame("mcp-sign-in-address".into(), c)
                    .px(px(8.))
                    .py(px(6.))
                    .child(
                        TextBox::XS
                            .mono()
                            .bare(Input::new(input).aria_label("The address the browser ended on")),
                    ),
            ),
            c,
        ))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    chip_button("mcp-sign-in-send", c)
                        .text_size(px(11.))
                        .child(if sending { "Signing in…" } else { "Continue" })
                        .pressable(Role::Button, "Continue", c.accent)
                        .on_click(cx.listener(|this, _, _, cx| this.send_callback(cx)))
                        .a11y(),
                )
                .child(
                    chip_button("mcp-sign-in-cancel", c)
                        .text_size(px(11.))
                        .child("Cancel")
                        .pressable(Role::Button, "Cancel the sign-in", c.accent)
                        .on_click(
                            cx.listener(|this, _, _, cx| this.act(McpPage::cancel_sign_in, cx)),
                        )
                        .a11y(),
                ),
        )
    }

    /// `AddServerForm` (page.tsx:450).
    fn form(&self, p: &McpPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let f = &p.form;
        let muted = h(c.muted);
        let Some(i) = &self.inputs else {
            return div();
        };
        let scopes = self.form_select(FormSelect::Scope, cx);
        let transports = self.form_select(FormSelect::Transport, cx);
        // Each control is named by its `Field`'s `<label>` (page.tsx:591-598).
        // (Tab's focus scrolls a field's frame into view, U22k2c.)
        // `px-2 py-1.5 font-mono text-xs` (page.tsx:760): the frame draws
        // the box around a bare line (U21p13n).
        let line = |sel: &str, label: &'static str, input: &Entity<InputState>| {
            scroll::field(
                input_frame(format!("mcp-form-{sel}"), c)
                    .px(px(8.))
                    .py(px(6.))
                    .child(TextBox::XS.mono().bare(Input::new(input).aria_label(label))),
            )
        };
        // `resize-y` through Tailwind's preflight: the corner drags the
        // box's height (U14c5b).
        let area_px = self.area_height();
        let area = |sel: &str,
                    label: &'static str,
                    input: &Entity<TextareaState>,
                    cx: &mut Context<Self>| {
            scroll::field(
                tab_leaves(input_frame(format!("mcp-form-{sel}"), c))
                    .relative()
                    .h(px(area_px))
                    .child(
                        Textarea::new(input)
                            .aria_label(label)
                            .h_full()
                            .text_size(px(12.))
                            // `text-xs`: 16 px lines.
                            .line_height(px(16.)),
                    )
                    .child(
                        resize::resizer(format!("mcp-form-{sel}-resize")).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, _, _| {
                                this.press_area_resizer(f32::from(e.position.y))
                            }),
                        ),
                    ),
            )
        };
        let fields = if f.transport == Transport::Stdio {
            div()
                .mt(px(8.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(field("Command", line("command", "Command", &i.command), c))
                .child(field(
                    "Args (space-separated)",
                    line("args", "Args (space-separated)", &i.args),
                    c,
                ))
                .child(field(
                    "Env (JSON object)",
                    area("env", "Env (JSON object)", &i.env, cx),
                    c,
                ))
        } else {
            div()
                .mt(px(8.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(field("URL", line("url", "URL", &i.url), c))
                .child(field(
                    "Headers (JSON object)",
                    area("headers", "Headers (JSON object)", &i.headers, cx),
                    c,
                ))
        };
        let check = |id: &str, checked: bool, text: &'static str| {
            hit(id.to_owned())
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .text_color(muted)
                .cursor_pointer()
                .child(checkbox(checked, c))
                .child(div().flex_1().min_w_0().child(text))
        };
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        div()
            .debug_selector(|| "mcp-form".into())
            .mb(px(16.))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 60.))
            .p(px(16.))
            .child(
                div()
                    .mb(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .child(icon("Plug2", 14., h(c.accent)))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Add MCP server"),
                    ),
            )
            .child(
                stack_below_sm(div().flex().gap(px(8.)), self.sm)
                    .child(field("Scope", scopes, c))
                    .child(field("Transport", transports, c))
                    .child(field("Name", line("name", "Name", &i.name), c)),
            )
            .child(fields)
            .child(
                div().mt(px(12.)).child(
                    check("mcp-form-always-load", f.always_load, ALWAYS_LOAD)
                        // page.tsx:540-551: an `<input type="checkbox">`
                        // named by its `<label>`'s text.
                        .pressable(Role::CheckBox, ALWAYS_LOAD, c.accent)
                        .toggle(f.always_load)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.act(
                                |p| {
                                    p.toggle_always_load();
                                    Vec::new()
                                },
                                cx,
                            )
                        }))
                        .a11y(),
                ),
            )
            .child(
                div().mt(px(6.)).child(
                    check("mcp-bare-elicitation", f.bare_elicitation, BARE_ELICITATION)
                        // page.tsx:552-565.
                        .pressable(Role::CheckBox, BARE_ELICITATION, c.accent)
                        .toggle(f.bare_elicitation)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.act(
                                |p| {
                                    p.toggle_bare_elicitation();
                                    Vec::new()
                                },
                                cx,
                            )
                        }))
                        .a11y(),
                ),
            )
            .when_some(f.error.clone(), |d, e| {
                d.child(
                    div()
                        .debug_selector(|| "mcp-form-error".into())
                        .mt(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(step("red-500"), 30.))
                        .bg(a(step("red-500"), 10.))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(11.))
                        .text_color(h(step("red-300")))
                        .child(e),
                )
            })
            .child(
                div()
                    .mt(px(12.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        hit("mcp-form-cancel")
                            .rounded(px(6.))
                            .border_1()
                            .border_color(h(c.border))
                            .bg(panel_2)
                            .px(px(12.))
                            .py(px(6.))
                            .text_size(px(12.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(panel))
                            .child("Cancel")
                            // page.tsx:572-578.
                            .pressable(Role::Button, "Cancel", c.accent)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.act(McpPage::cancel_add, cx)),
                            )
                            .a11y(),
                    )
                    .child(
                        hit("mcp-form-save")
                            .rounded(px(6.))
                            .border_1()
                            .border_color(h(c.accent))
                            .bg(h(c.accent))
                            .px(px(12.))
                            .py(px(6.))
                            .text_size(px(12.))
                            .text_color(h(step("white")))
                            .map(|d| {
                                if f.submitting {
                                    d.opacity(0.4)
                                } else {
                                    d.cursor_pointer().hover(|d| d.opacity(0.9))
                                }
                            })
                            .child(if f.submitting { "Saving…" } else { "Save" })
                            // page.tsx:579-585: `disabled` (no tab stop) while
                            // it saves. The foreground ring: the accent's
                            // would not show on the accent button.
                            .clickable_or_disabled(
                                f.submitting,
                                Role::Button,
                                if f.submitting { "Saving…" } else { "Save" },
                                c.foreground,
                                cx.listener(|this, _, _, cx| this.submit(cx)),
                            ),
                    ),
            )
    }

    /// The `confirm()` before a remove (`claudius-dialog`).
    fn confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        Some(d.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
            let ok = answer.ok();
            this.act(|p| p.answer_remove(ok), cx)
        }))
    }
}
