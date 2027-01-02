//! The [`Updater`] entity: `useElectronUpdater` (lib/client/useElectronUpdater.ts)
//! joined to the IPC handlers it talks to (electron/ipc/updater.ts
//! `registerUpdaterHandlers`, L619-756), over an [`UpdaterOps`].
//!
//! - [`Updater::status`] is the hook's `status`: `idle` until something
//!   happens, then what the handlers broadcast. One entity for the app, so
//!   the Settings card (and, later, the banner and the modal: U30) read the
//!   same status.
//! - [`Updater::mount`] is the hook's mount effect (L49-52): one check, the
//!   first time a window shows it. The app calls it when its first window
//!   gets the updater; later calls do nothing.
//!   It also starts `periodicTimer`: a check every [`PERIODIC_CHECK`], by
//!   the wall clock, so time asleep counts.
//! - [`Updater::check`], [`Updater::download`], [`Updater::apply`] and
//!   [`Updater::open_app_management_settings`] are `updater:check`,
//!   `updater:download`, `updater:apply` and
//!   `updater:open-app-management-settings`.
//!
//! What the handlers keep between calls is kept here: whether the first
//! check's post-launch block ran (`postQuitSwapChecked`), the update a check
//! found (`pendingMacUpdate`) and the bundle a download staged
//! (`customStaged`). An apply that starts the swap quits the app through
//! GPUI [`QUIT_DELAY`] later (L1060-1061), after emitting
//! [`UpdaterEvent::Quit`].

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use claudius_self_update::{
    QUIT_DELAY, RELEASES_URL, StageFailure, Staged, UpdateTarget, UpdaterStatus,
    is_missing_asset_error, same_release_tag,
};
use futures::channel::mpsc;
use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::{AppContext as _, AsyncApp, Context, EventEmitter, Task, WeakEntity};

use crate::card::Action;
use crate::ops::UpdaterOps;

/// `PERIODIC_CHECK_MS`: how often a running app looks for a release.
pub const PERIODIC_CHECK: Duration = Duration::from_secs(6 * 60 * 60);

/// How often the wall clock is read for [`PERIODIC_CHECK`].
pub const PERIODIC_TICK: Duration = Duration::from_secs(60);

/// What the updater tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdaterEvent {
    /// The swap script runs and the app quits now (`app.quit()`).
    Quit,
}

/// The app's updater: see the [module docs](self).
pub struct Updater {
    ops: Arc<dyn UpdaterOps>,
    status: UpdaterStatus,
    /// The mount check ran.
    mounted: bool,
    /// `postQuitSwapChecked`: the first check ran its post-launch block.
    post_quit_checked: bool,
    /// `pendingMacUpdate`: what the last `available` offered, until a
    /// download takes it.
    pending: Option<UpdateTarget>,
    /// `customStaged`: the bundle the last download staged.
    staged: Option<Staged>,
    /// `selfReplaceInFlight`: a download runs, its second try included.
    downloading: bool,
    /// `staleTagRetryUsed`: a missing asset was already looked for under
    /// another tag, until a download succeeds.
    stale_tag_retry_used: bool,
    /// `Date.now()`.
    clock: fn() -> SystemTime,
    /// An apply runs: another press starts no second swap script (GF1062).
    applying: bool,
    /// The app is quitting into the swap.
    quitting: bool,
    check_task: Option<Task<()>>,
    download_task: Option<Task<()>>,
    apply_task: Option<Task<()>>,
    quit_task: Option<Task<()>>,
    periodic_task: Option<Task<()>>,
}

impl EventEmitter<UpdaterEvent> for Updater {}

impl Updater {
    /// An updater over `ops`, `idle` (the hook's initial state).
    pub fn new(ops: Arc<dyn UpdaterOps>) -> Updater {
        Updater {
            ops,
            status: UpdaterStatus::Idle,
            mounted: false,
            post_quit_checked: false,
            pending: None,
            staged: None,
            downloading: false,
            stale_tag_retry_used: false,
            clock: SystemTime::now,
            applying: false,
            quitting: false,
            check_task: None,
            download_task: None,
            apply_task: None,
            quit_task: None,
            periodic_task: None,
        }
    }

    /// Another wall clock (tests), before [`Updater::mount`].
    pub fn set_clock(&mut self, clock: fn() -> SystemTime) {
        self.clock = clock;
    }

    /// What the card shows.
    pub fn status(&self) -> &UpdaterStatus {
        &self.status
    }

