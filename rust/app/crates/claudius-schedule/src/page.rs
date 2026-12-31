//! [`SchedulePage`]: `SchedulePage` (page.tsx:68) with its `JobForm`,
//! `JobDetail`, `RunTranscript` and `SessionLoopsGroup` state, as a model.
//! Each user action and each settled request is a method; what the page
//! then asks for (a request, a stream, a timer) comes back as [`Out`]s for
//! the view to carry out. The page's clocks are its own fields
//! ([`SchedulePage::tick_due`], [`SchedulePage::tick_loops`]), set by the
//! view's intervals, so the rules are testable at any time.

use std::collections::BTreeSet;

use claudius_agent::js;
use serde_json::{Value, json};

use crate::data::{Created, NewJob, ReadOnly};
use crate::types::{Job, LoopItem, Run, RunStatus};

/// The new-job form's initial cron (page.tsx:428).
pub const DEFAULT_CRON: &str = "*/5 * * * *";

/// What the page asks its host for.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// `GET /api/schedule` (the reply carries `generation`; an older one
    /// was aborted).
    Jobs {
        generation: u64,
    },
    /// `GET /api/schedule/<id>/runs?limit=50`.
    Runs {
        generation: u64,
        job_id: String,
    },
    /// `GET /api/schedule/session-loops`.
    Loops,
    CancelLoop {
        key: String,
        session_id: String,
        loop_id: String,
    },
    Create(NewJob),
    Patch {
        id: String,
        patch: Value,
    },
    Delete {
        id: String,
    },
    RunNow {
        id: String,
    },
    /// `setTimeout(() => { refresh(); refreshRuns(); }, 1500)` after a
    /// run-now (page.tsx:289).
    RefreshAfter {
        ms: u64,
    },
    /// Open the run's EventSource (a previous one is closed first).
    OpenStream {
        generation: u64,
        job_id: String,
        run_id: String,
    },
    /// `es.close()`.
    CloseStream,
    /// `<Link href>` (the header's "Chat", or a session loop's owning session).
    Navigate(String),
    /// Finish a Back navigation that was held for the dirty-form confirm
    /// (`useConfirmBackWhenDirty`, CC 2.1.334 `3e05f6df`).
    GoBack,
}

/// A `window.confirm` the page is waiting on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    /// "Discard unsaved changes?" (page.tsx:80).
    Discard,
    /// "Discard unsaved changes?" triggered by Back (`useConfirmBackWhenDirty`).
    DiscardAndBack,
    /// "Delete this job and its run history?" (page.tsx:279).
    Delete(String),
}

impl Confirm {
    pub fn message(&self) -> &'static str {
        match self {
            Confirm::Discard | Confirm::DiscardAndBack => "Discard unsaved changes?",
            Confirm::Delete(_) => "Delete this job and its run history?",
        }
    }
}

/// `JobForm`'s fields (page.tsx:425-442); `effort` `""` is the model's
/// default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fields {
    pub name: String,
    pub cron: String,
    pub prompt: String,
    pub cwd: String,
    pub model: String,
    pub effort: String,
}

impl Default for Fields {
    fn default() -> Self {
        Fields {
            name: String::new(),
            cron: DEFAULT_CRON.into(),
            prompt: String::new(),
            cwd: String::new(),
            model: String::new(),
            effort: String::new(),
        }
    }
}

/// `isScheduleFormDirty(current, initial)` (schedule-form.ts:23): any
/// field differs.
pub fn is_form_dirty(current: &Fields, initial: &Fields) -> bool {
    current.name != initial.name
        || current.cron != initial.cron
        || current.prompt != initial.prompt
        || current.cwd != initial.cwd
        || current.model != initial.model
        || current.effort != initial.effort
}

/// The new-job form while it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    /// Bumped per form shown: the view makes new inputs for a new one.
    pub generation: u64,
    pub initial: Fields,
    pub fields: Fields,
    pub submitting: bool,
}

impl Form {
    pub fn dirty(&self) -> bool {
        is_form_dirty(&self.fields, &self.initial)
    }

    /// `canSubmit` (page.tsx:451): name, cron and prompt not blank, and not
    /// already saving.
    pub fn can_submit(&self) -> bool {
        !js::trim(&self.fields.name).is_empty()
            && !js::trim(&self.fields.cron).is_empty()
            && !js::trim(&self.fields.prompt).is_empty()
            && !self.submitting
    }
}

