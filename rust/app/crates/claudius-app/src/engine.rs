//! Where the shell's data comes from (U04b): the engine in this process
//! (the default), or a `claudius` server elsewhere.
//!
//! [`Engine::start`] does what `claudius-server`'s `main` does before it
//! listens, minus the listener and the Next proxy: the process-wide session
//! manager with the CLI to spawn, the scheduler when asked for, and the
//! server's [`AppState`]. Every request then goes through the server's own
//! router in-process ([`InProcessTransport`]), so the routes answer as they
//! do over HTTP. The per-project databases migrate when a route first opens
//! them, as in the server. What stays off:
//!
//! - **The updater.** `main` boots it only with `--boot-tasks` (with the
//!   customization upgrade check and the workspace reconcile), which the
//!   app never runs: an updater can stash the work tree it runs from.
//! - **The scheduler, while another Claudius runs it** (U14c1). Two
//!   schedulers on one `jobs.json` (the desktop app's and this one) would
//!   run every job twice, so the engine runs the jobs only while it holds
//!   the scheduler's owner lock (`scheduler.lock` next to `jobs.json`,
//!   [`claudius_core::scheduler_lock`]): it tries at start and every 30 s
//!   while another live process holds it. Meanwhile the Schedule routes
//!   answer read-only ([`AppState::with_local_schedule`]: the reads from the
//!   store, mutations 409). `CLAUDIUS_APP_SCHEDULER` (trimmed, any case)
//!   overrides it: `0` / `false` / `no` / `off` never run it here (the
//!   routes stay read-only), `1` / `true` / `yes` / `on` run it whoever
//!   holds the lock ([`SchedulerMode`]).
//! - **Dev routes**, unless [`EngineOptions::dev_routes`] is set (for tests).
//! - The Next proxy (`/api/**` the server doesn't port answers 404 here),
//!   the listener and `preview_server::reserve_port`.
//!
//! [`Backend::Remote`] talks to a running server over HTTP instead
//! (`CLAUDIUS_APP_REMOTE=http://host:port`). That server checks no token,
//! Origin or Host (TODO U02e), which the app prints when it starts.
//!
//! Everything engine-side runs on a multi-thread tokio runtime the backend
//! owns; the GPUI side awaits its results (a tokio `JoinHandle` is
//! executor-agnostic).

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_core::scheduler::{self, RunnerOptions};
use claudius_core::scheduler_lock::LockState;
use claudius_core::session::RuntimeOptions;
use claudius_core::session_manager::session_manager;
use claudius_server::{AppState, exit};
use claudius_transport::{CookieJar, InProcessTransport, RemoteTransport, Transport, Writes};

/// The folder the engine runs in when the app was started in `/`.
const NO_WORKSPACE_DIR: &str = "no-workspace";

/// How long a quit waits for running writes. With [`STOP`] and the drafts
/// of `quit.rs` below the 20 s an update waits for the app to go.
const WRITES: Duration = Duration::from_secs(6);

/// For the engine's end, which has [`exit::ENGINE`] itself.
const STOP: Duration = Duration::from_secs(7);

/// Where to run instead of `cwd`: a folder of Claudius's own when `cwd` is
/// the filesystem's root, else `None` (stay).
pub fn folder_instead_of_root(cwd: &Path, claudius_root: &Path) -> Option<PathBuf> {
    cwd.parent()
        .is_none()
        .then(|| claudius_root.join(NO_WORKSPACE_DIR))
}

/// Moves this process out of `/`, where Finder, the Dock and a link start
/// an app (GF362). The routes fall back to the process's folder when a
/// request names no workspace (`process.cwd()` in the TS), so with none
/// known they would read and write project files in `/`. Electron gives its
/// server a folder too (`cwd: appDir`, electron/server.ts). Not HOME: its
/// `.claude/settings.json` is the user's own file. Call it before the
/// engine starts.
pub fn leave_filesystem_root() -> std::io::Result<()> {
    let cwd = std::env::current_dir()?;
    let Some(dir) = folder_instead_of_root(&cwd, &claudius_core::paths::claudius_root()) else {
        return Ok(());
    };
    std::fs::create_dir_all(&dir)?;
    std::env::set_current_dir(&dir)
}

