//! [`HooksScreen`]: the Hooks page on screen over a [`HooksData`]. The host
//! keeps one and tells it the workspace and its root whenever the route
//! shows the page ([`HooksScreen::sync`]: `None` unmounts it, as leaving the
//! route does, so coming back reads everything again, and another workspace
//! mounts a new page, even over the same root: either opens its body at the
//! top, U21p6j, U21p6i1; the same workspace over a new root keeps its page
//! and reads the hooks again, U21p6i2); the page's rules are
//! [`HooksPage`]'s, and this carries out its [`Out`]s and draws its state.
//!
//! Where GPUI draws differently from the browser:
//! - the form's four `<select>`s are `claudius-select`'s drop-down (U37:
//!   Chromium's macOS keys; the list opens under the trigger, not over it as
//!   macOS's native menu does); the model's `open_select` says which list
//!   is open;
//! - `confirm()` is `claudius-dialog`'s dialog over the page (the
//!   browser's keys: Escape cancels, Enter confirms, Tab cycles);
//! - the browser's validation bubble on the timeout field is a line under
//!   the form's fields;
//! - the form's `sm:` grids are rows of equal columns (the window is
//!   always wider than `sm`);
//! - the header's ScopeToggle is on a 13 px line where the browser's is
//!   13.33 (U13e3, [`TOGGLE_LINE`]): GPUI snaps a line to the device
//!   pixel, and 13 draws Chromium's edges at 2x and 1x.
//!
//! Accessibility (U22j): every control is a `claudius-a11y` pressable with
//! the role, name and state the React page gives it (the citations are at
//! each site): the Chat link, the scope radio group (ScopeToggle.tsx), the
//! search field and its Clear, Refresh, Add, the scope buttons, the
//! `disableAllHooks` and form checkboxes (the whole `<label>` is the
//! control, named by its text), each event's row (it says whether it is
//! open) and each group's Remove; the form's fields and selects take
//! their `Field` label's text. A `disabled` control is marked and leaves
//! the Tab order.

use std::sync::Arc;

use claudius_core::hooks;
use claudius_gpui_theme::resize::{self, Heights, ResizeY};
use claudius_gpui_theme::selectable::{dragged, selectable, selectable_line};
use claudius_gpui_theme::text_box::{self, TextBox};
use claudius_gpui_theme::tracking::{TRACKING_WIDE, Tracked, tracked};
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::base::TestTextExt as _;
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

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role, scroll, tab_leaves};
use claudius_dialog::{Ids, PageDialog, Spec};
use claudius_select::{self as select, Answer, PageSelect};

use crate::data::HooksData;
use crate::form::{self, AddForm, Method, Select, Texts, Toggle};
use crate::page::{HooksPage, Out};
use crate::types::{
    self, HOOK_EVENTS, HandlerType, HookEventSpec, IaScope, OnFailureIgnored, PieceKind,
};

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum HooksEvent {
    /// `<Link href>` (the header's "Chat").
    Navigate(String),
}

/// The form's text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Matcher,
    Command,
    Url,
    Headers,
    Prompt,
    Model,
    Server,
    Tool,
    Input,
    Timeout,
    If,
}

/// What the route shows: the workspace in its URL, and that workspace's
/// `rootPath` (`useActiveCwd`, the cwd `useHooks` reads the hooks for). The
/// workspace keys the page; a new root under it only reads the hooks again
/// (U21p6i2).
#[derive(Clone, Debug, PartialEq)]
pub struct RouteInfo {
    pub workspace: String,
    pub cwd: String,
}

struct Mounted {
    /// The workspace the page was mounted for. Its root is the page's
    /// `cwd`, which follows the workspace's (U21p6i2).
    workspace: String,
    page: HooksPage,
    /// Bumped on each mount: a reply of an earlier mount is dropped
    /// (React's unmount).
    generation: u64,
}

/// The add form's fields, made for one form mount.
struct FormInputs {
    form: u64,
    matcher: Entity<InputState>,
    command: Entity<InputState>,
    url: Entity<InputState>,
    headers: Entity<TextareaState>,
    prompt: Entity<TextareaState>,
    model: Entity<InputState>,
    server: Entity<InputState>,
    tool: Entity<InputState>,
    input: Entity<TextareaState>,
    timeout: Entity<InputState>,
    if_rule: Entity<InputState>,
    /// The placeholders that follow the form's choices, as last set.
    placeholders: (&'static str, &'static str, &'static str, &'static str),
    /// The `<textarea>`'s `resize-y` height (U14c5b) and which one it is
    /// ([`area_kind`]): a handler type that draws another one mounts a new
    /// `<textarea>`, which starts over.
    area: (Option<HandlerType>, Heights),
    /// The Event, Handler type, Method and On failure selects (the Method
    /// one only while the handler is `http`, On failure only for
    /// `mcp_tool`).
    event: Option<PageSelect>,
    handler: Option<PageSelect>,
    method: Option<PageSelect>,
    mcp_on_failure: Option<PageSelect>,
    _subscriptions: Vec<Subscription>,
}

impl FormInputs {
    fn select(&self, s: Select) -> Option<&PageSelect> {
        match s {
            Select::Event => self.event.as_ref(),
            Select::Type => self.handler.as_ref(),
            Select::Method => self.method.as_ref(),
            Select::McpOnFailure => self.mcp_on_failure.as_ref(),
        }
    }
}

/// The search field, the form's fields and the open `confirm()`.
struct Inputs {
    search: Entity<InputState>,
    form: Option<FormInputs>,
    dialog: Option<PageDialog>,
    _subscriptions: Vec<Subscription>,
}

/// See the module docs.
pub struct HooksScreen {
    data: Arc<dyn HooksData>,
    theme: ThemeName,
    mounted: Option<Mounted>,
    generation: u64,
    inputs: Option<Inputs>,
}

impl EventEmitter<HooksEvent> for HooksScreen {}

impl HooksScreen {
    pub fn new(data: Arc<dyn HooksData>, _cx: &mut Context<Self>) -> Self {
        HooksScreen {
            data,
            theme: ThemeName::DEFAULT,
            mounted: None,
            generation: 0,
            inputs: None,
        }
    }