/// A form field, for [`SchedulePage::set_field`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldId {
    Name,
    Cron,
    Prompt,
    Cwd,
    Model,
    Effort,
}

/// The job and run the page opens on (`?job=<id>&run=<id>`, U15a4): a
/// finished run's notification lands there (`notificationPath`,
/// lib/shared/notification-jump.ts). `ScheduleFocus`
/// (lib/shared/schedule-focus.ts).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Focus {
    pub job: String,
    pub run: Option<String>,
}

impl Focus {
    /// `readScheduleFocus(searchParams)`: none without a `job` (a `run`
    /// alone names nothing); an empty value is none.
    pub fn read(job: Option<&str>, run: Option<&str>) -> Option<Focus> {
        let job = job.filter(|j| !j.is_empty())?;
        Some(Focus {
            job: job.to_owned(),
            run: run.filter(|r| !r.is_empty()).map(str::to_owned),
        })
    }
}

/// The run's live stream: which run it is for, and whether it is still
/// open (closed by the server's done event, it stays closed for that run
/// key, as the TS effect doesn't re-run until the run's id or status
/// changes).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stream {
    key: String,
    open: bool,
}

/// See the module docs.
#[derive(Clone, Debug)]
pub struct SchedulePage {
    pub jobs: Vec<Job>,
    pub active_id: Option<String>,
    pub runs: Vec<Run>,
    pub loading: bool,
    pub error: Option<String>,
    pub creating: bool,
    pub form: Option<Form>,
    pub confirm: Option<Confirm>,
    pub loops: Vec<LoopItem>,
    pub loops_error: Option<String>,
    /// The "cancelling…" markers, by [`LoopItem::key`].
    pub cancelling: BTreeSet<String>,
    /// `JobDetail`'s `activeRunId` (reset with the job: `key={active.id}`).
    pub active_run_id: Option<String>,
    /// `RunTranscript`'s `liveEvents`.
    pub live_events: Vec<Value>,
    live_key: Option<String>,
    stream: Option<Stream>,
    stream_generation: u64,
    /// The 30 s "now" of the jobs list and the detail's Next stat.
    pub due_now: f64,
    /// The session loops' 1 s "now".
    pub loops_now: f64,
    jobs_generation: u64,
    runs_generation: u64,
    form_generation: u64,
    /// The focus the URL named, until the first jobs reply consumes it
    /// (`focusRef`, schedule/page.tsx:125, :155-165).
    focus: Option<Focus>,
    /// The focused run, until its row shows and is scrolled into view (the
    /// row's `ref`, schedule/page.tsx:620-622, :723); dropped with its job.
    scroll_to_run: Option<String>,
    /// U14c1: the native engine answers the schedule read-only (another
    /// Claudius process runs the jobs, or its scheduler is off): the page
    /// says so, and New job, Create your first job, Enable / Disable, Run
    /// now and Delete are off ([`SchedulePage::set_read_only`]).
    pub read_only: Option<ReadOnly>,
}

impl SchedulePage {
    /// The page mounted at `now`: the jobs and the session loops are
    /// fetched.
    pub fn mount(now: f64) -> (SchedulePage, Vec<Out>) {
        SchedulePage::mount_focused(now, None)
    }

    /// The page mounted at `now` on `/schedule?job=&run=` (U15a4): the first
    /// jobs reply selects the focused job when it holds it, and its detail
    /// opens the focused run (scrolled into view once its row shows); an id
    /// the reply doesn't hold just shows the page.
    pub fn mount_focused(now: f64, focus: Option<Focus>) -> (SchedulePage, Vec<Out>) {
        let page = SchedulePage {
            jobs: Vec::new(),
            active_id: None,
            runs: Vec::new(),
            loading: true,
            error: None,
            creating: false,
            form: None,
            confirm: None,
            loops: Vec::new(),
            loops_error: None,
            cancelling: BTreeSet::new(),
            active_run_id: None,
            live_events: Vec::new(),
            live_key: None,
            stream: None,
            stream_generation: 0,
            due_now: now,
            loops_now: now,
            jobs_generation: 1,
            runs_generation: 0,
            form_generation: 0,
            focus,
            scroll_to_run: None,
            read_only: None,
        };
        (page, vec![Out::Jobs { generation: 1 }, Out::Loops])
    }

    // ---- reads -------------------------------------------------------------

    /// `active` (page.tsx:247).
    pub fn active(&self) -> Option<&Job> {
        let id = self.active_id.as_deref()?;
        self.jobs.iter().find(|j| j.id == id)
    }

