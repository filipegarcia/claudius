//! [`FixtureOps`]: a fake updater for the tests and the screenshots. Each
//! operation answers with what the test set up (a status, an update, a
//! stage's steps), records that it was called, and can be held until the
//! test releases it, to see the states in between. It touches nothing:
//! no network, no file, no process, no quit; a "staged bundle" is only a
//! path in a string.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use claudius_self_update::{
    ApplyFailure, CheckResult, RELEASES_URL, ReleaseFile, StageFailure, Staged, UpdateTarget,
    UpdaterStatus,
};
use futures::FutureExt as _;
use futures::channel::oneshot;

use crate::ops::{OpFuture, StatusSender, UpdaterOps};

/// A label the fixtures use (`v0.3.330.1`).
pub const DEMO_LABEL: &str = "0.3.330.1";

/// What an operation was asked.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    LaunchCheck,
    Check,
    /// The label of the update staged.
    Stage(String),
    /// The staged bundle applied.
    Apply(String),
    OpenAppManagementSettings,
}

struct State {
    calls: Vec<Call>,
    launch: Option<UpdaterStatus>,
    checks: VecDeque<CheckResult>,
    /// What a check answers once `checks` is empty.
    default_check: CheckResult,
    /// The stage's statuses before it ends, and whether it ends staged.
    stage_steps: Option<Vec<UpdaterStatus>>,
    stage_ok: bool,
    /// Why the next stages fail, oldest first, before `stage_ok` counts.
    stage_failures: VecDeque<String>,
    apply: Result<(), ApplyFailure>,
    held: bool,
    holds: Vec<oneshot::Sender<()>>,
}

/// The fake: see the [module docs](self).
pub struct FixtureOps {
    armed: bool,
    state: Arc<Mutex<State>>,
}

/// The update an `available` check offers for `label`.
pub fn target(label: &str) -> UpdateTarget {
    let zip = ReleaseFile {
        url: format!("Claudius-Native-{label}-mac-arm64.zip"),
        sha512: None,
        size: None,
        signature: None,
    };
    UpdateTarget {
        label: label.to_string(),
        tag: format!("v{label}"),
        target_version: "0.3.330".to_string(),
        target_release: Some(1.),
        files: vec![zip.clone()],
        zip: Some(zip),
    }
}

/// A check finding `label`.
pub fn available(label: &str) -> CheckResult {
    CheckResult {
        status: UpdaterStatus::Available {
            version: label.to_string(),
        },
        update: Some(target(label)),
    }
}

/// A check settling to `status` with nothing to offer.
pub fn answer(status: UpdaterStatus) -> CheckResult {
    CheckResult {
        status,
        update: None,
    }
}

/// What a stage of `label` stages (a path only).
pub fn staged(label: &str) -> Staged {
    let staging = "/fixture/update-staging".to_string();
    let extract = format!("{staging}/claudius-update-{label}");
    Staged {
        app: format!("{extract}/Claudius.app"),
        extract_dir: extract,
        staging_dir: staging,
        label: label.to_string(),
        tag: format!("v{label}"),
        target_version: "0.3.330".to_string(),
        target_release: Some(1.),
    }
}

/// `manual-download` for `label`.
pub fn manual_download(label: &str) -> UpdaterStatus {
    UpdaterStatus::ManualDownload {
        version: label.to_string(),
        url: RELEASES_URL.to_string(),
    }
}

/// A stage's usual steps: `downloading 0`, `downloading 42`, `installing`.
pub fn stage_steps(label: &str) -> Vec<UpdaterStatus> {
    vec![
        UpdaterStatus::Downloading { percent: 0 },
        UpdaterStatus::Downloading { percent: 42 },
        UpdaterStatus::Installing {
            version: label.to_string(),
        },
    ]
}

impl FixtureOps {
    /// An armed fake: checks answer `up-to-date 0.3.327.0`, stages take
    /// [`stage_steps`] and succeed, applies start.
    pub fn armed() -> Arc<FixtureOps> {
        Arc::new(FixtureOps::new(true))
    }

    /// An unarmed one (dev, tests, `CLAUDIUS_UPDATER_DISABLED=1`).
    pub fn unarmed() -> Arc<FixtureOps> {
        Arc::new(FixtureOps::new(false))
    }

