//! `claudius-app`: the native shell.
//!
//! By default over the engine in this process (`engine.rs`: the server's
//! routes in-process, no sockets). `CLAUDIUS_CLAUDE_BIN` names the CLI to
//! spawn. Scheduled jobs run here while no other Claudius process runs
//! them (the scheduler's owner lock, U14c1); `CLAUDIUS_APP_SCHEDULER=0`
//! never runs them here, `=1` always does. The git updater never runs in
//! the app. The native self-updater (U19f) arms
//! only when the app runs from a `.app` bundle and
//! `CLAUDIUS_UPDATER_DISABLED` isn't `1`; it checks the release feed once
//! at launch, and the banner under the title bar (with its update modal,
//! U30) or Settings → "Self-update" downloads, installs and restarts.
//!
//! `CLAUDIUS_APP_REMOTE=http://host:port` talks to a running `claudius`
//! server instead (with `CLAUDIUS_ACCESS_TOKEN`, if it asks for one);
//! its saved state is a file of its own. `CLAUDIUS_APP_FIXTURE=<path>`
//! reads that JSON fixture (the shape is in `fixture.rs`; `builtin` for the
//! bundled one) and needs no engine. `CLAUDIUS_APP_THEME` is `system` (the
//! default: light or dark as macOS is) or a palette id (`dark`, `light`,
//! `paper`, …). `CLAUDIUS_APP_SESSIONS=<path>` is the sessions browser's
//! fixture (else the engine's session routes, U11b, or over the fixture the
//! bundled one). Over the fixture the notifications center (U15a) is
//! claudius-notifications' demo inbox plus that sessions fixture's unread
//! rows, which badge the Sessions page (U15a1a). Its drawer sits in the
//! chat's right rail: over the fixture that rail (and the session header's
//! goal row) reads the shown tab's transcript (`Shell::set_fixture_rail`,
//! T07b2a4), so the drawer shows there as over a live chat, besides the
//! badges (U15a1d). Over the fixture the
//! transcripts are claudius-chat's bundled ones
//! (`FixtureTranscripts::builtin`), and
//! the composer sends into them through `FixtureComposer` (a scripted
//! reply); over a live chat the shell sets its own (U07e). The Files page
//! (U12c) reads the engine's file routes through each workspace's page
//! transport, or over the fixture claudius-files' bundled demo tree. The
//! Git page (U12a) reads the engine's git routes, or over the fixture
//! claudius-git's demo repository. The MCP page (U13a) reads the engine's
//! `/api/mcp` routes, or over the fixture claudius-mcp's demo servers.
//! The Skills page (U13c) reads the engine's `/api/skills` routes, or over
//! the fixture claudius-skills' demo skills. The Agents page (U13d) reads
//! the engine's `/api/agents` routes, or over the fixture
//! claudius-agents-page's demo agents.
//! The Memory page (U13f) reads the engine's `/api/claudemd` and
//! `/api/memory/*` routes, or over the fixture claudius-memory's demo files.
//! The Assets page (U12d) reads the engine's `/api/assets` routes, or over
//! the fixture claudius-assets' demo files.
//! The Hooks page (U13e) reads the engine's `/api/hooks` routes, or over
//! the fixture claudius-hooks' demo hooks.
//! The Keybindings page (U13h) reads and writes the CLI's
//! `~/.claude/keybindings.json` through the engine's `/api/keybindings`
//! route, or over the fixture a demo file.
//! Over the fixture the status line reads the shown tab's fixture row
//! (`status::FixtureShellStatus`, U09e), and its transcript's turn, cost
//! and model (T07b2c).
//! `CLAUDIUS_APP_PROMPTS` puts sample prompt cards on the fixture's demo
//! session (comma-separated: `permission`, `permission-queue`, `plan`,
//! `plan-mode`, `elicitation`, `elicitation-url`, `ask`).
//!
//! Reduced motion follows live macOS display-option changes (U04n)
//! and the user-scope `prefersReducedMotion` (U04l).
//!
//! Focus mode and the per-workspace route memory persist in
//! `~/.claude/.claudius/native-app/local-storage.json` (`store.rs`).
//!
//! On macOS the first launch offers the file-permission priming (U18f);
//! its marker is `~/.claude/.claudius/native-app/file-permissions.json`.
//!
//! `claudius-app --smoke [SECONDS]` is CI's launch check on Linux (U21c2w2c,
//! `smoke.rs`): the fixture's window, exit 0 once its first frame is drawn,
//! 1 if none is within the timeout. macOS refuses it (exit 2).
//!
//! `claudius://workspace/<id>[?session=<id>]` and `claudius://session/<id>`
//! open that page (U18b, `deep_links.rs`): the URL that launches the app
//! and each later one (gpui's `on_open_urls` on macOS; the launch argv and
//! single-instance forwarding on Linux and Windows, U18b1,
//! `single_instance.rs`). macOS hands them only to a bundle whose
//! `Info.plist` declares the scheme (U20).