    /// Whether it armed (`canUpdate`).
    pub fn armed(&self) -> bool {
        self.ops.armed()
    }

    /// Whether the mount check ran.
    pub fn mounted(&self) -> bool {
        self.mounted
    }

    /// The update a check found and no download took yet.
    pub fn pending(&self) -> Option<&UpdateTarget> {
        self.pending.as_ref()
    }

    /// The bundle the last download staged.
    pub fn staged(&self) -> Option<&Staged> {
        self.staged.as_ref()
    }

    /// Whether an apply started the swap, so the app quits (or quit).
    pub fn quitting(&self) -> bool {
        self.quitting
    }

    /// Whether an apply runs or has started the swap: the page's Restart
    /// buttons are off.
    pub fn restarting(&self) -> bool {
        self.applying || self.quitting
    }

    fn set_status(&mut self, status: UpdaterStatus, cx: &mut Context<Self>) {
        if self.status != status {
            self.status = status;
            cx.notify();
        }
    }

    /// The hook's mount effect: checks once, the first time; then nothing.
    pub fn mount(&mut self, cx: &mut Context<Self>) {
        if !self.mounted {
            self.mounted = true;
            self.check(cx);
            self.start_periodic(cx);
        }
    }

    /// `periodicTimer`: [`Updater::check`] again every [`PERIODIC_CHECK`],
    /// unless it would replace something the user sees: an update waiting
    /// for consent, a download, a staged bundle.
    fn start_periodic(&mut self, cx: &mut Context<Self>) {
        if !self.ops.armed() {
            return;
        }
        let clock = self.clock;
        let mut last = clock();
        self.periodic_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PERIODIC_TICK).await;
                let now = clock();
                match now.duration_since(last) {
                    Ok(passed) if passed < PERIODIC_CHECK => continue,
                    Ok(_) => {}
                    // The clock was set back.
                    Err(_) => {
                        last = now;
                        continue;
                    }
                }
                last = now;
                let checked = this.update(cx, |u, cx| {
                    let busy = u.downloading || u.staged.is_some() || u.pending.is_some();
                    if !busy && !u.restarting() {
                        u.check(cx);
                    }
                });
                if checked.is_err() {
                    return;
                }
            }
        }));
    }

    /// A card button.
    pub fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Download => self.download(cx),
            Action::Apply => self.apply(cx),
            Action::OpenAppManagementSettings => self.open_app_management_settings(cx),
            Action::Check => self.check(cx),
        }
    }

    /// `updater:check` (L629-688). Unarmed it settles to `idle` and reads
    /// nothing. The first one runs the post-launch block, which shows
    /// `blocked-app-management` instead of checking when the last swap
    /// didn't take. Then `checking`, and the feed's answer; an `available`
    /// one parks its update for [`Updater::download`]. A check while one
    /// runs replaces it.
    pub fn check(&mut self, cx: &mut Context<Self>) {
        if !self.ops.armed() {
            self.set_status(UpdaterStatus::Idle, cx);
            return;
        }
        let first = !self.post_quit_checked;
        self.post_quit_checked = true;
        let ops = self.ops.clone();
        self.check_task = Some(cx.spawn(async move |this, cx| {
            if first && let Some(failure) = ops.launch_check().await {
                this.update(cx, |u, cx| u.set_status(failure, cx)).ok();
                return;
            }
            this.update(cx, |u, cx| u.set_status(UpdaterStatus::Checking, cx))
                .ok();
            let result = ops.check().await;
            this.update(cx, |u, cx| {
                if let Some(update) = result.update {
                    u.pending = Some(update);
                }
                u.set_status(result.status, cx);
            })
            .ok();
        }));
    }

    /// `updater:download` (L690-710): stages the parked update, each status
    /// as the stage reaches it. Unarmed, or with nothing parked, it does
    /// nothing (the TS's guard against a stray call). A staged bundle is
    /// kept for [`Updater::apply`] before its `downloaded` shows; a failed
    /// stage forgets the last one (`customStaged = null`). An asset that
    /// isn't at its tag is looked for under the newest one first, once
    /// ([`Updater::newer_tag`]).
    pub fn download(&mut self, cx: &mut Context<Self>) {
        // A stage clears the folder the swap script copies from.
        if !self.ops.armed() || self.restarting() {
            return;
        }
        let Some(target) = self.pending.take() else {
            return;
        };
        self.downloading = true;
        let ops = self.ops.clone();
        self.download_task = Some(cx.spawn(async move |this, cx| {
            let mut result = Self::stage(&ops, target.clone(), &this, cx).await;
            if let Err(failure) = &result
                && is_missing_asset_error(&failure.reason)
                && let Some(newer) = Self::newer_tag(&ops, &target, &this, cx).await
            {
                result = Self::stage(&ops, newer, &this, cx).await;
            }
            this.update(cx, |u, cx| {
                u.downloading = false;
                match result {
                    Ok(staged) => {
                        u.stale_tag_retry_used = false;
                        u.set_status(
                            UpdaterStatus::Downloaded {
                                version: staged.label.clone(),
                            },
                            cx,
                        );
                        u.staged = Some(staged);
                    }
                    Err(failure) => {
                        eprintln!("claudius-updater: the download failed: {}", failure.reason);
                        u.staged = None;
                        u.set_status(failure.status, cx);
                    }
                }
            })
            .ok();
        }));
    }

    /// One stage, each status shown as it comes but the last, which goes
    /// with the result.
    async fn stage(
        ops: &Arc<dyn UpdaterOps>,
        target: UpdateTarget,
        this: &WeakEntity<Self>,
        cx: &mut AsyncApp,
    ) -> Result<Staged, StageFailure> {
        let (tx, rx) = mpsc::unbounded();
        let mut stage = ops.stage(target, tx).fuse();
        let mut rx = rx.fuse();
        loop {
            futures::select_biased! {
                result = stage => return result,
                status = rx.select_next_some() => {
                    let last = matches!(
                        status,
                        UpdaterStatus::Downloaded { .. } | UpdaterStatus::ManualDownload { .. }
                    );
                    if !last {
                        this.update(cx, |u, cx| u.set_status(status, cx)).ok();
                    }
                }
            }
        }
    }

    /// `recheckAfterMissingAsset`: the update under the newest release's
    /// tag, when that isn't the one whose asset is missing.
    async fn newer_tag(
        ops: &Arc<dyn UpdaterOps>,
        missing: &UpdateTarget,
        this: &WeakEntity<Self>,
        cx: &mut AsyncApp,
    ) -> Option<UpdateTarget> {
        let used = this.update(cx, |u, cx| {
            if !u.stale_tag_retry_used {
                u.set_status(UpdaterStatus::Checking, cx);
            }
            u.stale_tag_retry_used
        });
        if used.unwrap_or(true) {
            return None;
        }
        let newer = ops.check().await.update?;
        if same_release_tag(&newer.tag, &missing.tag) {
            return None;
        }
        this.update(cx, |u, _| u.stale_tag_retry_used = true).ok()?;
        Some(newer)
    }

    /// `updater:apply` (L712-736). Unarmed it does nothing. With a staged
    /// bundle it starts the swap and quits [`QUIT_DELAY`] later, or shows
    /// why it couldn't (`manual-download` outside a bundle, else the error
    /// classified). Without one (a download that fell back to
    /// `manual-download`) it opens the Releases page in the browser.
    ///
    /// One at a time (GF1062): two scripts would delete each other's copy.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        if !self.ops.armed() || self.restarting() {
            return;
        }
        let Some(staged) = self.staged.clone() else {
            claudius_context_menu::open_app_url(RELEASES_URL, &["https"], cx);
            return;
        };
        self.applying = true;
        cx.notify();
        let applying = self.ops.apply(staged);
        self.apply_task = Some(cx.spawn(async move |this, cx| {
            let result = applying.await;
            this.update(cx, |u, cx| {
                u.applying = false;
                cx.notify();
                match result {
                    Ok(()) => u.quit_soon(cx),
                    Err(failure) => {
                        eprintln!(
                            "claudius-updater: the swap didn't start: {}",
                            failure.reason
                        );
                        u.set_status(failure.status, cx);
                    }
                }
            })
            .ok();
        }));
    }

    /// `setTimeout(() => app.quit(), 250)`.
    fn quit_soon(&mut self, cx: &mut Context<Self>) {
        self.quitting = true;
        cx.notify();
        let timer = cx.background_executor().timer(QUIT_DELAY);
        self.quit_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |_, cx| {
                cx.emit(UpdaterEvent::Quit);
                cx.quit();
            })
            .ok();
        }));
    }

    /// `updater:open-app-management-settings` (L738-743): armed or not, as
    /// the TS registers it everywhere (a no-op off macOS).
    pub fn open_app_management_settings(&mut self, cx: &mut Context<Self>) {
        let open = self.ops.open_app_management_settings();
        cx.background_spawn(open).detach();
    }
}
