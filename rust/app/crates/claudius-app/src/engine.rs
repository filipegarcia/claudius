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
//! - **The scheduler**, unless `CLAUDIUS_APP_SCHEDULER` is truthy (`1`,
//!   `true`, `yes`, `on`). The server runs it by default; two schedulers on
//!   one `jobs.json` (the desktop app's and this one) would run every job
//!   twice, so the app opts in.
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
use std::time::Duration;

use claudius_core::scheduler::{self, RunnerOptions};
use claudius_core::session::RuntimeOptions;
use claudius_core::session_manager::session_manager;
use claudius_server::AppState;
use claudius_transport::{CookieJar, InProcessTransport, RemoteTransport, Transport};

/// What the in-process engine runs with.
#[derive(Clone, Debug, Default)]
pub struct EngineOptions {
    /// The `claude` to spawn (`CLAUDIUS_CLAUDE_BIN`, as the server reads
    /// it); `None`: the SDK's lookup.
    pub claude_bin: Option<PathBuf>,
    /// The CLI's whole environment, in place of this process's (tests).
    pub env_override: Option<HashMap<String, String>>,
    /// Run scheduled jobs here.
    pub scheduler: bool,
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
        let exe = std::env::current_exe().ok();
        EngineOptions {
            claude_bin: resolve_claude_bin(env_bin.as_deref(), exe.as_deref()),
            env_override: None,
            scheduler: scheduler_opt_in(std::env::var("CLAUDIUS_APP_SCHEDULER").ok().as_deref()),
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
/// next to the running `.app` executable is used.
pub fn resolve_claude_bin(
    env_override: Option<&OsStr>,
    exec_path: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(v) = env_override.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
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

/// `CLAUDIUS_APP_SCHEDULER`: on only when `1` / `true` / `yes` / `on`
/// (trimmed, any case).
pub fn scheduler_opt_in(raw: Option<&str>) -> bool {
    raw.map(|v| claudius_agent::js::trim(v).to_ascii_lowercase())
        .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
}

/// The server's state in this process. One per process: the session
/// manager and the scheduler are process-wide, as in the server.
pub struct Engine {
    state: AppState,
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
        scheduler::set_enabled(opts.scheduler);
        if opts.scheduler {
            let sched = scheduler::scheduler();
            sched.set_runner(RunnerOptions {
                claude_bin: opts.claude_bin.clone(),
                env: opts.env_override.clone(),
            });
            sched.set_on_run_finished(Some(Arc::new(scheduler::record_on_bus)));
            if let Err(e) = sched.boot() {
                eprintln!("claudius-app: [scheduler] boot failed: {e}");
            }
        }
        Engine {
            state: AppState::new(mgr, None, opts.dev_routes),
            scheduler: opts.scheduler,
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
            scheduler::scheduler().shutdown().await;
        }
        claudius_core::preview_server::shutdown().await;
        let mgr = &self.state.mgr;
        let ids: Vec<String> = mgr.list().into_iter().map(|s| s.id.clone()).collect();
        futures::future::join_all(ids.iter().map(|id| mgr.remove(id))).await;
    }
}

/// The shell's backend: the runtime, and where requests go.
pub struct Backend {
    rt: Arc<tokio::runtime::Runtime>,
    kind: Kind,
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
                Arc::new(InProcessTransport::new(e.state().clone()).with_cookie_jar(jar))
            }
            Kind::Remote(origin, token) => Arc::new(
                RemoteTransport::new(origin)
                    .and_then(|t| t.with_access_token(token.as_deref()))
                    .expect("checked in Backend::remote")
                    .with_cookie_jar(jar),
            ),
        }
    }

    /// Ends the engine's sessions (in-process), waiting up to `limit`.
    pub fn shutdown(&self, limit: Duration) {
        if let Some(engine) = self.engine().cloned() {
            let done = self.rt.spawn(async move { engine.shutdown().await });
            let _ = self
                .rt
                .block_on(async { tokio::time::timeout(limit, done).await });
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
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::{bundled_claude_bin, resolve_claude_bin, scheduler_opt_in, version_line};

    #[test]
    fn the_scheduler_is_opt_in() {
        for on in ["1", "true", "TRUE", " yes ", "On"] {
            assert!(scheduler_opt_in(Some(on)), "{on:?}");
        }
        for off in [
            None,
            Some(""),
            Some("0"),
            Some("off"),
            Some("2"),
            Some("no"),
        ] {
            assert!(!scheduler_opt_in(off), "{off:?}");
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

        // Env override takes precedence over bundled helper
        assert_eq!(
            resolve_claude_bin(Some(OsStr::new("/custom/claude")), Some(&exe)),
            Some(PathBuf::from("/custom/claude"))
        );
        // Empty env override falls back to bundled helper
        assert_eq!(
            resolve_claude_bin(Some(OsStr::new("")), Some(&exe)),
            Some(helper)
        );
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
