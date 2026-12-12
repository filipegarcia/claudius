//! What the updater does outside the UI: the side of electron/ipc/updater.ts
//! that touches the feed, the disk and other processes, behind
//! [`UpdaterOps`]. [`NativeOps`] is the app's (claudius-self-update's
//! halves on a runtime of its own); tests and screenshots drive
//! [`crate::fixture::FixtureOps`], which answers with canned statuses and
//! never reaches the network, the disk, a process or the app's quit.
//!
//! The decisions in between (when to check, what is parked, what `apply`
//! means in each state) are [`crate::Updater`]'s, so both run the same.

use std::sync::{Arc, OnceLock};

use claudius_self_update::{
    ApplyFailure, ApplyOptions, CheckResult, FeedClient, LaunchCheck, OPEN_BIN, Running,
    StageFailure, StageOptions, Staged, Stager, UpdateTarget, UpdaterStatus, apply,
    check_after_launch, current_arch, node_platform, open_app_management_settings,
    read_installed_release,
};
use futures::FutureExt as _;
use futures::channel::mpsc::UnboundedSender;
use futures::future::BoxFuture;

use crate::arming::{DISABLED_ENV, arming, baked_release, directories, is_packaged};

/// Where the stage reports each status it reaches (`downloading` …,
/// then `downloaded` or `manual-download`).
pub type StatusSender = UnboundedSender<UpdaterStatus>;

/// An operation's answer, awaited on the UI's executor.
pub type OpFuture<T> = BoxFuture<'static, T>;

/// The updater's operations (updater.ts's main-process work). Each returns
/// at once; its future does the work.
pub trait UpdaterOps: Send + Sync + 'static {
    /// `canUpdate` (L623-627): [`crate::arming::arming`] for the real one.
    fn armed(&self) -> bool;
    /// The first check's post-launch block (L639-664,
    /// [`check_after_launch`]): the status to show instead of checking
    /// (`blocked-app-management`), or `None` to go on.
    fn launch_check(&self) -> OpFuture<Option<UpdaterStatus>>;
    /// The feed check (`checkForUpdates()`, [`FeedClient::check`]).
    fn check(&self) -> OpFuture<CheckResult>;
    /// `startMacSelfReplace` ([`Stager::stage`]): every status it reaches
    /// goes to `progress`, the last one included.
    fn stage(
        &self,
        target: UpdateTarget,
        progress: StatusSender,
    ) -> OpFuture<Result<Staged, StageFailure>>;
    /// `applyCustomStaged` ([`apply`]): `Ok` once the swap script runs, and
    /// the app must quit ([`claudius_self_update::QUIT_DELAY`] later).
    fn apply(&self, staged: Staged) -> OpFuture<Result<(), ApplyFailure>>;
    /// `openAppManagementSettings` (L587-603): System Settings at App
    /// Management; failures are swallowed, as the TS's.
    fn open_app_management_settings(&self) -> OpFuture<()>;
}

/// The app's updater: claudius-self-update over this process (its
/// executable, environment and home), on a runtime of its own.
pub struct NativeOps {
    armed: bool,
    feed: Arc<FeedClient>,
    /// `app.getVersion()`: package.json's version.
    version: &'static str,
    /// `runningRelease()`: the baked counter.
    release: Option<f64>,
    marker_dir: String,
    staging_dir: String,
    /// `appBundleFromExecPath(app.getPath("exe"))`, for a packaged build.
    running_bundle: Option<String>,
}

impl NativeOps {
    /// The updater of this process: armed when the executable is a bundle's
    /// and `CLAUDIUS_UPDATER_DISABLED` isn't `1` ([`arming`]). Reads the
    /// environment (and the feed's dev override, U19c) once, here.
    pub fn from_process() -> NativeOps {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let disabled = std::env::var(DISABLED_ENV).ok();
        let home = claudius_core::paths::home_dir()
            .to_string_lossy()
            .into_owned();
        let (marker_dir, staging_dir) = directories(&home);
        NativeOps {
            armed: arming(&exe, disabled.as_deref()),
            feed: Arc::new(FeedClient::from_process_env()),
            version: claudius_core::community::package_version(),
            release: baked_release(),
            marker_dir,
            staging_dir,
            running_bundle: is_packaged(&exe)
                .then(|| claudius_self_update::app_bundle_from_exec_path(&exe))
                .flatten()
                .map(str::to_owned),
        }
    }

    /// Runs `fut` on the updater's runtime (made on first use: only an
    /// armed updater, or the App Management link, ever starts one), and
    /// `fallback` when it panics.
    fn spawn<T: Send + 'static>(
        fut: impl Future<Output = T> + Send + 'static,
        fallback: impl FnOnce() -> T + Send + 'static,
    ) -> OpFuture<T> {
        match runtime() {
            Some(rt) => {
                let handle = rt.spawn(fut);
                async move { handle.await.unwrap_or_else(|_| fallback()) }.boxed()
            }
            None => async move { fallback() }.boxed(),
        }
    }
}

