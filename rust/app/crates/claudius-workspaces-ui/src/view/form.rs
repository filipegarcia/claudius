//! [`WorkspaceForm`]: `WorkspaceForm.tsx` on screen over a
//! [`WorkspacesData`], with its [`DirectoryPicker`] (Browse…) and the
//! `ModelPicker` overlay (`WorkspaceForm.tsx:804-820`, `ModelPicker.tsx`).
//! The host draws it over the window and handles its [`FormEvent`]s. The
//! Permission mode and Agent `<select>`s are `claudius-select`'s (U37a);
//! the TS form is no `<form>`, so Enter on a closed one does nothing.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role, scroll, tab_leaves};
use claudius_core::js_string;
use claudius_core::model_id::is_repick_of_current_model;
use claudius_dialog::FocusLoan;
use claudius_gpui_theme::picture::Picture;
use claudius_gpui_theme::resize::{self, Heights, ResizeY};
use claudius_gpui_theme::text_box::{self, TextBox};
use claudius_gpui_theme::{ThemeName, density, fonts};
use claudius_overlays::frame::FrameProps;
use claudius_overlays::{Dismiss, Overlay};
use claudius_select::{self as select, Answer, PageSelect};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, DragMoveEvent, Entity,
    EventEmitter, FocusHandle, Focusable as _, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, PathPromptOptions,
    Pixels, Point, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    anchored, deferred, div, px,
};
use serde_json::Value;

use super::icon_picker::{IconAction, icon_section};
use super::picker::{DirectoryPicker, PickerEvent};
use super::{
    Colors, a, button, checkbox, error_box, h, hit, icon, icon_problem, image_of, input_frame,
    label, read_icon, spinner, step, tag, tooltip,
};
use crate::data::WorkspacesData;
use crate::form::{
    Field, FormModel, MODE_UNSET_LABEL, Out, PERMISSION_MODES, PendingImage, Reply, Toggle,
};
use crate::types::{
    ModelOption, ProbeOption, WorkspaceInfo, find_model_entry, model_matches, needs_model_search,
    shown_in_field,
};

/// What the form asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum FormEvent {
    /// `onCreated(workspace)`: navigate into it.
    Created(Value),
    /// An edit saved.
    Saved(Value),
    /// `onCancel`, also while a request runs: what follows it still comes.
    Cancel,
    /// The save or the image upload failed; the form shows why.
    Failed,
    /// The picker's acknowledged TCC categories, to persist.
    Acked(Vec<String>),
}

enum Text {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

/// The form's `<select>`s (WorkspaceForm.tsx:514, :533).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormSelect {
    /// Permission mode.
    Mode,
    Agent,
}

impl FormSelect {
    /// The trigger's selector; its options are `<it>-<index>`
    /// (`ws-form-mode-3`, the chips' ids from before).
    fn id(self) -> &'static str {
        match self {
            FormSelect::Mode => "ws-form-mode",
            FormSelect::Agent => "ws-form-agent",
        }
    }
}

/// The selects' classes: `px-2 py-1.5 text-xs` (WorkspaceForm.tsx:535,
/// :554).
/// What the sandbox does beside its own options.
const SANDBOX_NOTE: &str = "Sandboxed commands run without asking, and where the sandbox can't start, commands run without it. In Bypass, other domains are reached without asking unless the allow-list is strict. Stricter values in your Claude Code settings win.";

const SELECT_BOX: TextBox = TextBox::XS.pad(8., 6.);

/// The model list's state (`GET /api/models`, ModelPicker.tsx `source="global"`).
#[derive(Default)]
struct Models {
    loading: bool,
    list: Vec<ModelOption>,
    error: Option<String>,
    loaded: bool,
}

/// The "More models" probe state (`GET /api/models/probe`, ModelPicker.tsx:332-358).
#[derive(Default)]
struct ProbeState {
    expanded: bool,
    loading: bool,
    results: Option<Vec<ProbeOption>>,
    error: Option<String>,
}

/// See the module docs.
pub struct WorkspaceForm {
    data: Arc<dyn WorkspacesData>,
    model: FormModel,
    /// Whether the window is at Tailwind's `sm` (640 px) as of this frame.
    sm: bool,
    theme: ThemeName,
    focus: FocusHandle,
    body_focus: FocusHandle,
    /// What had the focus before the first frame took it (GF319).
    loan: Option<FocusLoan>,
    drawn: bool,
    acked: Vec<String>,
    inputs: HashMap<Field, Text>,
    _subscriptions: Vec<Subscription>,
    picker: Option<(Entity<DirectoryPicker>, Subscription)>,
    models: Models,
    /// The open picker's search box, over a long list.
    model_search: Option<Entity<InputState>>,
    probe: ProbeState,
    /// Position of the mouse-down outside that just closed the model picker:
    /// if the trigger's click finishes at the same point, don't re-open it.
    model_picker_closed_at: Option<Point<Pixels>>,
    pending_image: Option<Picture>,
    current_image: Option<Picture>,
    /// The name changed: the letter field shows the re-derived letter on
    /// the next frame.
    letter_stale: bool,
    /// A pick set the root: its field follows on the next frame.
    root_follows: bool,
    mode_select: Option<PageSelect>,
    agent_select: Option<PageSelect>,
    /// The select whose list is open (the browser's state, not the form's).
    select_open: Option<FormSelect>,
    /// The textareas' `resize-y` heights (U14c5a): the network allow-list's,
    /// drawn while Sandbox is on (WorkspaceForm.tsx:651), and the three
    /// under Advanced (:564), in [`area_slot`]'s order. A section that
    /// closes takes its `<textarea>`s with it, so they start over when it
    /// opens again.
    allow_list_height: Heights,
    advanced_heights: Heights,
}

impl EventEmitter<FormEvent> for WorkspaceForm {}

impl WorkspaceForm {
    /// The form for a new workspace (`initial: None`) or an edit, with the
    /// stored TCC acknowledgments for its picker.
    pub fn new(
        data: Arc<dyn WorkspacesData>,
        initial: Option<WorkspaceInfo>,
        acked: Vec<String>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        let (model, outs) = FormModel::new(initial);
        let mut f = WorkspaceForm {
            data,
            model,
            sm: true,
            theme,
            focus: cx.focus_handle(),
            body_focus: cx.focus_handle(),
            loan: None,
            drawn: false,
            acked,
            inputs: HashMap::new(),
            _subscriptions: Vec::new(),
            picker: None,
            models: Models::default(),
            model_search: None,
            probe: ProbeState::default(),
            model_picker_closed_at: None,
            pending_image: None,
            current_image: None,
            letter_stale: false,
            root_follows: false,
            mode_select: None,
            agent_select: None,
            select_open: None,
            allow_list_height: Heights::default(),
            advanced_heights: Heights::default(),
        };
        f.run(outs, cx);
        f
    }

    /// The Permission mode (`""` then [`PERMISSION_MODES`]) and Agent
    /// (`""` then [`FormModel::agent_options`]) values, in order.
    fn select_values(&self, which: FormSelect) -> Vec<String> {
        let rest: Vec<String> = match which {
            FormSelect::Mode => PERMISSION_MODES.iter().map(|m| m.to_string()).collect(),
            FormSelect::Agent => self.model.agent_options(),
        };
        std::iter::once(String::new()).chain(rest).collect()
    }

