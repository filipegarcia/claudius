//! `claudius` — the Rust backend's HTTP front door.
//!
//! Serves the ported API (`/api/sessions/**`, `/api/rust/health`) and
//! reverse-proxies everything else — pages, assets, HMR websocket, and the
//! not-yet-ported API routes — to the Next.js server, so the existing React
//! UI runs unchanged on top of the Rust session engine.
//!
//! ```text
//! claudius --port 3100 --next http://127.0.0.1:3000
//! ```
//!
//! It also runs Claudius's scheduled jobs (`claudius_core::scheduler`),
//! which is the default since G07d. `--no-scheduler`, or
//! `CLAUDIUS_SCHEDULER=0|false|no|off`, turns that off; `--scheduler` forces
//! it on. Two schedulers on one `jobs.json` would run every job twice, so
//! the Next behind this front door must be started with
//! `CLAUDIUS_RUST_SCHEDULER=1`, which makes `lib/server/scheduler.ts` skip
//! its own boot and arm no timers.
//!
//! The pages can come from Next's static export instead (N05,
//! `claudius_server::static_ui`): `--ui-dir <out>` (or `CLAUDIUS_UI_DIR`)
//! serves a directory, and a build with the `embed-ui` feature serves the
//! export built into the binary unless `--ui-dir` names another or
//! `--no-ui` turns it off. Either way `/api/**` that no route takes still
//! goes to `--next`.
//!
//! `--exit-on-stdin-eof` is for a parent that owns this process (the
//! Electron shell, N08): it holds the write end of a pipe on our stdin and
//! never writes to it, so when the parent exits for any reason, a crash
//! included, the pipe reaches EOF and the server shuts down as on SIGTERM,
//! ending its sessions instead of outliving the app with their CLIs.
//!
//! `--claude-bin` (or `CLAUDIUS_CLAUDE_BIN`) names the CLI to run. Without
//! it, the CLI is the SDK's own, from `node_modules` up from `--sdk-dir`, or
//! from this executable's folder without one. A launcher passes `--sdk-dir`
//! when its install isn't above this executable (the packaged Electron app).
//! Neither the cwd nor a session's folder is ever searched
//! (`claudius_agent::binary`).

// A print panics once its output is gone; log instead (`claudius_agent::lines`).
#![cfg_attr(not(test), deny(clippy::print_stdout, clippy::print_stderr))]

use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use claudius_core::scheduler::{self, RunnerOptions};
use claudius_core::session::RuntimeOptions;
use claudius_core::session_manager::session_manager;
use claudius_server::static_ui::{self, StaticUi};
use claudius_server::{AppState, app, exit, finish, proxy};

/// jemalloc, and the purge after requests (F04).
mod allocator;

struct Args {
    host: String,
    port: u16,
    next: Option<String>,
    claude_bin: Option<PathBuf>,
    /// `--sdk-dir`: where the SDK's own CLI is looked up from.
    sdk_dir: Option<PathBuf>,
    scheduler: bool,
    boot_tasks: bool,
    /// `--token` / `CLAUDIUS_ACCESS_TOKEN`: the request guard's token mode.
    token: Option<String>,
    /// `--ui-dir` / `CLAUDIUS_UI_DIR`: serve the static UI from here.
    ui_dir: Option<PathBuf>,
    /// `--no-ui`: proxy pages to Next even with an embedded UI.
    no_ui: bool,
    /// `--exit-on-stdin-eof`: shut down when stdin reaches EOF.
    exit_on_stdin_eof: bool,
}

/// `CLAUDIUS_BOOT_TASKS`: `1` / `true` / `yes` / `on` (trimmed, any case)
/// runs `instrumentation.ts`'s boot tasks here; anything else, or unset,
/// leaves them to Next.
fn boot_tasks_by_env(raw: Option<&str>) -> bool {
    raw.map(|v| claudius_agent::js::trim(v).to_ascii_lowercase())
        .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
}