/// The runtime the real operations run on: one worker, never dropped (an
/// app quitting from inside another runtime's context can't drop one).
fn runtime() -> Option<&'static tokio::runtime::Runtime> {
    static RUNTIME: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("claudius-updater")
                .enable_all()
                .build()
                .map_err(|e| eprintln!("claudius-updater: no runtime: {e}"))
                .ok()
        })
        .as_ref()
}

fn now_ms() -> f64 {
    claudius_core::now_ms() as f64
}

impl UpdaterOps for NativeOps {
    fn armed(&self) -> bool {
        self.armed
    }

    fn launch_check(&self) -> OpFuture<Option<UpdaterStatus>> {
        if !self.armed {
            return async { None }.boxed();
        }
        let marker_dir = self.marker_dir.clone();
        let staging_dir = self.staging_dir.clone();
        let bundle = self.running_bundle.clone();
        let (version, release) = (self.version, self.release);
        Self::spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    let report = check_after_launch(&LaunchCheck {
                        marker_dir: &marker_dir,
                        platform: node_platform(),
                        current_version: version,
                        current_release: release,
                        running_bundle: bundle.as_deref(),
                        staging_dir: Some(&staging_dir),
                        now: now_ms(),
                    });
                    if let Some(e) = &report.record_error {
                        eprintln!("claudius-updater: recording the installed release: {e}");
                    }
                    report.status
                })
                .await
                .ok()
                .flatten()
            },
            || None,
        )
    }

    fn check(&self) -> OpFuture<CheckResult> {
        if !self.armed {
            return async {
                CheckResult {
                    status: UpdaterStatus::Idle,
                    update: None,
                }
            }
            .boxed();
        }
        let feed = self.feed.clone();
        let marker_dir = self.marker_dir.clone();
        let (version, release) = (self.version, self.release);
        Self::spawn(
            async move {
                let installed = read_installed_release(&marker_dir);
                feed.check(&Running {
                    version,
                    release,
                    installed: installed.as_ref(),
                    platform: node_platform(),
                    arch: current_arch(),
                })
                .await
            },
            || CheckResult {
                status: UpdaterStatus::Error {
                    message: "the update check stopped".to_string(),
                },
                update: None,
            },
        )
    }

    fn stage(
        &self,
        target: UpdateTarget,
        progress: StatusSender,
    ) -> OpFuture<Result<Staged, StageFailure>> {
        let label = target.label.clone();
        let failed = move || {
            Err(StageFailure {
                status: claudius_self_update::stage::manual_download(&label),
                reason: "the download stopped".to_string(),
            })
        };
        if !self.armed {
            return async move { failed() }.boxed();
        }
        let feed = self.feed.clone();
        let staging_dir = self.staging_dir.clone();
        let bundle = self.running_bundle.clone();
        Self::spawn(
            async move {
                let opts = StageOptions::new(&staging_dir, bundle.as_deref());
                Stager::new(&feed)
                    .stage(&target, &opts, |status| {
                        let _ = progress.unbounded_send(status);
                    })
                    .await
            },
            failed,
        )
    }

    fn apply(&self, staged: Staged) -> OpFuture<Result<(), ApplyFailure>> {
        let label = staged.label.clone();
        let failed = move |reason: &str| {
            Err(ApplyFailure {
                status: claudius_self_update::stage::manual_download(&label),
                reason: reason.to_string(),
            })
        };
        if !self.armed {
            return async move { failed("the updater isn't armed") }.boxed();
        }
        let marker_dir = self.marker_dir.clone();
        let bundle = self.running_bundle.clone();
        Self::spawn(
            async move {
                tokio::task::spawn_blocking(move || {
                    // The only call that names the real `open`: the script
                    // relaunches the swapped bundle with it.
                    apply(&staged, &ApplyOptions::app(&marker_dir, bundle.as_deref())).map(
                        |applied| {
                            if let Err(e) = &applied.pending {
                                eprintln!("claudius-updater: the pending-update marker: {e}");
                            }
                        },
                    )
                })
                .await
                .unwrap_or_else(|_| failed("the swap didn't start"))
            },
            move || {
                Err(ApplyFailure {
                    status: UpdaterStatus::Error {
                        message: "the swap didn't start".to_string(),
                    },
                    reason: "the apply task panicked".to_string(),
                })
            },
        )
    }

    fn open_app_management_settings(&self) -> OpFuture<()> {
        Self::spawn(
            async {
                if let Err(e) = open_app_management_settings(node_platform(), OPEN_BIN).await {
                    eprintln!("claudius-updater: opening App Management: {e}");
                }
            },
            || (),
        )
    }
}