    /// A select's answer: its list opened or closed, or an option picked
    /// (`setDefaultMode` / `setDefaultAgent`; the list closes). Enter on a
    /// closed one does nothing: the form is no `<form>`.
    pub fn select_answer(&mut self, which: FormSelect, answer: Answer, cx: &mut Context<Self>) {
        match answer {
            Answer::Open => self.select_open = Some(which),
            Answer::Close => {
                if self.select_open == Some(which) {
                    self.select_open = None;
                }
            }
            Answer::Pick(i) => {
                if self.select_open == Some(which) {
                    self.select_open = None;
                }
                if let Some(v) = self.select_values(which).into_iter().nth(i) {
                    match which {
                        FormSelect::Mode => self.model.default_mode = v,
                        FormSelect::Agent => self.model.default_agent = v,
                    }
                }
            }
            Answer::Submit => {}
        }
        cx.notify();
    }

    /// The select whose list is open.
    pub fn select_open(&self) -> Option<FormSelect> {
        self.select_open
    }

    /// Focus a select's trigger (the tests and the screenshots).
    pub fn focus_select(&self, which: FormSelect, window: &mut Window, cx: &mut gpui_kit::App) {
        let s = match which {
            FormSelect::Mode => self.mode_select.as_ref(),
            FormSelect::Agent => self.agent_select.as_ref(),
        };
        if let Some(s) = s {
            s.focus(window, cx);
        }
    }

    fn sync_selects(&mut self, cx: &mut Context<Self>) {
        let open = self.select_open;
        let spec = |this: &Self, which: FormSelect, labels: Vec<String>| {
            let values = this.select_values(which);
            let current = match which {
                FormSelect::Mode => &this.model.default_mode,
                FormSelect::Agent => &this.model.default_agent,
            };
            select::Spec::new(
                select::Ids::new(which.id()).options(which.id()),
                labels,
                values.iter().position(|v| v == current),
            )
            .keys((0..values.len()).map(|i| i.to_string()))
            // Its `<label>` (`Field`, WorkspaceForm.tsx:513, :532).
            .label(match which {
                FormSelect::Mode => "Permission mode",
                FormSelect::Agent => "Agent",
            })
            .open(open == Some(which))
            // `px-2 py-1.5 text-xs` (WorkspaceForm.tsx:535, :554): Chromium
            // draws them 32 px tall, 2 px over the fields with those
            // classes, their 16 px line centred and their text 13 px in
            // (U21p13n1).
            .look(select::Look {
                height: Some(SELECT_BOX.select_height()),
                ..select::Look::default()
            })
            .line_height(SELECT_BOX.select_line())
            .text_inset(text_box::SELECT_INNER_X)
        };
        let mode_labels = std::iter::once(MODE_UNSET_LABEL.to_owned())
            .chain(PERMISSION_MODES.iter().map(|m| m.to_string()))
            .collect();
        let agent_labels = std::iter::once("(default agent)".to_owned())
            .chain(self.model.agent_options())
            .collect();
        let mode = spec(self, FormSelect::Mode, mode_labels);
        let agent = spec(self, FormSelect::Agent, agent_labels);
        select::sync(&mut self.mode_select, Some(mode), cx);
        select::sync(&mut self.agent_select, Some(agent), cx);
    }

    fn form_select(&self, which: FormSelect, cx: &mut Context<Self>) -> AnyElement {
        let s = match which {
            FormSelect::Mode => self.mode_select.as_ref(),
            FormSelect::Agent => self.agent_select.as_ref(),
        };
        match s {
            Some(s) => s.render(self.theme, cx, move |this: &mut Self, a, _, cx| {
                this.select_answer(which, a, cx)
            }),
            None => div().into_any_element(),
        }
    }

    pub fn model(&self) -> &FormModel {
        &self.model
    }