fn parse_args() -> anyhow::Result<Args> {
    let mut a = Args {
        host: std::env::var("CLAUDIUS_RS_HOST").unwrap_or_else(|_| "127.0.0.1".into()),
        port: std::env::var("CLAUDIUS_RS_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(3100),
        next: Some(
            std::env::var("CLAUDIUS_NEXT_URL").unwrap_or_else(|_| "http://127.0.0.1:3000".into()),
        ),
        claude_bin: None,
        sdk_dir: None,
        scheduler: scheduler::enabled_by_env(std::env::var("CLAUDIUS_SCHEDULER").ok().as_deref()),
        boot_tasks: boot_tasks_by_env(std::env::var("CLAUDIUS_BOOT_TASKS").ok().as_deref()),
        token: std::env::var(claudius_server::request_guard::TOKEN_ENV).ok(),
        ui_dir: std::env::var_os("CLAUDIUS_UI_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
        no_ui: false,
        exit_on_stdin_eof: false,
    };
    let mut claude_bin = std::env::var_os(claudius_agent::binary::ENV_OVERRIDE);
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut val = |name: &str| {
            it.next()
                .ok_or_else(|| anyhow::anyhow!("{name} needs a value"))
        };
        match arg.as_str() {
            "--host" => a.host = val("--host")?,
            "--port" | "-p" => a.port = val("--port")?.parse()?,
            "--next" => a.next = Some(val("--next")?),
            "--no-next" => a.next = None,
            "--claude-bin" => claude_bin = Some(OsString::from(val("--claude-bin")?)),
            "--sdk-dir" => {
                a.sdk_dir =
                    Some(PathBuf::from(val("--sdk-dir")?)).filter(|d| !d.as_os_str().is_empty());
            }
            "--scheduler" => a.scheduler = true,
            "--no-scheduler" => a.scheduler = false,
            "--token" => a.token = Some(val("--token")?),
            "--boot-tasks" => a.boot_tasks = true,
            "--no-boot-tasks" => a.boot_tasks = false,
            "--ui-dir" => a.ui_dir = Some(PathBuf::from(val("--ui-dir")?)),
            "--no-ui" => a.no_ui = true,
            "--exit-on-stdin-eof" => a.exit_on_stdin_eof = true,
            "-h" | "--help" => {
                #[allow(clippy::print_stdout)] // asked for, and nothing runs yet
                {
                    println!(
                        "claudius [--host 127.0.0.1] [--port 3100] [--token TOKEN] [--next http://127.0.0.1:3000 | --no-next] [--ui-dir OUT | --no-ui] [--claude-bin PATH] [--sdk-dir DIR] [--no-scheduler] [--boot-tasks] [--exit-on-stdin-eof]\n\nOther users of this computer can read --token in the list of processes. Set CLAUDIUS_ACCESS_TOKEN instead."
                    );
                }
                std::process::exit(0);
            }
            other => anyhow::bail!("unknown argument: {other}"),
        }
    }
    // Absolute from here on: the CLI is started in the session's folder.
    if let Some(v) = claude_bin {
        a.claude_bin = claudius_agent::binary::explicit(&v)
            .map_err(|e| anyhow::anyhow!("--claude-bin / CLAUDIUS_CLAUDE_BIN: {e}"))?;
    }
    Ok(a)
}

/// The static UI to serve pages from: `--ui-dir`, else the embedded one
/// (the `embed-ui` feature), else none (pages go to `--next`).
fn static_ui_for(args: &Args) -> anyhow::Result<Option<StaticUi>> {
    if args.no_ui {
        return Ok(None);
    }
    match &args.ui_dir {
        Some(dir) => StaticUi::from_dir(dir).map(Some),
        None => Ok(static_ui::embedded()),
    }
}

/// The request guard's token for a server bound to `addr`. A non-loopback
/// bind needs one: without it anything that reaches the port could drive
/// every session, the `bash` route included (U02e).
fn access_token_for(addr: &SocketAddr, raw: Option<&str>) -> anyhow::Result<Option<String>> {
    use claudius_server::request_guard::{MIN_TOKEN_LENGTH, TOKEN_ENV, configured_token};
    let given = raw.is_some_and(|t| !t.trim().is_empty());
    let token = configured_token(raw);
    if given && token.is_none() {
        anyhow::bail!("the access token must be at least {MIN_TOKEN_LENGTH} characters");
    }
    if token.is_none() && !addr.ip().is_loopback() {
        anyhow::bail!(
            "refusing to listen on {} without an access token: set {TOKEN_ENV} (or --token) \
             to {MIN_TOKEN_LENGTH}+ random characters, or bind 127.0.0.1",
            addr.ip()
        );
    }
    Ok(token)
}

/// How long after the signal the exit still waits for file jobs
/// ([`finish::Job`]). With [`LEFT_THREADS`] it stays under the 8 s after which
/// the Electron shell kills the server.
const JOBS_LIMIT: std::time::Duration = std::time::Duration::from_millis(6500);

/// How long the exit waits for threads that are still in a system call.
/// [`run`] has given requests, chats and jobs their time by then. Without a
/// limit, a file call that never returns would keep the process alive
/// (GF936).
const LEFT_THREADS: std::time::Duration = std::time::Duration::from_millis(300);

fn main() -> anyhow::Result<()> {
    // SAFETY: nothing else runs yet.
    #[cfg(unix)]
    unsafe {
        claudius_core::login_path::adopt()
    };
    // SAFETY: as above.
    unsafe { claudius_server::launcher_env::leave() };
    claudius_core::advisor::follow_clock();
    let open_files = claudius_agent::fd_limit::raise();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let res = rt.block_on(run(open_files));
    rt.shutdown_timeout(LEFT_THREADS);
    claudius_server::logging::flush();
    res
}

/// Sees the exit through while calls that never return hold workers. Timers
/// and sockets are served by whichever worker went to sleep last, and when
/// that one is stuck, the others sleep on: a task now and then wakes one,
/// which takes over. With all of them stuck, the process ends after
/// [`exit::HARD`], and nothing it started stays.
fn drive_exit(asked: std::time::Instant) {
    let rt = tokio::runtime::Handle::current();
    let drive = move || {
        while asked.elapsed() < exit::HARD {
            rt.spawn(async {});
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        exit::kill_left();
        tracing::warn!("still shutting down after {:?}; exiting anyway", exit::HARD);
        claudius_server::logging::flush();
        claudius_agent::exit_now(0);
    };
    let started = std::thread::Builder::new().name("exit".into()).spawn(drive);
    if let Err(e) = started {
        tracing::warn!("can't limit the shutdown's time ({e})");
    }
}

async fn run(open_files: Option<(u64, u64)>) -> anyhow::Result<()> {
    claudius_server::logging::init();
    #[cfg(unix)]
    if let Some(path) = claudius_core::login_path::outcome() {
        tracing::info!("{path}");
    }
    #[cfg(unix)]
    tokio::task::spawn_blocking(claudius_core::login_path::refresh);
    let args = parse_args()?;
    if let Some((before, after)) = open_files.filter(|(before, after)| before != after) {
        tracing::info!("open files: {before} -> {after}");
    }
    // Watched from the start, so an EOF during the boot below still stops
    // the server as soon as it listens.
    let stdin_closed = if args.exit_on_stdin_eof {
        watch_stdin_eof()
    } else {
        None
    };
    // Pin Claudius's own state (~/.claude/.claudius, per-project DBs) to a
    // different home while the spawned CLI keeps the real $HOME — e.g. an
    // isolated test world that still uses the user's Claude login. The CLI's
    // session JSONL then still lands in the real config dir, so read it there.
    if let Some(state_home) = std::env::var_os("CLAUDIUS_STATE_HOME").filter(|v| !v.is_empty()) {
        let real_config = claudius_core::paths::claude_config_dir();
        claudius_core::paths::set_home_override(PathBuf::from(state_home));
        claudius_core::paths::set_config_dir_override(real_config);
    }
    // Before anything can start a CLI.
    if let Some(dir) = &args.sdk_dir {
        claudius_agent::binary::set_sdk_dir(dir);
    }
    let mgr = session_manager().clone();
    if args.claude_bin.is_some() {
        *mgr.runtime.lock().unwrap() = RuntimeOptions {
            claude_bin: args.claude_bin.clone(),
            env_override: None,
        };
    }
    // TS boots it from `instrumentation.ts`; here unless told not to (see
    // the module doc). Booted before the listener, so a health check
    // implies it.
    scheduler::set_enabled(args.scheduler);
    if args.scheduler {
        let sched = scheduler::scheduler();
        sched.set_runner(RunnerOptions {
            claude_bin: args.claude_bin.clone(),
            env: None,
        });
        // Finished runs and a missing folder reach the notification inbox.
        sched.set_on_run_finished(Some(Arc::new(scheduler::record_on_bus)));
        match sched.boot() {
            Ok(()) => tracing::info!("scheduler on: jobs in {}", sched.store().root().display()),
            Err(e) => tracing::error!(
                target: claudius_core::log::SCHEDULER,
                "[scheduler] boot failed: {e}"
            ),
        }
        // U14c1: another Claudius holds `scheduler.lock` (the desktop app's
        // Next, the native app): its jobs run there. Ask again every 30 s,
        // so they run here once it quits.
        if sched.lock().state() == claudius_core::scheduler_lock::LockState::Elsewhere {
            let pid = sched.lock().read_holder().map(|h| h.pid);
            tracing::info!(
                target: claudius_core::log::SCHEDULER,
                "[scheduler] jobs run in another Claudius process (pid {}); retrying every 30 s",
                pid.map_or_else(|| "?".to_owned(), |p| p.to_string())
            );
            sched.retry_until_owner(std::time::Duration::from_secs(30));
        }
    }
    // Chats that an earlier move put where nothing looks (GF953).
    tokio::task::spawn_blocking(|| {
        for ws in claudius_core::workspaces::list().unwrap_or_default() {
            match claudius_core::workspace_relocate::gather_misplaced(&ws.root_path) {
                Ok(0) => {}
                Ok(n) => tracing::info!("found {n} chats of {} again", ws.root_path),
                Err(e) => tracing::warn!("chats of {}: {}", ws.root_path, e.message()),
            }
        }
    });
    tokio::task::spawn_blocking(claudius_core::leftovers::sweep);
    // Copies made before the copy left these out (GF444, GF496).
    tokio::task::spawn_blocking(|| {
        if claudius_core::customize_runtime::is_running_inside_customization_mirror() {
            return;
        }
        let store = claudius_core::customizations::Store::from_env();
        let live = claudius_core::runtime_dir::live_source_dir();
        for c in store.list_customizations().unwrap_or_default() {
            if let Some(id) = c.get("id").and_then(|i| i.as_str()) {
                let src = store.customization_src_dir(id);
                if src.starts_with(&format!("{}/", store.root())) {
                    claudius_core::customization_files::drop_live_handles(&live, &src);
                }
            }
        }
    });
    // `instrumentation.ts`'s boot tasks after the scheduler (G12): the
    // customization upgrade check (auto-revert stale publishes), the
    // workspace reconcile, then `updaterScheduler.boot()`. Next runs them
    // itself while it serves beside this binary; two upgrade checks would
    // race on the same publishes and two updaters on one tree would stash it
    // twice, so they're off unless asked for (`--boot-tasks` /
    // `CLAUDIUS_BOOT_TASKS=1`) until Rust serves alone (N section). Awaited
    // before the listener, as Next awaits `register()`, so a health check
    // implies they ran.
    if args.boot_tasks {
        match claudius_core::customizations_startup::run_customizations_startup().await {
            Ok(()) => {
                // Its own gates: `CLAUDIUS_UPDATER_DISABLED=1` and a preview
                // running inside a customization mirror. The first tick is
                // 5 s out, on a tokio task.
                let updater = claudius_core::updater::scheduler::updater_scheduler();
                updater.set_apply_options(claudius_core::updater::apply::ApplyOptions {
                    claude_bin: mgr.runtime.lock().unwrap().claude_bin.clone(),
                    ..Default::default()
                });
                claudius_server::updater::watch_work(&mgr);
                updater.boot();
            }
            // `register()` rejects at the first failed `await`, so the TS
            // skips the reconcile and the updater boot with it.
            Err(e) => tracing::warn!(
                target: claudius_core::log::API,
                "[customizations] boot tasks failed: {e:#}"
            ),
        }
    }
    let proxy = args
        .next
        .as_deref()
        .map(proxy::Proxy::new)
        .transpose()?
        .map(Arc::new);
    let ui = static_ui_for(&args)?;
    let addr: SocketAddr = format!("{}:{}", args.host, args.port).parse()?;
    let token = access_token_for(&addr, args.token.as_deref())?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    claudius_core::preview_server::reserve_port(listener.local_addr()?.port());
    if let Some(proxy) = &proxy {
        claudius_core::preview_server::reserve_ui_port(proxy.port());
    }
    tracing::info!(
        "claudius (rust) listening on http://{addr}{}",
        proxy
            .as_ref()
            .map(|p| format!(" — proxying unported routes to {}", p.base()))
            .unwrap_or_default()
    );
    if let Some(ui) = &ui {
        tracing::info!("serving the UI from {}", ui.describe());
    }
    let dev_routes = claudius_server::dev::dev_routes_from_env();
    if dev_routes {
        tracing::info!("dev-only test routes (dev-*) enabled");
    }
    let on_terminal = std::io::IsTerminal::is_terminal(&std::io::stdout());
    let lan_login = token
        .as_deref()
        .filter(|_| !addr.ip().is_loopback())
        .map(|t| login_link(addr.port(), t, on_terminal));
    if let Some(next) = proxy.clone().filter(|_| !args.scheduler) {
        tokio::spawn(claudius_server::notifications::follow_next(
            next,
            token.clone(),
        ));
    }
    let state = AppState::new(mgr.clone(), proxy, dev_routes)
        .with_access_token(token)
        .with_ui(ui);
    claudius_server::move_sessions::finish_cut_off(state.clone());
    if let Some(link) = lan_login {
        tracing::warn!("token mode: requests need the access token; open once per device: {link}");
    }
    let (stop_http, http_stopped) = tokio::sync::oneshot::channel::<()>();
    // Freed memory back to the OS once requests go quiet (F04).
    tokio::spawn(allocator::purge_when_quiet(
        &allocator::ACTIVITY,
        allocator::purge,
    ));
    let router = app(state).layer(axum::middleware::from_fn(allocator::track));
    let router = router.into_make_service_with_connect_info::<finish::Accepted>();
    let server =
        axum::serve(finish::Listener::new(listener), router).with_graceful_shutdown(async {
            let _ = http_stopped.await;
        });
    let mut server = tokio::spawn(server.into_future());
    // SIGINT (Ctrl-C) or, on unix, SIGTERM: what the Electron shell and
    // process managers send.
    let signal = claudius_core::exit_signal::watch()?;
    // The server never ends by itself but for a panic; the rest still has to
    // be ended then.
    let ended = tokio::select! {
        res = &mut server => Some(res),
        Ok(sig) = signal => {
            tracing::info!("{sig}: shutting down");
            None
        }
        () = closed(stdin_closed) => {
            tracing::info!("stdin closed: shutting down");
            None
        }
    };
    let asked = std::time::Instant::now();
    let jobs_end = asked + JOBS_LIMIT;
    drive_exit(asked);
    // HTTP goes on meanwhile: a page that is still open can save its draft.
    exit::stop(&mgr, args.scheduler, exit::ENGINE).await;
    // Then stop HTTP. Open SSE streams never finish on their own, so don't let
    // graceful shutdown wait on them forever. Handlers whose client left get
    // the rest of the same time, so a move isn't cut in half here; what is
    // still running then ends with the runtime.
    let _ = stop_http.send(());
    let stopped = async {
        if ended.is_none() {
            let _ = (&mut server).await;
        }
        finish::settled().await;
    };
    let limit = exit::http_time(asked.elapsed());
    if tokio::time::timeout(limit, stopped).await.is_err() {
        tracing::info!("open connections or handlers after {limit:.1?}; exiting anyway");
    }
    // This is the main thread, so the handlers go on while it waits.
    let left = finish::wait_for_jobs(jobs_end);
    if left > 0 {
        tracing::warn!("file jobs still running: {left}; exiting anyway");
    }
    ended.map_or(Ok(()), |res| res?.map_err(Into::into))
}

/// `--exit-on-stdin-eof`: a receiver that fires once stdin reaches EOF
/// (or can't be read). Read on a plain thread, not `tokio::io::stdin`, whose
/// blocking read can't be cancelled and would hold the runtime's shutdown
/// open after a SIGTERM while the parent's pipe is still open. The thread
/// ends with the process. Whatever the parent writes is read and dropped.
/// `None` (and a warning) when the thread can't start: keep serving.
fn watch_stdin_eof() -> Option<tokio::sync::oneshot::Receiver<()>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("stdin-eof".into())
        .spawn(move || {
            drain_to_eof(&mut std::io::stdin().lock());
            let _ = tx.send(());
        });
    match spawned {
        Ok(_) => Some(rx),
        Err(e) => {
            tracing::warn!("--exit-on-stdin-eof: can't watch stdin ({e})");
            None
        }
    }
}

/// Read `r` until EOF or a read error (an interrupted read is retried).
fn drain_to_eof(r: &mut impl std::io::Read) {
    let mut buf = [0u8; 1024];
    loop {
        match r.read(&mut buf) {
            Ok(0) => return,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// Resolves when the watched stdin closed; never without a watcher.
async fn closed(watch: Option<tokio::sync::oneshot::Receiver<()>>) {
    match watch {
        // A dropped sender (the watcher thread gone) counts as closed.
        Some(rx) => {
            let _ = rx.await;
        }
        None => std::future::pending().await,
    }
}

/// The link that logs a device in. Only a terminal gets it with the token:
/// anything else that reads the log may keep it.
fn login_link(port: u16, token: &str, on_terminal: bool) -> String {
    let token = if on_terminal {
        token
    } else {
        "<the access token>"
    };
    format!("http://<this-machine>:{port}/?token={token}")
}

#[cfg(test)]
mod tests {
    use super::{
        Args, access_token_for, boot_tasks_by_env, drain_to_eof, login_link, static_ui_for,
    };

    #[test]
    fn the_ui_comes_from_ui_dir_unless_no_ui() {
        let args = |ui_dir: Option<&str>, no_ui: bool| Args {
            host: "127.0.0.1".into(),
            port: 3100,
            next: None,
            claude_bin: None,
            sdk_dir: None,
            scheduler: false,
            boot_tasks: false,
            token: None,
            ui_dir: ui_dir.map(Into::into),
            no_ui,
            exit_on_stdin_eof: false,
        };
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/static-export");
        let ui = static_ui_for(&args(Some(fixture), false)).unwrap().unwrap();
        assert_eq!(ui.describe(), fixture);
        assert!(static_ui_for(&args(Some(fixture), true)).unwrap().is_none());
        assert!(static_ui_for(&args(Some("/definitely/not/here"), false)).is_err());
        // Neither: the embedded UI, which only the `embed-ui` build has.
        let embedded = static_ui_for(&args(None, false)).unwrap();
        assert_eq!(embedded.is_some(), cfg!(feature = "embed-ui"));
    }

    #[test]
    fn a_log_says_how_to_log_in_without_the_token() {
        let link = |terminal| login_link(3100, "secret-token", terminal);
        assert_eq!(link(true), "http://<this-machine>:3100/?token=secret-token");
        assert_eq!(
            link(false),
            "http://<this-machine>:3100/?token=<the access token>"
        );
    }

    #[test]
    fn non_loopback_bind_needs_a_token() {
        let local: std::net::SocketAddr = "127.0.0.1:3100".parse().unwrap();
        let lan: std::net::SocketAddr = "0.0.0.0:3100".parse().unwrap();
        let v6: std::net::SocketAddr = "[::1]:3100".parse().unwrap();
        let good = "test-token-xxxxxxxxxxxxxxxxxxxxx";
        assert_eq!(access_token_for(&local, None).unwrap(), None);
        assert_eq!(access_token_for(&v6, None).unwrap(), None);
        assert!(access_token_for(&lan, None).is_err());
        assert!(access_token_for(&lan, Some("  ")).is_err());
        assert!(access_token_for(&lan, Some("short")).is_err());
        assert!(access_token_for(&local, Some("short")).is_err());
        assert_eq!(
            access_token_for(&lan, Some(good)).unwrap().as_deref(),
            Some(good)
        );
        assert_eq!(
            access_token_for(&local, Some(good)).unwrap().as_deref(),
            Some(good)
        );
    }

    /// The stdin watcher returns at EOF or on a read error, and only then:
    /// input and an interrupted read keep it reading.
    #[test]
    fn the_stdin_watch_ends_at_eof_or_an_error() {
        use std::io::{Error, ErrorKind, Read};
        struct Script(Vec<std::io::Result<usize>>, usize);
        impl Read for Script {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                self.1 += 1;
                self.0.remove(0)
            }
        }
        let interrupted = || Err(Error::from(ErrorKind::Interrupted));
        let mut eof = Script(vec![Ok(5), interrupted(), Ok(1), Ok(0)], 0);
        drain_to_eof(&mut eof);
        assert_eq!(eof.1, 4, "read past input and an interrupted read to EOF");
        let mut broken = Script(vec![Ok(3), Err(Error::from(ErrorKind::BrokenPipe))], 0);
        drain_to_eof(&mut broken);
        assert_eq!(broken.1, 2);
    }

    #[test]
    fn boot_tasks_env_is_opt_in() {
        for on in ["1", "true", "TRUE", " yes ", "On"] {
            assert!(boot_tasks_by_env(Some(on)), "{on:?}");
        }
        for off in [
            None,
            Some(""),
            Some("0"),
            Some("false"),
            Some("no"),
            Some("off"),
            Some("2"),
        ] {
            assert!(!boot_tasks_by_env(off), "{off:?}");
        }
    }
}
