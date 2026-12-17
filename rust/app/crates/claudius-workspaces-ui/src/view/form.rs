//! [`WorkspaceForm`]: `WorkspaceForm.tsx` on screen over a
//! [`WorkspacesData`], with its [`DirectoryPicker`] (Browse…) and the model
//! list (the Model field). The host draws it over the window and handles
//! its [`FormEvent`]s. The Permission mode and Agent `<select>`s are
//! `claudius-select`'s (U37a); the TS form is no `<form>`, so Enter on a
//! closed one does nothing.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, Pressable as _, Role, scroll, tab_leaves};
use claudius_gpui_theme::{ThemeName, fonts};
use claudius_overlays::Overlay;
use claudius_overlays::frame::FrameProps;
use claudius_select::{self as select, Answer, PageSelect};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle, Image,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use serde_json::Value;

use super::icon_picker::{IconAction, icon_section};
use super::picker::{DirectoryPicker, PickerEvent};
use super::{
    Colors, a, button, checkbox, error_box, h, hit, icon, image_of, input_frame, label, tag,
};
use crate::data::WorkspacesData;
use crate::form::{
    Field, FormModel, MODE_UNSET_LABEL, Out, PERMISSION_MODES, PendingImage, Reply, Toggle,
};
use crate::types::{ModelOption, WorkspaceInfo};

/// What the form asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum FormEvent {
    /// `onCreated(workspace)`: navigate into it.
    Created(Value),
    /// An edit saved.
    Saved(Value),
    /// `onCancel`.
    Cancel,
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

/// The model list's state (the Model field's dropdown).
#[derive(Default)]
struct Models {
    loading: bool,
    list: Vec<ModelOption>,
    error: Option<String>,
    loaded: bool,
}