    pub fn picker(&self) -> Option<Entity<DirectoryPicker>> {
        self.picker.as_ref().map(|(p, _)| p.clone())
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            if let Some((p, _)) = &self.picker {
                p.update(cx, |p, cx| p.set_theme(theme, cx));
            }
            cx.notify();
        }
    }

    /// The workspace's uploaded icon (edit), for the Image preview.
    pub fn set_current_image(&mut self, image: Option<Picture>, cx: &mut Context<Self>) {
        self.current_image = image;
        cx.notify();
    }

    /// Runs `f` on the model and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut FormModel) -> Vec<Out>, cx: &mut Context<Self>) {
        let outs = f(&mut self.model);
        self.run(outs, cx);
        cx.notify();
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        for out in outs {
            match out {
                Out::LoadAgents { generation, cwd } => {
                    let fut = self.data.agent_names(&cwd);
                    cx.spawn(async move |this, cx| {
                        let names = fut.await;
                        this.update(cx, |this, cx| {
                            this.model.agents_loaded(generation, names);
                            cx.notify();
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Submit(input) => {
                    let fut = match &self.model.initial {
                        None => self.data.create(&input),
                        Some(w) => {
                            let id = w.id.clone();
                            let update = self.data.update(&id, input.to_json());
                            let mut saved = input.to_json();
                            if let Some(m) = saved.as_object_mut() {
                                m.insert("id".into(), id.into());
                            }
                            Box::pin(async move {
                                if update.await {
                                    Reply::Ok(saved)
                                } else {
                                    Reply::Failed("save failed".into())
                                }
                            })
                        }
                    };
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            this.act(|m| m.submit_settled(reply), cx);
                            this.tell_failure(cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::UploadIcon { id, bytes } => {
                    let fut = self.data.upload_icon(&id, bytes);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            this.act(|m| m.upload_settled(ok), cx);
                            this.tell_failure(cx);
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Created(ws) => self.done(FormEvent::Created(ws), cx),
                Out::Saved(ws) => self.done(FormEvent::Saved(ws), cx),
                Out::Cancel => self.done(FormEvent::Cancel, cx),
            }
        }
    }

    /// The form closes: its host drops it.
    fn done(&mut self, ev: FormEvent, cx: &mut Context<Self>) {
        if let Some(loan) = self.loan.take() {
            loan.give_back_later(cx);
            // Shown again after a failure, it takes the keyboard again.
            self.drawn = false;
        }
        cx.emit(ev);
    }

    fn tell_failure(&mut self, cx: &mut Context<Self>) {
        if !self.model.submitting && self.model.error.is_some() {
            cx.emit(FormEvent::Failed);
        }
    }

    /// What a one-line field shows.
    pub fn line_text(&self, field: Field, cx: &App) -> Option<String> {
        match self.inputs.get(&field)? {
            Text::Line(i) => Some(i.read(cx).value().to_string()),
            Text::Area(_) => None,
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
        match self.inputs.get(&field) {
            Some(Text::Line(i)) => {
                let t = text.to_owned();
                i.update(cx, |s, cx| s.set_value(t, window, cx));
            }
            Some(Text::Area(i)) => {
                let t = text.to_owned();
                i.update(cx, |s, cx| s.set_value(t, window, cx));
            }
            None => {}
        }
        let t = text.to_owned();
        self.act(|m| m.set_field(field, &t), cx);
        // The letter field follows a name the form re-derived.
        self.sync_letter(window, cx);
    }

    /// Save.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        if self.model.save_disabled() {
            return;
        }
        self.act(FormModel::submit, cx);
    }

    /// The ✕, Escape, the backdrop, Cancel.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        let out = self.model.close();
        self.run(vec![out], cx);
    }

    /// An image picked (the file dialog's, or a test's). One Save would
    /// refuse leaves the icon as it was (GF320).
    pub fn pick_image(&mut self, bytes: Vec<u8>, name: &str, cx: &mut Context<Self>) {
        if let Some(why) = icon_problem(&bytes) {
            return self.refuse_image(why.into(), cx);
        }
        self.model.error = None;
        self.pending_image = image_of(&bytes, cx);
        let img = PendingImage {
            bytes,
            name: name.to_owned(),
        };
        self.act(
            |m| {
                m.icon.pick_image(img);
                Vec::new()
            },
            cx,
        );
    }

    /// Browse…: the directory picker over the form.
    pub fn open_picker(&mut self, cx: &mut Context<Self>) {
        self.model.show_picker = true;
        let initial = Some(self.model.root_path.clone()).filter(|r| !r.is_empty());
        let picker = cx.new(|cx| {
            DirectoryPicker::new(
                self.data.clone(),
                initial,
                self.acked.clone(),
                self.theme,
                cx,
            )
        });
        let sub = cx.subscribe(
            &picker,
            |this: &mut Self, _, ev: &PickerEvent, cx| match ev {
                PickerEvent::Pick(p) => {
                    let p = p.clone();
                    this.picker = None;
                    this.act(|m| m.pick_root(&p), cx);
                    this.root_follows = true;
                }
                PickerEvent::Cancel => {
                    this.picker = None;
                    this.model.show_picker = false;
                    cx.notify();
                }
                PickerEvent::Acked(v) => {
                    this.acked = v.clone();
                    cx.emit(FormEvent::Acked(v.clone()));
                }
            },
        );
        self.picker = Some((picker, sub));
        cx.notify();
    }

    /// Opens the ModelPicker overlay (reading `/api/models` once).
    pub fn open_model_picker(&mut self, cx: &mut Context<Self>) {
        self.model.show_model_picker = true;
        if !self.models.loaded && !self.models.loading {
            self.models.loading = true;
            self.models.error = None;
            let fut = self.data.models();
            cx.spawn(async move |this, cx| {
                let r = fut.await;
                this.update(cx, |this, cx| {
                    this.models.loading = false;
                    // A failed list is asked for again at the next opening,
                    // as the web's picker asks at every one.
                    this.models.loaded = r.is_ok();
                    match r {
                        Ok(list) => {
                            this.models.list = list;
                        }
                        Err(e) => {
                            this.models.error = Some(e);
                            this.models.list.clear();
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// Closes the ModelPicker overlay (resetting transient probe state as
    /// `ModelPicker` unmounts).
    pub fn close_model_picker(&mut self, cx: &mut Context<Self>) {
        if self.model.show_model_picker {
            self.model.show_model_picker = false;
            self.probe = ProbeState::default();
            cx.notify();
        }
    }

    /// The search box of the open picker: made empty and focused, as the TS's
    /// mounts with `autoFocus`; a closed picker hands the focus back.
    fn sync_model_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.model.show_model_picker || !needs_model_search(self.models.list.len()) {
            if let Some(i) = self.model_search.take()
                && i.focus_handle(cx).is_focused(window)
            {
                window.focus(&self.body_focus, cx);
            }
        } else if self.model_search.is_none() {
            let i = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Search models")
                    .placeholder_color(claudius_gpui_theme::placeholder_muted(100.))
            });
            i.update(cx, |i, cx| i.focus(window, cx));
            cx.observe(&i, |_, _, cx| cx.notify()).detach();
            self.model_search = Some(i);
        }
    }

    /// The Model button: opens (reading `/api/models` once) or closes the
    /// ModelPicker overlay.
    pub fn toggle_model_picker(&mut self, cx: &mut Context<Self>) {
        self.model_picker_closed_at = None;
        if self.model.show_model_picker {
            self.close_model_picker(cx);
        } else {
            self.open_model_picker(cx);
        }
    }

    fn on_model_trigger_click(
        &mut self,
        ev: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(pos) = self.model_picker_closed_at.take() {
            let d = pos - ev.position();
            if d.x.abs() < px(10.) && d.y.abs() < px(10.) {
                return;
            }
        }
        self.toggle_model_picker(cx);
        if self.model.show_model_picker && !self.body_focus.contains_focused(window, cx) {
            window.focus(&self.body_focus, cx);
        }
    }

    fn pick_model(&mut self, value: &str, cx: &mut Context<Self>) {
        self.probe = ProbeState::default();
        self.act(
            |m| {
                m.pick_model(value);
                Vec::new()
            },
            cx,
        );
    }

    /// "More models" toggle (`ModelPicker.tsx:528-540`): lazily probes
    /// `/api/models/probe` the first time the section expands while open.
    fn toggle_more_models(&mut self, cx: &mut Context<Self>) {
        self.probe.expanded = !self.probe.expanded;
        if self.probe.expanded
            && self.probe.results.is_none()
            && self.probe.error.is_none()
            && !self.probe.loading
        {
            self.probe.loading = true;
            let fut = self.data.probe_models();
            cx.spawn(async move |this, cx| {
                let r = fut.await;
                this.update(cx, |this, cx| {
                    this.probe.loading = false;
                    if !this.model.show_model_picker {
                        return;
                    }
                    match r {
                        Ok(results) => {
                            this.probe.error = None;
                            this.probe.results = Some(results);
                        }
                        Err(e) => {
                            this.probe.error = Some(e);
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// "Choose image…": the platform's open dialog, the file read off the
    /// UI thread.
    fn choose_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            this.update(cx, |this, cx| match read {
                Ok(bytes) => this.pick_image(bytes, &name, cx),
                Err(why) => this.refuse_image(why, cx),
            })
            .ok();
        })
        .detach();
    }

    fn refuse_image(&mut self, why: String, cx: &mut Context<Self>) {
        self.model.error = Some(why);
        cx.notify();
    }

    fn on_icon(&mut self, action: IconAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            IconAction::Kind(k) => {
                self.model.icon.kind = k;
                cx.notify();
            }
            IconAction::Color(col) => {
                self.model.icon.color = col;
                cx.notify();
            }
            IconAction::ChooseImage => self.choose_image(window, cx),
            IconAction::RemoveImage => {
                self.model.icon.remove_pending();
                self.pending_image = None;
                cx.notify();
            }
        }
    }

    /// The text fields, made on the first frame.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.inputs.is_empty() {
            return;
        }
        let lines: [(Field, &str, bool); 7] = [
            (Field::Name, "Claudius", false),
            (Field::RootPath, "/Users/you/projects/claudius", true),
            (Field::Letter, "", true),
            (Field::Budget, "no cap", false),
            (Field::Fallback, "none (e.g. claude-haiku-4-5)", true),
            (Field::TaskBudget, "no hint", false),
            (Field::MaxTurns, "no cap", false),
        ];
        for (field, placeholder, _) in lines {
            let value = js_string::lossy(self.model.field(field)).into_owned();
            let i = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
                    // `spellCheck={false}` (WorkspaceForm.tsx:603).
                    .spellcheck(field != Field::Fallback)
            });
            let sub = cx.subscribe(&i, move |this: &mut Self, i, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let t = i.read(cx).value().to_string();
                    if js_string::lossy(this.model.field(field)) != t {
                        this.act(|m| m.set_field(field, &t), cx);
                        // The letter box shows what was kept of it, as the
                        // web's does (WorkspaceForm.tsx:405).
                        if matches!(field, Field::Name | Field::Letter) {
                            this.letter_stale = true;
                        }
                    }
                }
            });
            self._subscriptions.push(sub);
            self.inputs.insert(field, Text::Line(i));
        }
        let areas: [(Field, &str, usize); 4] = [
            (
                Field::SandboxDomains,
                "api.github.com\nregistry.npmjs.org",
                3,
            ),
            (
                Field::SysAppend,
                "Extra steering added to every session (e.g. \"Always use TypeScript\"). Distinct from CLAUDE.md.",
                3,
            ),
            (
                Field::PlanInstr,
                "Custom plan-mode workflow steps (used only in plan mode). Empty = default workflow.",
                3,
            ),
            (
                Field::AddlDirs,
                "One absolute path per line \u{2014} extra dirs the agent may access beyond the workspace root.",
                2,
            ),
        ];
        for (field, placeholder, rows) in areas {
            let value = js_string::lossy(self.model.field(field)).into_owned();
            let i = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(rows)
                    .placeholder(placeholder)
                    .default_value(value)
                    // `spellCheck={false}` (WorkspaceForm.tsx:719, 802).
                    .spellcheck(!matches!(field, Field::SandboxDomains | Field::AddlDirs))
            });
            let sub = cx.subscribe(&i, move |this: &mut Self, i, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let t = i.read(cx).value().to_string();
                    if js_string::lossy(this.model.field(field)) != t {
                        this.act(|m| m.set_field(field, &t), cx);
                    }
                }
            });
            self._subscriptions.push(sub);
            self.inputs.insert(field, Text::Area(i));
        }
    }

    /// The letter field shows the model's letter (re-derived from the
    /// name, or cut to two units).
    fn sync_letter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.letter_stale = false;
        if let Some(Text::Line(i)) = self.inputs.get(&Field::Letter) {
            let want = shown_in_field(&self.model.icon.letter);
            if i.read(cx).value().as_ref() != want {
                i.update(cx, |s, cx| s.set_value(want, window, cx));
            }
        }
        if self.root_follows {
            self.root_follows = false;
            if let Some(Text::Line(i)) = self.inputs.get(&Field::RootPath) {
                let want = shown_in_field(&self.model.root_path);
                if i.read(cx).value().as_ref() != want {
                    i.update(cx, |s, cx| s.set_value(want, window, cx));
                }
            }
        }
    }

    fn line(&self, field: Field, c: &Colors, mono: bool, cx: &mut Context<Self>) -> AnyElement {
        let sel = format!("ws-form-{}", field_slug(field));
        let name = field_name(field);
        // (Tab's focus scrolls a field's frame into view, U22k2e.)
        match self.inputs.get(&field) {
            // `px-2 py-1.5 [font-mono] text-xs` (WorkspaceForm.tsx:356,
            // :594-628), the name's `px-2 py-1.5 text-sm` (:347): the frame
            // draws the box around a bare line (U21p13n).
            Some(Text::Line(i)) => scroll::field(
                input_frame(sel, c)
                    .px(px(8.))
                    .py(px(6.))
                    .when(mono, |d| d.font_family(fonts::MONO))
                    .child(
                        match (field, mono) {
                            (Field::Name, _) => TextBox::SM,
                            (_, true) => TextBox::XS.mono(),
                            (_, false) => TextBox::XS,
                        }
                        .bare(Input::new(i).when_some(name, |i, name| i.aria_label(name))),
                    ),
            )
            .into_any_element(),
            // Tab and Shift-Tab leave the field, as the `<textarea>`s
            // (WorkspaceForm.tsx:659, :724, :733, :742), and stay in the
            // dialog (U22i1).
            // `resize-y` (Tailwind's preflight gives every `<textarea>`
            // `resize: vertical`): the corner drags the box's height
            // (U14c5a).
            Some(Text::Area(i)) => {
                let (_, font, line, _) = area_metrics(field);
                let corner = format!("{sel}-resize");
                scroll::field(
                    tab_leaves(input_frame(sel, c))
                        .relative()
                        .h(px(self.area_height(field)))
                        .when(mono, |d| d.font_family(fonts::MONO))
                        .child(
                            Textarea::new(i)
                                .h_full()
                                .text_size(px(font))
                                .line_height(px(line))
                                .when_some(name, |i, name| i.aria_label(name)),
                        )
                        .child(resize::resizer(corner).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _, _| {
                                this.press_area_resizer(field, f32::from(e.position.y))
                            }),
                        )),
                )
                .into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    /// Textarea `field`'s height: [`area_px`] until a drag of its corner
    /// (U14c5a).
    pub fn area_height(&self, field: Field) -> f32 {
        let default = area_px(field);
        match area_slot(field) {
            Some((true, ix)) => self.allow_list_height.height(ix, default),
            Some((false, ix)) => self.advanced_heights.height(ix, default),
            None => default,
        }
    }

    /// Textarea `field`'s editor (none for a one-line field, or before the
    /// first frame).
    pub fn area(&self, field: Field) -> Option<&Entity<TextareaState>> {
        match self.inputs.get(&field)? {
            Text::Area(i) => Some(i),
            Text::Line(_) => None,
        }
    }

    /// A press on textarea `field`'s resizer at `y`: a drag starts there.
    ///
    /// The press before it is over: a mouse-up can't say so, since GPUI
    /// calls `capture_any_mouse_up` only while the element is hovered
    /// (gpui-pre 0.3.12 `elements/div.rs:236`) and the dialog covers the
    /// root, so a press left in the other [`Heights`] would move its box
    /// too.
    fn press_area_resizer(&mut self, field: Field, y: f32) {
        self.allow_list_height.release();
        self.advanced_heights.release();
        let default = area_px(field);
        match area_slot(field) {
            Some((true, ix)) => self.allow_list_height.press(ix, y, default),
            Some((false, ix)) => self.advanced_heights.press(ix, y, default),
            None => {}
        }
    }

    /// The textareas of a closed section are gone: the next ones start at
    /// their own height.
    fn forget_closed_areas(&mut self) {
        if !self.model.show_advanced {
            self.advanced_heights = Heights::default();
        }
        if !self.model.show_advanced || !self.model.sandbox {
            self.allow_list_height = Heights::default();
        }
    }
}

/// Where textarea `field`'s height lives: the allow-list's [`Heights`]
/// (`true`) or Advanced's, and its index there. None for a one-line field.
fn area_slot(field: Field) -> Option<(bool, usize)> {
    match field {
        Field::SandboxDomains => Some((true, 0)),
        Field::SysAppend => Some((false, 0)),
        Field::PlanInstr => Some((false, 1)),
        Field::AddlDirs => Some((false, 2)),
        _ => None,
    }
}

/// A textarea's `rows`, font size, line height and vertical padding:
/// - the network allow-list (WorkspaceForm.tsx:659): `rows={3}`, `py-1`
///   and `text-[11px]`, which sets no line height, so its lines take the
///   `text-xs` ratio of the `<div>` around it (:651; 4/3, through the
///   preflight's `font: inherit`): 11 x 4/3 px (GPUI's editor draws them
///   on whole pixels, 15 px; the box keeps the TS's height);
/// - System prompt append and Plan-mode instructions (:724, :733):
///   `rows={3}`, `py-1.5`, `text-xs` (16 px lines);
/// - Additional directories (:742): `rows={2}`, the same.
fn area_metrics(field: Field) -> (f32, f32, f32, f32) {
    match field {
        Field::SandboxDomains => (3., 11., 11. * 4. / 3., 4.),
        Field::AddlDirs => (2., 12., 16., 6.),
        _ => (3., 12., 16., 6.),
    }
}

/// Textarea `field`'s height until a drag of its corner (U14c5a), as
/// Chromium sizes a `<textarea>`: its `rows` lines, its vertical padding
/// and a 1 px border ([`area_metrics`]).
pub fn area_px(field: Field) -> f32 {
    let (rows, _, line, pad) = area_metrics(field);
    rows * line + 2. * pad + 2.
}

/// A field's accessible name: its `Field` `<label>` (WorkspaceForm.tsx:324,
/// :332, :567-601, :723-741). The letter field (:385) and the network
/// allow-list (:659, under a `<div>`, not a `<label>`) have none.
fn field_name(f: Field) -> Option<&'static str> {
    match f {
        Field::Name => Some("Name"),
        Field::RootPath => Some("Root folder (absolute path)"),
        Field::Budget => Some("Spend cap (USD)"),
        Field::Fallback => Some("Fallback model"),
        Field::TaskBudget => Some("Token budget (soft)"),
        Field::MaxTurns => Some("Max turns"),
        Field::SysAppend => Some("System prompt append"),
        Field::PlanInstr => Some("Plan-mode instructions"),
        Field::AddlDirs => Some("Additional directories"),
        Field::Letter | Field::SandboxDomains => None,
    }
}

fn field_slug(f: Field) -> &'static str {
    match f {
        Field::Name => "name",
        Field::RootPath => "root",
        Field::Letter => "letter",
        Field::Budget => "budget",
        Field::Fallback => "fallback",
        Field::TaskBudget => "task-budget",
        Field::MaxTurns => "max-turns",
        Field::SandboxDomains => "sandbox-domains",
        Field::SysAppend => "sys-append",
        Field::PlanInstr => "plan-instr",
        Field::AddlDirs => "addl-dirs",
    }
}

/// `Field`: an uppercase label over its control.
fn field(label_text: &str, control: impl IntoElement, c: &Colors) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(label(label_text, c))
        .child(control)
}

