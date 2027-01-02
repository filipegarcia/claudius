//! [`ScheduleScreen`]: the Schedule page on screen over a [`ScheduleData`].
//! The host keeps one and tells it the route's workspace while the route
//! shows the page ([`ScheduleScreen::sync`]: `None` unmounts it, as leaving
//! the route does, so coming back reads everything again, with the aside
//! at the top; another workspace's page is a new page too); the page's
//! rules are
//! [`SchedulePage`]'s, and this carries out its [`Out`]s, runs its clocks
//! (the 30 s "now", the loops' 1 s tick, the 5 s loops poll and the 2 s
//! runs poll while a run is live) and draws its state.
//!
//! Where GPUI draws differently from the browser:
//! - the effort `<select>` is `claudius-select`'s (U37a): the list drops
//!   down in the window, with Chromium's keys on macOS (Enter on the
//!   closed select submits the form);
//! - `confirm()` is `claudius-dialog`'s dialog over the page (the
//!   browser's keys: Escape cancels, Enter confirms, Tab cycles);
//! - `sticky top-0` (the "Durable jobs" header): the header scrolls with
//!   the aside, and once the aside scrolls past it a copy is drawn pinned
//!   at the aside's top, over the jobs scrolling under it (GPUI has no
//!   sticky position);
//! - `animate-pulse` (the live run's dot) and `tracking-wide` (the
//!   upper-cased labels) are `claudius-gpui-theme`'s `motion::pulse` and
//!   `tracking::tracked`.
//!
//! Accessibility (U22i), through claudius-a11y, with the names page.tsx
//! and CronEditor.tsx give: Chat is a Link; Refresh, "New job" / Cancel,
//! "Create your first job", Disable / Enable, "Run now", Delete, "Refresh
//! runs", the cron presets and the form's Cancel and Save are Buttons
//! (Save disabled until the form can be sent); a loop's X is named by its
//! `aria-label` and described by its `title`; a job row is a Button named
//! by its job and described by the rest of its text, a run row one named
//! by its status and start; the form's fields and its effort select are
//! named by their `<label>`s; "Schedule" is the page's level-1 Heading,
//! the `<h2>`s level 2; the skip banner is a polite Status.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::Local;
use claudius_a11y::{
    A11yExt as _, A11yExtra, FocusScroll as _, Live, Message, Messages as _, Pressable as _, Role,
    held_row, scroll, tab_leaves,
};
use claudius_core::cron;
use claudius_core::schedule_form::SCHEDULE_EFFORT_LEVELS;
use claudius_gpui_theme::clamp::{Drawn, clamped_text};
use claudius_gpui_theme::motion::pulse;
use claudius_gpui_theme::resize::{self, Heights, ResizeY};
use claudius_gpui_theme::text_box::{self, TextBox};
use claudius_gpui_theme::tracking::{TRACKING_WIDE, Tracked, tracked};
use claudius_gpui_theme::{ThemeName, density, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use futures::StreamExt as _;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, DragMoveEvent, ElementId, Entity, EventEmitter,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Render, ScrollHandle, Stateful, StatefulInteractiveElement as _, Styled,
    Subscription, Task, Window, div, point, px,
};

use claudius_dialog::{Ids, PageDialog, Spec};
use claudius_select::{self as select, Answer, PageSelect};

use crate::data::ScheduleData;
use crate::describe::describe_cron;
use crate::page::{FieldId, Focus, Out, SchedulePage};
use crate::types::{self, CRON_PRESETS, Job, LoopItem, Run, RunStatus};

/// What the screen asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum ScheduleEvent {
    /// `<Link href>` (the header's "Chat", or a session loop's owning session).
    Navigate(String),
    /// Finish a Back navigation that was held for the dirty-form confirm
    /// (CC 2.1.334 `3e05f6df`).
    GoBack,
}

/// The form's text fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Cron,
    Prompt,
    Cwd,
    Model,
}

struct Inputs {
    form: u64,
    name: Entity<InputState>,
    cron: Entity<InputState>,
    prompt: Entity<TextareaState>,
    cwd: Entity<InputState>,
    model: Entity<InputState>,
    /// The prompt box's `resize-y` height: a new form is a new
    /// `<textarea>`, so it starts at [`PROMPT_AREA_PX`] again.
    prompt_height: Heights,
    _subscriptions: Vec<Subscription>,
}

/// The prompt box until a drag of its corner (page.tsx's `<textarea
/// rows={5}>`): five `text-xs` lines of 16 px, `py-1.5` and a 1 px border.
pub const PROMPT_AREA_PX: f32 = 5. * 16. + 2. * 6. + 2.;

struct Mounted {
    /// The route's workspace: another one's page is a new page.
    workspace: String,
    page: SchedulePage,
    /// Bumped on each mount: a reply or timer of an earlier mount is
    /// dropped (React's unmount).
    generation: u64,
    _clocks: Vec<Task<()>>,
    runs_poll: Option<Task<()>>,
    stream: Option<Task<()>>,
}

/// The clock the page reads (`Date.now()`): the wall clock, or the data's
/// own fixed "now" ([`ScheduleData::fixed_now`], the fixture's); the
/// screenshots and the view tests can pin it ([`ScheduleScreen::set_clock`]).
pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

/// See the module docs.
pub struct ScheduleScreen {
    data: Arc<dyn ScheduleData>,
    /// Whether the window is at Tailwind's `sm` (640 px) as of this frame.
    sm: bool,
    /// The window's height as of this frame (`vh`).
    height: gpui_kit::Pixels,
    theme: ThemeName,
    clock: Clock,
    mounted: Option<Mounted>,
    generation: u64,
    inputs: Option<Inputs>,
    /// The open `confirm()`.
    dialog: Option<PageDialog>,
    /// The aside's scroll, for the sticky "Durable jobs" header.
    aside_scroll: ScrollHandle,
    /// The form's effort select, while the form shows.
    effort_select: Option<PageSelect>,
    /// Whether its list is open (the browser's state, not the page's).
    effort_open: bool,
    /// The loops' prompts as the last frame drew them, by loop key (what
    /// [`ScheduleScreen::drawn_prompt`] reads).
    prompts: RefCell<HashMap<String, Drawn>>,
}

impl EventEmitter<ScheduleEvent> for ScheduleScreen {}

impl ScheduleScreen {
    pub fn new(data: Arc<dyn ScheduleData>, _cx: &mut Context<Self>) -> Self {
        // The data's own "now" (a fixture's), else the wall clock.
        let clock: Clock = match data.fixed_now() {
            Some(now) => Arc::new(move || now),
            None => Arc::new(|| claudius_core::now_ms() as f64),
        };
        ScheduleScreen {
            data,
            sm: true,
            height: px(0.),
            theme: ThemeName::DEFAULT,
            clock,
            mounted: None,
            generation: 0,
            inputs: None,
            dialog: None,
            aside_scroll: ScrollHandle::new(),
            effort_select: None,
            effort_open: false,
            prompts: RefCell::default(),
        }
    }

    /// The aside's scroll (the view tests scroll it).
    pub fn aside_scroll(&self) -> &ScrollHandle {
        &self.aside_scroll
    }

    /// A loop's prompt (its [`LoopItem::key`]) as the last frame drew it,
    /// `line-clamp-2` (U36c2a): its lines with a `\n` between them, the
    /// second ending in "…" when cut. `None` when the loop isn't drawn.
    pub fn drawn_prompt(&self, key: &str) -> Option<String> {
        self.prompts.borrow().get(key)?.text()
    }

    /// Pins `Date.now()` (the screenshots and the view tests), over the
    /// data's own.
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    fn now(&self) -> f64 {
        (self.clock)()
    }

    /// The route's workspace while it shows the page (`None` off it):
    /// mounts the page (the aside at the top), or unmounts it off the
    /// route. The same workspace again changes nothing; another
    /// workspace's mounts a new page (U21p6d1), as the TS's switch loads a
    /// new document (`select`, useWorkspaces.ts:157-181), though the page
    /// reads nothing per workspace (`/api/schedule` and its loops are the
    /// server's, page.tsx:110, :188): the selected job, the form, the
    /// confirm, the effort list and the aside's offset start over, and
    /// everything is read again.
    pub fn sync(&mut self, workspace: Option<&str>, theme: ThemeName, cx: &mut Context<Self>) {
        self.sync_focused(workspace, None, theme, cx);
    }