use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use claudius_agents_page::fixture::FixtureAgentsData;
use claudius_agents_page::{AgentsData, TransportAgentsData};
use claudius_app::data::ShellData;
use claudius_app::engine::{Backend, EngineOptions};
use claudius_app::fixture::FixtureShellData;
use claudius_app::live::TransportShellData;
use claudius_app::remote::{self, Remote};
use claudius_app::sessions::data::SessionsData;
use claudius_app::sessions::fixture::FixtureSessionsData;
use claudius_app::sessions::live::TransportSessionsData;
use claudius_app::shell::{Appearance, open_main_window};
use claudius_app::status::FixtureShellStatus;
use claudius_app::store::{self, LocalStore};
use claudius_assets::fixture::FixtureAssetsData;
use claudius_assets::{AssetsData, TransportAssetsData};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, ids};
use claudius_community::fixture::FixtureCommunityData;
use claudius_community::{CommunityData, TransportCommunityData};
use claudius_composer::fixture::FixtureComposer;
use claudius_cost::fixture::FixtureCostData;
use claudius_cost::{CostData, TransportCostData};
use claudius_doctor::fixture::FixtureDoctorData;
use claudius_doctor::{DoctorData, TransportDoctorData};
use claudius_file_permissions::priming::app_marker_dir;
use claudius_file_permissions::{DiskPriming, FixturePriming, Priming};
use claudius_files::FilesData;
use claudius_files::fixture::FixtureFilesData;
use claudius_files::live::LiveFilesData;
use claudius_git::data::{GitData, TransportGitData};
use claudius_git::fixture::FixtureGitData;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
use claudius_hooks::fixture::FixtureHooksData;
use claudius_hooks::{HooksData, TransportHooksData};
use claudius_keybindings::fixture::FixtureKeybindingsData;
use claudius_keybindings::{KeybindingsData, TransportKeybindingsData};
use claudius_mcp::fixture::FixtureMcpData;
use claudius_mcp::{McpData, TransportMcpData};
use claudius_memory::fixture::FixtureMemoryData;
use claudius_memory::{MemoryData, TransportMemoryData};
use claudius_notifications::fixture::FixtureNotificationsData;
use claudius_notifications::{NotificationsData, TransportNotificationsData};
use claudius_os_notifications::OsDelivery;
use claudius_overlays::{FixtureOverlayData, OverlaySources, TransportOverlayData};
use claudius_permissions::fixture::FixturePermissionsData;
use claudius_permissions::{PermissionsData, TransportPermissionsData};
use claudius_plugins::fixture::FixturePluginsData;
use claudius_plugins::{PluginsData, TransportPluginsData};
use claudius_prompts::target::samples;
use claudius_prompts::{FixturePromptSource, PromptSource};
use claudius_release_notes::fixture::FixtureReleaseNotesData;
use claudius_release_notes::{ReleaseNotesData, TransportReleaseNotesData};
use claudius_schedule::fixture::FixtureScheduleData;
use claudius_schedule::{ScheduleData, TransportScheduleData};
use claudius_settings::fixture::FixtureSettingsData;
use claudius_settings::{SettingsData, TransportSettingsData};
use claudius_skills::fixture::FixtureSkillsData;
use claudius_skills::{SkillsData, TransportSkillsData};
use claudius_transport::CookieJar;
use claudius_usage::fixture::FixtureUsageData;
use claudius_usage::{TransportUsageData, UsageData};
use claudius_workspace_page::fixture::FixtureWorkspacePageData;
use claudius_workspace_page::{TransportWorkspacePageData, WorkspacePageData};
use claudius_workspaces_ui::fixture::FixtureWorkspacesData;
use claudius_workspaces_ui::{TransportWorkspacesData, WorkspacesData};
use gpui_kit::AppContext as _;

