//! Claudius HTTP front door (library half, so tests can mount the router).

// A print panics once its output is gone; log instead (`claudius_agent::lines`).
#![cfg_attr(not(test), deny(clippy::print_stdout, clippy::print_stderr))]

pub mod accounts;
pub mod accounts_oauth;
pub mod agents;
pub mod assets;
pub mod body;
pub mod chat_folder;
pub mod community;
pub mod compress;
pub mod cost;
pub mod cost_prices;
pub mod customization_actions;
pub mod customization_preview;
pub mod customizations;
pub mod customize;
pub mod dev;
pub mod docker;
pub mod doctor;
pub mod drain;
pub mod exit;
pub mod feedback;
pub mod files_preview;
pub mod finish;
pub mod fs_routes;
pub mod git;
pub mod git_branches;
pub mod git_commit;
pub mod git_sync;
pub mod heapdump;
pub mod heartbeat;
pub mod launcher_env;
pub mod limits;
pub mod logging;
pub mod mcp_config;
pub mod memory;
pub mod models;
pub mod move_sessions;
pub mod notification_prefs;
pub mod notifications;
pub mod open_tabs;
pub mod pages;
pub mod peer_source;
pub mod plugin_install;
pub mod plugins;
pub mod proxy;
pub mod request_guard;
pub mod schedule;
pub mod schedule_live;
pub mod session_account;
pub mod session_search;
pub mod session_transcript;
pub mod sessions;
pub mod sessions_collection;
pub mod settings_bundle;
pub mod settings_routes;
pub mod skills_hooks;
pub mod splash_examples;
pub mod static_ui;
pub mod updater;
pub mod voice;
pub mod workspace_files;
pub mod workspace_roots;
pub mod workspaces;
pub mod worktrees;

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::get;
use claudius_core::account_profile::ProfileInfoResolver;
use claudius_core::fetch::HttpsClient;
use claudius_core::session_manager::SessionManager;
use serde_json::json;

#[derive(Clone)]
pub struct AppState {
    pub mgr: Arc<SessionManager>,
    pub proxy: Option<Arc<proxy::Proxy>>,
    /// Whether the dev-only `dev-*` test routes answer (see [`dev`]).
    pub dev_routes: bool,
    /// The outbound HTTPS client ([`accounts_oauth::https_client`]).
    pub https: Arc<HttpsClient>,
    /// The account profile-info cache over [`Self::https`] (TS
    /// `account-profile.ts` module state; [`accounts::profile_resolver`]).
    pub profile_info: Arc<ProfileInfoResolver>,
    /// [`request_guard`]'s token mode: `Some` makes every request carry it.
    /// `None` (the default, and always in-process) is local mode.
    pub access_token: Option<Arc<str>>,
    /// The static UI (N05): pages and assets come from it instead of the
    /// Next proxy ([`pages`], [`static_ui`]). `None` (the default) proxies.
    pub ui: Option<Arc<static_ui::StaticUi>>,
    /// What answers `/release-notes.json` when no static UI and no Next
    /// serve it ([`pages`], U14e3): the copy built into the binary
    /// ([`static_ui::bundled_release_notes`]) by default, `None` (a 404)
    /// when the build had none.
    pub release_notes: Option<Arc<static_ui::StaticUi>>,
    /// U14c1: `/api/schedule/**` answers here even while this process
    /// doesn't run the jobs ([`schedule`]'s read-only mode: reads from the
    /// store, mutations 409). The native app's engine sets it: it has no
    /// Next to proxy to. `false` (the server) proxies to Next instead.
    pub schedule_local: bool,
    /// This process is the native app, not a server: the Doctor asks for no
    /// Node.js and no `node_modules` (GF358).
    pub in_app: bool,
}

impl AppState {
    pub fn new(
        mgr: Arc<SessionManager>,
        proxy: Option<Arc<proxy::Proxy>>,
        dev_routes: bool,
    ) -> AppState {
        let https = Arc::new(accounts_oauth::https_client(dev_routes));
        let profile_info = Arc::new(accounts::profile_resolver(https.clone()));
        AppState {
            mgr,
            proxy,
            dev_routes,
            https,
            profile_info,
            access_token: None,
            ui: None,
            release_notes: static_ui::bundled_release_notes_ui(),
            schedule_local: false,
            in_app: false,
        }
    }