    /// [`ScheduleScreen::sync`] on `/schedule?job=&run=` (U15a4): a page
    /// mounted now opens on `focus` ([`SchedulePage::mount_focused`]). The
    /// TS reads the query at mount only (the jump is a document load, see
    /// [`ScheduleScreen::document_loaded`]), so a mounted page ignores it.
    pub fn sync_focused(
        &mut self,
        workspace: Option<&str>,
        focus: Option<Focus>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        let Some(workspace) = workspace else {
            if self.mounted.take().is_some() {
                self.inputs = None;
                cx.notify();
            }
            return;
        };
        if self
            .mounted
            .as_ref()
            .is_some_and(|m| m.workspace == workspace)
        {
            return;
        }
        // A new page's aside opens at the top, as the browser mounts a
        // fresh page (its `overflow-y-auto` aside, page.tsx:328, is new
        // DOM): the handle outlives the page it scrolled (U21p6d).
        self.aside_scroll.set_offset(point(px(0.), px(0.)));
        self.generation += 1;
        let generation = self.generation;
        let (page, outs) = SchedulePage::mount_focused(self.now(), focus);
        let clocks = vec![
            // The page's and the detail's 30 s "now" (page.tsx:88, :572).
            self.every(generation, 30_000, cx, |p, now| {
                p.tick_due(now);
                Vec::new()
            }),
            // The loops group's 1 s "now" (page.tsx:877).
            self.every(generation, 1_000, cx, |p, now| {
                p.tick_loops(now);
                Vec::new()
            }),
            // The 5 s loops poll (page.tsx:214).
            self.every(generation, 5_000, cx, |p, _| p.poll_loops()),
        ];
        self.mounted = Some(Mounted {
            workspace: workspace.to_owned(),
            page,
            generation,
            _clocks: clocks,
            runs_poll: None,
            stream: None,
        });
        self.inputs = None;
        self.run(outs, cx);
        cx.notify();
    }

    /// The window loads a new document (a finished run's notification,
    /// `location.assign`; a Back across documents): the page goes, and the
    /// next [`ScheduleScreen::sync_focused`] on the route mounts a new one,
    /// with the new URL's focus (U15a4).
    pub fn document_loaded(&mut self, cx: &mut Context<Self>) {
        if self.mounted.take().is_some() {
            self.inputs = None;
            cx.notify();
        }
    }

    /// A task that calls `f` with the clock every `ms` while this mount
    /// lasts.
    fn every(
        &self,
        generation: u64,
        ms: u64,
        cx: &mut Context<Self>,
        f: impl Fn(&mut SchedulePage, f64) -> Vec<Out> + 'static,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(ms))
                    .await;
                let alive = this
                    .update(cx, |this, cx| {
                        if this.mounted.as_ref().map(|m| m.generation) != Some(generation) {
                            return false;
                        }
                        let now = this.now();
                        this.act(|p| f(p, now), cx);
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        })
    }

    /// The mounted page.
    pub fn page(&self) -> Option<&SchedulePage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// Runs `f` on the page and carries out what it asks for.
    pub fn act(&mut self, f: impl FnOnce(&mut SchedulePage) -> Vec<Out>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let outs = f(&mut m.page);
        self.run(outs, cx);
        cx.notify();
    }