    /// `activeRun` (page.tsx:568).
    pub fn active_run(&self) -> Option<&Run> {
        let id = self.active_run_id.as_deref()?;
        self.runs.iter().find(|r| r.id == id)
    }

    /// `hasLive` (page.tsx:174): the runs poll runs while it holds.
    pub fn has_live(&self) -> bool {
        self.runs.iter().any(|r| r.status == RunStatus::Running)
    }

    /// The loops shown (page.tsx:886): the stale wake-ups dropped.
    pub fn visible_loops(&self) -> Vec<&LoopItem> {
        self.loops
            .iter()
            .filter(|l| !l.is_stale(self.loops_now))
            .collect()
    }

    /// The group's count (page.tsx:887).
    pub fn live_loop_count(&self) -> usize {
        self.visible_loops()
            .iter()
            .filter(|l| !l.inner.cancelled)
            .count()
    }

    /// A loop is muted (cancelled, or being cancelled).
    pub fn is_muted(&self, l: &LoopItem) -> bool {
        l.inner.cancelled || self.cancelling.contains(&l.key())
    }

    /// The transcript the run pane shows (page.tsx:798): the live events
    /// while it runs, else the stored ones.
    pub fn transcript(&self) -> Vec<Value> {
        match self.active_run() {
            Some(r) if r.status == RunStatus::Running => self.live_events.clone(),
            Some(r) => r.transcript.clone(),
            None => Vec::new(),
        }
    }

    /// The `<pre>`'s text: each event `JSON.stringify`'d, one per line.
    pub fn transcript_text(&self) -> String {
        self.transcript()
            .iter()
            .map(js::stringify)
            .collect::<Vec<_>>()
            .join("\n")
    }

    // ---- clocks ------------------------------------------------------------

    pub fn tick_due(&mut self, now: f64) {
        self.due_now = now;
    }

    pub fn tick_loops(&mut self, now: f64) {
        self.loops_now = now;
    }

    // ---- the jobs ----------------------------------------------------------

    /// `refresh` (page.tsx:134): loading, and the jobs again (the one in
    /// flight aborted).
    pub fn refresh(&mut self) -> Vec<Out> {
        self.loading = true;
        self.jobs_generation += 1;
        vec![Out::Jobs {
            generation: self.jobs_generation,
        }]
    }

    /// The jobs fetch settled (page.tsx:115-129).
    pub fn jobs_settled(&mut self, generation: u64, reply: Result<Vec<Job>, String>) -> Vec<Out> {
        if generation != self.jobs_generation {
            return Vec::new();
        }
        self.loading = false;
        match reply {
            Ok(jobs) => {
                let first = jobs.first().map(|j| j.id.clone());
                self.jobs = jobs;
                self.error = None;
                // The first reply consumes the focus (`applyScheduleFocus`).
                let focus = self.focus.take();
                if let Some(f) = focus.filter(|f| self.jobs.iter().any(|j| j.id == f.job)) {
                    let mut outs = self.set_active(Some(f.job));
                    // `JobDetail`'s `initialRunId`.
                    self.active_run_id = f.run.clone();
                    self.scroll_to_run = f.run;
                    outs.extend(self.reconcile());
                    return outs;
                }
                if self.active_id.is_none() {
                    return self.set_active(first);
                }
                self.reconcile()
            }
            Err(e) => {
                self.error = Some(e);
                Vec::new()
            }
        }
    }

    /// A job in the list was clicked (page.tsx:358).
    pub fn select(&mut self, id: &str) -> Vec<Out> {
        self.set_active(Some(id.to_owned()))
    }

    /// `setActiveId`: a new id resets the detail (its run) and fetches its
    /// runs; none clears the runs (page.tsx:142-165).
    fn set_active(&mut self, id: Option<String>) -> Vec<Out> {
        if self.active_id == id {
            return Vec::new();
        }
        self.active_id = id;
        self.active_run_id = None;
        self.scroll_to_run = None;
        let mut outs = Vec::new();
        match self.active_id.clone() {
            None => self.runs.clear(),
            Some(job_id) => {
                self.runs_generation += 1;
                outs.push(Out::Runs {
                    generation: self.runs_generation,
                    job_id,
                });
            }
        }
        outs.extend(self.reconcile());
        outs
    }