    /// The route's workspace and its root (`None` off the page): mounts the
    /// page for a new workspace, unmounts it off the route; the same
    /// workspace again keeps the page.
    ///
    /// A mount is a new page, as the browser's: another workspace's page
    /// is a new document in the TS (`select`, useWorkspaces.ts:157-181),
    /// even when the two share a root, which `createWorkspace` allows
    /// (workspaces-store.ts:385-413) (U21p6i1); and coming back to the
    /// route is a new React page. So its body opens at the top: the body's
    /// scroll handle is the mount's, see `render` (U21p6j). The search, the
    /// open rows, the form and its fields, and the confirm are the page's
    /// and its inputs', made anew here.
    ///
    /// The same workspace over a new root (another client's save, another
    /// window's move) keeps the page, as the TS's stays mounted once
    /// `useWorkspaces`' re-read lands (useWorkspaces.ts:119-136; the
    /// `WorkspaceIdGuard` keeps a known id's children mounted,
    /// WorkspaceRedirects.tsx:150-152, :183): only `useHooks(cwd)` runs
    /// again, a read for the new root ([`HooksPage::set_cwd`], U21p6i2).
    /// The search, the rows, the form, the confirm, the scroll and the
    /// writes in flight stay.
    pub fn sync(&mut self, route: Option<RouteInfo>, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match route {
            None => {
                if self.mounted.take().is_some() {
                    self.inputs = None;
                    cx.notify();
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
                        cx.notify();
                    }
                    return;
                }
                self.generation += 1;
                let (page, outs) = HooksPage::mount(&route.cwd);
                self.mounted = Some(Mounted {
                    workspace: route.workspace,
                    page,
                    generation: self.generation,
                });
                self.inputs = None;
                self.run(outs, cx);
                cx.notify();
            }
        }
    }

    /// The mounted page.
    pub fn page(&self) -> Option<&HooksPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// The `<textarea>` the form's handler type draws, if any
    /// ([`area_kind`]).
    fn shown_area(&self) -> Option<HandlerType> {
        area_kind(self.page()?.form.as_ref()?.handler)
    }

    /// The form's textarea height: [`area_px`] until a drag of its corner
    /// (U14c5b).
    pub fn area_height(&self) -> f32 {
        let default = area_px(self.shown_area());
        self.inputs
            .as_ref()
            .and_then(|i| i.form.as_ref())
            .map_or(default, |f| f.area.1.height(0, default))
    }

    /// The form's textarea (Headers, the prompt or Input, as the handler
    /// type has it), for tests.
    pub fn area_editor(&self) -> Option<&Entity<TextareaState>> {
        let f = self.inputs.as_ref()?.form.as_ref()?;
        Some(match self.shown_area()? {
            HandlerType::Http => &f.headers,
            HandlerType::McpTool => &f.input,
            _ => &f.prompt,
        })
    }

    /// A press on the textarea's resizer at `y`: a drag starts there.
    fn press_area_resizer(&mut self, y: f32) {
        let default = area_px(self.shown_area());
        if let Some(f) = self.inputs.as_mut().and_then(|i| i.form.as_mut()) {
            f.area.1.press(0, y, default);
        }
    }

    /// Another handler type draws another `<textarea>` (or none): the next
    /// one starts at its own height.
    fn forget_unmounted_area(&mut self) {
        let shown = self.shown_area();
        if let Some(f) = self.inputs.as_mut().and_then(|i| i.form.as_mut())
            && f.area.0 != shown
        {
            f.area = (shown, Heights::default());
        }
    }

    /// Runs `f` on the page and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut HooksPage) -> Vec<Out>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let outs = f(&mut m.page);
        self.run(outs, cx);
        cx.notify();
    }

    /// Runs `f` on the open form.
    fn form_act(&mut self, f: impl FnOnce(&mut AddForm), cx: &mut Context<Self>) {
        self.act(
            |p| {
                p.with_form(f);
                Vec::new()
            },
            cx,
        );
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        // Applies `f` to the page when the reply belongs to this mount.
        fn back(
            this: &mut HooksScreen,
            generation: u64,
            cx: &mut Context<HooksScreen>,
            f: impl FnOnce(&mut HooksPage) -> Vec<Out>,
        ) {
            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                this.act(f, cx);
            }
        }
        for out in outs {
            let data = self.data.clone();
            match out {
                Out::List { cwd, read } => {
                    let fut = data.list(&cwd);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.list_settled(read, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Add {
                    form,
                    scope,
                    cwd,
                    event,
                    group,
                } => {
                    let fut = data.add(scope, &cwd, event, &group);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.add_settled(form, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Remove {
                    scope,
                    cwd,
                    event,
                    index,
                    group,
                } => {
                    let fut = data.remove(scope, &cwd, event, index, group.as_ref());
                    self.settle_write(fut, generation, cx);
                }
                Out::SetDisabled {
                    scope,
                    cwd,
                    disabled,
                } => {
                    let fut = data.set_disabled(scope, &cwd, disabled);
                    self.settle_write(fut, generation, cx);
                }
                Out::Navigate(url) => cx.emit(HooksEvent::Navigate(url)),
            }
        }
    }

    fn settle_write(
        &mut self,
        fut: futures::future::BoxFuture<'static, crate::data::Reply>,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |this, cx| {
                if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                    this.act(|p| p.write_settled(reply), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Types into the search field.
    pub fn search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        if let Some(i) = &self.inputs {
            let text = text.to_owned();
            i.search
                .update(cx, |s, cx| s.set_value(text.clone(), window, cx));
        }
        let text = text.to_owned();
        self.act(
            |p| {
                p.set_query(&text);
                Vec::new()
            },
            cx,
        );
    }

    /// Types into one of the form's fields (as the user would).
    pub fn fill(&mut self, field: Field, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        let Some(f) = self.inputs.as_ref().and_then(|i| i.form.as_ref()) else {
            return;
        };
        let text = text.to_owned();
        match field {
            Field::Headers | Field::Prompt | Field::Input => {
                let e = match field {
                    Field::Headers => &f.headers,
                    Field::Prompt => &f.prompt,
                    _ => &f.input,
                };
                e.update(cx, |s, cx| s.set_value(text, window, cx));
            }
            _ => {
                let e = match field {
                    Field::Matcher => &f.matcher,
                    Field::Command => &f.command,
                    Field::Url => &f.url,
                    Field::Model => &f.model,
                    Field::Server => &f.server,
                    Field::Tool => &f.tool,
                    Field::Timeout => &f.timeout,
                    _ => &f.if_rule,
                };
                e.update(cx, |s, cx| s.set_value(text, window, cx));
            }
        }
        cx.notify();
    }

    /// The form's fields as typed.
    pub fn texts(&self, cx: &App) -> Texts {
        let Some(f) = self.inputs.as_ref().and_then(|i| i.form.as_ref()) else {
            return Texts::default();
        };
        let line = |e: &Entity<InputState>| e.read(cx).value().to_string();
        let area = |e: &Entity<TextareaState>| e.read(cx).value().to_string();
        Texts {
            matcher: line(&f.matcher),
            command: line(&f.command),
            url: line(&f.url),
            headers: area(&f.headers),
            prompt: area(&f.prompt),
            model: line(&f.model),
            server: line(&f.server),
            tool: line(&f.tool),
            input: area(&f.input),
            timeout: line(&f.timeout),
            if_rule: line(&f.if_rule),
        }
    }

    /// The form's Save (or Enter in a one-line field).
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        let texts = self.texts(cx);
        self.act(|p| p.submit(&texts), cx);
    }

    /// Focus a form select's trigger (the keyboard's way in; the tests' and
    /// the screenshots' hook).
    pub fn focus_select(&self, s: Select, window: &mut Window, cx: &mut App) {
        let select = self
            .inputs
            .as_ref()
            .and_then(|i| i.form.as_ref())
            .and_then(|f| f.select(s));
        if let Some(sel) = select {
            sel.focus(window, cx);
        }
    }

    /// A select's answer on the form: its list opened or closed, an
    /// option picked (the `<select>`'s `onChange`, which closes the list),
    /// or Enter on the closed select (the form's implicit submission).
    fn select_answer(&mut self, s: Select, answer: Answer, cx: &mut Context<Self>) {
        match answer {
            Answer::Open => self.form_act(|f| f.open_select = Some(s), cx),
            Answer::Close => self.form_act(
                |f| {
                    if f.open_select == Some(s) {
                        f.open_select = None;
                    }
                },
                cx,
            ),
            Answer::Pick(i) => self.form_act(
                |f| match s {
                    Select::Event => {
                        if let Some(e) = HOOK_EVENTS.get(i) {
                            f.set_event(e.name);
                        }
                    }
                    Select::Type => {
                        if let Some(t) = HandlerType::options(f.event).get(i) {
                            f.set_handler(*t);
                        }
                    }
                    Select::Method => {
                        if let Some(m) = Method::ALL.get(i) {
                            f.set_method(*m);
                        }
                    }
                    Select::McpOnFailure => {
                        if let Some((_, v, _)) = form::MCP_ON_FAILURE_OPTIONS.get(i) {
                            f.set_mcp_on_failure(*v);
                        }
                    }
                },
                cx,
            ),
            Answer::Submit => self.submit(cx),
        }
    }

    /// The text fields: the search on the first frame, the form's for each
    /// form mount; the placeholders follow the form's choices.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mounted.is_none() {
            self.inputs = None;
            return;
        }
        if self.inputs.is_none() {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search hooks"));
            let sub = cx.subscribe(&search, |this: &mut Self, input, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let text = input.read(cx).value().to_string();
                    this.act(
                        |p| {
                            p.set_query(&text);
                            Vec::new()
                        },
                        cx,
                    );
                }
            });
            self.inputs = Some(Inputs {
                search,
                form: None,
                dialog: None,
                _subscriptions: vec![sub],
            });
        }
        let form = self.page().and_then(|p| p.form.clone());
        let dialog = self
            .page()
            .and_then(|p| p.confirm.as_ref())
            .map(|q| Spec::confirm(q.message.clone(), Ids::page("hooks", "confirm")));
        let Some(inputs) = self.inputs.as_mut() else {
            return;
        };
        claudius_dialog::sync(&mut inputs.dialog, dialog, window, cx);
        let Some(form) = form else {
            inputs.form = None;
            return;
        };
        let placeholders = placeholders(&form);
        if inputs
            .form
            .as_ref()
            .is_none_or(|f| f.form != form.generation)
        {
            let line = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
            };
            let area = |rows: usize,
                        placeholder: &'static str,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
                cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .rows(rows)
                        .placeholder(placeholder)
                })
            };
            let matcher = line(placeholders.0, window, cx);
            let command = line("/path/to/script.sh", window, cx);
            let url = line("https://hooks.example.com/claude", window, cx);
            let headers = area(2, "{\"Authorization\":\"Bearer \u{2026}\"}", window, cx);
            let prompt = area(3, placeholders.1, window, cx);
            let model = line(placeholders.2, window, cx);
            let server = line("myserver", window, cx);
            let tool = line("notify", window, cx);
            let input = area(2, "{\"path\":\"${tool_input.file_path}\"}", window, cx);
            let timeout = line(placeholders.3, window, cx);
            let if_rule = line("(always)", window, cx);
            // Enter in a one-line field submits the form.
            let subscriptions = [
                &matcher, &command, &url, &model, &server, &tool, &timeout, &if_rule,
            ]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |this: &mut Self, _, ev: &InputEvent, cx| {
                    if let InputEvent::PressEnter { .. } = ev {
                        this.submit(cx);
                    }
                })
            })
            .collect();
            inputs.form = Some(FormInputs {
                form: form.generation,
                matcher,
                command,
                url,
                headers,
                prompt,
                model,
                server,
                tool,
                input,
                timeout,
                if_rule,
                placeholders,
                area: (area_kind(form.handler), Heights::default()),
                event: None,
                handler: None,
                method: None,
                mcp_on_failure: None,
                _subscriptions: subscriptions,
            });
        }
        let Some(f) = inputs.form.as_mut() else {
            return;
        };
        let [event, handler, method, mcp_on_failure] = select_specs(&form);
        select::sync(&mut f.event, event, cx);
        select::sync(&mut f.handler, handler, cx);
        select::sync(&mut f.method, method, cx);
        select::sync(&mut f.mcp_on_failure, mcp_on_failure, cx);
        if f.placeholders != placeholders {
            let (m, p, md, t) = placeholders;
            f.matcher
                .update(cx, |s, cx| s.set_placeholder(m, window, cx));
            f.prompt
                .update(cx, |s, cx| s.set_placeholder(p, window, cx));
            f.model
                .update(cx, |s, cx| s.set_placeholder(md, window, cx));
            f.timeout
                .update(cx, |s, cx| s.set_placeholder(t, window, cx));
            f.placeholders = placeholders;
        }
    }
}