    fn run(&mut self, outs: Vec<Out>, cx: &mut Context<Self>) {
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        fn back(
            this: &mut ScheduleScreen,
            generation: u64,
            cx: &mut Context<ScheduleScreen>,
            f: impl FnOnce(&mut SchedulePage) -> Vec<Out>,
        ) {
            if this.mounted.as_ref().map(|m| m.generation) == Some(generation) {
                this.act(f, cx);
            }
        }
        for out in outs {
            let data = self.data.clone();
            match out {
                Out::Jobs { generation: g } => {
                    let fut = data.jobs();
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        // U14c1: what the answer said about the schedule here.
                        let read_only = data.read_only();
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| {
                                p.set_read_only(read_only);
                                p.jobs_settled(g, reply)
                            })
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Runs {
                    generation: g,
                    job_id,
                } => {
                    let fut = data.runs(&job_id);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.runs_settled(g, reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Loops => {
                    let fut = data.loops();
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.loops_settled(reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::CancelLoop {
                    key,
                    session_id,
                    loop_id,
                } => {
                    let fut = data.cancel_loop(&session_id, &loop_id);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.cancel_settled(&key, ok))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Create(job) => {
                    let fut = data.create(&job);
                    cx.spawn(async move |this, cx| {
                        let reply = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.create_settled(reply))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Patch { id, patch } => {
                    let fut = data.patch(&id, &patch);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.patch_settled(ok))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::Delete { id } => {
                    let fut = data.delete(&id);
                    cx.spawn(async move |this, cx| {
                        let ok = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.delete_settled(&id, ok))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::RunNow { id } => {
                    let fut = data.run_now(&id);
                    cx.spawn(async move |this, cx| {
                        let resolved = fut.await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, |p| p.run_now_settled(resolved))
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::RefreshAfter { ms } => {
                    // A `setTimeout`: it fires even after the page left
                    // (its setters then do nothing).
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(ms))
                            .await;
                        this.update(cx, |this, cx| {
                            back(this, generation, cx, SchedulePage::refresh_both)
                        })
                        .ok();
                    })
                    .detach();
                }
                Out::OpenStream {
                    generation: g,
                    job_id,
                    run_id,
                } => {
                    let mut stream = data.stream(&job_id, &run_id);
                    let task = cx.spawn(async move |this, cx| {
                        while let Some(msg) = stream.next().await {
                            let alive = this
                                .update(cx, |this, cx| {
                                    back(this, generation, cx, |p| p.stream_message(g, &msg));
                                    this.page().and_then(SchedulePage::stream_generation) == Some(g)
                                })
                                .unwrap_or(false);
                            if !alive {
                                break;
                            }
                        }
                    });
                    if let Some(m) = self.mounted.as_mut() {
                        m.stream = Some(task);
                    }
                }
                Out::CloseStream => {
                    if let Some(m) = self.mounted.as_mut() {
                        m.stream = None;
                    }
                }
                Out::Navigate(url) => cx.emit(ScheduleEvent::Navigate(url)),
                Out::GoBack => cx.emit(ScheduleEvent::GoBack),
            }
        }
        self.sync_runs_poll(cx);
    }

    /// CC 2.1.334 (`3e05f6df`): called by the host when Back is triggered
    /// while the Schedule page is shown. If the new-job form is open and
    /// dirty, opens the discard confirmation dialog and returns `true`
    /// (holding Back until the user confirms); otherwise returns `false`.
    pub fn intercept_back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.mounted.as_mut() else {
            return false;
        };
        if m.page.request_back() {
            cx.notify();
            return true;
        }
        false
    }

    /// The 2 s runs poll runs while any run is live (page.tsx:174-179).
    fn sync_runs_poll(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_ref() else {
            return;
        };
        let live = m.page.has_live();
        let generation = m.generation;
        match (live, m.runs_poll.is_some()) {
            (true, false) => {
                let task = self.every(generation, 2_000, cx, |p, _| p.refresh_runs());
                if let Some(m) = self.mounted.as_mut() {
                    m.runs_poll = Some(task);
                }
            }
            (false, true) => {
                if let Some(m) = self.mounted.as_mut() {
                    m.runs_poll = None;
                }
            }
            _ => {}
        }
    }

    /// Whether the runs poll is running.
    pub fn polling_runs(&self) -> bool {
        self.mounted.as_ref().is_some_and(|m| m.runs_poll.is_some())
    }

    /// Whether a run's stream is open.
    pub fn streaming(&self) -> bool {
        self.mounted.as_ref().is_some_and(|m| m.stream.is_some())
    }

    /// Save: the form's checks, then the request.
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        self.act(SchedulePage::submit, cx);
    }

    /// The effort select's answer: its list opened or closed, a level
    /// picked (`setEffort`; the list closes), or Enter on the closed
    /// select (the `<form>`'s implicit submission: Create).
    pub fn effort_answer(&mut self, answer: Answer, cx: &mut Context<Self>) {
        match answer {
            Answer::Open => self.effort_open = true,
            Answer::Close => self.effort_open = false,
            Answer::Pick(i) => {
                self.effort_open = false;
                if let Some(value) = effort_values().get(i).copied() {
                    self.act(
                        move |p| {
                            p.set_field(FieldId::Effort, value);
                            Vec::new()
                        },
                        cx,
                    );
                }
            }
            Answer::Submit => return self.submit(cx),
        }
        cx.notify();
    }

    /// Whether the effort select's list is open.
    /// The form's prompt box height: [`PROMPT_AREA_PX`] until a drag of
    /// its corner (U14c4).
    pub fn prompt_area_height(&self) -> f32 {
        self.inputs.as_ref().map_or(PROMPT_AREA_PX, |i| {
            i.prompt_height.height(0, PROMPT_AREA_PX)
        })
    }

    /// The prompt box's laid-out line height (`text-xs`: 16 px); `None`
    /// before the form's first frame.
    pub fn prompt_line_height(&self, cx: &App) -> Option<f32> {
        let i = self.inputs.as_ref()?;
        i.prompt.read(cx).line_height().map(f32::from)
    }

    /// A press on the prompt box's resizer at `y`: a drag starts there.
    fn press_prompt_resizer(&mut self, y: f32) {
        if let Some(i) = self.inputs.as_mut() {
            i.prompt_height.press(0, y, PROMPT_AREA_PX);
        }
    }

    pub fn effort_open(&self) -> bool {
        self.effort_open
    }

    /// Focus the effort select's trigger (the tests and the screenshots).
    pub fn focus_effort(&self, window: &mut Window, cx: &mut App) {
        if let Some(s) = &self.effort_select {
            s.focus(window, cx);
        }
    }

    /// The effort select follows the form: shown with it, closed and
    /// dropped with it.
    fn sync_effort(&mut self, cx: &mut Context<Self>) {
        let effort = self
            .page()
            .and_then(|p| p.form.as_ref())
            .map(|f| f.fields.effort.clone());
        if effort.is_none() {
            self.effort_open = false;
        }
        let spec = effort.map(|value| {
            let values = effort_values();
            let labels = values
                .iter()
                .map(|v| if v.is_empty() { "Default" } else { v });
            let keys = values
                .iter()
                .map(|v| if v.is_empty() { "default" } else { v });
            select::Spec::new(
                select::Ids::new("schedule-effort-select").options("schedule-effort"),
                labels,
                values.iter().position(|v| *v == value),
            )
            .keys(keys)
            // page.tsx:515: its `<Field label>`.
            .label("Effort (optional)")
            .open(self.effort_open)
            // Both it and the Model field beside it are `px-2 py-1.5
            // text-xs` in the TS; Chromium draws the select 32 px tall
            // against the field's 30, its text 13 px in against 9
            // (U21p13n).
            .look(select::Look {
                height: Some(EFFORT_HEIGHT),
                ..select::Look::default()
            })
            .line_height(TextBox::XS.line)
            .text_inset(text_box::SELECT_INNER_X)
        });
        select::sync(&mut self.effort_select, spec, cx);
    }

    /// Types `text` into a field of the shown form (tests, screenshots).
    pub fn fill(&mut self, field: Field, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        let Some(i) = &self.inputs else {
            return;
        };
        let value = text.to_owned();
        match field {
            Field::Name => i.name.update(cx, |s, cx| s.set_value(value, window, cx)),
            Field::Cron => i.cron.update(cx, |s, cx| s.set_value(value, window, cx)),
            Field::Prompt => i.prompt.update(cx, |s, cx| s.set_value(value, window, cx)),
            Field::Cwd => i.cwd.update(cx, |s, cx| s.set_value(value, window, cx)),
            Field::Model => i.model.update(cx, |s, cx| s.set_value(value, window, cx)),
        }
        let id = match field {
            Field::Name => FieldId::Name,
            Field::Cron => FieldId::Cron,
            Field::Prompt => FieldId::Prompt,
            Field::Cwd => FieldId::Cwd,
            Field::Model => FieldId::Model,
        };
        let text = text.to_owned();
        self.act(
            move |p| {
                p.set_field(id, &text);
                Vec::new()
            },
            cx,
        );
    }

    /// The form's inputs, made when a form shows (a new form starts from
    /// its initial fields) and dropped when it closes.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = self.page().and_then(|p| p.form.clone());
        let Some(form) = form else {
            self.inputs = None;
            return;
        };
        if self
            .inputs
            .as_ref()
            .is_some_and(|i| i.form == form.generation)
        {
            return;
        }
        let f = &form.initial;
        let line = |placeholder: &'static str,
                    value: &str,
                    window: &mut Window,
                    cx: &mut Context<Self>| {
            let value = value.to_owned();
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let name = line("Daily build status", &f.name, window, cx);
        let cron = line("*/5 * * * *", &f.cron, window, cx);
        // `spellCheck={false}` (CronEditor.tsx:23).
        cron.update(cx, |s, cx| s.set_spellcheck(false, cx));
        let cwd = line("(default: server cwd)", &f.cwd, window, cx);
        let model = line("claude-sonnet-4-6", &f.model, window, cx);
        let prompt_value = f.prompt.clone();
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(5)
                .placeholder("Summarize today's commits and post a 3-bullet update.")
                .default_value(prompt_value)
        });
        let mut subscriptions = Vec::new();
        for (input, id) in [
            (&name, FieldId::Name),
            (&cron, FieldId::Cron),
            (&cwd, FieldId::Cwd),
            (&model, FieldId::Model),
        ] {
            subscriptions.push(cx.subscribe(
                input,
                move |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        this.act(
                            |p| {
                                p.set_field(id, &text);
                                Vec::new()
                            },
                            cx,
                        );
                    }
                    // Enter in a one-line field submits the form.
                    InputEvent::PressEnter { .. } => this.submit(cx),
                    _ => {}
                },
            ));
        }
        subscriptions.push(
            cx.subscribe(&prompt, |this: &mut Self, input, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    let text = input.read(cx).value().to_string();
                    this.act(
                        |p| {
                            p.set_field(FieldId::Prompt, &text);
                            Vec::new()
                        },
                        cx,
                    );
                }
            }),
        );
        self.inputs = Some(Inputs {
            form: form.generation,
            name,
            cron,
            prompt,
            cwd,
            model,
            prompt_height: Heights::default(),
            _subscriptions: subscriptions,
        });
    }

    /// A cron preset: the field's text and the form's value.
    fn pick_preset(&mut self, cron: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = &self.inputs {
            i.cron
                .update(cx, |s, cx| s.set_value(cron.to_owned(), window, cx));
        }
        self.act(
            move |p| {
                p.set_field(FieldId::Cron, cron);
                Vec::new()
            },
            cx,
        );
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

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| {
        let tip = Tooltip::new(text.clone()).build(window, cx);
        let text = text.clone();
        cx.new(|_| Tip { text, tip }).into()
    }
}

struct Tip {
    text: String,
    tip: gpui_kit::AnyView,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let sel = format!("tooltip: {}", self.text);
        div()
            .debug_selector(move || sel)
            .test_text(self.text.clone())
            .child(self.tip.clone())
    }
}

/// A clickable element with a test selector.
/// The effort `<select>`'s values (page.tsx:516): `""` ("Default"), then
/// `SCHEDULE_EFFORT_LEVELS`.
fn effort_values() -> Vec<&'static str> {
    std::iter::once("")
        .chain(SCHEDULE_EFFORT_LEVELS.iter().copied())
        .collect()
}

/// The effort select's height: `px-2 py-1.5 text-xs` as a `<select>`.
const EFFORT_HEIGHT: f32 = TextBox::XS.pad(8., 6.).select_height();

fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

/// A plain element with a test selector.
fn tagged(sel: impl Into<String>) -> Div {
    let sel: String = sel.into();
    div().debug_selector(move || sel.clone())
}

/// `uppercase tracking-wide` (every upper-cased label on the page).
fn upper(s: &str) -> Tracked {
    tracked(s.to_uppercase(), TRACKING_WIDE)
}

/// Whether `sticky top-0` pins the "Durable jobs" header: the aside has
/// scrolled (`scroll_top`) past the header's place in it (`natural_top`,
/// the session loops group's height above it).
pub fn jobs_header_stuck(natural_top: f32, scroll_top: f32) -> bool {
    scroll_top > natural_top
}