    /// `refreshRuns` (page.tsx:167), also the runs poll's tick.
    pub fn refresh_runs(&mut self) -> Vec<Out> {
        let Some(job_id) = self.active_id.clone() else {
            return Vec::new();
        };
        self.runs_generation += 1;
        vec![Out::Runs {
            generation: self.runs_generation,
            job_id,
        }]
    }

    /// The runs fetch settled (page.tsx:157): a list replaces the runs,
    /// `None` (not ok, failed) changes nothing.
    pub fn runs_settled(&mut self, generation: u64, reply: Option<Vec<Run>>) -> Vec<Out> {
        if generation != self.runs_generation {
            return Vec::new();
        }
        if let Some(runs) = reply {
            self.runs = runs;
        }
        self.reconcile()
    }

    // ---- the header and the form -------------------------------------------

    /// The header's "Chat" link.
    pub fn chat_link(&mut self) -> Vec<Out> {
        vec![Out::Navigate("/".into())]
    }

    /// U14c1: what the last jobs answer said about the schedule here (set
    /// before [`Self::jobs_settled`]). Read-only closes the form and drops a
    /// pending delete: neither can be sent.
    pub fn set_read_only(&mut self, read_only: Option<ReadOnly>) {
        self.read_only = read_only;
        if read_only.is_some() {
            self.close_form();
            if matches!(self.confirm, Some(Confirm::Delete(_) | Confirm::Discard)) {
                self.confirm = None;
            }
        }
    }

    /// The header's New job / Cancel (page.tsx:319).
    pub fn toggle_new(&mut self) -> Vec<Out> {
        if self.read_only.is_some() && !self.creating {
            return Vec::new();
        }
        if self.creating {
            self.discard();
        } else {
            self.open_form();
        }
        Vec::new()
    }

    /// "Create your first job" (page.tsx:347).
    pub fn open_form(&mut self) {
        if self.creating || self.read_only.is_some() {
            return;
        }
        self.creating = true;
        self.form_generation += 1;
        self.form = Some(Form {
            generation: self.form_generation,
            initial: Fields::default(),
            fields: Fields::default(),
            submitting: false,
        });
    }

    /// `discardCreate` (page.tsx:79): a dirty form asks first.
    pub fn discard(&mut self) {
        if self.form.as_ref().is_some_and(Form::dirty) {
            self.confirm = Some(Confirm::Discard);
            return;
        }
        self.close_form();
    }

    /// CC 2.1.334 (`3e05f6df`, `useConfirmBackWhenDirty`): called when the user
    /// triggers Back while on the Schedule page. If the new-job form is open
    /// and dirty, opens the discard confirmation and returns `true` (holding
    /// Back until the user confirms); otherwise returns `false`.
    pub fn request_back(&mut self) -> bool {
        if self.creating && self.form.as_ref().is_some_and(Form::dirty) {
            self.confirm = Some(Confirm::DiscardAndBack);
            return true;
        }
        false
    }

    fn close_form(&mut self) {
        self.creating = false;
        self.form = None;
    }

    /// A field was typed into (or a preset / effort picked).
    pub fn set_field(&mut self, field: FieldId, value: &str) {
        let Some(f) = self.form.as_mut() else {
            return;
        };
        let slot = match field {
            FieldId::Name => &mut f.fields.name,
            FieldId::Cron => &mut f.fields.cron,
            FieldId::Prompt => &mut f.fields.prompt,
            FieldId::Cwd => &mut f.fields.cwd,
            FieldId::Model => &mut f.fields.model,
            FieldId::Effort => &mut f.fields.effort,
        };
        *slot = value.to_owned();
    }

    /// The form's submit (page.tsx:455-471).
    pub fn submit(&mut self) -> Vec<Out> {
        if self.read_only.is_some() {
            return Vec::new();
        }
        let Some(f) = self.form.as_mut() else {
            return Vec::new();
        };
        if !f.can_submit() {
            return Vec::new();
        }
        f.submitting = true;
        let v = &f.fields;
        vec![Out::Create(NewJob {
            name: js::trim(&v.name).to_owned(),
            cron: js::trim(&v.cron).to_owned(),
            prompt: v.prompt.clone(),
            cwd: v.cwd.clone(),
            model: (!v.model.is_empty()).then(|| v.model.clone()),
            effort: (!v.effort.is_empty()).then(|| v.effort.clone()),
        })]
    }