impl Render for WorkspaceForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sm = density::is_sm(window.viewport_size().width);
        if !self.drawn {
            self.drawn = true;
            self.loan = Some(FocusLoan::take(&self.focus, window, cx));
        }
        self.ensure_inputs(window, cx);
        self.forget_closed_areas();
        if self.letter_stale || self.root_follows {
            self.sync_letter(window, cx);
        }
        self.sync_selects(cx);
        self.sync_model_search(window, cx);
        let c = Colors::of(self.theme);
        let this = cx.entity().downgrade();
        let on_close: claudius_overlays::view::frame::Handler = Rc::new(move |_, cx| {
            this.update(cx, |f, cx| f.close(cx)).ok();
        });
        let body = div()
            .flex()
            .flex_col()
            .track_focus(&self.body_focus)
            // ModelPicker.tsx:233-235: Escape closes only the ModelPicker
            // overlay while it is open (never the WorkspaceForm underneath).
            // Intercept `overlay::Dismiss` (bound to Escape in `ClaudiusOverlay`)
            // as well as raw Escape keydown.
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| {
                if this.model.show_model_picker {
                    this.close_model_picker(cx);
                } else {
                    cx.propagate();
                }
            }))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                if this.model.show_model_picker
                    && ev.keystroke.key == "escape"
                    && !ev.keystroke.modifiers.modified()
                {
                    this.close_model_picker(cx);
                    cx.stop_propagation();
                }
            }))
            .child(self.fields(&c, window, cx))
            .child(self.footer(&c, cx));
        let frame = Overlay::new("ws-form", FrameProps::with_width(520.), c.frame(), on_close)
            .title(self.model.title())
            .subtitle("Workspace")
            .track_focus(&self.focus)
            .child(body)
            .render(window, cx);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            // A textarea corner's drag follows the pointer anywhere
            // (U14c5a). GPUI sends it only while the drag is on, and drops
            // the drag at the mouse-up.
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeY>, _, cx| {
                let y = f32::from(e.event.position.y);
                // Both: only the pressed one moves.
                if this.allow_list_height.drag(y) | this.advanced_heights.drag(y) {
                    cx.notify();
                }
            }))
            .child(frame)
            .when_some(self.picker.as_ref(), |d, (p, _)| d.child(p.clone()))
    }
}