/// A `--smoke` run's exit code: 1 until its first frame is drawn.
static SMOKE_EXIT: AtomicI32 = AtomicI32::new(1);

fn main() -> anyhow::Result<()> {
    if matches!(std::env::args().nth(1).as_deref(), Some("--version" | "-V")) {
        println!(
            "{}",
            claudius_app::engine::version_line(
                claudius_core::community::package_version(),
                option_env!("NEXT_PUBLIC_CLAUDIUS_RELEASE"),
            )
        );
        return Ok(());
    }
    // SAFETY: nothing else runs yet.
    #[cfg(unix)]
    unsafe {
        claudius_core::login_path::adopt()
    };
    claudius_app::crash_log::install(
        claudius_app::crash_log::default_path(),
        std::env::home_dir().map(|h| h.to_string_lossy().into_owned()),
        claudius_core::community::package_version(),
    );
    claudius_core::advisor::follow_clock();
    // Before any thread or child: the engine's chats run in this process.
    claudius_agent::fd_limit::raise();
    // The language dates and numbers are written in (GF492).
    claudius_locale::set(&claudius_locale::system());
    // `--smoke` (U21c2w2c): CI's launch check, over the fixture; never on
    // macOS, where its window would open on the user's screen.
    let smoke = match claudius_app::smoke::parse(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        Ok(smoke) => smoke,
        Err(e) => {
            eprintln!("claudius-app: {e}");
            std::process::exit(2);
        }
    };
    if smoke.is_some() && !claudius_app::smoke::SUPPORTED {
        eprintln!(
            "claudius-app: {} runs on Linux and Windows only: on macOS it would open a window",
            claudius_app::smoke::FLAG
        );
        std::process::exit(2);
    }
    // The fixture needs no server.
    let server = match smoke.is_some() || std::env::var_os("CLAUDIUS_APP_FIXTURE").is_some() {
        true => None,
        false => remote::from_env(),
    };
    // Single-instance lock (U18b1): on Linux and Windows a second launch
    // forwards any `claudius://` argv URLs (or a focus ping) to the running
    // primary instance and exits 0 before spinning up a second backend or
    // GPUI window. On macOS this is a no-op because the OS routes `open-url`
    // directly to the running bundle. A smoke run takes no lock: a running
    // app would take its launch and it would pass without a window.
    let (single_instance_guard, second_instance_rx) = if smoke.is_some() {
        (None, None)
    } else {
        match claudius_app::single_instance::acquire_default(std::env::args_os(), server.as_deref())
        {
            Ok(claudius_app::single_instance::Acquire::Primary { guard, rx }) => {
                (Some(guard), Some(rx))
            }
            Ok(claudius_app::single_instance::Acquire::Secondary) => return Ok(()),
            Err(e) => {
                eprintln!("claudius-app: single-instance lock unavailable: {e:#}");
                (None, None)
            }
        }
    };
    let mut backend: Option<Arc<Backend>> = None;
    let mut other_server: Option<Remote> = None;
    // The Files page's data: the fixture's demo tree, or the engine's
    // routes through each workspace's page transport.
    let mut files: Arc<dyn FilesData> = Arc::new(FixtureFilesData::builtin());
    // Over the fixture, the status line's target's rows (U09e).
    let mut status_rows: Option<FixtureShellData> = None;
    // Over the fixture, U24's dialogs and U25's page write its own
    // workspaces (U25b): one list with the rail.
    let mut workspaces_fixture: Option<FixtureWorkspacesData> = None;
    let fixture_path = if smoke.is_some() {
        Some("builtin".into())
    } else {
        std::env::var_os("CLAUDIUS_APP_FIXTURE")
    };
    let data: Arc<dyn ShellData> = if let Some(path) = fixture_path {
        let fixture = if path == "builtin" {
            FixtureShellData::builtin()
        } else {
            FixtureShellData::from_path(path.as_ref())?
        };
        status_rows = Some(fixture.clone());
        workspaces_fixture = Some(fixture.workspaces_data());
        Arc::new(fixture)
    } else {
        let b = match &server {
            Some(origin) => {
                let token = std::env::var("CLAUDIUS_ACCESS_TOKEN").unwrap_or_default();
                let with = match token.trim().is_empty() {
                    true => "without an access token (set CLAUDIUS_ACCESS_TOKEN if it needs one)",
                    false => "with the access token in CLAUDIUS_ACCESS_TOKEN",
                };
                eprintln!("claudius-app: using the server at {origin}, {with}");
                Backend::remote(origin)?
            }
            None => {
                if let Err(e) = claudius_app::engine::leave_filesystem_root() {
                    eprintln!("claudius-app: leaving the filesystem root: {e}");
                }
                Backend::in_process(EngineOptions::from_env())?
            }
        };
        let b = Arc::new(b);
        backend = Some(b.clone());
        other_server = server.as_deref().map(|origin| Remote::ask(origin, &b));
        let live = Arc::new(TransportShellData::new(b.clone()));
        // While this thread makes the window (GP24).
        live.load_early();
        let pages = live.clone();
        files = Arc::new(LiveFilesData::new(
            b.handle(),
            Arc::new(move |id: &str| pages.page(id)),
        ));
        live
    };
    // `CLAUDIUS_APP_SESSIONS=<path>`: the sessions browser's fixture; else
    // the engine's routes (U11b), or over the fixture the bundled one, its
    // ages moved to now. Over the fixture (no backend) the notifications
    // center's demo inbox holds that fixture's unread rows too, so the
    // demo's Sessions page draws its badges off the center's map (U15a1a).
    let mut demo_notifications: Option<FixtureNotificationsData> = None;
    let sessions: Arc<dyn SessionsData> =
        match (std::env::var_os("CLAUDIUS_APP_SESSIONS"), &backend) {
            (Some(path), Some(_)) => Arc::new(FixtureSessionsData::from_path(path.as_ref())?),
            (None, Some(b)) => Arc::new(TransportSessionsData::new(
                b.transport(Arc::new(CookieJar::new())),
                b.handle(),
            )),
            (path, None) => {
                let fixture = match path {
                    Some(path) => FixtureSessionsData::from_path(path.as_ref())?,
                    None => {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0., |d| d.as_millis() as f64);
                        FixtureSessionsData::builtin().rebased(now)
                    }
                };
                demo_notifications = Some(fixture.demo_notifications());
                Arc::new(fixture)
            }
        };
    // Over the fixture, the bundled sessions' transcripts; the demo session
    // streams a reply every few seconds (a word each 60 ms).
    let fixture = if backend.is_none() {
        FixtureTranscripts::builtin()
    } else {
        Arc::new(FixtureTranscripts::new())
    };
    let _player = backend
        .is_none()
        .then(|| fixture.spawn_player(Duration::from_millis(60), Duration::from_secs(4)));
    // The composer's fixture server: a send plays a scripted reply.
    let composer = backend
        .is_none()
        .then(|| FixtureComposer::builtin(fixture.clone(), Some(Duration::from_millis(120))));
    let transcripts: Arc<dyn TranscriptSource> = fixture;
    // Over the fixture, the status line's target (U09e), following the
    // shown session's transcript (T07b2c).
    let status: Option<Arc<dyn claudius_status::StatusTarget>> =
        status_rows.map(|rows| FixtureShellStatus::following(rows, transcripts.clone()) as _);
    // The prompt cards' chats over the fixture (the shell sets a live
    // chat's itself, U08c).
    let prompts = if backend.is_none() {
        let prompts = FixturePromptSource::new();
        if let Ok(kinds) = std::env::var("CLAUDIUS_APP_PROMPTS") {
            let unknown = samples::seed(&prompts.session(ids::DEMO), &kinds);
            anyhow::ensure!(
                unknown.is_empty(),
                "CLAUDIUS_APP_PROMPTS: unknown {unknown:?}"
            );
        }
        Some(prompts as Arc<dyn PromptSource>)
    } else {
        None
    };
    let store = if smoke.is_some() {
        LocalStore::in_memory()
    } else {
        match &server {
            Some(origin) => {
                LocalStore::open_for_server(store::path_for(origin), &store::default_path())
            }
            None => LocalStore::open(store::default_path()),
        }
    };
    // `CLAUDIUS_APP_THEME`, else the palette the user picked last (GF108).
    let appearance =
        Appearance::at_launch(std::env::var("CLAUDIUS_APP_THEME").ok().as_deref(), &store)
            .map_err(anyhow::Error::msg)?;
    let workspaces_fixture = workspaces_fixture.unwrap_or_else(FixtureWorkspacesData::demo);
    let demo_notifications = demo_notifications.unwrap_or_else(FixtureNotificationsData::demo);
    // Deep links (U18b): the launch argv's `claudius://` arguments, then
    // each batch the OS hands over (`open-url`; registered before `run`, so
    // the URL that launches the app is kept), in a channel the shell reads
    // once its window is open.
    let (deep_links, deep_links_rx) = futures::channel::mpsc::unbounded::<Vec<String>>();
    let launch = claudius_app::deep_links::launch_urls(std::env::args_os());
    if !launch.is_empty() {
        let _ = deep_links.unbounded_send(launch);
    }
    let forwarded_deep_links = deep_links.clone();
    claudius_app::deep_links::forward_open_urls(gpui_kit::application(), deep_links)
        .with_assets(IconAssets)
        .run(move |cx| {
            claudius_app::init(ThemeName::DEFAULT, cx);
            cx.set_global(claudius_app::WhatsNewByItself(!cfg!(debug_assertions)));
            // Not in `init`: no test asks macOS for anything.
            claudius_app::app_nap::hold(cx);
            claudius_app::secure_entry::install();
            claudius_app::end_composition::install();
            #[cfg(target_os = "macos")]
            claudius_app::native_undo::install();
            claudius_app::traffic_lights::install_move(cx);
            // The text fields' spelling: macOS's spell checker (U18c1a). Not
            // in `init`, so the tests' screenshots don't depend on the
            // machine's dictionary.
            claudius_context_menu::spelling::install_system(cx);
            // The native web views (U06c, U18e): the HTML previews' wry
            // panes, the in-app browser and the link clicks' link-target
            // routing. Not in `init`: no test makes a web view.
            claudius_app::webview_host::install(cx);
            // The app menu's About is AppKit's standard panel (U18a4).
            #[cfg(target_os = "macos")]
            claudius_app::menu_bar::set_about_panel(
                claudius_app::menu_bar::show_standard_about_panel,
                cx,
            );
            if let Some(mut second_instances) = second_instance_rx {
                use futures::StreamExt as _;
                let deep_links_tx = forwarded_deep_links.clone();
                cx.spawn(async move |cx| {
                    while let Some(msg) = second_instances.next().await {
                        if !msg.urls.is_empty() {
                            let _ = deep_links_tx.unbounded_send(msg.urls);
                        }
                        cx.update(|cx| {
                            cx.activate(true);
                            for window in cx.windows() {
                                window
                                    .update(cx, |_, window, _| window.activate_window())
                                    .ok();
                            }
                            claudius_app::main_window::show_main(cx);
                        });
                    }
                })
                .detach();
            }
            if let Some(origin) = server {
                claudius_app::link_target::set_app_origin(origin, cx);
            }
            if let Some(b) = backend.clone() {
                // SIGINT / SIGTERM quit as Cmd-Q does (U04g), as the
                // server's `main` shuts down on them.
                match b.on_shutdown_signal() {
                    Ok(signal) => cx
                        .spawn(async move |cx| {
                            if let Ok(sig) = signal.await {
                                eprintln!("claudius-app: {sig}: shutting down");
                                cx.update(|cx| cx.quit());
                            }
                        })
                        .detach(),
                    Err(e) => eprintln!("claudius-app: no SIGINT / SIGTERM handler: {e:#}"),
                }
            }
            // What a quit cuts off (GF854).
            if let Some(mgr) = backend
                .as_ref()
                .and_then(|b| b.engine())
                .map(|e| e.state().mgr.clone())
            {
                let untitled = || "Untitled chat".to_owned();
                let at_work = move || {
                    let chats = mgr.list_with_starting();
                    let busy = chats.iter().filter(|s| s.is_at_work());
                    busy.map(|s| s.title().unwrap_or_else(untitled)).collect()
                };
                claudius_app::at_work::watch(Arc::new(at_work), cx);
                #[cfg(target_os = "macos")]
                claudius_app::at_work::dock_quit::listen(cx);
            }
            // Every session ends with the app, its CLI with it.
            let engine = backend.clone();
            let stop = move || {
                if let Some(b) = engine {
                    b.quit();
                }
            };
            // First of all: a launch from here on waits for this one's end.
            let quitting = single_instance_guard.as_ref().map(|g| g.quitting());
            let hide = move || {
                if let Some(q) = quitting {
                    q.begin();
                }
                claudius_app::quit::hide_windows();
            };
            claudius_app::quit::on_quit(hide, stop, single_instance_guard, cx);
            // The Git page (U12a): the engine's git routes, or the demo
            // repository over the fixture.
            // The Settings page (U13): the engine's settings routes, or the
            // demo settings over the fixture. It reads the user's file alone
            // until the workspaces arrive, then the active workspace (U29).
            let settings: Arc<dyn SettingsData> = match &backend {
                Some(b) => Arc::new(TransportSettingsData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureSettingsData::demo()),
            };
            let git: Arc<dyn GitData> = match &backend {
                Some(b) => Arc::new(TransportGitData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureGitData::demo()),
            };
            // The MCP page (U13a): the engine's `/api/mcp` routes, or the
            // demo servers over the fixture.
            let mcp: Arc<dyn McpData> = match &backend {
                Some(b) => Arc::new(TransportMcpData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureMcpData::demo()),
            };
            // The Skills page (U13c): the engine's `/api/skills` routes, or
            // the demo skills over the fixture.
            let skills: Arc<dyn SkillsData> = match &backend {
                Some(b) => Arc::new(TransportSkillsData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureSkillsData::demo()),
            };
            // The Cost page (U14a): the engine's cost and limits routes, or
            // the demo project over the fixture.
            let cost: Arc<dyn CostData> = match &backend {
                Some(b) => Arc::new(TransportCostData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureCostData::demo()),
            };
            // The native self-updater (U19f): unarmed (`idle`, no feed
            // request) outside a `.app` bundle or with
            // CLAUDIUS_UPDATER_DISABLED=1.
            let updater = cx.new(|_| {
                claudius_updater::Updater::new(
                    Arc::new(claudius_updater::NativeOps::from_process()),
                )
            });
            // The update modal's "What's new" (U30): the engine's
            // `/api/updater/changelog`, or the demo list over the fixture.
            let updater_changelog: Arc<dyn claudius_updater::ChangelogData> = match &backend {
                Some(b) => Arc::new(claudius_updater::TransportChangelogData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(claudius_updater::changelog::FixtureChangelogData::demo()),
            };
            // The Plugins page (U13p): the engine's `/api/plugins` routes and
            // the live session's `/plugin install`, or the demo over the
            // fixture.
            let plugins: Arc<dyn PluginsData> = match &backend {
                Some(b) => Arc::new(TransportPluginsData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixturePluginsData::demo()),
            };
            // OS notifications and the dock badge (U15b): macOS's
            // notification center (from an app bundle only) and the dock
            // tile; this run's start keeps its test toasts' tags apart.
            let os_delivery = Arc::new(OsDelivery::new(
                claudius_os_notifications::platform(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis())
                    .to_string(),
            ));
            // The Community page (U16a): the engine's community routes and
            // the chat server next.config.ts names (the process's
            // NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL, else the canonical one; on
            // another computer's server that server's, GF456), or the demo
            // rooms over the fixture.
            let community: Arc<dyn CommunityData> = match &backend {
                Some(b) => {
                    let here = claudius_community::data::configured_server_url();
                    let chat = match &other_server {
                        Some(server) => server.chat_server(b, here),
                        None => here,
                    };
                    Arc::new(TransportCommunityData::new(
                        b.transport(Arc::new(CookieJar::new())),
                        b.handle(),
                        &chat,
                    ))
                }
                None => Arc::new(FixtureCommunityData::demo()),
            };
            // macOS file-permission priming (U18f): the GUI process touches
            // the real home's protected folders (on "Allow & set up") and
            // keeps its marker in the app's data dir; over the fixture, the
            // demo answers in memory (priming done: no first-run modal).
            let file_permissions: Arc<dyn Priming> = match &backend {
                Some(_) => Arc::new(DiskPriming::this_platform(
                    claudius_core::paths::home_dir(),
                    app_marker_dir(&claudius_core::paths::claudius_root()),
                )),
                None => FixturePriming::demo(),
            };
            // The notifications center (U15a): the engine's notification
            // routes and stream, or over the fixture the demo inbox with the
            // sessions fixture's unread rows (U15a1a).
            let notifications: Arc<dyn NotificationsData> = match &backend {
                Some(b) => Arc::new(TransportNotificationsData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(demo_notifications),
            };
            // The context, skills and diff overlays (U10b1): the engine's
            // context and skill-overrides routes and the Git page's, or the
            // demo session over the fixtures.
            let overlay_data = OverlaySources {
                data: match &backend {
                    Some(b) => Arc::new(TransportOverlayData::new(
                        b.transport(Arc::new(CookieJar::new())),
                        b.handle(),
                    )),
                    None => Arc::new(FixtureOverlayData::demo()),
                },
                git: git.clone(),
            };
            // The Assets page (U12d): the engine's `/api/assets` routes, or
            // the demo files over the fixture.
            let assets: Arc<dyn AssetsData> = match &backend {
                Some(b) => Arc::new(TransportAssetsData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureAssetsData::demo()),
            };
            // The Release notes page (U14e): the engine's
            // `/release-notes.json` (in-process: the copy built into the
            // binary, U14e3; 404 when the build had none), or the demo
            // history over the fixture.
            let release_notes: Arc<dyn ReleaseNotesData> = match &backend {
                Some(b) => Arc::new(TransportReleaseNotesData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureReleaseNotesData::demo()),
            };
            // The Workspace settings page (U25): the engine's workspace,
            // move-sessions and notifications routes, or the fixture's own
            // workspaces (U25b).
            let workspace_page: Arc<dyn WorkspacePageData> = match &backend {
                Some(b) => Arc::new(TransportWorkspacePageData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureWorkspacePageData::new(workspaces_fixture.clone())),
            };
            // The Doctor page (U14d): the engine's `/api/doctor` routes, or
            // the demo checks over the fixture.
            let doctor: Arc<dyn DoctorData> = match &backend {
                Some(b) => Arc::new(TransportDoctorData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureDoctorData::demo()),
            };
            // The Schedule page (U14c): the engine's `/api/schedule` routes,
            // or the demo jobs over the fixture.
            let schedule: Arc<dyn ScheduleData> = match &backend {
                Some(b) => Arc::new(TransportScheduleData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureScheduleData::demo()),
            };
            // Workspace management (U24): the engine's workspace and fs
            // routes, or the demo folders and the fixture's own workspaces
            // (U25b).
            let workspaces: Arc<dyn WorkspacesData> = match &backend {
                Some(b) => Arc::new(TransportWorkspacesData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(workspaces_fixture.clone()),
            };
            // The Permissions page (U13g): the engine's permissions,
            // auto-mode and session routes, or the demo rules over the
            // fixture.
            let permissions: Arc<dyn PermissionsData> = match &backend {
                Some(b) => Arc::new(TransportPermissionsData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixturePermissionsData::demo()),
            };
            // The Keybindings page (U13h): the engine's `/api/keybindings`
            // route, or the demo file over the fixture.
            let keybindings: Arc<dyn KeybindingsData> = match &backend {
                Some(b) => Arc::new(TransportKeybindingsData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureKeybindingsData::demo()),
            };
            // The Account page (U14b): the engine's accounts and overview
            // routes, or the demo machine over the fixture.
            let usage: Arc<dyn UsageData> = match &backend {
                Some(b) => Arc::new(TransportUsageData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureUsageData::demo()),
            };
            // The Hooks page (U13e): the engine's `/api/hooks` routes, or the
            // demo hooks over the fixture.
            let hooks: Arc<dyn HooksData> = match &backend {
                Some(b) => Arc::new(TransportHooksData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureHooksData::demo()),
            };
            // The Memory page (U13f): the engine's CLAUDE.md, auto-memory
            // and rules routes, or the demo files over the fixture.
            let memory: Arc<dyn MemoryData> = match &backend {
                Some(b) => Arc::new(TransportMemoryData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureMemoryData::demo()),
            };
            // The Agents page (U13d): the engine's `/api/agents` routes, or
            // the demo agents over the fixture.
            let agents: Arc<dyn AgentsData> = match &backend {
                Some(b) => Arc::new(TransportAgentsData::new(
                    b.transport(Arc::new(CookieJar::new())),
                    b.handle(),
                )),
                None => Arc::new(FixtureAgentsData::demo()),
            };
            let opened = open_main_window(data, transcripts, sessions, appearance, store, cx);
            if let Ok(shell) = &opened {
                // Closed while a pop-out is open, it stays, hidden (GF519,
                // GF536); the app quits with its last window.
                let hide = claudius_app::main_window::hide;
                claudius_app::main_window::keep(shell, hide, |cx| cx.quit(), cx);
                claudius_app::internal_links::install(shell, cx);
            }
            match opened {
                Ok(shell) => shell.update(cx, |s, cx| {
                    if let Some(composer) = composer {
                        s.set_composer_target(composer, cx);
                    }
                    if let Some(prompts) = prompts {
                        s.set_prompt_source(prompts, cx);
                    }
                    if let Some(status) = status {
                        s.set_status_target(status, cx);
                        // The rail and the goal row over the fixture
                        // chats, their requests to that target (T07b2a4).
                        s.set_fixture_rail(cx);
                    }
                    if let Some(server) = &other_server {
                        s.set_remote(server, cx);
                    }
                    s.set_files_data(files, cx);
                    s.set_git_data(git, cx);
                    s.set_mcp_data(mcp, cx);
                    s.set_skills_data(skills, cx);
                    s.set_cost_data(cost, cx);
                    s.set_updater_changelog(updater_changelog, cx);
                    s.set_updater(updater, cx);
                    s.set_plugins_data(plugins, cx);
                    s.set_os_delivery(os_delivery, cx);
                    // The community notifications (U16c), over the same data:
                    // app-wide, as the layout's provider.
                    s.set_community_notifications_data(community.clone(), cx);
                    s.set_community_data(community, cx);
                    s.set_file_permissions(file_permissions, cx);
                    s.set_notifications_data(notifications, cx);
                    s.set_overlay_data(overlay_data, cx);
                    s.set_assets_data(assets, cx);
                    s.set_release_notes_data(release_notes, cx);
                    s.set_workspace_page_data(workspace_page, cx);
                    s.set_doctor_data(doctor, cx);
                    s.set_schedule_data(schedule, cx);
                    s.set_workspaces_data(workspaces, cx);
                    s.set_permissions_data(permissions, cx);
                    s.set_keybindings_data(keybindings, cx);
                    s.set_usage_data(usage, cx);
                    s.set_hooks_data(hooks, cx);
                    s.set_memory_data(memory, cx);
                    s.set_agents_data(agents, cx);
                    s.tell_cut_off(cx);
                    s.set_pill_settings(settings.clone(), cx);
                    s.set_deep_links(deep_links_rx, cx);
                    s.set_settings_data(settings.clone(), String::new(), cx);
                    // Reduced motion (U04l): macOS "Reduce motion" or the
                    // user's `prefersReducedMotion`.
                    s.set_reduced_motion_sources(
                        claudius_app::motion::os_motion(),
                        Some(settings),
                        String::new(),
                        cx,
                    );
                }),
                Err(e) => {
                    eprintln!("claudius-app: opening the window: {e:#}");
                    cx.quit();
                    return;
                }
            }
            if let Some(smoke) = smoke
                && let Some(window) = cx.windows().first().copied()
            {
                window
                    .update(cx, |_, window, cx| {
                        claudius_app::smoke::arm(window, cx, smoke, move |outcome, cx| {
                            eprintln!("{}", outcome.message(smoke.timeout));
                            SMOKE_EXIT.store(outcome.exit_code(), Ordering::SeqCst);
                            cx.quit();
                        });
                    })
                    .ok();
            }
            // The first code block needn't wait for the languages (GP06).
            if let Some(window) = cx.windows().first().copied() {
                let load = |_: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
                    cx.background_spawn(async {
                        claudius_gpui_theme::code::load_languages();
                        // For the next start, which doesn't wait then (GP04).
                        #[cfg(unix)]
                        claudius_core::login_path::refresh();
                    })
                    .detach();
                };
                window
                    .update(cx, |_, window, _| window.on_next_frame(load))
                    .ok();
            }
            cx.activate(true);
        });
    // Linux's and Windows' `run` return once the app quits. Dropping the
    // runtime could wait for a stuck file call.
    let code = match smoke {
        Some(_) => SMOKE_EXIT.load(Ordering::SeqCst),
        None => 0,
    };
    std::process::exit(code)
}