    /// `onCreate`'s answer (page.tsx:255-266).
    pub fn create_settled(&mut self, reply: Created) -> Vec<Out> {
        if let Some(f) = self.form.as_mut() {
            f.submitting = false;
        }
        match reply {
            Created::Ok(job) => {
                let mut outs = self.refresh();
                outs.extend(self.set_active(Some(job.id)));
                self.close_form();
                outs
            }
            Created::Failed(e) => {
                self.error = Some(e);
                Vec::new()
            }
            Created::Rejected(_) => Vec::new(),
        }
    }

    // ---- the job -----------------------------------------------------------

    /// Enable / Disable (page.tsx:585).
    pub fn toggle_enabled(&mut self) -> Vec<Out> {
        if self.read_only.is_some() {
            return Vec::new();
        }
        let Some(job) = self.active() else {
            return Vec::new();
        };
        vec![Out::Patch {
            id: job.id.clone(),
            patch: json!({ "enabled": !job.enabled }),
        }]
    }

    /// `onPatch`'s answer: ok refreshes.
    pub fn patch_settled(&mut self, ok: bool) -> Vec<Out> {
        if ok { self.refresh() } else { Vec::new() }
    }

    /// Delete: asks first (page.tsx:279).
    pub fn ask_delete(&mut self) -> Vec<Out> {
        if self.read_only.is_some() {
            return Vec::new();
        }
        if let Some(id) = self.active_id.clone().filter(|_| self.active().is_some()) {
            self.confirm = Some(Confirm::Delete(id));
        }
        Vec::new()
    }

    /// The confirm's answer.
    pub fn answer(&mut self, yes: bool) -> Vec<Out> {
        let Some(q) = self.confirm.take() else {
            return Vec::new();
        };
        if !yes {
            return Vec::new();
        }
        match q {
            Confirm::Discard => {
                self.close_form();
                Vec::new()
            }
            Confirm::DiscardAndBack => {
                self.close_form();
                vec![Out::GoBack]
            }
            Confirm::Delete(id) => vec![Out::Delete { id }],
        }
    }

    /// `onDelete`'s answer (page.tsx:281-284).
    pub fn delete_settled(&mut self, id: &str, ok: bool) -> Vec<Out> {
        if !ok {
            return Vec::new();
        }
        let mut outs = Vec::new();
        if self.active_id.as_deref() == Some(id) {
            outs.extend(self.set_active(None));
        }
        outs.extend(self.refresh());
        outs
    }

    /// Run now (page.tsx:287).
    pub fn run_now(&mut self) -> Vec<Out> {
        if self.read_only.is_some() {
            return Vec::new();
        }
        match self.active() {
            Some(j) => vec![Out::RunNow { id: j.id.clone() }],
            None => Vec::new(),
        }
    }

    /// The run-now POST resolved: refresh both 1.5 s later. A rejected
    /// fetch throws before the timer is set.
    pub fn run_now_settled(&mut self, resolved: bool) -> Vec<Out> {
        if resolved {
            vec![Out::RefreshAfter { ms: 1500 }]
        } else {
            Vec::new()
        }
    }

    /// The run-now timer fired.
    pub fn refresh_both(&mut self) -> Vec<Out> {
        let mut outs = self.refresh();
        outs.extend(self.refresh_runs());
        outs
    }

    /// The focused run's place in the runs list once its row shows, for the
    /// view to scroll into view (`scrollIntoView({ block: "nearest" })`);
    /// asked once, as the row's `ref` runs when the row first mounts.
    pub fn take_scroll_to_run(&mut self) -> Option<usize> {
        let id = self.scroll_to_run.as_deref()?;
        let ix = self.runs.iter().position(|r| r.id == id)?;
        self.scroll_to_run = None;
        Some(ix)
    }

    /// The focused run while its row hasn't been scrolled to.
    pub fn scroll_to_run(&self) -> Option<&str> {
        self.scroll_to_run.as_deref()
    }

    /// A run in the runs list was clicked (page.tsx:668).
    pub fn select_run(&mut self, id: &str) -> Vec<Out> {
        self.active_run_id = Some(id.to_owned());
        self.reconcile()
    }

    // ---- the live stream ---------------------------------------------------