    /// Answer `/api/schedule/**` here whoever runs the jobs (U14c1, see
    /// [`Self::schedule_local`]).
    pub fn with_local_schedule(mut self) -> AppState {
        self.schedule_local = true;
        self
    }

    /// The native app's engine ([`Self::in_app`]).
    pub fn inside_the_app(mut self) -> AppState {
        self.in_app = true;
        self
    }

    /// Turn on [`request_guard`]'s token mode (`None` leaves local mode).
    pub fn with_access_token(mut self, token: Option<String>) -> AppState {
        self.access_token = token.map(Arc::from);
        self
    }

    /// Serve pages from a static UI ([`static_ui`]); `None` keeps the proxy.
    pub fn with_ui(mut self, ui: Option<static_ui::StaticUi>) -> AppState {
        self.ui = ui.map(Arc::new);
        self
    }

    /// Answer `/release-notes.json` with `notes` instead of the built-in
    /// copy when no UI and no Next serve it; `None` answers the 404.
    pub fn with_release_notes(mut self, notes: Option<bytes::Bytes>) -> AppState {
        self.release_notes = notes.map(|data| Arc::new(static_ui::release_notes_ui(data, None)));
        self
    }
}

/// How many routers this process has built (tests).
#[doc(hidden)]
pub static ROUTERS_BUILT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn app(state: AppState) -> Router {
    ROUTERS_BUILT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Router::new()
        .route(
            "/api/rust/health",
            // `pid` lets a parent that spawned the binary (the Electron
            // shell, N08) tell its own child from another server that took
            // the port.
            get(|| async {
                axum::Json(json!({
                    "ok": true,
                    "backend": "rust",
                    "version": env!("CARGO_PKG_VERSION"),
                    "pid": std::process::id(),
                }))
            }),
        )
        .merge(sessions::router())
        .merge(agents::router())
        .merge(workspaces::router())
        .merge(mcp_config::router())
        .merge(git::router())
        .merge(git_branches::router())
        .merge(git_sync::router())
        .merge(fs_routes::router())
        .merge(session_search::router())
        .merge(open_tabs::router())
        .merge(heartbeat::router())
        .merge(heapdump::router())
        .merge(splash_examples::router())
        .merge(models::router())
        .merge(schedule::router())
        .merge(schedule_live::router())
        .merge(memory::router())
        .merge(accounts_oauth::router())
        .merge(assets::router())
        .merge(docker::router())
        .merge(doctor::router())
        .merge(plugins::router())
        .merge(notifications::router())
        .merge(accounts::router())
        .merge(workspace_roots::router())
        .merge(session_account::router())
        .merge(move_sessions::router())
        .merge(peer_source::router())
        .merge(settings_routes::router())
        .merge(workspace_files::router())
        .merge(skills_hooks::router())
        .merge(customization_actions::router())
        .merge(customizations::router())
        .merge(sessions_collection::router())
        .merge(worktrees::router())
        .merge(community::router())
        .merge(feedback::router())
        .merge(limits::router())
        .merge(cost_prices::router())
        .merge(customize::router())
        .merge(files_preview::router())
        .merge(voice::router())
        .merge(settings_bundle::router())
        .merge(updater::router())
        .merge(git_commit::router())
        .merge(cost::router())
        .merge(customization_preview::router())
        // The one fallback: page rules (N02), which pass everything else on to
        // the static UI when there is one (N05), else the Next proxy. A second
        // `.fallback` would replace this one.
        .fallback(pages::handler)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            compress::layer,
        ))
        .layer(axum::middleware::map_request(drain::unread_bodies))
        .layer(DefaultBodyLimit::max(256 * 1024 * 1024))
        // Answers before any route or the Next proxy runs.
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            request_guard::layer,
        ))
        // Outside even that, so it covers a request from its first poll: a
        // handler whose client leaves still runs to its end (GF76).
        .layer(axum::middleware::from_fn(finish::layer))
        .with_state(state)
}