    fn new(armed: bool) -> FixtureOps {
        FixtureOps {
            armed,
            state: Arc::new(Mutex::new(State {
                calls: Vec::new(),
                launch: None,
                checks: VecDeque::new(),
                default_check: answer(UpdaterStatus::UpToDate {
                    version: "0.3.327.0".to_string(),
                }),
                stage_steps: None,
                stage_ok: true,
                stage_failures: VecDeque::new(),
                apply: Ok(()),
                held: false,
                holds: Vec::new(),
            })),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What the first check's post-launch block reports.
    pub fn set_launch(&self, status: Option<UpdaterStatus>) {
        self.state().launch = status;
    }

    /// The next check's answer (queued; then the default again).
    pub fn push_check(&self, result: CheckResult) {
        self.state().checks.push_back(result);
    }

    /// What every check answers once the queue is empty.
    pub fn set_default_check(&self, result: CheckResult) {
        self.state().default_check = result;
    }

    /// The stage's steps before it ends, and whether it ends staged
    /// (`downloaded`) or not (`manual-download`).
    pub fn set_stage(&self, steps: Vec<UpdaterStatus>, ok: bool) {
        let mut s = self.state();
        s.stage_steps = Some(steps);
        s.stage_ok = ok;
    }

    /// The next stage (queued) fails for `reason`.
    pub fn push_stage_failure(&self, reason: &str) {
        self.state().stage_failures.push_back(reason.to_owned());
    }

    /// What an apply answers.
    pub fn set_apply(&self, result: Result<(), ApplyFailure>) {
        self.state().apply = result;
    }

    /// Operations called from now on wait for [`FixtureOps::release`] (a
    /// stage after sending its steps).
    pub fn hold(&self) {
        self.state().held = true;
    }

    /// Lets every held operation answer, and stops holding.
    pub fn release(&self) {
        let holds = {
            let mut s = self.state();
            s.held = false;
            std::mem::take(&mut s.holds)
        };
        for h in holds {
            let _ = h.send(());
        }
    }

    /// Every call so far, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.state().calls.clone()
    }

    /// Records `call`, and the gate it waits at when held.
    fn enter(&self, call: Call) -> Option<oneshot::Receiver<()>> {
        let mut s = self.state();
        s.calls.push(call);
        if s.held {
            let (tx, rx) = oneshot::channel();
            s.holds.push(tx);
            Some(rx)
        } else {
            None
        }
    }
}

async fn wait(gate: Option<oneshot::Receiver<()>>) {
    if let Some(rx) = gate {
        let _ = rx.await;
    }
}

impl UpdaterOps for FixtureOps {
    fn armed(&self) -> bool {
        self.armed
    }

    fn launch_check(&self) -> OpFuture<Option<UpdaterStatus>> {
        let gate = self.enter(Call::LaunchCheck);
        let launch = self.state().launch.clone();
        async move {
            wait(gate).await;
            launch
        }
        .boxed()
    }

    fn check(&self) -> OpFuture<CheckResult> {
        let gate = self.enter(Call::Check);
        let result = {
            let mut s = self.state();
            s.checks
                .pop_front()
                .unwrap_or_else(|| s.default_check.clone())
        };
        async move {
            wait(gate).await;
            result
        }
        .boxed()
    }

    fn stage(
        &self,
        target: UpdateTarget,
        progress: StatusSender,
    ) -> OpFuture<Result<Staged, StageFailure>> {
        let label = target.label.clone();
        let gate = self.enter(Call::Stage(label.clone()));
        let (steps, failure) = {
            let mut s = self.state();
            let failed = (!s.stage_ok).then(|| "fixture: the download failed".to_owned());
            (
                s.stage_steps.clone().unwrap_or_else(|| stage_steps(&label)),
                s.stage_failures.pop_front().or(failed),
            )
        };
        async move {
            for step in steps {
                let _ = progress.unbounded_send(step);
            }
            wait(gate).await;
            let Some(reason) = failure else {
                let _ = progress.unbounded_send(UpdaterStatus::Downloaded {
                    version: label.clone(),
                });
                return Ok(staged(&label));
            };
            let status = manual_download(&label);
            let _ = progress.unbounded_send(status.clone());
            Err(StageFailure { status, reason })
        }
        .boxed()
    }

    fn apply(&self, staged: Staged) -> OpFuture<Result<(), ApplyFailure>> {
        let gate = self.enter(Call::Apply(staged.app.clone()));
        let result = self.state().apply.clone();
        async move {
            wait(gate).await;
            result
        }
        .boxed()
    }

    fn open_app_management_settings(&self) -> OpFuture<()> {
        // Recorded when the future runs, not when it is made (the trait's
        // "its future does the work"): an updater that drops the future
        // records nothing.
        let state = self.state.clone();
        async move {
            state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .calls
                .push(Call::OpenAppManagementSettings);
        }
        .boxed()
    }
}