/// What the in-process engine runs with.
#[derive(Clone, Debug, Default)]
pub struct EngineOptions {
    /// The `claude` to spawn (`CLAUDIUS_CLAUDE_BIN`, as the server reads
    /// it); `None`: the SDK's lookup.
    pub claude_bin: Option<PathBuf>,
    /// The CLI's whole environment, in place of this process's (tests).
    pub env_override: Option<HashMap<String, String>>,
    /// Whether scheduled jobs run here ([`SchedulerMode`]; tests: `Off`).
    pub scheduler: SchedulerMode,
    /// How often [`SchedulerMode::Auto`] asks for the lock again while
    /// another process holds it; `None`: every 30 s.
    pub scheduler_retry: Option<Duration>,
    /// Enable the server's dev-only `dev-*` routes (`dev-broadcast`,
    /// `dev-reap`, `dev-inject-denial`, `notifications/dev-emit`). Off by
    /// default; tests opt in so flows can POST `dev-broadcast` through the
    /// in-process engine instead of calling `Session::broadcast` directly.
    pub dev_routes: bool,
}

impl EngineOptions {
    /// From the environment: `CLAUDIUS_CLAUDE_BIN` (falling back to
    /// `<bundle>.app/Contents/Helpers/claude` when running from a macOS `.app`
    /// bundle) and `CLAUDIUS_APP_SCHEDULER` (see the module docs).
    pub fn from_env() -> Self {
        let env_bin = std::env::var_os(claudius_agent::binary::ENV_OVERRIDE);
        let exe = claudius_agent::binary::own_exe();
        EngineOptions {
            claude_bin: resolve_claude_bin(env_bin.as_deref(), exe.as_deref()),
            env_override: None,
            scheduler: scheduler_mode(std::env::var("CLAUDIUS_APP_SCHEDULER").ok().as_deref()),
            scheduler_retry: None,
            dev_routes: false,
        }
    }
}

/// If `exec_path` lives inside a macOS `.app` bundle (e.g.
/// `<root>.app/Contents/MacOS/<name>`), returns
/// `<root>.app/Contents/Helpers/claude` when that file exists.
pub fn bundled_claude_bin(exec_path: &Path) -> Option<PathBuf> {
    let bundle_root = exec_path
        .ancestors()
        .find(|p| p.extension() == Some(OsStr::new("app")))?;
    let helper = bundle_root.join("Contents/Helpers/claude");
    helper.is_file().then_some(helper)
}

/// Resolves the `claude` binary path for `EngineOptions::from_env`: explicit
/// `CLAUDIUS_CLAUDE_BIN` wins; otherwise a bundled `Contents/Helpers/claude`
/// next to the running `.app` executable is used. The path is made absolute
/// here, since the CLI is started in the session's folder; a bare name that
/// isn't on `PATH` is reported and ignored.
pub fn resolve_claude_bin(
    env_override: Option<&OsStr>,
    exec_path: Option<&Path>,
) -> Option<PathBuf> {
    match env_override.map(claudius_agent::binary::explicit) {
        Some(Ok(Some(path))) => return Some(path),
        Some(Err(e)) => eprintln!(
            "claudius-app: {}: {e}",
            claudius_agent::binary::ENV_OVERRIDE
        ),
        Some(Ok(None)) | None => {}
    }
    exec_path.and_then(bundled_claude_bin)
}

/// Formats the `--version` output line printed before GPUI starts (U20b).
pub fn version_line(package_version: &str, baked_release: Option<&str>) -> String {
    match baked_release.map(str::trim).filter(|s| !s.is_empty()) {
        Some(release) => format!("claudius-app {package_version}.{release}"),
        None => format!("claudius-app {package_version}"),
    }
}

/// Where scheduled jobs run (U14c1, see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SchedulerMode {
    /// Never here: the Schedule routes are read-only (`CLAUDIUS_APP_SCHEDULER=0`,
    /// and the default for tests, which shouldn't take a real lock).
    #[default]
    Off,
    /// Here while this process holds the owner lock, asking again every
    /// 30 s while another one does (the app's default).
    Auto,
    /// Here whoever holds the lock (`CLAUDIUS_APP_SCHEDULER=1`).
    On,
}

/// The default interval of [`SchedulerMode::Auto`]'s lock retry.
pub const SCHEDULER_RETRY: Duration = Duration::from_secs(30);

/// `CLAUDIUS_APP_SCHEDULER` (trimmed, any case): `1` / `true` / `yes` /
/// `on` is [`SchedulerMode::On`], `0` / `false` / `no` / `off`
/// [`SchedulerMode::Off`], anything else (unset) [`SchedulerMode::Auto`].
pub fn scheduler_mode(raw: Option<&str>) -> SchedulerMode {
    match raw
        .map(|v| claudius_agent::js::trim(v).to_ascii_lowercase())
        .as_deref()
    {
        Some("1" | "true" | "yes" | "on") => SchedulerMode::On,
        Some("0" | "false" | "no" | "off") => SchedulerMode::Off,
        _ => SchedulerMode::Auto,
    }
}