/// The accent button (`rounded-md bg-[var(--accent)] text-white`).
fn accent_button(id: impl Into<String>, c: &Colors) -> Stateful<Div> {
    hit(id)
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
}

/// A bordered button (`rounded-md border bg-[var(--panel-2)]`).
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

/// A tinted button (`border-<p>-500/N bg-<p>-500/10 text-<p>-<t>`).
fn tone_button(id: impl Into<String>, palette: &str, border: f64, text: &str) -> Stateful<Div> {
    let base = step(&format!("{palette}-500"));
    hit(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(a(base, border))
        .bg(a(base, 10.))
        .px(px(8.))
        .py(px(2.))
        .text_size(px(11.))
        .text_color(h(step(&format!("{palette}-{text}"))))
        .cursor_pointer()
        .hover(move |d| d.bg(a(base, 20.)))
}

/// `Field`: an uppercase label over its control (page.tsx:834).
fn field(label: &str, control: impl IntoElement, c: &Colors) -> Div {
    div()
        .flex()
        .flex_col()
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

/// `Stat`: an uppercase label and its value (page.tsx:843).
fn stat(sel: &str, label: &str, value: impl Into<String>, c: &Colors) -> Div {
    let value = value.into();
    // The TS runs label and value inline in a block: once the value wraps
    // to its own line it sits right under the label, at the cell's top
    // (`content_start`; flex lines would share the row's extra height).
    tagged(format!("schedule-stat-{sel}"))
        .flex()
        .flex_wrap()
        .content_start()
        .items_baseline()
        .gap(px(4.))
        .min_w_0()
        .child(
            div()
                .text_size(px(10.))
                .text_color(h(c.muted))
                .test_text(label.to_uppercase())
                .child(upper(label)),
        )
        .child(
            tagged(format!("schedule-stat-{sel}-value"))
                .min_w_0()
                .font_family(fonts::MONO)
                .text_color(h(c.foreground))
                .test_text(value.clone())
                .child(value),
        )
}

/// An input's frame.
fn input_frame(sel: &str, border: Hsla, c: &Colors) -> Div {
    tagged(format!("schedule-form-{sel}"))
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(h(c.panel_2))
}

/// A `<pre>` line: leading spaces kept.
fn preserve_indent(line: &str) -> String {
    let indent = line.len() - line.trim_start_matches(' ').len();
    format!("{}{}", "\u{a0}".repeat(indent), &line[indent..])
}

// ---- the page -----------------------------------------------------------------

impl Render for ScheduleScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prompts.get_mut().clear();
        self.sm = density::is_sm(window.viewport_size().width);
        self.height = window.viewport_size().height;
        self.ensure_inputs(window, cx);
        self.sync_effort(cx);
        // The run the page opened on (`?run=`, U15a4) is scrolled into view
        // once its row shows: the row's `ref` (`scrollIntoView({ block:
        // "nearest" })`). The runs list's first child is its header.
        if let Some(ix) = self
            .mounted
            .as_mut()
            .filter(|m| m.page.form.is_none() && m.page.active().is_some())
            .and_then(|m| m.page.take_scroll_to_run())
        {
            scroll::area_handle("schedule-runs-scroll", window, cx).scroll_to_item(ix + 1);
        }
        let dialog = self
            .page()
            .and_then(|p| p.confirm.as_ref())
            .map(|q| Spec::confirm(q.message(), Ids::page("schedule", "confirm")));
        claudius_dialog::sync(&mut self.dialog, dialog, window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("schedule-screen")
            .debug_selector(|| "schedule-screen".into())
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
            // The prompt box's `resize-y` drag, wherever the pointer goes.
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ResizeY>, _, cx| {
                let y = f32::from(e.event.position.y);
                if this
                    .inputs
                    .as_mut()
                    .is_some_and(|i| i.prompt_height.drag(y))
                {
                    cx.notify();
                }
            }))
            .capture_any_mouse_up(cx.listener(|this, _, _, _| {
                if let Some(i) = this.inputs.as_mut() {
                    i.prompt_height.release();
                }
            }));
        let Some(m) = &self.mounted else {
            return root;
        };
        let p = &m.page;
        let now = self.now();
        let header = self.header(p, &c, cx);
        // `sticky top-0`: the header's place in the aside is under the loops
        // group (the scroll's first item, from the last layout).
        let stuck = self.aside_scroll.bounds_for_item(0).is_some_and(|loops| {
            // A wheel's offset isn't limited to the list until it is laid
            // out (GF917).
            let max = self.aside_scroll.max_offset().y.max(px(0.));
            let top = (-self.aside_scroll.offset().y).min(max);
            jobs_header_stuck(f32::from(loops.size.height), f32::from(top))
        });
        // While pinned at the top of the aside, keep the header's height
        // clear so Shift-Tab back up reveals jobs below it (U22k2g).
        let sticky_inset = if stuck {
            self.aside_scroll
                .bounds_for_item(1)
                .map_or(px(0.), |header| header.size.height)
        } else {
            px(0.)
        };
        let in_place = if stuck {
            Self::jobs_header(p, &c, "schedule-jobs-header-slot").invisible()
        } else {
            Self::jobs_header(p, &c, "schedule-jobs-header")
        };
        let aside = div()
            .relative()
            .flex_none()
            .w(px(288.))
            .h_full()
            .border_r_1()
            .border_color(h(c.border))
            .child(
                div()
                    .id("schedule-aside")
                    .debug_selector(|| "schedule-aside".into())
                    .flex()
                    .flex_col()
                    .size_full()
                    .overflow_y_scroll()
                    // A job or loop button Tab focuses is scrolled into
                    // view (U22k2a), as a browser does in the TS's
                    // `overflow-auto` aside. (It tracks the handle, as
                    // `track_scroll`.)
                    .scroll_focus_into_view(&self.aside_scroll)
                    .scroll_top_inset(sticky_inset)
                    .child(self.loops_group(p, &c, cx))
                    .child(in_place.flex_none())
                    .child(self.jobs_list(p, now, &c, cx)),
            )
            .when(stuck, |d| {
                // `z-10`: on top of the jobs for the pointer too; the wheel
                // still scrolls the aside, as it does over a sticky box.
                d.child(
                    Self::jobs_header(p, &c, "schedule-jobs-header")
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .block_mouse_except_scroll(),
                )
            });
        // The form and the runs list follow Tab's focus too; their
        // scroll lasts as long as each is drawn.
        let section = if let Some(form) = &p.form {
            let scroll = scroll::area_handle("schedule-form-scroll", window, cx);
            self.form(form, &scroll, &c, cx).into_any_element()
        } else if let Some(job) = p.active() {
            let scroll = scroll::area_handle("schedule-runs-scroll", window, cx);
            self.detail(p, job, now, &scroll, &c, cx).into_any_element()
        } else {
            tagged("schedule-pick-job")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .text_size(px(14.))
                .text_color(h(c.muted))
                .child("Pick a job to see runs.")
                .into_any_element()
        };
        let body = div()
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(aside)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(section),
            );
        let confirm = self.confirm(cx);
        root.child(header)
            .children(Self::read_only_note(p))
            .child(body)
            .children(confirm)
    }
}