/// See the module docs.
pub struct WorkspaceForm {
    data: Arc<dyn WorkspacesData>,
    model: FormModel,
    theme: ThemeName,
    focus: FocusHandle,
    acked: Vec<String>,
    inputs: HashMap<Field, Text>,
    _subscriptions: Vec<Subscription>,
    picker: Option<(Entity<DirectoryPicker>, Subscription)>,
    models: Models,
    pending_image: Option<Arc<Image>>,
    current_image: Option<Arc<Image>>,
    /// The name changed: the letter field shows the re-derived letter on
    /// the next frame.
    letter_stale: bool,
    /// A pick set the root: its field follows on the next frame.
    root_follows: bool,
    mode_select: Option<PageSelect>,
    agent_select: Option<PageSelect>,
    /// The select whose list is open (the browser's state, not the form's).
    select_open: Option<FormSelect>,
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
            theme,
            focus: cx.focus_handle(),
            acked,
            inputs: HashMap::new(),
            _subscriptions: Vec::new(),
            picker: None,
            models: Models::default(),
            pending_image: None,
            current_image: None,
            letter_stale: false,
            root_follows: false,
            mode_select: None,
            agent_select: None,
            select_open: None,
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
    pub fn set_current_image(&mut self, image: Option<Arc<Image>>, cx: &mut Context<Self>) {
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
                        this.update(cx, |this, cx| this.act(|m| m.submit_settled(reply), cx))
                            .ok();
                    })
                    .detach();
                }
                Out::UploadIcon { id, bytes } => {
                    let fut = self.data.upload_icon(&id, bytes);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| this.act(|m| m.upload_settled(ok), cx))
                            .ok();
                    })
                    .detach();
                }
                Out::Created(ws) => cx.emit(FormEvent::Created(ws)),
                Out::Saved(ws) => cx.emit(FormEvent::Saved(ws)),
                Out::Cancel => cx.emit(FormEvent::Cancel),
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

    /// An image picked (the file dialog's, or a test's).
    pub fn pick_image(&mut self, bytes: Vec<u8>, name: &str, cx: &mut Context<Self>) {
        self.pending_image = image_of(&bytes);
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

    /// The Model button: opens (reading `/api/models` once) or closes the list.
    pub fn toggle_model_picker(&mut self, cx: &mut Context<Self>) {
        self.model.show_model_picker = !self.model.show_model_picker;
        if self.model.show_model_picker && !self.models.loaded && !self.models.loading {
            self.models.loading = true;
            let fut = self.data.models();
            cx.spawn(async move |this, cx| {
                let r = fut.await;
                this.update(cx, |this, cx| {
                    this.models.loading = false;
                    this.models.loaded = true;
                    match r {
                        Ok(list) => this.models.list = list,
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
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let bytes = cx
                .background_spawn(async move { std::fs::read(&path) })
                .await;
            if let Ok(bytes) = bytes {
                this.update(cx, |this, cx| this.pick_image(bytes, &name, cx))
                    .ok();
            }
        })
        .detach();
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
            let value = self.model.field(field).to_owned();
            let i = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            });
            let sub = cx.subscribe(&i, move |this: &mut Self, i, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let t = i.read(cx).value().to_string();
                    if this.model.field(field) != t {
                        this.act(|m| m.set_field(field, &t), cx);
                        if field == Field::Name {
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
            let value = self.model.field(field).to_owned();
            let i = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(rows)
                    .placeholder(placeholder)
                    .default_value(value)
            });
            let sub = cx.subscribe(&i, move |this: &mut Self, i, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let t = i.read(cx).value().to_string();
                    if this.model.field(field) != t {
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
            let want = self.model.icon.letter.clone();
            if i.read(cx).value().as_ref() != want {
                i.update(cx, |s, cx| s.set_value(want, window, cx));
            }
        }
        if self.root_follows {
            self.root_follows = false;
            if let Some(Text::Line(i)) = self.inputs.get(&Field::RootPath) {
                let want = self.model.root_path.clone();
                if i.read(cx).value().as_ref() != want {
                    i.update(cx, |s, cx| s.set_value(want, window, cx));
                }
            }
        }
    }

    fn line(&self, field: Field, c: &Colors, mono: bool) -> AnyElement {
        let sel = format!("ws-form-{}", field_slug(field));
        let name = field_name(field);
        // (Tab's focus scrolls a field's frame into view, U22k2e.)
        match self.inputs.get(&field) {
            Some(Text::Line(i)) => scroll::field(
                input_frame(sel, c)
                    .when(mono, |d| d.font_family(fonts::MONO))
                    .child(
                        Input::new(i)
                            .h(px(28.))
                            .text_size(px(12.))
                            .when_some(name, |i, name| i.aria_label(name)),
                    ),
            )
            .into_any_element(),
            // Tab and Shift-Tab leave the field, as the `<textarea>`s
            // (WorkspaceForm.tsx:659, :724, :733, :742), and stay in the
            // dialog (U22i1).
            Some(Text::Area(i)) => scroll::field(
                tab_leaves(input_frame(sel, c))
                    .when(mono, |d| d.font_family(fonts::MONO))
                    .child(
                        Textarea::new(i)
                            .text_size(px(12.))
                            .when_some(name, |i, name| i.aria_label(name)),
                    ),
            )
            .into_any_element(),
            None => div().into_any_element(),
        }
    }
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
        self.ensure_inputs(window, cx);
        if self.letter_stale || self.root_follows {
            self.sync_letter(window, cx);
        }
        self.sync_selects(cx);
        let c = Colors::of(self.theme);
        let this = cx.entity().downgrade();
        let on_close: claudius_overlays::view::frame::Handler = Rc::new(move |_, cx| {
            this.update(cx, |f, cx| f.close(cx)).ok();
        });
        let body = div()
            .flex()
            .flex_col()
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
            .child(frame)
            .when_some(self.picker.as_ref(), |d, (p, _)| d.child(p.clone()))
    }
}

impl WorkspaceForm {
    fn fields(&self, c: &Colors, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        let (muted, fg, panel, panel_2) = (h(c.muted), h(c.foreground), h(c.panel), h(c.panel_2));
        let root_row = div()
            .flex()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.line(Field::RootPath, c, true)),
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
        // The Model field: a button, the list under it while open.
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
            .text_size(px(12.))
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
            .on_click(cx.listener(|this, _, _, cx| this.toggle_model_picker(cx)))
            .a11y();
        let model_list = m.show_model_picker.then(|| self.model_list(c, cx));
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
                div()
                    .flex()
                    .gap(px(8.))
                    .child(field(
                        "Model",
                        div().flex().flex_col().child(model_button).children(model_list),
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
            .child(field("Name", self.line(Field::Name, c, false), c))
            .child(field("Root folder (absolute path)", root_row, c))
            .child(icon_block)
            .child(defaults)
            .when_some(m.error.as_ref(), |d, e| {
                d.child(error_box("ws-form-error", e, 11.))
            })
            .into_any_element()
    }

    fn model_list(&self, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let (muted, panel_2) = (h(c.muted), h(c.panel_2));
        // ModelPicker.tsx:397: `role="listbox" aria-label="Available
        // models"`; its rows are `role="option"` buttons with
        // `aria-selected` (:400-406, :439-445), named by their text.
        let current = self.model.default_model.clone();
        let mut list = tag(div(), "ws-form-model-list")
            .id("ws-form-model-list")
            .role(Role::ListBox)
            .aria_label("Available models")
            .mt(px(4.))
            .flex()
            .flex_col()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .py(px(4.))
            .text_size(px(12.))
            .shadow_lg();
        let row =
            |id: String, title: String, sub: String, value: String, cx: &mut Context<Self>| {
                let name = if sub.is_empty() {
                    title.clone()
                } else {
                    format!("{title} {sub}")
                };
                let selected = value == current;
                hit(id)
                    .flex()
                    .flex_col()
                    .px(px(8.))
                    .py(px(4.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(panel_2))
                    .child(title)
                    .when(!sub.is_empty(), |d| {
                        d.child(div().text_size(px(10.)).text_color(muted).child(sub))
                    })
                    .pressable(Role::ListBoxOption, name, c.accent)
                    .aria_selected(selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let v = value.clone();
                        this.act(
                            |m| {
                                m.pick_model(&v);
                                Vec::new()
                            },
                            cx,
                        )
                    }))
                    .a11y()
            };
        list = list.child(row(
            "ws-form-model-inherit".into(),
            "Inherit machine default".into(),
            String::new(),
            String::new(),
            cx,
        ));
        if self.models.loading {
            list = list.child(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .text_color(muted)
                    .child("Loading models\u{2026}"),
            );
        }
        if let Some(e) = &self.models.error {
            list = list.child(
                div()
                    .px(px(8.))
                    .child(error_box("ws-form-model-error", e, 11.)),
            );
        }
        for (i, mo) in self.models.list.iter().enumerate() {
            let title = if mo.display_name.is_empty() {
                mo.value.clone()
            } else {
                mo.display_name.clone()
            };
            list = list.child(row(
                format!("ws-form-model-{i}"),
                title,
                mo.description.clone(),
                mo.value.clone(),
                cx,
            ));
        }
        list.a11y().into_any_element()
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
                div()
                    .flex()
                    .gap(px(8.))
                    .child(field(
                        "Spend cap (USD)",
                        self.line(Field::Budget, c, false),
                        c,
                    ))
                    .child(field(
                        "Fallback model",
                        self.line(Field::Fallback, c, true),
                        c,
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(field(
                        "Token budget (soft)",
                        self.line(Field::TaskBudget, c, false),
                        c,
                    ))
                    .child(field("Max turns", self.line(Field::MaxTurns, c, false), c)),
            );
        let sandbox_extra = m.sandbox.then(|| {
            div()
                .ml(px(20.))
                .child(check(
                    "ws-form-sandbox-nofs",
                    Toggle::SandboxNoFs,
                    "Skip filesystem isolation",
                    "Keeps network egress control; commands see the real filesystem.",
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
                        .child(self.line(Field::SandboxDomains, c, true))
                        .child(check(
                            "workspace-sandbox-strict",
                            Toggle::SandboxStrict,
                            "Strict allow-list",
                            "Deny every domain not listed above (instead of adding to the defaults).",
                            cx,
                        )),
                )
        });
        div()
            .mt(px(4.))
            .child(grid)
            .child(check(
                "ws-form-sandbox",
                Toggle::Sandbox,
                "Sandbox shell commands",
                "Linux only (bubblewrap); no-op on macOS.",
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
            .child(div().mt(px(8.)).child(field("System prompt append", self.line(Field::SysAppend, c, false), c)))
            .child(div().mt(px(8.)).child(field("Plan-mode instructions", self.line(Field::PlanInstr, c, false), c)))
            .child(div().mt(px(8.)).child(field("Additional directories", self.line(Field::AddlDirs, c, true), c)))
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
                    .map(|d| {
                        if m.save_disabled() {
                            d.role(Role::Button).aria_label(m.save_label())
                        } else {
                            d.pressable(Role::Button, m.save_label(), c.foreground)
                                .on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                        }
                    })
                    .a11y_disabled(m.save_disabled()),
            )
            .into_any_element()
    }
}