/// The server's state in this process. One per process: the session
/// manager and the scheduler are process-wide, as in the server.
pub struct Engine {
    state: AppState,
    /// The server's router, for every page's transport.
    pages: InProcessTransport,
    scheduler: bool,
}

impl Engine {
    /// Sets up the engine on `rt` (see the module docs).
    pub fn start(opts: EngineOptions, rt: &tokio::runtime::Handle) -> Self {
        let _guard = rt.enter();
        let mgr = session_manager().clone();
        if opts.claude_bin.is_some() || opts.env_override.is_some() {
            *mgr.runtime.lock().expect("runtime lock") = RuntimeOptions {
                claude_bin: opts.claude_bin.clone(),
                env_override: opts.env_override.clone(),
            };
        }
        let on = opts.scheduler != SchedulerMode::Off;
        scheduler::set_enabled(on);
        if on {
            let sched = scheduler::scheduler();
            sched.set_runner(RunnerOptions {
                claude_bin: opts.claude_bin.clone(),
                env: opts.env_override.clone(),
            });
            sched.set_on_run_finished(Some(Arc::new(scheduler::record_on_bus)));
            sched.set_forced(opts.scheduler == SchedulerMode::On);
            // Not on this thread: the window waits for it (GP29).
            let retry = opts.scheduler_retry.unwrap_or(SCHEDULER_RETRY);
            sched.boot_in_background(move |sched, booted| {
                if let Err(e) = booted {
                    eprintln!("claudius-app: [scheduler] boot failed: {e}");
                }
                if !sched.runs_jobs() && sched.lock().state() == LockState::Elsewhere {
                    eprintln!(
                        "claudius-app: [scheduler] jobs run in another Claudius process; the Schedule page is read-only until this one takes over"
                    );
                    sched.retry_until_owner(retry);
                }
            });
        }
        let state = AppState::new(mgr, None, opts.dev_routes)
            .with_local_schedule()
            .inside_the_app();
        claudius_server::move_sessions::finish_cut_off(state.clone());
        Engine {
            pages: InProcessTransport::new(state.clone()),
            state,
            scheduler: on,
        }
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// What `main` does on SIGTERM: CLIs get SIGTERM at once, the scheduler
    /// and the previews stop, and every session ends (each waits for its
    /// CLI to exit).
    pub async fn shutdown(&self) {
        claudius_agent::begin_exit();
        if self.scheduler {
            // A boot still under way would arm jobs after the shutdown.
            scheduler::scheduler().started().await;
            scheduler::scheduler().shutdown().await;
        }
        claudius_core::preview_server::shutdown().await;
        self.state.mgr.close_all().await;
    }

    /// [`Self::shutdown`] when the process ends after it: everything stops
    /// at the same time, and nothing can start again.
    async fn stop_for_good(&self) {
        if self.scheduler {
            // As above, but a boot that hangs holds nothing up.
            let boot = scheduler::scheduler().started();
            let _ = tokio::time::timeout(Duration::from_millis(500), boot).await;
        }
        exit::stop(&self.state.mgr, self.scheduler, exit::ENGINE).await;
    }
}

/// The shell's backend: the runtime, and where requests go.
pub struct Backend {
    rt: Arc<tokio::runtime::Runtime>,
    kind: Kind,
    writes: Writes,
}

enum Kind {
    InProcess(Arc<Engine>),
    /// The server's origin, and its access token (token mode, U02e).
    Remote(String, Option<String>),
}

impl Backend {
    /// The engine in this process, on a new runtime.
    pub fn in_process(opts: EngineOptions) -> anyhow::Result<Backend> {
        let rt = Arc::new(runtime()?);
        let engine = Arc::new(Engine::start(opts, rt.handle()));
        Ok(Backend {
            rt,
            kind: Kind::InProcess(engine),
            writes: Writes::default(),
        })
    }

    /// A server at `origin` (`http://host:port`), on a new runtime. A server
    /// in token mode needs `CLAUDIUS_ACCESS_TOKEN` set to its token.
    pub fn remote(origin: &str) -> anyhow::Result<Backend> {
        let token = std::env::var("CLAUDIUS_ACCESS_TOKEN").ok();
        // Checked now, so a bad origin / token fails at start, not at each request.
        RemoteTransport::new(origin)
            .and_then(|t| t.with_access_token(token.as_deref()))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(Backend {
            rt: Arc::new(runtime()?),
            kind: Kind::Remote(origin.to_owned(), token),
            writes: Writes::default(),
        })
    }