/// The form's selects' classes: `px-2 py-1.5 text-xs` (page.tsx:598,
/// :619, :673, :862), as the fields beside them.
const SELECT_BOX: TextBox = TextBox::XS.pad(8., 6.);

/// The form's four selects as the model has them: the Event select
/// (page.tsx:542, every `HOOK_EVENTS` name), the Handler type (page.tsx:569,
/// `agent` only where it can run), for an `http` handler the Method
/// (page.tsx:615) and for an `mcp_tool` one "On failure" (page.tsx:857, CC
/// 2.1.353); each open when `open_select` says so.
fn select_specs(f: &AddForm) -> [Option<select::Spec>; 4] {
    let spec = |s: Select, options: Vec<&'static str>, at: Option<usize>| {
        select::Spec::new(select::Ids::new(s.trigger()), options, at)
            .open(f.open_select == Some(s))
            // The `Field`'s `<label>` (page.tsx:797-803) names its select.
            .label(select_label(f, s))
            // Chromium draws them 32 px tall beside the 30 px Matcher and URL,
            // their 16 px line centred, their text 13 px in against the
            // fields' 9 (U21p13n1). The Method has no `w-full`: its `auto`
            // column (`sm:grid-cols-[1fr_auto]`) is as wide as its options.
            .look(select::Look {
                height: Some(SELECT_BOX.select_height()),
                fit: s == Select::Method,
                ..select::Look::default()
            })
            .line_height(SELECT_BOX.select_line())
            .text_inset(text_box::SELECT_INNER_X)
    };
    let events: Vec<&'static str> = HOOK_EVENTS.iter().map(|e| e.name).collect();
    let at = events.iter().position(|e| *e == f.event);
    let event = spec(Select::Event, events, at);
    let types_ = HandlerType::options(f.event);
    let at = types_.iter().position(|t| *t == f.handler);
    let handler = spec(
        Select::Type,
        types_.iter().map(|t| t.as_str()).collect(),
        at,
    );
    let method = (f.handler == HandlerType::Http).then(|| {
        let at = Method::ALL.iter().position(|m| *m == f.method);
        spec(
            Select::Method,
            Method::ALL.iter().map(|m| m.as_str()).collect(),
            at,
        )
    });
    // Its options are named by their `value` (`default` for the empty one):
    // `hook-mcp-onfailure-select-option-block`.
    let mcp_on_failure = (f.handler == HandlerType::McpTool).then(|| {
        let at = form::MCP_ON_FAILURE_OPTIONS
            .iter()
            .position(|(_, v, _)| *v == f.mcp_on_failure);
        spec(
            Select::McpOnFailure,
            form::MCP_ON_FAILURE_OPTIONS
                .iter()
                .map(|(_, _, text)| *text)
                .collect(),
            at,
        )
        .keys(form::MCP_ON_FAILURE_OPTIONS.iter().map(|(key, _, _)| *key))
    });
    [Some(event), Some(handler), method, mcp_on_failure]
}

/// A select's accessible name: its `Field` label's whole text
/// (page.tsx:541, :568, :614). The Handler type's label also holds the
/// hint under the select while it shows (page.tsx:582-588).
fn select_label(f: &AddForm, s: Select) -> String {
    match s {
        Select::Event => "Event".into(),
        Select::Type
            if types::agent_handler_allowed(f.event) && types::prompt_handler_allowed(f.event) =>
        {
            "Handler type".into()
        }
        Select::Type if types::prompt_handler_allowed(f.event) => format!(
            "Handler type agent handlers can't run on {} \u{2014} use command or http.",
            f.event
        ),
        Select::Type => format!(
            "Handler type prompt and agent handlers can't run on {} \u{2014} use command or http.",
            f.event
        ),
        Select::Method => "Method".into(),
        Select::McpOnFailure => "On failure".into(),
    }
}