impl WorkspaceForm {
    fn fields(&self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        let (muted, fg, panel, panel_2) = (h(c.muted), h(c.foreground), h(c.panel), h(c.panel_2));
        let root_row = div()
            .flex()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.line(Field::RootPath, c, true, cx)),
            )
            .child(
                hit("ws-form-browse")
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
                    .child(icon("FolderOpen", 12., fg))
                    .child("Browse\u{2026}")
                    .tooltip(super::tooltip("Browse for folder".into()))
                    // WorkspaceForm.tsx:340-347: named by its text, the
                    // `title` describes it.
                    .pressable(Role::Button, "Browse\u{2026}", c.accent)
                    .aria_description("Browse for folder")
                    .on_click(cx.listener(|this, _, _, cx| this.open_picker(cx)))
                    .a11y(),
            );
        let this = cx.entity().downgrade();
        let on_icon: super::icon_picker::OnIcon = Rc::new(move |a, window, cx| {
            this.update(cx, |f, cx| f.on_icon(a, window, cx)).ok();
        });
        let letter = match self.inputs.get(&Field::Letter) {
            Some(Text::Line(i)) => Some(i),
            _ => None,
        };
        let icon_block = icon_section(
            &m.icon,
            letter,
            self.pending_image.clone(),
            self.current_image.clone(),
            c,
            on_icon,
        );
        // The Model field: trigger button + anchored ModelPicker overlay
        // (WorkspaceForm.tsx:483-512, :804-820; ModelPicker.tsx).
        let model_button = hit("ws-form-model")
            .flex()
            .w_full()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(panel_2)
            .px(px(8.))
            .py(px(6.))
            .font_family(fonts::MONO)
            // `text-xs`: 12 px on its 16 px line, the button 30 px, 2 px
            // under the Permission mode `<select>` beside it (U21p13n1).
            .text_size(px(12.))
            .line_height(px(SELECT_BOX.line))
            .cursor_pointer()
            .hover(move |d| d.bg(panel))
            .child(icon("CircuitBoard", 12., h(c.accent)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(m.default_model.is_empty(), |d| d.text_color(muted))
                    .child(m.model_label().to_owned()),
            )
            .child(icon(
                if m.show_model_picker {
                    "ChevronUp"
                } else {
                    "ChevronDown"
                },
                12.,
                muted,
            ))
            // WorkspaceForm.tsx:488-511: a `<button aria-expanded>` in the
            // "Model" `<label>`, which names it (a label names the button
            // it wraps, before the button's own text).
            .pressable(Role::Button, "Model", c.accent)
            .disclosure(m.show_model_picker)
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                this.on_model_trigger_click(ev, window, cx);
            }))
            .a11y();
        let model_picker = m
            .show_model_picker
            .then(|| self.model_picker(c, window, cx));
        let mode_row = self.form_select(FormSelect::Mode, cx);
        let agent_row = self.form_select(FormSelect::Agent, cx);
        let advanced_toggle = hit("ws-form-advanced")
            .mt(px(8.))
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(10.))
            .text_color(muted)
            .cursor_pointer()
            .hover(move |d| d.text_color(fg))
            .child(icon(
                if m.show_advanced {
                    "ChevronDown"
                } else {
                    "ChevronRight"
                },
                12.,
                muted,
            ))
            .child("ADVANCED")
            // WorkspaceForm.tsx:551-563: `aria-expanded`; the text is
            // "Advanced" (`uppercase` is CSS).
            .pressable(Role::Button, "Advanced", c.accent)
            .disclosure(m.show_advanced)
            .on_click(cx.listener(|this, _, _, cx| {
                this.model.show_advanced = !this.model.show_advanced;
                cx.notify();
            }))
            .a11y();
        let defaults = div()
            .child(label("Defaults for new sessions", c))
            .child(
                density::stack_below_sm(div().flex().gap(px(8.)), self.sm)
                    .child(field(
                        "Model",
                        div().relative().child(model_button).children(model_picker),
                        c,
                    ))
                    .child(field("Permission mode", mode_row, c)),
            )
            .child(div().mt(px(8.)).child(field("Agent", agent_row, c)))
            .child(advanced_toggle)
            .when(m.show_advanced, |d| d.child(self.advanced(c, cx)))
            .child(
                div()
                    .mt(px(8.))
                    .text_size(px(10.))
                    .text_color(muted)
                    .child("Apply only to new sessions. An explicit per-session override still wins. Setting an agent also applies its own model."),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(16.))
            .py(px(16.))
            .child(field("Name", self.line(Field::Name, c, false, cx), c))
            .child(field("Root folder (absolute path)", root_row, c))
            .child(icon_block)
            .child(defaults)
            .when_some(m.error.as_ref(), |d, e| {
                d.child(error_box("ws-form-error", e, 11.))
            })
            .into_any_element()
    }

    /// The floating `ModelPicker` overlay (`WorkspaceForm.tsx:804-820`,
    /// `ModelPicker.tsx`: `source="global"`, `showInherit`).
    fn model_picker(&self, c: &Colors, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let picker_scroll = scroll::area_handle("ws-model-picker-scroll", window, cx);
        let (muted, fg, panel_2, accent) = (h(c.muted), h(c.foreground), h(c.panel_2), h(c.accent));
        let mut panel = tag(div(), "model-picker-panel")
            .id("model-picker-panel")
            .role(Role::Dialog)
            .aria_label("Model and effort picker")
            .occlude()
            // `Math.max(rect.width, 280)`: the field is never that wide.
            .w(px(280.))
            // `max-h-[70vh]` (ModelPicker.tsx).
            .max_h(window.viewport_size().height * 0.7)
            .overflow_y_scroll()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .py(px(4.))
            .text_size(px(12.))
            .line_height(px(16.))
            .shadow_lg()
            // ModelPicker.tsx:371-376: header ("Model" with Cpu icon).
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .border_b_1()
                    .border_color(a(c.border, 60.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(icon("Cpu", 12., accent))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted)
                            .child("MODEL"),
                    ),
            );

        if self.models.loading {
            // ModelPicker.tsx:378-383.
            panel = panel.child(
                tag(div(), "model-picker-loading")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(16.))
                    .text_color(muted)
                    .child(spinner(12., muted, "ws-form-model-spin"))
                    .child("Loading models\u{2026}"),
            );
        } else if let Some(err) = &self.models.error {
            // ModelPicker.tsx:385-390.
            panel = panel.child(
                tag(div(), "ws-form-model-error")
                    .px(px(12.))
                    .py(px(12.))
                    .text_color(muted)
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child("Couldn't load models"),
                    )
                    .child(div().mt(px(4.)).text_size(px(10.)).child(err.clone())),
            );
        } else if self.models.list.is_empty() {
            // ModelPicker.tsx:392-394.
            panel = panel.child(
                tag(div(), "model-picker-empty")
                    .px(px(12.))
                    .py(px(12.))
                    .text_color(muted)
                    .child("No models available."),
            );
        } else {
            // ModelPicker.tsx:396-513: `role="listbox" aria-label="Available models"`.
            let current = &self.model.default_model;
            let active_idx = find_model_entry(&self.models.list, current);
            let inherit_selected = current.is_empty();
            // ModelPicker.tsx:405-425: over a long list, the search box.
            let mut query = String::new();
            if let Some(search) = &self.model_search {
                query = search.read(cx).value().to_string();
                let field =
                    tag(div(), "model-picker-search")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(panel_2)
                        .px(px(8.))
                        .py(px(4.))
                        .child(icon("Search", 12., muted))
                        .child(div().flex_1().min_w_0().child(
                            TextBox::PX11.bare(Input::new(search).aria_label("Search models")),
                        ));
                panel = panel.child(
                    div()
                        .border_b_1()
                        .border_color(a(c.border, 60.))
                        .px(px(12.))
                        .py(px(8.))
                        .child(field),
                );
            }
            let inherit_sub = "Use whatever the host CLI picks. New sessions can still override.";
            let mut list = tag(div(), "ws-form-model-list")
                .id("ws-form-model-list")
                .role(Role::ListBox)
                .aria_label("Available models")
                .flex()
                .flex_col()
                .py(px(4.));

            // ModelPicker.tsx:398-432: `showInherit` entry.
            list = list.child(
                hit("ws-form-model-inherit")
                    .flex()
                    .w_full()
                    .items_start()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .cursor_pointer()
                    .when(inherit_selected, |d| {
                        d.bg(a(c.panel_2, 40.)).hover(move |d| d.bg(panel_2))
                    })
                    .when(!inherit_selected, |d| d.hover(|d| d.bg(a(c.panel_2, 60.))))
                    .child(div().mt(px(2.)).flex_none().child(icon(
                        "Check",
                        12.,
                        if inherit_selected {
                            accent
                        } else {
                            Hsla::transparent_black()
                        },
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(fg)
                                    .child("Inherit machine default"),
                            )
                            .child(
                                div()
                                    .mt(px(2.))
                                    .truncate()
                                    .text_size(px(10.))
                                    .text_color(muted)
                                    .child(inherit_sub),
                            ),
                    )
                    .pressable(
                        Role::ListBoxOption,
                        format!("Inherit machine default {inherit_sub}"),
                        c.accent,
                    )
                    .aria_selected(inherit_selected)
                    .on_click(cx.listener(|this, _, _, cx| this.pick_model("", cx)))
                    .a11y(),
            );

            // ModelPicker.tsx:433-511: model rows.
            if !self.models.list.iter().any(|m| model_matches(m, &query)) {
                list = list.child(
                    tag(div(), "model-picker-no-match")
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(11.))
                        .text_color(muted)
                        .child("No models match."),
                );
            }
            for (i, mo) in self.models.list.iter().enumerate() {
                if !model_matches(mo, &query) {
                    continue;
                }
                let is_current = active_idx == Some(i);
                // CC 2.1.354: the row the default already is (`opus` for a
                // saved `opus[1m]`) keeps the saved spelling; `onRepick`
                // just closes.
                let repick = is_current && is_repick_of_current_model(&mo.value, Some(current));
                let title = mo.label().to_owned();
                let name = if mo.description.is_empty() {
                    title.clone()
                } else {
                    format!("{title} {}", mo.description)
                };
                let value = mo.value.clone();
                list = list.child(
                    hit(format!("ws-form-model-{i}"))
                        .flex()
                        .w_full()
                        .items_start()
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(8.))
                        .cursor_pointer()
                        .when(is_current, |d| {
                            d.bg(a(c.panel_2, 40.)).hover(move |d| d.bg(panel_2))
                        })
                        .when(!is_current, |d| d.hover(|d| d.bg(a(c.panel_2, 60.))))
                        .child(div().mt(px(2.)).flex_none().child(icon(
                            "Check",
                            12.,
                            if is_current {
                                accent
                            } else {
                                Hsla::transparent_black()
                            },
                        )))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .truncate()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(fg)
                                                .child(title),
                                        )
                                        .when(mo.supports_effort, |d| {
                                            d.child(
                                                div()
                                                    .rounded(px(4.))
                                                    .border_1()
                                                    .border_color(h(c.border))
                                                    .bg(panel_2)
                                                    .px(px(4.))
                                                    .py(px(1.))
                                                    .text_size(px(9.))
                                                    .text_color(muted)
                                                    .child("effort"),
                                            )
                                        })
                                        .when(mo.supports_fast_mode, |d| {
                                            d.child(
                                                div()
                                                    .rounded(px(4.))
                                                    .border_1()
                                                    .border_color(a(step("amber-500"), 30.))
                                                    .bg(a(step("amber-500"), 10.))
                                                    .px(px(4.))
                                                    .py(px(1.))
                                                    .text_size(px(9.))
                                                    .text_color(h(step("amber-200")))
                                                    .child("fast"),
                                            )
                                        }),
                                )
                                .when(!mo.description.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .mt(px(2.))
                                            .truncate()
                                            .text_size(px(10.))
                                            .text_color(muted)
                                            .child(mo.description.clone()),
                                    )
                                })
                                .child(
                                    div()
                                        .mt(px(2.))
                                        .truncate()
                                        .font_family(fonts::MONO)
                                        .text_size(px(9.))
                                        .text_color(a(c.muted, 80.))
                                        .child(mo.value.clone()),
                                ),
                        )
                        .pressable(Role::ListBoxOption, name, c.accent)
                        .aria_selected(is_current)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if repick {
                                this.close_model_picker(cx);
                            } else {
                                this.pick_model(&value, cx);
                            }
                        }))
                        .a11y(),
                );
            }
            panel = panel.child(list.a11y());
        }

        // ModelPicker.tsx:518-608: "More models" collapsible probe section.
        if let Some(more) = self.more_models_section(c, cx) {
            panel = panel.child(more);
        }

        // A control Tab focuses is scrolled into view (U22k2d), as a browser
        // does in ModelPicker.tsx's `overflow-y-auto` panel.
        let panel = panel
            .on_mouse_down_out(cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                if this.model.show_model_picker {
                    this.model_picker_closed_at = Some(ev.position);
                    this.close_model_picker(cx);
                }
            }))
            .scroll_focus_into_view(&picker_scroll);
        // Not TS: in a short window it moves up until its end shows (GF583).
        div()
            .absolute()
            .left_0()
            .top_full()
            .mt(px(4.))
            .child(
                deferred(anchored().snap_to_window_with_margin(px(8.)).child(panel))
                    .with_priority(1),
            )
            .into_any_element()
    }

    fn more_models_section(&self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let extra: Vec<&ProbeOption> = self
            .probe
            .results
            .iter()
            .flatten()
            .filter(|r| !self.models.list.iter().any(|m| m.value == r.value))
            .collect();
        // ModelPicker.tsx:524: hide once the probe returned nothing extra and no error.
        if self.probe.results.is_some() && extra.is_empty() && self.probe.error.is_none() {
            return None;
        }
        let (muted, fg, accent) = (h(c.muted), h(c.foreground), h(c.accent));
        let probing =
            self.probe.expanded && self.probe.results.is_none() && self.probe.error.is_none();
        let mut section = div().border_t_1().border_color(a(c.border, 60.)).child(
            hit("ws-form-model-more")
                .flex()
                .w_full()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .py(px(8.))
                .cursor_pointer()
                .hover(|d| d.bg(a(c.panel_2, 40.)))
                .child(icon(
                    if self.probe.expanded {
                        "ChevronDown"
                    } else {
                        "ChevronRight"
                    },
                    12.,
                    muted,
                ))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .child("More models"),
                )
                .when(probing, |d| {
                    d.child(
                        div()
                            .ml_auto()
                            .child(spinner(12., muted, "ws-form-probe-spin")),
                    )
                })
                .pressable(Role::Button, "More models", c.accent)
                .disclosure(self.probe.expanded)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_more_models(cx)))
                .a11y(),
        );
        if self.probe.expanded {
            let mut body = div().px(px(12.)).pb(px(12.));
            if probing {
                body = body.child(
                    div()
                        .text_size(px(10.))
                        .text_color(muted)
                        .child("Testing availability\u{2026} this takes a few seconds."),
                );
            }
            if let Some(err) = &self.probe.error {
                body = body.child(
                    tag(div(), "ws-form-model-probe-error")
                        .text_size(px(10.))
                        .text_color(h(step("amber-300")))
                        .child(err.clone()),
                );
            }
            if self.probe.results.is_some() {
                let mut rows = div().mt(px(4.)).flex().flex_col().gap(px(2.));
                for (i, r) in extra.iter().enumerate() {
                    let is_current = r.value == self.model.default_model;
                    let status_icon = if is_current {
                        icon("Check", 12., accent)
                    } else if r.ok {
                        icon("Check", 12., h(step("emerald-400")))
                    } else {
                        icon("X", 12., h(step("red-400")))
                    };
                    let label = r.label().to_owned();
                    let value = r.value.clone();
                    let row = hit(format!("ws-form-model-probe-{i}"))
                        .flex()
                        .w_full()
                        .items_start()
                        .gap(px(8.))
                        .rounded(px(4.))
                        .px(px(8.))
                        .py(px(6.))
                        .when(r.ok && !is_current, |d| {
                            d.cursor_pointer().hover(|d| d.bg(a(c.panel_2, 60.)))
                        })
                        .when(is_current, |d| d.cursor_pointer().bg(a(c.panel_2, 40.)))
                        .when(!r.ok, |d| d.opacity(0.5))
                        .child(div().mt(px(2.)).flex_none().child(status_icon))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .child(label.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(fonts::MONO)
                                        .text_size(px(9.))
                                        .text_color(a(c.muted, 80.))
                                        .child(r.value.clone()),
                                )
                                .when(!r.ok, |d| {
                                    d.when_some(r.error.as_ref(), |d, e| {
                                        d.child(
                                            div()
                                                .truncate()
                                                .text_size(px(9.))
                                                .text_color(a(step("red-300"), 80.))
                                                .child(e.clone()),
                                        )
                                    })
                                }),
                        );
                    // `<button disabled={!r.ok}>` (ModelPicker.tsx:603).
                    let row = row
                        .when(!r.ok, |row| {
                            let tip = r
                                .error
                                .clone()
                                .unwrap_or_else(|| "Not available".to_owned());
                            row.tooltip(tooltip(tip))
                        })
                        .clickable_or_disabled(
                            !r.ok,
                            Role::Button,
                            label,
                            c.accent,
                            cx.listener(move |this, _, _, cx| this.pick_model(&value, cx)),
                        );
                    rows = rows.child(row);
                }
                body = body.child(rows);
            }
            body = body.child(
                div()
                    .mt(px(8.))
                    .text_size(px(9.))
                    .text_color(a(c.muted, 70.))
                    .child("Pinned versions bypass alias resolution. Availability depends on your plan."),
            );
            section = section.child(body);
        }
        Some(section.into_any_element())
    }

    fn advanced(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        let muted = h(c.muted);
        let check = |id: &'static str,
                     t: Toggle,
                     text: &'static str,
                     note: &'static str,
                     cx: &mut Context<Self>| {
            let on = m.toggle(t);
            hit(id)
                .mt(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .cursor_pointer()
                .child(checkbox(on, c))
                .child(div().flex_none().child(text))
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(10.))
                        .text_color(muted)
                        .child(note),
                )
                // WorkspaceForm.tsx:614-722: a checkbox in a `<label>`,
                // named by the label's whole text (the title, then the
                // note).
                .pressable(Role::CheckBox, format!("{text} {note}"), c.accent)
                .toggle(on)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = !this.model.toggle(t);
                    this.model.set_toggle(t, next);
                    cx.notify();
                }))
                .a11y()
        };
        let grid = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                density::stack_below_sm(div().flex().gap(px(8.)), self.sm)
                    .child(field(
                        "Spend cap (USD)",
                        self.line(Field::Budget, c, false, cx),
                        c,
                    ))
                    .child(field(
                        "Fallback model",
                        self.line(Field::Fallback, c, true, cx),
                        c,
                    )),
            )
            .child(
                density::stack_below_sm(div().flex().gap(px(8.)), self.sm)
                    .child(field(
                        "Token budget (soft)",
                        self.line(Field::TaskBudget, c, false, cx),
                        c,
                    ))
                    .child(field(
                        "Max turns",
                        self.line(Field::MaxTurns, c, false, cx),
                        c,
                    )),
            );
        let sandbox_extra = m.sandbox.then(|| {
            let logins_disabled = m.sandbox_no_fs;
            let logins_on = m.toggle(Toggle::SandboxLogins);
            let logins_text = "Let sandboxed commands read saved logins";
            let logins_note = if logins_disabled {
                "Already readable without filesystem isolation."
            } else {
                "For git over SSH and cloud CLIs: exposes ~/.ssh, ~/.aws, gcloud, GnuPG and Claude's own sign-in."
            };
            let logins_row = hit("workspace-sandbox-saved-logins")
                .mt(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .when(logins_disabled, |d| d.opacity(0.6))
                .when(!logins_disabled, |d| d.cursor_pointer())
                .child(checkbox(logins_on, c))
                .child(div().flex_none().child(logins_text))
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(10.))
                        .text_color(muted)
                        .child(logins_note),
                )
                .toggle(logins_on)
                // `<input type="checkbox" disabled={defaultSandboxNoFs}>`
                // (WorkspaceForm.tsx:674-681): no Tab stop meanwhile.
                .clickable_or_disabled(
                    logins_disabled,
                    Role::CheckBox,
                    format!("{logins_text} {logins_note}"),
                    c.accent,
                    cx.listener(|this, _, _, cx| {
                        let next = !this.model.toggle(Toggle::SandboxLogins);
                        this.model.set_toggle(Toggle::SandboxLogins, next);
                        cx.notify();
                    }),
                );
            div()
                .ml(px(20.))
                .child(check(
                    "ws-form-sandbox-nofs",
                    Toggle::SandboxNoFs,
                    "Skip filesystem isolation",
                    "Keeps network egress control; commands see the real filesystem.",
                    cx,
                ))
                .child(logins_row)
                .child(check(
                    "workspace-sandbox-new-repos",
                    Toggle::SandboxNewRepos,
                    "Let sandboxed commands create git repositories",
                    "macOS: allows git clone / git init in the working directory. Existing repositories stay protected.",
                    cx,
                ))
                .child(
                    div()
                        .mt(px(8.))
                        .text_size(px(12.))
                        .child(
                            div()
                                .mb(px(4.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child("Network allow-list")
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(muted)
                                        .child("One domain per line (e.g. api.github.com)."),
                                ),
                        )
                        .child(self.line(Field::SandboxDomains, c, true, cx))
                        .child(check(
                            "workspace-sandbox-strict",
                            Toggle::SandboxStrict,
                            "Strict allow-list",
                            "Shell commands only: deny every domain not listed above (instead of adding to the defaults).",
                            cx,
                        )),
                )
                .child(check(
                    "workspace-sandbox-stay-in",
                    Toggle::SandboxStayIn,
                    "Keep every command in the sandbox",
                    "Claude can't run one outside it. Otherwise it can ask to, and Bypass, Auto or an allow rule answers yes.",
                    cx,
                ))
                .child(
                    hit("workspace-sandbox-note")
                        .mt(px(8.))
                        .text_size(px(10.))
                        .text_color(muted)
                        .child(SANDBOX_NOTE),
                )
        });
        div()
            .mt(px(4.))
            .child(grid)
            .child(check(
                "ws-form-sandbox",
                Toggle::Sandbox,
                "Sandbox shell commands",
                "macOS (Seatbelt) and Linux (bubblewrap).",
                cx,
            ))
            .children(sandbox_extra)
            .child(check(
                "ws-form-1m",
                Toggle::OneM,
                "1M context window",
                "Only needed for Sonnet 4/4.5; newer models include 1M by default. Significantly higher cost.",
                cx,
            ))
            .child(check(
                "ws-form-ephemeral",
                Toggle::Ephemeral,
                "Ephemeral sessions",
                "Not saved to disk \u{2014} can't be resumed or shown in history.",
                cx,
            ))
            .child(check(
                "workspace-restricted-mode",
                Toggle::Restricted,
                "Restricted mode",
                "Blocks command/code tools (Bash) and web fetch, and refuses bypass-permissions. File edits stay confined to the workspace.",
                cx,
            ))
            .child(div().mt(px(8.)).child(field("System prompt append", self.line(Field::SysAppend, c, false, cx), c)))
            .child(div().mt(px(8.)).child(field("Plan-mode instructions", self.line(Field::PlanInstr, c, false, cx), c)))
            .child(div().mt(px(8.)).child(field("Additional directories", self.line(Field::AddlDirs, c, true, cx), c)))
            .into_any_element()
    }

    fn footer(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 50.))
            .px(px(16.))
            .py(px(12.))
            .child(div().flex_1())
            // WorkspaceForm.tsx:779-791: Cancel, and Save (`disabled` while
            // saving or without a name and a root: no tab stop). Save's
            // ring is the foreground's: the accent's would not show on it.
            .child(
                button("ws-form-cancel", "Cancel", false, false, c)
                    .pressable(Role::Button, "Cancel", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    .a11y(),
            )
            .child(
                button("ws-form-save", m.save_label(), true, m.save_disabled(), c)
                    .clickable_or_disabled(
                        m.save_disabled(),
                        Role::Button,
                        m.save_label(),
                        c.foreground,
                        cx.listener(|this, _, _, cx| this.submit(cx)),
                    ),
            )
            .into_any_element()
    }
}