    /// After any change: reset the live buffer when the run's key changed
    /// (page.tsx:749-754), and open or close its stream (page.tsx:756-796).
    fn reconcile(&mut self) -> Vec<Out> {
        let run = self.active_run().cloned();
        let job_id = self.active_id.clone();
        let key = run.as_ref().map(Run::key);
        if key != self.live_key {
            self.live_key = key.clone();
            self.live_events.clear();
        }
        let wanted = match (&run, job_id) {
            (Some(r), Some(job)) if r.status == RunStatus::Running => Some((r, job)),
            _ => None,
        };
        let mut outs = Vec::new();
        match wanted {
            Some((r, job_id)) => {
                let k = format!("{job_id}/{}", r.key());
                if self.stream.as_ref().is_some_and(|s| s.key == k) {
                    return outs;
                }
                if self.stream.as_ref().is_some_and(|s| s.open) {
                    outs.push(Out::CloseStream);
                }
                self.stream_generation += 1;
                self.stream = Some(Stream { key: k, open: true });
                outs.push(Out::OpenStream {
                    generation: self.stream_generation,
                    job_id,
                    run_id: r.id.clone(),
                });
            }
            None => {
                if let Some(s) = self.stream.take()
                    && s.open
                {
                    outs.push(Out::CloseStream);
                }
            }
        }
        outs
    }

    /// The generation of the stream now open, if any.
    pub fn stream_generation(&self) -> Option<u64> {
        self.stream
            .as_ref()
            .filter(|s| s.open)
            .map(|_| self.stream_generation)
    }

    /// A message on the run's stream (page.tsx:765-786): the server's done
    /// (or not-live) event closes it and refreshes the runs; anything else
    /// that parses is appended.
    pub fn stream_message(&mut self, generation: u64, data: &str) -> Vec<Out> {
        if self.stream_generation(/* open */) != Some(generation) {
            return Vec::new();
        }
        let Ok(ev) = js::read(data).map(|r| r.value) else {
            return Vec::new();
        };
        let ty = ev.get("type").and_then(Value::as_str);
        let run_id = self.active_run_id.clone().unwrap_or_default();
        let done = ty == Some("ready")
            && ev.get("sessionId").and_then(Value::as_str) == Some(&format!("{run_id}:done"));
        let not_live = ty == Some("error")
            && ev.get("message").and_then(Value::as_str) == Some("run_not_live");
        if done || not_live {
            if let Some(s) = self.stream.as_mut() {
                s.open = false;
            }
            let mut outs = vec![Out::CloseStream];
            outs.extend(self.refresh_runs());
            return outs;
        }
        self.live_events.push(ev);
        Vec::new()
    }

    // ---- the session loops -------------------------------------------------

    /// The 5 s poll's tick (page.tsx:214).
    pub fn poll_loops(&mut self) -> Vec<Out> {
        vec![Out::Loops]
    }

    /// The loops poll settled (page.tsx:190-211): the list, and the
    /// cancelling markers kept only for loops still alive.
    pub fn loops_settled(&mut self, reply: Result<Vec<LoopItem>, String>) -> Vec<Out> {
        match reply {
            Ok(loops) => {
                let alive: BTreeSet<String> = loops
                    .iter()
                    .filter(|l| !l.inner.cancelled)
                    .map(LoopItem::key)
                    .collect();
                self.cancelling.retain(|k| alive.contains(k));
                self.loops = loops;
                self.loops_error = None;
            }
            Err(e) => self.loops_error = Some(e),
        }
        Vec::new()
    }

    /// A loop's ✕ (page.tsx:221): marked cancelling, then the request.
    pub fn cancel_loop(&mut self, key: &str) -> Vec<Out> {
        let Some(l) = self.loops.iter().find(|l| l.key() == key) else {
            return Vec::new();
        };
        let (session_id, loop_id) = (l.session_id.clone(), l.inner.id.clone());
        self.cancelling.insert(key.to_owned());
        vec![Out::CancelLoop {
            key: key.to_owned(),
            session_id,
            loop_id,
        }]
    }

    /// A loop card (or its "in <session>" link) was clicked (`3a306cbe`):
    /// navigate to `/?session=<encoded_session_id>`.
    pub fn open_loop_session(&mut self, session_id: &str) -> Vec<Out> {
        let encoded = claudius_core::js_string::encode_uri_component(session_id)
            .unwrap_or_else(|| session_id.to_owned());
        vec![Out::Navigate(format!("/?session={encoded}"))]
    }

    /// The cancel's answer: a failure drops the marker so it can be
    /// retried.
    pub fn cancel_settled(&mut self, key: &str, ok: bool) -> Vec<Out> {
        if !ok {
            self.cancelling.remove(key);
        }
        Vec::new()
    }
}