impl ScheduleScreen {
    fn header(&self, p: &SchedulePage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        div()
            .debug_selector(|| "schedule-header".into())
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
                hit("schedule-chat-link")
                    // page.tsx:300: a `<Link>` named by its text.
                    .pressable(Role::Link, "Chat", c.accent)
                    .flex()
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
            .child(div().opacity(0.5).child("·"))
            .child(icon("Calendar", 14., muted))
            .child(
                // page.tsx:305 is a `<span>`: the page has no `<h1>`, so its
                // title is the level-1 heading (U22i).
                div()
                    .id("schedule-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label("Schedule")
                    .font_weight(FontWeight::MEDIUM)
                    .child("Schedule")
                    .a11y(),
            )
            .child(
                hit("schedule-count")
                    .text_color(muted)
                    .tooltip(tooltip("Durable jobs · Active session loops".into()))
                    .child(types::header_count(p.jobs.len(), &p.loops)),
            )
            .when(p.loading, |d| {
                d.child(
                    tagged("schedule-loading")
                        .text_color(muted)
                        .child("loading…"),
                )
            })
            .when_some(p.error.clone(), |d, e| {
                d.child(
                    hit("schedule-error")
                        .min_w_0()
                        .truncate()
                        .tooltip(tooltip(e.clone()))
                        .text_color(h(step("red-400")))
                        .child(e),
                )
            })
            .child(div().flex_1())
            .child(
                chip_button("schedule-refresh", c)
                    // page.tsx:312-317.
                    .pressable(Role::Button, "Refresh", c.accent)
                    .child(icon("RefreshCw", 12., fg))
                    .child("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.act(SchedulePage::refresh, cx)))
                    .a11y(),
            )
            .child({
                // U14c1: off while the schedule is read-only here.
                let off = p.read_only.is_some() && !p.creating;
                accent_button("schedule-new", c)
                    .child(icon(
                        if p.creating { "X" } else { "Plus" },
                        12.,
                        h(step("white")),
                    ))
                    .child(if p.creating { "Cancel" } else { "New job" })
                    .when(off, |d| d.opacity(0.4).cursor_default())
                    // page.tsx:318-324: named by its text. The ring is the
                    // foreground: the accent's would not show on the accent
                    // button.
                    .clickable_or_disabled(
                        off,
                        Role::Button,
                        if p.creating { "Cancel" } else { "New job" },
                        c.foreground,
                        cx.listener(|this, _, _, cx| this.act(SchedulePage::toggle_new, cx)),
                    )
            })
    }

    /// U14c1: the read-only note under the header (the native engine while
    /// another Claudius process runs the jobs, or with its scheduler off),
    /// styled as the detail's "Last run didn't start" banner.
    fn read_only_note(p: &SchedulePage) -> Option<A11yExtra<Stateful<Div>>> {
        let why = p.read_only?;
        let amber = step("amber-500");
        Some(
            tagged("schedule-read-only")
                .id("schedule-read-only")
                .a11y_message(Message::Status, Live::Polite, why.note())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .border_b_1()
                .border_color(a(amber, 40.))
                .bg(a(amber, 10.))
                .px(px(16.))
                .py(px(6.))
                .text_size(px(12.))
                .child(icon("Lock", 14., h(step("amber-400"))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .test_text(why.note())
                        .child(why.note()),
                ),
        )
    }

    /// `SessionLoopsGroup` (page.tsx:859).
    fn loops_group(&self, p: &SchedulePage, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let visible = p.visible_loops();
        let mut group = tagged("schedule-loops")
            .flex()
            .flex_col()
            .flex_none()
            .border_b_1()
            .border_color(h(c.border))
            .child(
                hit("schedule-loops-header")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .bg(a(c.panel_2, 40.))
                    .px(px(12.))
                    .py(px(6.))
                    .text_size(px(10.))
                    .text_color(muted)
                    .tooltip(tooltip("Loops the agent armed via /loop or CronCreate. Live inside a Claude session — die when the session ends.".into()))
                    .child(icon("Timer", 12., muted))
                    .child(upper("Session loops"))
                    .child(div().flex_1())
                    .child(
                        tagged("schedule-loops-count").opacity(0.7).child(tracked(
                            format!("({})", p.live_loop_count()),
                            TRACKING_WIDE,
                        )),
                    ),
            );
        if let Some(e) = &p.loops_error {
            group = group.child(
                tagged("schedule-loops-error")
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(10.))
                    .text_color(h(step("red-400")))
                    .child(e.clone()),
            );
        }
        if visible.is_empty() {
            return group.child(
                tagged("schedule-loops-empty")
                    .flex()
                    .flex_wrap()
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(10.))
                    .line_height(px(16.))
                    .text_color(muted)
                    .gap_x(px(3.))
                    .children(
                        // Word by word, so the line wraps as text does.
                        "None right now. Use /loop or /schedule in a chat to arm one."
                            .split(' ')
                            .map(|w| {
                                let d = div().child(w);
                                if w.starts_with('/') {
                                    d.font_family(fonts::MONO)
                                } else {
                                    d
                                }
                            }),
                    ),
            );
        }
        for l in visible {
            // The loops are read again every 5 s (GF633).
            group = group.child(held_row(
                format!("loop-{}", l.key()),
                self.loop_item(p, l, c, cx),
            ));
        }
        group
    }

    fn loop_item(
        &self,
        p: &SchedulePage,
        l: &LoopItem,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let muted = h(c.muted);
        let key = l.key();
        let is_muted = p.is_muted(l);
        let cancelling = p.cancelling.contains(&key);
        let wakeup = l.is_wakeup();
        let chip = |sel: String, text: String| {
            tagged(sel)
                .flex_none()
                .rounded(px(4.))
                .bg(h(c.panel_2))
                .px(px(4.))
                .text_size(px(9.))
                .opacity(0.7)
                .child(upper(&text))
        };
        let mut top = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(icon(
                if wakeup { "Timer" } else { "Repeat" },
                12.,
                h(step(if wakeup { "amber-300" } else { "violet-300" })),
            ))
            .child(
                tagged(format!("schedule-loop-cadence-{key}"))
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(l.cadence(p.loops_now)),
            );
        if !wakeup && l.inner.recurring {
            top = top.child(chip(
                format!("schedule-loop-recurring-{key}"),
                "recurring".into(),
            ));
        }
        if let Some(q) = l.quiet_hold() {
            let sel = format!("schedule-loop-noop-{key}");
            top = top.child(
                chip(sel.clone(), q)
                    .id(gpui_kit::SharedString::from(sel))
                    .tooltip(tooltip(
                        "The agent reported this tick changed nothing \u{2014} it checked and had nothing to report.".into(),
                    )),
            );
        }
        top = top.child(div().flex_1());
        if is_muted {
            top = top.child(
                tagged(format!("schedule-loop-cancelled-{key}"))
                    .text_size(px(9.))
                    .opacity(0.7)
                    .child(upper(if l.inner.cancelled {
                        "cancelled"
                    } else if cancelling {
                        "cancelling…"
                    } else {
                        ""
                    })),
            );
        } else {
            let fg = h(c.foreground);
            let panel_2 = h(c.panel_2);
            let k = key.clone();
            top = top.child(
                hit(format!("schedule-loop-cancel-{key}"))
                    // page.tsx:974-991: `aria-label`, and its `title`.
                    .pressable(
                        Role::Button,
                        if wakeup {
                            "Ask the agent to stop this self-paced loop"
                        } else {
                            "Ask the agent to cancel this loop"
                        },
                        c.accent,
                    )
                    .aria_description(if wakeup {
                        "Ask the agent to stop the loop (sends a ScheduleWakeup stop request into the owning session)"
                    } else {
                        "Ask the agent to cancel (sends a CronDelete request into the owning session)"
                    })
                    .rounded(px(4.))
                    .p(px(2.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(panel_2).text_color(fg))
                    .tooltip(tooltip(
                        if wakeup {
                            "Ask the agent to stop the loop (sends a ScheduleWakeup stop request into the owning session)"
                        } else {
                            "Ask the agent to cancel (sends a CronDelete request into the owning session)"
                        }
                        .into(),
                    ))
                    .child(icon("X", 12., muted))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let k = k.clone();
                        this.act(move |p| p.cancel_loop(&k), cx)
                    }))
                    .a11y(),
            );
        }
        let session_text = l.session_text();
        let mut meta = div()
            .mt(px(4.))
            .flex()
            .gap(px(8.))
            .text_size(px(9.))
            .text_color(muted);
        if let Some(cron) = l.cron_under() {
            meta = meta.child(div().font_family(fonts::MONO).child(cron.to_owned()));
        }
        meta = meta.child(
            tagged(format!("schedule-loop-open-{key}"))
                .min_w_0()
                .truncate()
                .child(session_text.clone()),
        );
        let prompt = clamped_text(l.first_line(), 2);
        self.prompts
            .borrow_mut()
            .insert(key.clone(), prompt.drawn().clone());
        let sid = l.session_id.clone();
        let hover_bg = a(c.panel_2, 40.);
        // `3a306cbe` (page.tsx:953-1035): the whole card opens the owning
        // session (`/?session=<id>`), while the cancel button sits above it
        // (`stop_propagation`) and still cancels in place.
        hit(format!("schedule-loop-{key}"))
            .pressable(Role::Link, session_text, c.accent)
            .border_b_1()
            .border_color(a(c.border, 60.))
            .px(px(12.))
            .py(px(8.))
            .text_size(px(12.))
            .cursor_pointer()
            .hover(move |d| d.bg(hover_bg))
            .when(is_muted, |d| d.opacity(0.6))
            .tooltip(tooltip(l.inner.prompt.clone()))
            .on_click(cx.listener(move |this, _, _, cx| {
                let sid = sid.clone();
                this.act(move |p| p.open_loop_session(&sid), cx)
            }))
            .child(top)
            .child(
                div()
                    .debug_selector(|| format!("schedule-loop-prompt-{key}"))
                    .mt(px(4.))
                    .text_size(px(10.))
                    .text_color(muted)
                    // `line-clamp-2` (page.tsx:1002): Chromium's second
                    // line, its own words and then "…" (U36c2a).
                    .child(prompt),
            )
            .child(meta)
            .a11y()
    }

    /// The "Durable jobs" header (`sticky top-0 z-10 border-y
    /// bg-[var(--panel)]/95 backdrop-blur`; GPUI has no backdrop blur).
    fn jobs_header(p: &SchedulePage, c: &Colors, sel: &str) -> Stateful<Div> {
        let muted = h(c.muted);
        hit(sel)
            .flex()
            .items_center()
            .gap(px(6.))
            .border_t_1()
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 95.))
            .px(px(12.))
            .py(px(6.))
            .text_size(px(10.))
            .text_color(muted)
            .tooltip(tooltip("Persisted cron jobs that spawn a fresh Claude session on each fire — survive server restarts.".into()))
            .child(icon("Calendar", 12., muted))
            .child(upper("Durable jobs"))
            .child(div().flex_1())
            // `normal-case` keeps the header's tracking.
            .child(
                div()
                    .opacity(0.7)
                    .child(tracked(format!("({})", p.jobs.len()), TRACKING_WIDE)),
            )
    }

    /// The jobs (under the "Durable jobs" header).
    fn jobs_list(&self, p: &SchedulePage, now: f64, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let tz = Local;
        let mut col = div().flex().flex_col();
        if p.jobs.is_empty() && !p.creating {
            return col.child(
                tagged("schedule-jobs-empty")
                    .flex()
                    .flex_col()
                    .items_center()
                    .px(px(16.))
                    .py(px(40.))
                    .text_size(px(12.))
                    .text_color(muted)
                    .child("No durable jobs yet.")
                    .child(
                        accent_button("schedule-create-first", c)
                            .mt(px(8.))
                            .w_full()
                            .justify_center()
                            .px(px(12.))
                            .py(px(6.))
                            .child("Create your first job")
                            // U14c1: off while the schedule is read-only.
                            .when(p.read_only.is_some(), |d| d.opacity(0.4).cursor_default())
                            // page.tsx:346-351.
                            .clickable_or_disabled(
                                p.read_only.is_some(),
                                Role::Button,
                                "Create your first job",
                                c.foreground,
                                cx.listener(|this, _, _, cx| {
                                    this.act(
                                        |p| {
                                            p.open_form();
                                            Vec::new()
                                        },
                                        cx,
                                    )
                                }),
                            ),
                    ),
            );
        }
        for j in &p.jobs {
            let active = p.active_id.as_deref() == Some(j.id.as_str());
            let panel_2 = h(c.panel_2);
            let id = j.id.clone();
            let times = format!(
                "next {} · last {}",
                types::next_short(j.next_run_at, p.due_now, &tz),
                types::fmt_rel(j.last_run_at, now, &tz)
            );
            // page.tsx:357-381: a `<button>`; the job's name names it and
            // the rest of its text (on / off, the cron, the times)
            // describes it.
            let described = format!(
                "{} {} {times}",
                if j.enabled { "on" } else { "off" },
                j.cron
            );
            let badge = if j.enabled {
                let e = step("emerald-500");
                tagged(format!("schedule-job-badge-{}", j.id))
                    .flex_none()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(e, 30.))
                    .bg(a(e, 10.))
                    .text_color(h(step("emerald-200")))
            } else {
                tagged(format!("schedule-job-badge-{}", j.id))
                    .flex_none()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel))
                    .text_color(muted)
            };
            col = col.child(held_row(
                format!("job-{}", j.id),
                hit(format!("schedule-job-{}", j.id))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .w_full()
                    .border_b_1()
                    .border_color(h(c.border))
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(panel_2))
                    .when(!active, |d| d.hover(move |d| d.bg(panel_2.opacity(0.6))))
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .items_baseline()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(j.name.clone()),
                            )
                            .child(
                                badge
                                    .px(px(6.))
                                    .py(px(2.))
                                    .text_size(px(10.))
                                    .child(if j.enabled { "on" } else { "off" }),
                            ),
                    )
                    .child(
                        div()
                            .font_family(fonts::MONO)
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(j.cron.clone()),
                    )
                    .child(
                        tagged(format!("schedule-job-times-{}", j.id))
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(times),
                    )
                    .pressable(Role::Button, j.name.clone(), c.accent)
                    .aria_description(described)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.act(move |p| p.select(&id), cx)
                    }))
                    .a11y(),
            ));
        }
        col
    }

    /// `JobDetail` (page.tsx:552).
    fn detail(
        &self,
        p: &SchedulePage,
        job: &Job,
        now: f64,
        runs_scroll: &ScrollHandle,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let tz = Local;
        let toggle = if job.enabled {
            tone_button("schedule-toggle", "amber", 40., "200")
                .child(icon("Pause", 12., h(step("amber-200"))))
                .child("Disable")
        } else {
            tone_button("schedule-toggle", "emerald", 30., "200")
                .child(icon("Play", 12., h(step("emerald-200"))))
                .child("Enable")
        };
        // U14c1: all three off while the schedule is read-only here.
        let off = p.read_only.is_some();
        let dim = |d: Stateful<Div>| d.when(off, |d| d.opacity(0.4).cursor_default());
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                // page.tsx:584-594: a plain `<button>` whose text says what
                // a press does (no `aria-pressed`).
                dim(toggle).clickable_or_disabled(
                    off,
                    Role::Button,
                    if job.enabled { "Disable" } else { "Enable" },
                    c.accent,
                    cx.listener(|this, _, _, cx| this.act(SchedulePage::toggle_enabled, cx)),
                ),
            )
            .child(
                // page.tsx:595-600.
                dim(accent_button("schedule-run-now", c)
                    .text_size(px(11.))
                    .child(icon("Play", 12., h(step("white"))))
                    .child("Run now"))
                .clickable_or_disabled(
                    off,
                    Role::Button,
                    "Run now",
                    c.foreground,
                    cx.listener(|this, _, _, cx| this.act(SchedulePage::run_now, cx)),
                ),
            )
            .child(
                // page.tsx:601-606.
                dim(tone_button("schedule-delete", "red", 30., "300")
                    .child(icon("Trash2", 12., h(step("red-300"))))
                    .child("Delete"))
                .clickable_or_disabled(
                    off,
                    Role::Button,
                    "Delete",
                    c.accent,
                    cx.listener(|this, _, _, cx| this.act(SchedulePage::ask_delete, cx)),
                ),
            );
        // `grid-cols-2 sm:grid-cols-4`.
        let part = if self.sm { 0.25 } else { 0.5 };
        let quarter = |d: Div| d.w(gpui_kit::relative(part)).pr(px(12.));
        let mut stats = div()
            .mt(px(8.))
            .flex()
            .flex_wrap()
            .gap_y(px(4.))
            .text_size(px(11.))
            .text_color(muted)
            .child(quarter(stat("cron", "Cron", job.cron.clone(), c)))
            .child(quarter(stat(
                "schedule",
                "Schedule",
                describe_cron(&job.cron),
                c,
            )))
            .child(quarter(stat(
                "last",
                "Last",
                types::fmt_rel(job.last_run_at, now, &tz),
                c,
            )))
            .child(quarter(stat(
                "next",
                "Next",
                types::next_long(job.next_run_at, p.due_now, &tz),
                c,
            )))
            .child(quarter(stat("cwd", "cwd", job.cwd.clone(), c)));
        if let Some(m) = job.model.as_deref().filter(|m| !m.is_empty()) {
            stats = stats.child(quarter(stat("model", "Model", m.to_owned(), c)));
        }
        if let Some(e) = job.effort_stat() {
            stats = stats.child(quarter(stat("effort", "Effort", e.to_owned(), c)));
        }
        let top = tagged("schedule-detail-top")
            .flex_none()
            .border_b_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .px(px(16.))
            .py(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        tagged("schedule-detail-name")
                            // page.tsx:582: an `<h2>`.
                            .id("schedule-detail-name")
                            .role(Role::Heading)
                            .aria_level(2)
                            .aria_label(job.name.clone())
                            .min_w_0()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(job.name.clone())
                            .a11y(),
                    )
                    .child(buttons),
            )
            .child(stats);
        let skip = types::active_skip(job).map(|s| {
            let amber = step("amber-500");
            let why = format!("{} · {}", s.text, types::fmt_rel(Some(s.at), now, &tz));
            tagged("schedule-skip-banner")
                // page.tsx:633-636: `role="status"` (a polite live region),
                // read as its text.
                .id("schedule-skip-banner")
                .a11y_message(
                    Message::Status,
                    Live::Polite,
                    format!("Last run didn't start {why}"),
                )
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .border_b_1()
                .border_color(a(amber, 40.))
                .bg(a(amber, 10.))
                .px(px(16.))
                .py(px(6.))
                .text_size(px(12.))
                .child(icon("TriangleAlert", 14., h(step("amber-400"))))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child("Last run didn't start"),
                )
                .child(div().min_w_0().truncate().text_color(muted).child(why))
        });
        let runs = self.runs_list(p, now, runs_scroll, c, cx);
        let pane = match p.active_run() {
            Some(r) => self.transcript(p, r, c).into_any_element(),
            None => tagged("schedule-pick-run")
                .flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_size(px(14.))
                .text_color(muted)
                .child("Pick a run.")
                .into_any_element(),
        };
        tagged("schedule-detail")
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .child(top)
            .children(skip)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(runs)
                    .child(
                        tagged("schedule-run-pane")
                            .id("schedule-run-pane")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .child(pane)
                            .a11y()
                            .keyboard_scroll(self.theme),
                    ),
            )
    }

    fn runs_list(
        &self,
        p: &SchedulePage,
        now: f64,
        scroll: &ScrollHandle,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> A11yExtra<Stateful<Div>> {
        let muted = h(c.muted);
        let tz = Local;
        let panel = h(c.panel);
        let mut col = div()
            .id("schedule-runs")
            .debug_selector(|| "schedule-runs".into())
            .flex()
            .flex_col()
            .flex_none()
            .w(px(320.))
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(h(c.border))
            .scroll_focus_into_view(scroll)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel_2, 40.))
                    .px(px(12.))
                    .py(px(6.))
                    .text_size(px(11.))
                    .child(div().font_weight(FontWeight::MEDIUM).child("Runs"))
                    .child(
                        tagged("schedule-runs-count")
                            .text_color(muted)
                            .child(format!("({})", p.runs.len())),
                    )
                    .child(div().flex_1())
                    .child(
                        hit("schedule-runs-refresh")
                            // page.tsx:651-657: an icon button named by its
                            // `title`.
                            .pressable(Role::Button, "Refresh runs", c.accent)
                            .rounded(px(4.))
                            .p(px(2.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(panel))
                            .tooltip(tooltip("Refresh runs".into()))
                            .child(icon("RefreshCw", 12., muted))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(SchedulePage::refresh_runs, cx)
                            }))
                            .a11y(),
                    ),
            );
        if p.runs.is_empty() {
            return col.child(
                tagged("schedule-runs-empty")
                    .flex()
                    .justify_center()
                    .px(px(12.))
                    .py(px(24.))
                    .text_size(px(11.))
                    .text_color(muted)
                    .child("No runs yet."),
            );
        }
        for r in &p.runs {
            let active = p.active_run_id.as_deref() == Some(r.id.as_str());
            let panel_2 = h(c.panel_2);
            let id = r.id.clone();
            let (border, bg, fg) = match r.status {
                // CC 2.1.347 (`d7b6ccb6`, page.tsx:63): `border-blue-400/50
                // bg-blue-500/15 text-blue-200` — blue, distinct from amber
                // `cancelled` and sky `running`.
                RunStatus::NeedsInput => (
                    a(step("blue-400"), 50.),
                    a(step("blue-500"), 15.),
                    h(step("blue-200")),
                ),
                _ => match r.status.tone() {
                    Some(t) => {
                        let base = step(&format!("{t}-500"));
                        let border = if r.status == RunStatus::Success {
                            30.
                        } else {
                            40.
                        };
                        (a(base, border), a(base, 10.), h(step(&format!("{t}-200"))))
                    }
                    None => (h(c.border), h(c.panel_2), muted),
                },
            };
            let running = r.status == RunStatus::Running;
            let started = types::fmt_rel(Some(r.started_at), now, &tz);
            // page.tsx:667-712: a `<button>`; its status and start name it,
            // the rest of its text (attached / unattended, the duration,
            // cost and note) describes it.
            let named = format!("{} {started}", r.chip());
            let described = match r.live_kind() {
                Some(kind) => format!("{} {}", kind.label, r.line()),
                None => r.line(),
            };
            let mut head = div().flex().w_full().items_center().gap(px(8.)).child(
                tagged(format!("schedule-run-status-{}", r.id))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .px(px(6.))
                    .py(px(2.))
                    .text_size(px(10.))
                    .text_color(fg)
                    .test_text(r.chip().to_uppercase())
                    .when(running, |d| {
                        let sel = format!("schedule-run-pulse-{}", r.id);
                        d.child(pulse(
                            div().size(px(6.)).rounded_full().bg(fg).debug_selector({
                                let sel = sel.clone();
                                move || sel.clone()
                            }),
                            ElementId::Name(sel.into()),
                        ))
                    })
                    .child(upper(r.chip())),
            );
            if let Some(kind) = r.live_kind() {
                let (label, tip, eye) = (kind.label, kind.tooltip, kind.icon);
                head = head.child(
                    hit(format!("run-live-kind-{}", r.id))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel_2))
                        .px(px(6.))
                        .py(px(2.))
                        .text_size(px(10.))
                        .text_color(muted)
                        .tooltip(tooltip(tip.into()))
                        .test_text(label.to_uppercase())
                        .child(icon(eye, 12., muted))
                        .child(upper(label)),
                );
            }
            head = head.child(div().flex_1()).child(
                div()
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .text_color(muted)
                    .child(started),
            );
            col = col.child(
                hit(format!("schedule-run-{}", r.id))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .w_full()
                    .border_b_1()
                    .border_color(h(c.border))
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(11.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(panel_2))
                    .when(!active, |d| d.hover(move |d| d.bg(panel_2.opacity(0.6))))
                    .child(head)
                    .child(
                        tagged(format!("schedule-run-line-{}", r.id))
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(r.line()),
                    )
                    .pressable(Role::Button, named, c.accent)
                    .aria_description(described)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.act(move |p| p.select_run(&id), cx)
                    }))
                    .a11y(),
            );
        }
        col
    }

    /// `RunTranscript` (page.tsx:731).
    fn transcript(&self, p: &SchedulePage, r: &Run, c: &Colors) -> Div {
        let tz = Local;
        let mut stats = div()
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .pb(px(8.));
        for s in r.stats(&tz) {
            stats = stats.child(stat(s.key, s.label, s.value, c));
        }
        let events = p.transcript();
        let body = if events.is_empty() {
            tagged("schedule-transcript-empty")
                .text_color(h(c.muted))
                .child("No captured events.")
                .into_any_element()
        } else {
            // `max-h-[60vh] overflow-auto`, and no wrap: an event is one line
            // and scrolls sideways (GF618). GPUI counts only the box of the
            // text, so that one is as wide as its longest line.
            tagged("schedule-transcript-pre")
                .id("schedule-transcript-pre")
                .overflow_scroll()
                .flex_none()
                .max_h(self.height * 0.6)
                .flex()
                .items_start()
                .rounded(px(6.))
                .border_1()
                .border_color(h(c.border))
                .bg(h(c.panel_2))
                .font_family(fonts::MONO)
                .text_size(px(11.))
                .line_height(px(16.))
                .child(
                    tagged("schedule-transcript-lines")
                        .flex_none()
                        .min_w_full()
                        .whitespace_nowrap()
                        .p(px(8.))
                        .children(
                            p.transcript_text()
                                .lines()
                                .map(|l| div().child(preserve_indent(l)))
                                .collect::<Vec<_>>(),
                        ),
                )
                .a11y()
                .keyboard_scroll(self.theme)
                .into_any_element()
        };
        tagged("schedule-transcript")
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(16.))
            .py(px(16.))
            .text_size(px(12.))
            .child(stats)
            .child(body)
    }

    /// `JobForm` (page.tsx:413) with its `CronEditor`.
    fn form(
        &self,
        form: &crate::page::Form,
        scroll: &ScrollHandle,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> A11yExtra<Stateful<Div>> {
        let Some(i) = &self.inputs else {
            return div().id("schedule-form").a11y();
        };
        // Each field is named by its `<Field label>` (page.tsx:834-840).
        // (Tab's focus scrolls a field's frame into view, U22k2c.)
        // `px-2 py-1.5 text-sm` (the name, page.tsx:505) or `px-2 py-1.5
        // font-mono text-xs` (:525, :537): the frame draws the box around a
        // bare line (U21p13n).
        let line = |sel: &str, label: &'static str, input: &Entity<InputState>, mono: bool| {
            let look = if mono {
                TextBox::XS.mono()
            } else {
                TextBox::SM
            };
            scroll::field(
                input_frame(sel, h(c.border), c)
                    .px(px(8.))
                    .py(px(6.))
                    .child(look.bare(Input::new(input).aria_label(label))),
            )
        };
        let v = &form.fields;
        let can = form.can_submit();
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        let efforts = match &self.effort_select {
            Some(s) => s.render(self.theme, cx, |this: &mut Self, a, _, cx| {
                this.effort_answer(a, cx)
            }),
            None => div().into_any_element(),
        };
        hit("schedule-form")
            .flex()
            .flex_col()
            .gap(px(16.))
            .size_full()
            .overflow_y_scroll()
            .p(px(24.))
            .scroll_focus_into_view(scroll)
            .child(
                // page.tsx:474: an `<h2>`.
                div()
                    .id("schedule-form-title")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label("New scheduled job")
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("New scheduled job")
                    .a11y(),
            )
            .child(field("Name", line("name", "Name", &i.name, false), c))
            .child(field("Cron expression", self.cron_editor(&v.cron, i, c, cx), c))
            .child(field(
                "Prompt (or /slash command)",
                scroll::field(
                    // `resize-y` (page.tsx:492, U14c4): the browser's
                    // corner drags the box's height.
                    tab_leaves(input_frame("prompt", h(c.border), c))
                        .relative()
                        .h(px(self.prompt_area_height()))
                        .child(
                            Textarea::new(&i.prompt)
                                .aria_label("Prompt (or /slash command)")
                                .h_full()
                                .text_size(px(12.))
                                // `text-xs`: 16 px lines.
                                .line_height(px(16.))
                                .font_family(fonts::MONO),
                        )
                        .child(resize::resizer("schedule-form-prompt-resize").on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, _, _| {
                                this.press_prompt_resizer(f32::from(e.position.y))
                            }),
                        )),
                ),
                c,
            ))
            .child(field(
                "Working directory",
                line("cwd", "Working directory", &i.cwd, true),
                c,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(field(
                                "Model (optional)",
                                line("model", "Model (optional)", &i.model, true),
                                c,
                            )),
                    )
                    .child(
                        hit("schedule-effort")
                            // `grid-cols-[minmax(0,1fr)_10rem]`.
                            .w(px(160.))
                            .flex_none()
                            .tooltip(tooltip("Reasoning effort for each run. Default uses the model's own level; models without effort ignore it.".into()))
                            .child(field("Effort (optional)", efforts, c)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(h(c.border))
                    .pt(px(12.))
                    .child(
                        hit("schedule-form-cancel")
                            // page.tsx:533-539.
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
                                        p.discard();
                                        Vec::new()
                                    },
                                    cx,
                                )
                            }))
                            .a11y(),
                    )
                    .child(
                        accent_button("schedule-form-save", c)
                            .px(px(12.))
                            .py(px(6.))
                            .text_size(px(12.))
                            .when(!can, |d| d.opacity(0.4).cursor_default())
                            .child(icon("Save", 12., h(step("white"))))
                            .child(if form.submitting { "Saving…" } else { "Save" })
                            // page.tsx:540-546: `disabled={!canSubmit}` (no
                            // tab stop); the foreground ring, as on the
                            // other accent buttons.
                            .clickable_or_disabled(
                                !can,
                                Role::Button,
                                if form.submitting { "Saving…" } else { "Save" },
                                c.foreground,
                                cx.listener(|this, _, _, cx| this.submit(cx)),
                            ),
                    ),
            )
            .text_color(h(c.foreground))
    }

    /// `CronEditor` (CronEditor.tsx).
    fn cron_editor(&self, value: &str, i: &Inputs, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let validation = cron::validate_cron(value);
        let border = if validation.is_ok() {
            h(c.border)
        } else {
            a(step("amber-500"), 50.)
        };
        let mut presets = div().flex().flex_wrap().gap(px(6.));
        let trimmed = claudius_agent::js::trim(value);
        let (panel, panel_2) = (h(c.panel), h(c.panel_2));
        for (n, (label, cron)) in CRON_PRESETS.iter().enumerate() {
            let selected = trimmed == *cron;
            let cron: &'static str = cron;
            presets = presets.child(
                hit(format!("schedule-preset-{n}"))
                    // CronEditor.tsx:31-43: a `<button>` named by its label.
                    .pressable(Role::Button, *label, c.accent)
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if selected { h(c.accent) } else { h(c.border) })
                    .bg(if selected { panel } else { panel_2 })
                    .when(!selected, move |d| d.hover(move |d| d.bg(panel)))
                    .px(px(8.))
                    .py(px(2.))
                    .font_family(fonts::MONO)
                    .text_size(px(10.))
                    .cursor_pointer()
                    .child(*label)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.pick_preset(cron, window, cx)),
                    )
                    .a11y(),
            );
        }
        let result = match &validation {
            Ok(cron) => {
                let tz = Local;
                let fires = cron::next_fires(cron, 5, self.now());
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child({
                        let description = describe_cron(cron);
                        tagged("schedule-cron-description")
                            .text_size(px(11.))
                            .text_color(muted)
                            .test_text(description.clone())
                            .child(description)
                    })
                    .child(
                        tagged("schedule-cron-fires")
                            .rounded(px(6.))
                            .border_1()
                            .border_color(h(c.border))
                            .bg(a(c.panel, 40.))
                            .p(px(8.))
                            .child(
                                div()
                                    .mb(px(4.))
                                    .text_size(px(10.))
                                    .text_color(muted)
                                    .child(upper("Next 5 fires (local)")),
                            )
                            .children(fires.iter().map(|t| {
                                div()
                                    .font_family(fonts::MONO)
                                    .text_size(px(11.))
                                    .text_color(h(c.foreground))
                                    .child(types::locale_string(&tz, *t as f64))
                            })),
                    )
            }
            Err(e) => {
                let amber = step("amber-500");
                div().child(
                    tagged("schedule-cron-error")
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(amber, 30.))
                        .bg(a(amber, 10.))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(11.))
                        .text_color(h(step("amber-200")))
                        .child(e.clone()),
                )
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                // `px-2 py-1.5 font-mono text-sm` (CronEditor.tsx:25): the
                // frame draws the box around a bare line (U21p13n).
                scroll::field(
                    input_frame("cron", border, c)
                        .px(px(8.))
                        .py(px(6.))
                        .child(
                            TextBox::SM.mono().bare(
                                Input::new(&i.cron)
                                    // The `<Field label>` around the editor names
                                    // its first control, this field.
                                    .aria_label("Cron expression"),
                            ),
                        ),
                ),
            )
            .child(presets)
            .child(result)
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(muted)
                    .child("Five-field expression — minute hour day-of-month month day-of-week. No seconds field."),
            )
    }

    /// The discard / delete `confirm()` (`claudius-dialog`).
    fn confirm(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        Some(d.render(self.theme, cx, |this: &mut Self, answer, _, cx| {
            this.act(|p| p.answer(answer.ok()), cx)
        }))
    }
}