/// The Model field's accessible name: its label's whole text, the note
/// under the input included (page.tsx:657-668).
const MODEL_LABEL: &str = "Model (optional) An alias like haiku or a full model id.";

/// The If field's label (page.tsx:762).
const IF_LABEL: &str =
    "If (rule filter \u{2014} runs only when tool call matches, e.g. Bash(git *))";

/// The placeholders that follow the form's choices: the matcher's (the
/// event's hint), the prompt's and the model's (agent or prompt), the
/// timeout's.
fn placeholders(f: &AddForm) -> (&'static str, &'static str, &'static str, &'static str) {
    let agent = f.handler == HandlerType::Agent;
    (
        f.matcher_placeholder(),
        if agent {
            "Verify that unit tests ran and passed. $ARGUMENTS is the hook input JSON."
        } else {
            "System-style instruction injected when this event fires"
        },
        if agent {
            "haiku (default)"
        } else {
            "small fast model (default)"
        },
        f.timeout_placeholder(),
    )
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

/// The header's `text-xs` line (page.tsx:100, U13e3): Chat, the `·`, the
/// title, the count, "loading…" and the error on 16 px, 9.5 px down the 36
/// px header; Refresh (`border px-2 py-0.5`) 22 px, 6.5 down; Add (no
/// border) 20 px, 7.5 down.
const HEADER_LINE: f32 = 16.;
/// The header's ScopeToggle line (ScopeToggle.tsx:36, U13e3). Its
/// `text-[10px]` sets no line, so it keeps the header's `text-xs` one, a
/// unitless `calc(1 / 0.75)`: 13.33 px at 10 px, not the 16 px of the
/// header's other text (Chromium: the radios 17.33 px, the toggle 23.33,
/// 5.83 down). GPUI snaps a text's line to the device pixel before layout,
/// so 13.33 would be a 13.5 px line at 2x, and the toggle would draw 0.5 px
/// taller and higher than Chromium paints it. A 13 px line draws Chromium's
/// edges at 2x and 1x: the radios at 9..26 in the header, the toggle at
/// 6..29 (as Memory's, U13f7).
const TOGGLE_LINE: f32 = 13.;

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

/// A test selector on a plain element.
fn tag(d: Div, selector: String) -> Div {
    d.debug_selector(move || selector.clone())
}

/// `uppercase tracking-wide` (every upper-cased heading and label on the page).
fn upper(s: &str) -> Tracked {
    tracked(s.to_uppercase(), TRACKING_WIDE)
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

/// An input's frame (`rounded-md border bg-[var(--panel-2)] text-xs`).
/// Which `<textarea>` handler type `h` draws (page.tsx:626 Headers for
/// http, :640 the prompt for prompt and agent, one element that a switch
/// between the two keeps, :682 Arguments for mcp_tool); none for command.
fn area_kind(h: HandlerType) -> Option<HandlerType> {
    match h {
        HandlerType::Command => None,
        HandlerType::Prompt | HandlerType::Agent => Some(HandlerType::Prompt),
        other => Some(other),
    }
}

/// A textarea's height until a drag of its corner: its `rows` (3 for the
/// prompt, 2 for Headers and Arguments) of `text-xs` 16 px lines, `py-1.5`
/// and a 1 px border.
pub fn area_px(kind: Option<HandlerType>) -> f32 {
    let rows = if kind == Some(HandlerType::Prompt) {
        3.
    } else {
        2.
    };
    rows * 16. + 2. * 6. + 2.
}

fn input_frame(selector: String, mono: bool, c: &Colors) -> Div {
    div()
        .debug_selector(move || selector.clone())
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .when(mono, |d| d.font_family(fonts::MONO))
        .text_size(px(12.))
}

/// An amber warning badge (`rounded border border-amber-500/40
/// bg-amber-500/10 px-1 py-0.5 text-[10px] text-amber-300`).
fn warn_badge(text: String) -> Div {
    div()
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .border_color(a(step("amber-500"), 40.))
        .bg(a(step("amber-500"), 10.))
        .px(px(4.))
        .py(px(2.))
        .text_size(px(10.))
        .text_color(h(step("amber-300")))
        .child(text)
}

// ---- the page -----------------------------------------------------------------

impl Render for HooksScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        self.forget_unmounted_area();
        let c = Colors::of(self.theme);
        let root = div()
            .id("hooks-screen")
            .debug_selector(|| "hooks-screen".into())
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
                if let Some(f) = this.inputs.as_mut().and_then(|i| i.form.as_mut())
                    && f.area.1.drag(y)
                {
                    cx.notify();
                }
            }));
        let Some(m) = &self.mounted else {
            return root;
        };
        let p = &m.page;
        let generation = m.generation;
        let header = self.header(p, &c, cx);
        let bar = self.scope_bar(p, &c, cx);
        let mut inner = div()
            .mx_auto()
            .w_full()
            .max_w(px(896.))
            .px(px(24.))
            .py(px(24.))
            .flex()
            .flex_col();
        if let Some(f) = &p.form {
            inner = inner.child(self.form(p, f, &c, cx));
        }
        for cat in p.categories() {
            let mut list = div().flex().flex_col().gap(px(6.));
            for s in &cat.visible {
                list = list.child(self.event_row(p, s, &c, cx));
            }
            let heading = cat.category.label().to_uppercase();
            inner = inner.child(
                tag(div(), format!("hooks-category-{}", cat.category.id()))
                    .mb(px(20.))
                    .child(
                        div()
                            .mb(px(8.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(h(c.muted))
                            .test_text(heading.clone())
                            .child(tracked(heading, TRACKING_WIDE)),
                    )
                    .child(list),
            );
        }
        if p.no_matches() {
            inner = inner.child(
                div()
                    .debug_selector(|| "hooks-no-match".into())
                    .py(px(40.))
                    .text_center()
                    .text_size(px(14.))
                    .text_color(h(c.muted))
                    .child(types::no_match_message(&p.query)),
            );
        }
        // A control or field Tab focuses is scrolled into view (U22k2d),
        // as a browser does in the TS's `overflow-y-auto` body
        // (page.tsx:179). The handle is the mount's (U21p6j): another
        // workspace's page (U21p6i1: even over the same root) is drawn in
        // the next frame with no frame off the route between, so a handle
        // kept by name would keep the last page's offset; the frames of one
        // page keep it, a new root under it included (U21p6i2).
        let body_scroll = scroll::area_handle(("hooks-body-scroll", generation), window, cx);
        let body = div()
            .id("hooks-body")
            .debug_selector(|| "hooks-body".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .scroll_focus_into_view(&body_scroll)
            .child(inner);
        let confirm = self.confirm(cx);
        root.child(header).child(bar).child(body).children(confirm)
    }
}

impl HooksScreen {
    fn header(&self, p: &HooksPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let toggle_side = |side: IaScope, cx: &mut Context<Self>| {
            let on = p.ia_scope == side;
            hit(format!("hooks-scope-{}", side.label().to_lowercase()))
                // ScopeToggle.tsx:43-72: `role="radio"`, `aria-checked`,
                // named by its text.
                .pressable(Role::RadioButton, side.label(), c.accent)
                .toggle(on)
                .rounded(px(4.))
                .px(px(8.))
                .py(px(2.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .when(on, |d| d.bg(panel).text_color(fg).shadow_sm())
                .when(!on, |d| {
                    d.text_color(muted).hover(move |d| d.text_color(fg))
                })
                .child(side.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.act(
                        |p| {
                            p.set_ia_scope(side);
                            Vec::new()
                        },
                        cx,
                    )
                }))
                .a11y()
        };
        let toggle = div()
            .id("hooks-scope-toggle")
            .debug_selector(|| "hooks-scope-toggle".into())
            // ScopeToggle.tsx:32-42: `role="radiogroup"`, labelled by its
            // `sr-only` "Scope".
            .role(Role::RadioGroup)
            .aria_label("Scope")
            .ml(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(panel_2)
            .p(px(2.))
            // ScopeToggle.tsx:36: `text-[10px]`, on the header's line
            // (U13e3).
            .text_size(px(10.))
            .line_height(px(TOGGLE_LINE))
            .child(toggle_side(IaScope::Workspace, cx))
            .child(toggle_side(IaScope::Account, cx))
            .a11y();
        let search = self.inputs.as_ref().map(|i| i.search.clone());
        let query_set = !p.query.is_empty();
        let search_box = div().flex_1().min_w_0().px(px(12.)).child(
            div()
                .debug_selector(|| "hooks-search".into())
                .relative()
                .mx_auto()
                .max_w(px(448.))
                .w_full()
                .flex()
                .items_center()
                .h(px(26.))
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(panel_2)
                .pl(px(32.))
                .pr(px(28.))
                // `absolute left-2.5 top-1/2 -translate-y-1/2` on the box's
                // wrapper: 10 px from the box's outer edge, 6 down. This box
                // draws the border, and an absolute child's insets start
                // inside it (U21p13n3).
                .child(
                    div()
                        .debug_selector(|| "hooks-search-icon".into())
                        .absolute()
                        .left(px(9.))
                        .top(px(5.))
                        .child(icon("Search", 14., muted)),
                )
                .when_some(search, |d, s| {
                    d.child(
                        // The box's `pl-8 pr-7`, its `text-xs` line (U21p13n).
                        div().flex_1().min_w_0().child(TextBox::XS.bare(
                            // page.tsx:118.
                            Input::new(&s).aria_label("Search hooks"),
                        )),
                    )
                })
                .when(query_set, |d| {
                    d.child(
                        hit("hooks-search-clear")
                            // page.tsx:122-129: `aria-label`.
                            .pressable(Role::Button, "Clear search", c.accent)
                            .absolute()
                            // `absolute right-1.5 top-1/2 -translate-y-1/2`: 6 px
                            // from the box's outer edge, 3 down, inside its
                            // 1 px border (U21p13n3).
                            .right(px(5.))
                            .top(px(2.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .tooltip(tooltip("Clear search".into()))
                            .child(icon("X", 12., muted))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.search("", window, cx)),
                            )
                            .a11y(),
                    )
                }),
        );
        let white = h(step("white"));
        // page.tsx:100: `flex h-9 items-center gap-3 border-b px-4
        // text-xs`, its text on `text-xs`'s 16 px line (U13e3).
        div()
            .debug_selector(|| "hooks-header".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(36.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(panel)
            .px(px(16.))
            .text_size(px(12.))
            .line_height(px(HEADER_LINE))
            .child(
                hit("hooks-chat-link")
                    // page.tsx:101-103: a `<Link>` named by its text.
                    .pressable(Role::Link, "Chat", c.accent)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |d| d.text_color(fg))
                    .child(icon("ArrowLeft", 14., muted))
                    .child("Chat")
                    .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.chat_link(), cx)))
                    .a11y(),
            )
            .child(tag(div(), "hooks-dot".into()).opacity(0.5).child("\u{b7}"))
            .child(icon("Webhook", 14., muted))
            .child(
                tag(div(), "hooks-title".into())
                    .font_weight(FontWeight::MEDIUM)
                    .child("Hooks"),
            )
            .child(toggle)
            .child(
                div()
                    .debug_selector(|| "hooks-count".into())
                    .flex_none()
                    .text_color(muted)
                    .child(format!("({} configured)", p.total_configured())),
            )
            .when(p.loading, |d| {
                d.child(
                    div()
                        .debug_selector(|| "hooks-loading".into())
                        .flex_none()
                        .text_color(muted)
                        .child("loading\u{2026}"),
                )
            })
            .when_some(p.error.clone(), |d, e| {
                d.child(
                    hit("hooks-error")
                        .min_w_0()
                        .truncate()
                        .tooltip(tooltip(e.clone()))
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            })
            .child(search_box)
            .child(
                hit("hooks-refresh")
                    // page.tsx:133-138: named by its text.
                    .pressable(Role::Button, "Refresh", c.accent)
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
                    .child(icon("RefreshCw", 12., fg))
                    .child("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.act(HooksPage::refresh, cx)))
                    .a11y(),
            )
            .child(
                hit("hooks-add")
                    // page.tsx:139-144: named by its text. The ring is the
                    // foreground's: the accent's would not show on the
                    // accent button.
                    .pressable(Role::Button, "Add", c.foreground)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .bg(h(c.accent))
                    .px(px(8.))
                    .py(px(2.))
                    .text_color(white)
                    .cursor_pointer()
                    .hover(|d| d.opacity(0.9))
                    .child(icon("Plus", 12., white))
                    .child("Add")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(
                            |p| {
                                p.toggle_add();
                                Vec::new()
                            },
                            cx,
                        )
                    }))
                    .a11y(),
            )
    }

    /// The scope buttons, the shown scope's file and its `disableAllHooks`
    /// box (page.tsx:147).
    fn scope_bar(&self, p: &HooksPage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let mut bar = div()
            .debug_selector(|| "hooks-scope-bar".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .px(px(16.))
            .py(px(8.));
        for &s in p.ia_scope.tabs() {
            let on = p.scope == s;
            let path = p.scoped(s).and_then(|sc| sc.path.clone());
            let described = path.clone();
            bar = bar.child(
                hit(format!("hooks-tab-{}", s.as_str()))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .px(px(12.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(h(c.panel_2)))
                    .when(!on, |d| {
                        d.bg(h(c.panel))
                            .text_color(muted)
                            .hover(move |d| d.text_color(fg))
                    })
                    .when_some(path, |d, path| d.tooltip(tooltip(path)))
                    .child(s.label())
                    .child(
                        tag(div(), format!("hooks-tab-count-{}", s.as_str()))
                            .ml(px(4.))
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(p.scope_total(s).to_string()),
                    )
                    // page.tsx:152-163: named by its text, the label and
                    // the count's inline `<span>` run together ("Project3");
                    // its `title` (the file's path) the description.
                    .pressable(
                        Role::Button,
                        format!("{}{}", s.label(), p.scope_total(s)),
                        c.accent,
                    )
                    .when_some(described, |d, path| d.aria_description(path))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.act(
                            |p| {
                                p.set_scope(s);
                                Vec::new()
                            },
                            cx,
                        )
                    }))
                    .a11y(),
            );
        }
        let active = p.active();
        let path = active
            .and_then(|s| s.path.clone())
            .unwrap_or_else(|| "\u{2014}".into());
        let checked = active.is_some_and(|s| s.disable_all_hooks);
        bar.child(
            div()
                .debug_selector(|| "hooks-path".into())
                .ml(px(8.))
                .min_w_0()
                .truncate()
                .font_family(fonts::MONO)
                .text_size(px(10.))
                .text_color(muted)
                .child(selectable_line("hooks-path-text", path)),
        )
        .children(p.disabled_elsewhere().map(|note| {
            div()
                .debug_selector(|| "hooks-disabled-elsewhere".into())
                .ml_auto()
                .flex_none()
                .text_size(px(11.))
                .text_color(h(c.accent))
                .child(format!("disableAllHooks {note}"))
        }))
        .child(
            hit("hooks-disable-all")
                .when(p.disabled_elsewhere().is_none(), |d| d.ml_auto())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.))
                .text_color(muted)
                .cursor_pointer()
                .child(checkbox(checked, c))
                .child(icon("PowerOff", 12., muted))
                .child("disableAllHooks")
                // page.tsx:167-176: a checkbox in a `<label>`, named by the
                // label's text; the label is the click target here.
                .pressable(Role::CheckBox, "disableAllHooks", c.accent)
                .toggle(checked)
                .on_click(cx.listener(|this, _, _, cx| this.act(HooksPage::toggle_disabled, cx)))
                .a11y(),
        )
    }

    /// `EventRow` (page.tsx:226).
    fn event_row(
        &self,
        p: &HooksPage,
        s: &'static HookEventSpec,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let name = s.name;
        let count = p.count(name);
        let open = p.is_open(name);
        let groups = p.groups(name);
        let head = hit(format!("hook-event-{name}"))
            .flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .text_size(px(12.))
            .cursor_pointer()
            .child(icon(
                if open { "ChevronDown" } else { "ChevronRight" },
                14.,
                h(c.foreground),
            ))
            .child(
                div()
                    .flex_none()
                    .font_family(fonts::MONO)
                    .test_text(name)
                    .child(name),
            )
            .child({
                let desc = format!("\u{2014} {}", s.description);
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .test_text(desc.clone())
                    .child(selectable_line(format!("hook-event-text-{name}"), desc))
            })
            .when(s.can_block, |d| {
                d.child(
                    tag(div(), format!("hook-can-block-{name}"))
                        .ml_auto()
                        .flex_none()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(step("amber-500"), 30.))
                        .bg(a(step("amber-500"), 10.))
                        .px(px(6.))
                        .py(px(2.))
                        .text_size(px(10.))
                        .text_color(h(step("amber-200")))
                        .test_text("can block")
                        .child("can block"),
                )
            })
            .child(
                tag(div(), format!("hook-count-{name}"))
                    .ml(px(8.))
                    .flex_none()
                    .rounded(px(6.))
                    .border_1()
                    .px(px(6.))
                    .py(px(2.))
                    .text_size(px(10.))
                    .map(|d| {
                        if count > 0 {
                            d.border_color(a(step("emerald-500"), 30.))
                                .bg(a(step("emerald-500"), 10.))
                                .text_color(h(step("emerald-300")))
                        } else {
                            d.border_color(h(c.border)).text_color(muted)
                        }
                    })
                    .child(count.to_string()),
            )
            // page.tsx:246-268: named by its text (the name, the
            // description, "can block", the count: flex items, so spaced);
            // it shows and hides the row's groups.
            .pressable(
                Role::Button,
                format!(
                    "{name} \u{2014} {}{} {count}",
                    s.description,
                    if s.can_block { " can block" } else { "" }
                ),
                c.accent,
            )
            .disclosure(open)
            .on_click(cx.listener(move |this, ev, window, cx| {
                if dragged(ev, window, cx) {
                    return;
                }
                this.act(
                    |p| {
                        p.toggle_row(name);
                        Vec::new()
                    },
                    cx,
                )
            }))
            .a11y();
        let mut row = tag(div(), format!("hook-row-{name}"))
            .flex()
            .flex_col()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .when(p.dim(name), |d| d.opacity(0.6))
            .child(head);
        if open && count > 0 {
            let mut list = tag(div(), format!("hook-groups-{name}"))
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(h(c.border));
            let last = groups.len().saturating_sub(1);
            for (i, g) in groups.iter().enumerate() {
                list = list.child(self.group(name, i, g, i == last, c, cx));
            }
            row = row.child(list);
        }
        if open
            && count == 0
            && let Some(hint) = s.matcher_hint
        {
            row = row.child(
                tag(div(), format!("hook-hint-{name}"))
                    .flex()
                    .flex_wrap()
                    .border_t_1()
                    .border_color(h(c.border))
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(11.))
                    .text_color(muted)
                    .child("matcher hint:\u{a0}")
                    .child(div().font_family(fonts::MONO).child(hint)),
            );
        }
        row
    }

    /// One matcher group of an open row (page.tsx:272).
    fn group(
        &self,
        event: &'static str,
        index: usize,
        g: &serde_json::Value,
        last: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let red = h(step("red-400"));
        let panel_2 = h(c.panel_2);
        let mut handlers = div().flex().flex_col().gap(px(4.));
        for (j, handler) in types::group_handlers(g).iter().enumerate() {
            let mut line = tag(div(), format!("hook-handler-{event}-{index}-{j}"))
                .flex()
                .flex_wrap()
                .items_center()
                .rounded(px(6.))
                .bg(a(c.panel_2, 40.))
                .px(px(8.))
                .py(px(4.))
                .font_family(fonts::MONO)
                .text_size(px(11.));
            for (k, piece) in types::handler_pieces(event, handler)
                .into_iter()
                .enumerate()
            {
                let el = match piece.kind {
                    PieceKind::Type => div()
                        .flex_none()
                        .text_color(h(c.accent))
                        .child(format!("{}\u{a0}", piece.text)),
                    PieceKind::Text => div().min_w_0().child(selectable(
                        SharedString::from(format!("hook-text-{event}-{index}-{j}-{k}")),
                        piece.text,
                    )),
                    PieceKind::Muted => div()
                        .flex_none()
                        .ml(px(8.))
                        .text_color(muted)
                        .child(piece.text),
                    PieceKind::Warn => warn_badge(piece.text).ml(px(8.)),
                };
                let el = match piece.test_id {
                    Some(id) => el.debug_selector(move || format!("{id}-{event}-{index}-{j}")),
                    None => el,
                };
                line = line.child(match piece.title {
                    Some(t) => div()
                        .id(ElementId::Name(
                            format!("hook-piece-{event}-{index}-{j}-{k}").into(),
                        ))
                        .flex_none()
                        .tooltip(tooltip(t))
                        .child(el)
                        .into_any_element(),
                    None => el.into_any_element(),
                });
            }
            handlers = handlers.child(line);
        }
        div()
            .px(px(12.))
            .py(px(8.))
            .when(!last, |d| d.border_b_1().border_color(h(c.border)))
            .child(
                div()
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(11.))
                    .child(div().flex_none().text_color(muted).child("matcher:"))
                    .child(
                        tag(div(), format!("hook-matcher-{event}-{index}"))
                            .min_w_0()
                            .font_family(fonts::MONO)
                            .child(selectable(
                                SharedString::from(format!("hook-matcher-text-{event}-{index}")),
                                types::matcher_text(g),
                            )),
                    )
                    .when_some(types::matcher_problem(event, g), |d, (text, why)| {
                        let id = format!("hook-matcher-problem-{event}-{index}");
                        d.child(
                            hit(id)
                                .flex_none()
                                .tooltip(tooltip(why))
                                .child(warn_badge(text.into())),
                        )
                    })
                    .child(
                        hit(format!("hook-remove-{event}-{index}"))
                            // page.tsx:276-284: an icon button, named by
                            // its `title`.
                            .pressable(Role::Button, "Remove", c.accent)
                            .ml_auto()
                            .flex_none()
                            .rounded(px(4.))
                            .p(px(2.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(panel_2).text_color(red))
                            .tooltip(tooltip("Remove".into()))
                            .child(icon("Trash2", 12., muted))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.act(
                                    |p| {
                                        p.ask_remove(event, index);
                                        Vec::new()
                                    },
                                    cx,
                                )
                            }))
                            .a11y(),
                    ),
            )
            .child(handlers)
    }

    /// A `<select>`: `claudius-select`'s trigger and, when open, its list.
    fn select(&self, which: Select, cx: &mut Context<Self>) -> AnyElement {
        let select = self
            .inputs
            .as_ref()
            .and_then(|i| i.form.as_ref())
            .and_then(|f| f.select(which));
        match select {
            Some(sel) => sel.render(self.theme, cx, move |this: &mut Self, a, _, cx| {
                this.select_answer(which, a, cx)
            }),
            None => div().into_any_element(),
        }
    }

    /// A `ToggleField` (page.tsx:806).
    fn toggle_field(&self, f: &AddForm, t: Toggle, c: &Colors, cx: &mut Context<Self>) -> Div {
        let on = f.is_on(t);
        let el = hit(format!("hook-form-toggle-{}", t.id()))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel_2))
            .px(px(8.))
            .py(px(6.))
            .text_size(px(12.))
            .cursor_pointer()
            .child(checkbox(on, c))
            .child(div().min_w_0().truncate().child(t.label()))
            .when(t == Toggle::BlockOnFailure, |d| {
                d.tooltip(tooltip(form::BLOCK_ON_FAILURE_TITLE.into()))
            })
            // page.tsx:819-832: a checkbox in a `<label>`, named by the
            // label's text; the label is the click target here. (The
            // `title` is the label's, not the checkbox's.)
            .pressable(Role::CheckBox, t.label(), c.accent)
            .toggle(on)
            .on_click(cx.listener(move |this, _, _, cx| this.form_act(|f| f.toggle(t), cx)))
            .a11y();
        // A padless cell, so the grid's columns come out equal; the box
        // stretches to the row's height (the grid's `stretch`).
        div().flex_1().min_w_0().flex().child(el)
    }

    /// `AddHookForm` (page.tsx:528).
    fn form(&self, p: &HooksPage, f: &AddForm, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let amber = h(step("amber-300"));
        let Some(i) = self.inputs.as_ref().and_then(|i| i.form.as_ref()) else {
            return div();
        };
        // A `Field`'s `<label>` names its control (page.tsx:797-803).
        // (Tab's focus scrolls a field's frame into view, U22k2d.)
        // `px-2 py-1.5 [font-mono] text-xs` (page.tsx:608-612): the frame
        // draws the box around a bare line (U21p13n).
        let line = |sel: &str, input: &Entity<InputState>, mono: bool, name: &'static str| {
            let look = if mono {
                TextBox::XS.mono()
            } else {
                TextBox::XS
            };
            scroll::field(
                input_frame(format!("hook-form-{sel}"), mono, c)
                    .px(px(8.))
                    .py(px(6.))
                    .child(look.bare(Input::new(input).aria_label(name))),
            )
        };
        let area_px = self.area_height();
        let area = |sel: &str,
                    input: &Entity<TextareaState>,
                    mono: bool,
                    name: &'static str,
                    cx: &mut Context<Self>| {
            // Tab and Shift-Tab leave the field, as the `<textarea>`s
            // (page.tsx:626, :640, :682; U22i1). `resize-y` through
            // Tailwind's preflight: the corner drags the box's height
            // (U14c5b).
            scroll::field(
                tab_leaves(input_frame(format!("hook-form-{sel}"), mono, c))
                    .relative()
                    .h(px(area_px))
                    .child(
                        Textarea::new(input)
                            .h_full()
                            .text_size(px(12.))
                            // `text-xs`: 16 px lines.
                            .line_height(px(16.))
                            .aria_label(name),
                    )
                    .child(
                        resize::resizer(format!("hook-form-{sel}-resize")).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, _, _| {
                                this.press_area_resizer(f32::from(e.position.y))
                            }),
                        ),
                    ),
            )
        };
        let code = |s: &str| div().font_family(fonts::MONO).child(s.to_owned());
        let type_field = {
            let mut d = div().flex().flex_col().child(self.select(Select::Type, cx));
            if !types::agent_handler_allowed(f.event) || !types::prompt_handler_allowed(f.event) {
                let mut hint = div()
                    .debug_selector(|| "hook-handler-types-hint".into())
                    .mt(px(4.))
                    .flex()
                    .flex_wrap()
                    .text_size(px(11.))
                    .text_color(muted);
                if types::prompt_handler_allowed(f.event) {
                    hint = hint.child(code("agent"));
                } else {
                    hint = hint
                        .child(code("prompt"))
                        .child("\u{a0}and\u{a0}")
                        .child(code("agent"));
                }
                d = d.child(
                    hint.child("\u{a0}handlers can't run on\u{a0}")
                        .child(code(f.event))
                        .child("\u{a0}\u{2014} use\u{a0}")
                        .child(code("command"))
                        .child("\u{a0}or\u{a0}")
                        .child(code("http"))
                        .child("."),
                );
            }
            d
        };
        let top = div()
            .flex()
            .items_start()
            .gap(px(8.))
            // The Event select (page.tsx:542).
            .child(field("Event", self.select(Select::Event, cx), c))
            .when(hooks::matcher_allowed(f.event), |d| {
                d.child(field(
                    "Matcher (string, pipe-list, or regex)",
                    line(
                        "matcher",
                        &i.matcher,
                        true,
                        "Matcher (string, pipe-list, or regex)",
                    ),
                    c,
                ))
            })
            .child(field("Handler type", type_field, c));
        let specific = match f.handler {
            HandlerType::Command => div().mt(px(8.)).child(field(
                "Command",
                line("command", &i.command, true, "Command"),
                c,
            )),
            HandlerType::Http => div()
                .mt(px(8.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(field("URL", line("url", &i.url, true, "URL"), c))
                        .child(div().flex_none().child(field(
                            "Method",
                            self.select(Select::Method, cx),
                            c,
                        ))),
                )
                .child(field(
                    "Headers (JSON)",
                    area("headers", &i.headers, true, "Headers (JSON)", cx),
                    c,
                )),
            HandlerType::Prompt | HandlerType::Agent => {
                let agent = f.handler == HandlerType::Agent;
                div()
                    .mt(px(8.))
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(field(
                        if agent { "What to verify" } else { "Prompt" },
                        area(
                            "prompt",
                            &i.prompt,
                            false,
                            if agent { "What to verify" } else { "Prompt" },
                            cx,
                        ),
                        c,
                    ))
                    .child(
                        div().flex_none().w(px(224.)).child(field(
                            "Model (optional)",
                            div()
                                .flex()
                                .flex_col()
                                .child(line("model", &i.model, true, MODEL_LABEL))
                                .child(
                                    div()
                                        .mt(px(4.))
                                        .flex()
                                        .flex_wrap()
                                        .text_size(px(11.))
                                        .text_color(muted)
                                        .child("An alias like\u{a0}")
                                        .child(code("haiku"))
                                        .child("\u{a0}or a full model id."),
                                ),
                            c,
                        )),
                    )
            }
            HandlerType::McpTool => div()
                .mt(px(8.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .child(field(
                            "Server (an already-configured MCP server)",
                            line(
                                "server",
                                &i.server,
                                true,
                                "Server (an already-configured MCP server)",
                            ),
                            c,
                        ))
                        .child(field(
                            "Tool (its name on that server)",
                            line("tool", &i.tool, true, "Tool (its name on that server)"),
                            c,
                        )),
                )
                .child(field(
                    "Input (JSON)",
                    area("input", &i.input, true, "Input (JSON)", cx),
                    c,
                )),
        };
        let timeout = |c: &Colors| {
            field(
                "Timeout (seconds)",
                line("timeout", &i.timeout, false, "Timeout (seconds)"),
                c,
            )
        };
        let options = if f.shows_on_failure_row() {
            let ignored = f.on_failure_ignored();
            let mut d = div().mt(px(12.)).flex().flex_col().gap(px(8.)).child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(timeout(c))
                    .child(self.toggle_field(f, Toggle::Async, c, cx))
                    .child(self.toggle_field(f, Toggle::AsyncRewake, c, cx))
                    .child(self.toggle_field(f, Toggle::Once, c, cx))
                    .child(self.toggle_field(f, Toggle::BlockOnFailure, c, cx)),
            );
            match ignored {
                Some(OnFailureIgnored::Async | OnFailureIgnored::AsyncRewake) => {
                    d = d.child(
                        div()
                            .debug_selector(|| "hook-onfailure-async-hint".into())
                            .flex()
                            .flex_wrap()
                            .text_size(px(11.))
                            .text_color(amber)
                            .child("A background (")
                            .child(code("async"))
                            .child("\u{a0}/\u{a0}")
                            .child(code("asyncRewake"))
                            .child(wraps(") hook can't block the action \u{2014} it has already proceeded by the time the hook fails.")),
                    );
                }
                Some(OnFailureIgnored::Event) => {
                    d = d.child(
                        div()
                            .debug_selector(|| "hook-onfailure-event-hint".into())
                            .flex()
                            .flex_wrap()
                            .text_size(px(11.))
                            .text_color(amber)
                            .child("Claude Code ignores\u{a0}")
                            .child(code("onFailure: block"))
                            .child("\u{a0}on\u{a0}")
                            .child(code(f.event))
                            .child(wraps(
                                "\u{a0}\u{2014} a failure here is reported but never blocks.",
                            )),
                    );
                }
                None => {}
            }
            Some(d)
        } else {
            let mut row = div()
                .flex()
                .gap(px(8.))
                .child(timeout(c))
                .child(self.toggle_field(f, Toggle::Once, c, cx));
            row = match f.handler {
                HandlerType::Prompt => {
                    row.child(self.toggle_field(f, Toggle::ContinueOnBlock, c, cx))
                }
                // CC 2.1.353: "On failure" (unset / continue / block) in
                // place of the `onFailure: block` toggle (page.tsx:856-867).
                // Its `title` is the select's: the tooltip is over the
                // select, not its label.
                HandlerType::McpTool => row.child(field(
                    "On failure",
                    hit("hook-mcp-onfailure-select-title")
                        .tooltip(tooltip(form::MCP_ON_FAILURE_TITLE.into()))
                        .child(self.select(Select::McpOnFailure, cx)),
                    c,
                )),
                // The grid's empty third column (agent).
                _ => row.child(div().flex_1()),
            };
            let mut d = div().mt(px(12.)).flex().flex_col().gap(px(8.)).child(row);
            // CC 2.1.354: what unset does (page.tsx:870-878).
            if f.shows_mcp_default_note() {
                // A piece's edge spaces are no-break ones: a flex item drops
                // its edge whitespace, the browser's inline flow keeps it.
                let edge = |t: &str| {
                    let nb = |on: bool| if on { "\u{a0}" } else { "" };
                    format!(
                        "{}{}{}",
                        nb(t.starts_with(' ')),
                        t.trim(),
                        nb(t.ends_with(' '))
                    )
                };
                let mut note = div()
                    .debug_selector(|| "hook-mcp-onfailure-default-note".into())
                    .flex()
                    .flex_wrap()
                    .text_size(px(11.))
                    .text_color(muted);
                for (text, is_code) in form::MCP_DEFAULT_NOTE {
                    note = note.child(if is_code {
                        code(text)
                    } else {
                        div().min_w_0().child(edge(text))
                    });
                }
                let text: String = form::MCP_DEFAULT_NOTE.iter().map(|p| p.0).collect();
                d = d.child(note.test_text(text));
            }
            if f.shows_mcp_block_note() {
                if f.on_failure_ignored() == Some(OnFailureIgnored::Event) {
                    d = d.child(
                        div()
                            .debug_selector(|| "hook-onfailure-event-hint".into())
                            .flex()
                            .flex_wrap()
                            .text_size(px(11.))
                            .text_color(amber)
                            .child("Claude Code ignores\u{a0}")
                            .child(code("onFailure: block"))
                            .child("\u{a0}on\u{a0}")
                            .child(code(f.event))
                            .child(wraps(
                                "\u{a0}\u{2014} a failure here is reported but never blocks.",
                            )),
                    );
                } else {
                    d = d.child(
                        div()
                            .debug_selector(|| "hook-mcp-onfailure-note".into())
                            .flex()
                            .flex_wrap()
                            .text_size(px(11.))
                            .text_color(muted)
                            .child("With\u{a0}")
                            .child(code("block"))
                            .child(wraps(", the tool must answer with a hook's JSON output,\u{a0}"))
                            .child(code("{}"))
                            .child(wraps("\u{a0}or nothing \u{2014} plain text or an image also counts as a failure (except on PreCompact and WorktreeCreate, where text is the answer).")),
                    );
                }
            }
            Some(d)
        };
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let red = step("red-300");
        let save_label = if f.submitting {
            "Saving\u{2026}"
        } else {
            "Save"
        };
        div()
            .debug_selector(|| "hook-form".into())
            .mb(px(16.))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 60.))
            .p(px(16.))
            .child(
                div()
                    .mb(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .child(icon("Webhook", 14., h(c.accent)))
                    .child(
                        div()
                            .debug_selector(|| "hook-form-title".into())
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("Add hook to {} scope", p.scope.label())),
                    ),
            )
            .child(top)
            .child(specific)
            .children(options)
            .when(hooks::if_allowed(f.event), |d| {
                d.child(div().mt(px(12.)).child(field(
                    IF_LABEL,
                    line("if", &i.if_rule, true, IF_LABEL),
                    c,
                )))
            })
            .when_some(f.validity.clone(), |d, v| {
                d.child(
                    div()
                        .debug_selector(|| "hook-form-validity".into())
                        .mt(px(8.))
                        .text_size(px(11.))
                        .text_color(amber)
                        .child(format!("Timeout (seconds): {v}")),
                )
            })
            .when_some(f.error.clone(), |d, e| {
                d.child(
                    div()
                        .debug_selector(|| "hook-form-error".into())
                        .mt(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(step("red-500"), 30.))
                        .bg(a(step("red-500"), 10.))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(11.))
                        .text_color(h(red))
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
                        hit("hook-form-cancel")
                            // page.tsx:778-784: named by its text.
                            .pressable(Role::Button, "Cancel", c.accent)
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
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(
                                    |p| {
                                        p.cancel_add();
                                        Vec::new()
                                    },
                                    cx,
                                )
                            }))
                            .a11y(),
                    )
                    .child(
                        hit("hook-form-save")
                            .rounded(px(6.))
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
                            .child(save_label)
                            // page.tsx:785-791: named by its text;
                            // `disabled={submitting}` (no tab stop). The
                            // ring is the foreground's: the accent's would
                            // not show on the accent button.
                            .clickable_or_disabled(
                                f.submitting,
                                Role::Button,
                                save_label,
                                c.foreground,
                                cx.listener(|this, _, _, cx| this.submit(cx)),
                            ),
                    ),
            )
    }

    /// The remove `confirm()` (`claudius-dialog`).
    fn confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.inputs.as_ref()?.dialog.as_ref()?;
        Some(d.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
            this.act(|p| p.answer_remove(answer.ok()), cx)
        }))
    }
}