    /// The runtime everything engine-side runs on.
    pub fn handle(&self) -> tokio::runtime::Handle {
        self.rt.handle().clone()
    }

    /// The in-process engine, if this is one.
    pub fn engine(&self) -> Option<&Arc<Engine>> {
        match &self.kind {
            Kind::InProcess(e) => Some(e),
            Kind::Remote(..) => None,
        }
    }

    /// A transport with its own cookies: one "page" (the shell's front
    /// door, or one workspace's chat).
    pub fn transport(&self, jar: Arc<CookieJar>) -> Arc<dyn Transport> {
        match &self.kind {
            Kind::InProcess(e) => {
                let page = e.pages.clone().with_cookie_jar(jar);
                Arc::new(page.with_writes(self.writes.clone()))
            }
            Kind::Remote(origin, token) => Arc::new(
                RemoteTransport::new(origin)
                    .and_then(|t| t.with_access_token(token.as_deref()))
                    .expect("checked in Backend::remote")
                    .with_cookie_jar(jar)
                    .with_writes(self.writes.clone()),
            ),
        }
    }

    /// The process ends after this (GF725, GF185): running saves, moves and
    /// commits get up to [`WRITES`], then the whole engine stops at once.
    /// Blocks on the OS clock, so a runtime with every thread stuck can't
    /// hold the quit up (GF946).
    pub fn quit(&self) {
        let end = Instant::now() + WRITES;
        let writes = self.writes.wait(end);
        let jobs = claudius_server::finish::wait_for_jobs(end);
        if writes.max(jobs) > 0 {
            eprintln!("claudius-app: still saving after {WRITES:?}; quitting anyway");
        }
        let Some(engine) = self.engine().cloned() else {
            return;
        };
        // A commit whose hook waits for something would stay behind unseen.
        claudius_core::process_group::end_work(claudius_core::process_group::KILL_GRACE);
        let (tx, rx) = std::sync::mpsc::channel();
        self.rt.spawn(async move {
            engine.stop_for_good().await;
            let _ = tx.send(());
        });
        if rx.recv_timeout(STOP).is_err() {
            eprintln!("claudius-app: the engine didn't stop in time");
            exit::kill_left();
        }
    }

    /// Ends the engine's sessions (in-process), waiting up to `limit`.
    /// Commits, pulls, moves and the like get what is left of it (GF1109).
    pub fn shutdown(&self, limit: Duration) {
        let end = Instant::now() + limit;
        if let Some(engine) = self.engine().cloned() {
            let done = self.rt.spawn(async move { engine.shutdown().await });
            let _ = self
                .rt
                .block_on(async { tokio::time::timeout(limit, done).await });
            claudius_server::finish::wait_for_jobs(end);
        }
    }

    /// Resolves with the first SIGINT / SIGTERM's name (U04g): the app
    /// quits on it, and its quit runs [`Self::shutdown`] as Cmd-Q does.
    /// The handlers are installed before this returns and stay installed,
    /// so neither signal kills the process outright any more.
    pub fn on_shutdown_signal(
        &self,
    ) -> anyhow::Result<futures::channel::oneshot::Receiver<&'static str>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let signal = {
            let _rt = self.rt.enter();
            ShutdownSignal::install()?
        };
        self.rt.spawn(async move {
            let _ = tx.send(signal.recv().await);
        });
        Ok(rx)
    }
}

/// SIGINT (Ctrl-C) and, on unix, SIGTERM: what the server's `main` shuts
/// down on (`shutdown_signal` there), and what a terminal or a process
/// manager sends.
pub struct ShutdownSignal {
    #[cfg(unix)]
    int: tokio::signal::unix::Signal,
    #[cfg(unix)]
    term: tokio::signal::unix::Signal,
}

impl ShutdownSignal {
    /// Installs the handlers now; call it inside a tokio runtime.
    pub fn install() -> std::io::Result<ShutdownSignal> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            Ok(ShutdownSignal {
                int: signal(SignalKind::interrupt())?,
                term: signal(SignalKind::terminate())?,
            })
        }
        #[cfg(not(unix))]
        Ok(ShutdownSignal {})
    }

    /// The first signal's name.
    pub async fn recv(mut self) -> &'static str {
        #[cfg(unix)]
        {
            tokio::select! {
                _ = self.int.recv() => "SIGINT",
                _ = self.term.recv() => "SIGTERM",
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
            "Ctrl-C"
        }
    }
}

fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("claudius-engine")
        .build()?)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;

    use tempfile::TempDir;

    use super::{
        SchedulerMode, bundled_claude_bin, resolve_claude_bin, scheduler_mode, version_line,
    };

    #[test]
    fn the_scheduler_follows_the_lock_unless_the_env_says() {
        for on in ["1", "true", "TRUE", " yes ", "On"] {
            assert_eq!(scheduler_mode(Some(on)), SchedulerMode::On, "{on:?}");
        }
        for off in ["0", "off", " FALSE ", "No"] {
            assert_eq!(scheduler_mode(Some(off)), SchedulerMode::Off, "{off:?}");
        }
        for auto in [None, Some(""), Some("2"), Some("auto")] {
            assert_eq!(scheduler_mode(auto), SchedulerMode::Auto, "{auto:?}");
        }
    }

    #[test]
    fn bundled_claude_bin_finds_helper_inside_app_bundle() {
        let tmp = TempDir::new().unwrap();
        let app = tmp.path().join("Claudius Native.app");
        let exe = app.join("Contents/MacOS/Claudius Native");
        let helper = app.join("Contents/Helpers/claude");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"app").unwrap();

        // No helper yet -> None
        assert_eq!(bundled_claude_bin(&exe), None);

        // With helper -> Some(helper)
        fs::create_dir_all(helper.parent().unwrap()).unwrap();
        fs::write(&helper, b"claude").unwrap();
        assert_eq!(bundled_claude_bin(&exe), Some(helper.clone()));

        // Outside a .app bundle -> None
        let plain = tmp.path().join("target/debug/claudius-app");
        fs::create_dir_all(plain.parent().unwrap()).unwrap();
        fs::write(&plain, b"app").unwrap();
        assert_eq!(bundled_claude_bin(&plain), None);

        // Env override takes precedence over bundled helper. An absolute path
        // is kept; `/custom/claude` isn't one on Windows (it has no drive).
        let custom = tmp.path().join("custom").join("claude");
        assert_eq!(
            resolve_claude_bin(Some(custom.as_os_str()), Some(&exe)),
            Some(custom)
        );
        // A relative one is taken from this process's cwd
        assert_eq!(
            resolve_claude_bin(Some(OsStr::new("bin/claude")), Some(&exe)),
            Some(std::env::current_dir().unwrap().join("bin/claude"))
        );
        // An empty env override, or a name that isn't on PATH, falls back to
        // the bundled helper
        for v in ["", "claudius-no-such-program"] {
            assert_eq!(
                resolve_claude_bin(Some(OsStr::new(v)), Some(&exe)),
                Some(helper.clone()),
                "{v:?}"
            );
        }
    }

    #[test]
    fn version_line_formats_with_optional_release_counter() {
        assert_eq!(version_line("0.3.327", None), "claudius-app 0.3.327");
        assert_eq!(version_line("0.3.327", Some("")), "claudius-app 0.3.327");
        assert_eq!(version_line("0.3.327", Some("4")), "claudius-app 0.3.327.4");
    }

    #[test]
    fn dev_routes_are_off_by_default_and_opt_in_on_the_in_process_engine() {
        use std::sync::Arc;

        use claudius_transport::{CookieJar, Request};
        use serde_json::{Value, json};

        use super::{Backend, EngineOptions};

        assert!(!EngineOptions::default().dev_routes);
        assert!(!EngineOptions::from_env().dev_routes);

        let body = json!({"event": {"type": "sdk"}}).to_string();

        // Default (dev_routes: false) refuses with the dev-only 404 before
        // touching the session manager.
        let off = Backend::in_process(EngineOptions::default()).unwrap();
        let t_off = off.transport(Arc::new(CookieJar::new()));
        let res_off = off
            .handle()
            .block_on(t_off.fetch(Request::post("/api/sessions/missing/dev-broadcast").json(&body)))
            .unwrap();
        assert_eq!(res_off.status, 404);
        assert_eq!(
            serde_json::from_slice::<Value>(&res_off.body).unwrap(),
            json!({"error": "dev-only endpoint"})
        );

        // Opt-in (dev_routes: true) passes the dev gate and reaches the
        // session lookup.
        let on = Backend::in_process(EngineOptions {
            dev_routes: true,
            ..EngineOptions::default()
        })
        .unwrap();
        let t_on = on.transport(Arc::new(CookieJar::new()));
        let res_on = on
            .handle()
            .block_on(t_on.fetch(Request::post("/api/sessions/missing/dev-broadcast").json(&body)))
            .unwrap();
        assert_eq!(res_on.status, 404);
        assert_eq!(
            serde_json::from_slice::<Value>(&res_on.body).unwrap(),
            json!({"error": "session not bound"})
        );
    }
}
