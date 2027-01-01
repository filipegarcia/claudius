//! The marketing gallery's shots (T07b1): `site/index.html`'s
//! `screenshots/<name>.png`, taken from the native shell the way
//! `tests/e2e/site-screenshots.spec.ts` takes them from the React app, over
//! the bundled fixtures instead of this repo's live data. Shared by
//! `examples/site_shots.rs` (the PNGs, through Metal) and
//! `tests/site_shots.rs` (the same scenes headless), each
//! `#[path]`-including this file.
//!
//! A scene is one row of [`scenes`]: the PNG's name, the URL the spec opens,
//! the `localStorage` it seeds, the data it stubs and what it clicks before
//! its snap. The shell under every scene is `main.rs`'s over the bundled
//! fixture ([`fixtures`], [`install`]), with no scrollbar shown
//! ([`still_scrollbars`]) and every clock pinned (T07b2e1): the pages' at
//! [`DEMO_NOW`] ([`open`]), the chats' on their logs (from [`STATUS_NOW`],
//! which is [`DEMO_NOW`]), all read in [`SHOT_TZ`], which the example sets
//! before anything reads the zone; so a run draws the same PNGs on any
//! machine and any day. The Customize shots (T07b3) are rows too; a row the
//! native app has no page for yet sets [`Scene::missing`].
//!
//! The chat shots (T07b2) are the spec's chat states, which
//! `chat-screenshots.spec.ts` snaps from hand-built dev previews and the
//! live specs (`site-screenshots.spec.ts` with `SCREENSHOTS_INCLUDE_CHAT=1`,
//! `focus-mode.spec.ts`, `goal-showcase.spec.ts`) drive the agent or a
//! mocked stream into. Here each is the real chat surface over a [`Chat`]:
//! the workspace's open tabs and the shown session's event log, replayed
//! through the client as the fixture's transcripts are (no CLI, no API
//! key), with the prompt it waits on and the peer lookup the spec stubs.
//! The spec's hover is [`Scene::hover`]; goal-states.png, two snaps of the
//! session header stacked under captions, is [`Scene::frames`].
//!
//! Their Activity rail (T07b2a2) is the real one over that chat, not the
//! dev previews' `PreviewChrome` mock: the spec's fresh HOME has no
//! notifications, so the chats start from an empty inbox (no unread count
//! on the Notifications row or the workspace tiles); the session card
//! names the model the session reports ([`SHOT_MODEL`]), where the mock
//! drew an em dash; and its to-dos, turns and time come from the chat's
//! own events (the mock's three to-dos beside peer-message's conversation
//! and its "0 turns · -1s" are not copied).

// Each includer reads a different part (the test never draws a PNG, the
// example never resolves a route on its own).
#![allow(dead_code)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use claudius_agents_page::types::AgentScope;
use claudius_app::data::{OpenTabs, ShellData};
use claudius_app::fixture::FixtureShellData;
use claudius_app::sessions::data::SessionsData;
use claudius_app::sessions::fixture::FixtureSessionsData;
use claudius_app::shell::Shell;
use claudius_app::status::FixtureShellStatus;
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{EventLine, FixtureTranscripts};
use claudius_chat::script::Script;
use claudius_chat::source::{Changed, Revision, TranscriptChange};
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_community::CommunityData;
use claudius_community::fixture::{FixtureCommunityData, msg, room};
use claudius_composer::ComposerTarget;
use claudius_composer::fixture::FixtureComposer;
use claudius_cost::fixture::{Answer, FixtureCostData};
use claudius_cost::types::CostReport;
use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::fixture::{FixtureGitData, VIEWER};
use claudius_notifications::fixture::{DEMO_NOW, FixtureNotificationsData};
use claudius_prompts::{FixturePromptSource, FixturePrompts};
use claudius_status::StatusTarget;
use claudius_workspace_page::fixture::FixtureWorkspacePageData;
use claudius_workspaces_ui::fixture::FixtureWorkspacesData;
use futures::channel::{mpsc, oneshot};
use gpui_kit::base::{ScrollbarMode, ScrollbarMotion, Theme as BaseTheme};
use gpui_kit::{App, Bounds, Context, Pixels, Window};
use serde_json::{Value, json};

/// The bundled fixture's active workspace, `claudius` (the spec's
/// `activateClaudiusWorkspace`).
pub const W1: &str = "wks_3f2a9c81d0e4";

/// That workspace's root, where the Settings data reads.
pub const W1_ROOT: &str = "/Users/demo/src/claudius";

/// The spec's viewport and scale: the `screenshots` project's
/// `devices["Desktop Chrome"]` (playwright.config.ts), 1280 x 720 CSS px at
/// `deviceScaleFactor: 1`, so 1280 x 720 pixels.
pub const VIEWPORT: (u32, u32) = (1280, 720);

/// What the example takes on its command line.
pub const USAGE: &str = "usage: site_shots <out-dir> [scene]";

/// A step on the shell: a stub over its data, or a click once the page is
/// up.
pub type Step = fn(&mut Shell, &mut Context<Shell>);

/// One shot of the gallery.
pub struct Scene {
    /// The PNG's name in `site/index.html` (`screenshots/<name>.png`).
    pub name: &'static str,
    /// The URL the spec opens (`page.goto`). A bare page path like `/git`
    /// goes under the active workspace, as in the app (R2).
    pub route: &'static str,
    /// The `localStorage` the spec seeds (`addInitScript`).
    pub store: &'static [(&'static str, &'static str)],
    /// The responses the spec stubs (`page.route`), over the fixture's.
    pub data: Step,
    /// What the spec does on the page before its snap (`click`).
    pub act: Step,
    /// The `debug_selector` the shot must draw: the page's root, or what
    /// [`Scene::act`] opens.
    pub shows: &'static str,
    /// The native app has no such page yet: why, and the TODO item that
    /// adds it. The example skips the shot and says so.
    pub missing: Option<&'static str>,
    /// A chat shot's chat: the tabs, the shown session's event log and
    /// what it waits on (see the module docs). `None`: the bundled
    /// fixture's tabs and transcripts.
    pub chat: Option<fn() -> Chat>,
    /// Where the spec rests the pointer for its snap (`hover`): the probe
    /// id (`claudius_a11y::probe`) of the element under it.
    pub hover: Option<&'static str>,
    /// A stacked shot: each frame a snap of [`Scene::crop`] under its
    /// caption, one under the other (goal-showcase.spec.ts's composite).
    /// Empty: one snap of the window.
    pub frames: &'static [Frame],
    /// What a stacked shot's frames snap ([`Crop`]).
    pub crop: Option<Crop>,
    /// Whether the chat's status line is drawn: `false` where the spec's
    /// shot has none, so the framing matches it (customize-drawer-closed,
    /// whose overlay covered it, T07b3e). `install` leaves it out
    /// (`Shell::set_chat_chrome_hidden`).
    pub status_line: bool,
    /// Whether the chat's session header is drawn: `false` where the
    /// spec's shot has none (customize-drawer-closed, T07b3e;
    /// ask-user-question, whose dev preview draws none, and whose whole
    /// card shows at 720 px only without it, T07b2b1).
    pub session_header: bool,
}

/// One state of a stacked shot: its caption band, and how many of the
/// chat's held-back events ([`Chat::held`]) land before its snap (what
/// the spec does between snaps: the goal API, a dev broadcast).
pub struct Frame {
    /// The band's number, in the accent.
    pub badge: &'static str,
    pub caption: &'static str,
    pub events: usize,
    /// The `debug_selector` the frame must draw.
    pub shows: &'static str,
}

/// The part of the window a stacked shot's frame snaps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crop {
    /// The chat's session header (`header.screenshot()`, the
    /// `session-header` testid): the band between the status line and
    /// the transcript, across the chat column.
    SessionHeader,
}

fn nothing(_: &mut Shell, _: &mut Context<Shell>) {}

/// A page the spec only opens.
fn page(name: &'static str, route: &'static str, shows: &'static str) -> Scene {
    Scene {
        name,
        route,
        store: &[],
        data: nothing,
        act: nothing,
        shows,
        missing: None,
        chat: None,
        hover: None,
        frames: &[],
        crop: None,
        status_line: true,
        session_header: true,
    }
}

/// A chat shot: the chat route (the shown tab is [`Chat::active`]) over
/// `chat`, its spinner tip pinned ([`steady_tips`]).
fn chat_shot(name: &'static str, chat: fn() -> Chat, shows: &'static str) -> Scene {
    Scene {
        chat: Some(chat),
        act: steady_tips,
        ..page(name, "/", shows)
    }
}

/// A running turn's working row rolls its spinner tip (`Math.random`,
/// cosmetic); the shot's rolls are a fixed 0, so it shows the rotation's
/// first tip on every run. The chat's own clock (its stamps' "today", its
/// running calls' timers and the splash's greeting, which rotates with the
/// hour: `greeting.ts`) and the status line's timers run on
/// [`STATUS_NOW`], not the wall clock (T07b2e1), and the Activity rail's
/// (T07b2a) on [`SHOT_NOW`].
fn steady_tips(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(view) = shell.chat_tab().and_then(|tab| shell.chat_view(&tab)) {
        view.update(cx, |v, cx| {
            v.set_tip_rng(Box::new(|| 0.));
            v.set_now(STATUS_NOW, cx);
        });
    }
    if let Some(status) = shell.status_view() {
        status.update(cx, |v, cx| v.set_now_local(STATUS_NOW, cx));
    }
    if let Some(rail) = shell.rail_view() {
        rail.update(cx, |r, cx| r.set_now(SHOT_NOW, cx));
    }
}

/// The chat shots' clock: the demo's "now" ([`DEMO_NOW`], the sessions
/// page's and the cost page's), 18 s after the logs start ([`T0`]), so a
/// turn running since the prompt (the ask's, the workflow's, started 4 s
/// in) has run 14 s, as the dev previews' status line reads ("Working — 2
/// turns · 14s").
pub const STATUS_NOW: f64 = DEMO_NOW;

/// The Activity rail's clock (T07b2a): 3m 41s after the workflow's task
/// started (its log's seventh event, a second apart), as its progress
/// reads.
pub const SHOT_NOW: f64 = T0 + 7_000. + 221_000.;

/// The time zone every shot reads its clocks in (T07b2e1): the example
/// sets `TZ` to it before anything reads the zone, so a run anywhere draws
/// the same PNGs (React's Playwright config pins none, so its shots took
/// the machine's).
pub const SHOT_TZ: &str = "UTC";

/// Every shot, in the spec's order ("site screenshots — static routes",
/// then "— community").
pub fn scenes() -> Vec<Scene> {
    vec![
        page("sessions", "/sessions", "sessions-list"),
        // "Open the first agent so the right pane shows its frontmatter
        // and body": `code-reviewer`.
        Scene {
            act: open_code_reviewer,
            ..page("agents", "/agents", "agent-editor")
        },
        page("skills", "/skills", "skills-screen"),
        page("mcp", "/mcp", "mcp-screen"),
        page("plugins", "/plugins", "plugins-screen"),
        // `/api/cost` answers the spec's `buildCostFixture()`.
        Scene {
            data: stub_cost,
            ..page("cost", "/cost", "cost-screen")
        },
        // Split mode pinned, and a changed file open so the right pane
        // shows a real diff. The spec prefers `site/index.html` (this
        // repo's churn); the demo repo's change with both sides is the
        // diff viewer.
        Scene {
            store: &[(claudius_git::view::SPLIT_MODE_KEY, "1")],
            act: open_changed_file,
            ..page("git", "/git", "git-file-editor")
        },
        // README.md open in the right pane.
        Scene {
            act: open_readme,
            ..page("files", "/files", "files-file-bar")
        },
        page("workspace", "/workspace", "workspace-page"),
        // The chat server's rooms and replay stubbed, a nick set, the bell
        // on and consent given; the spec waits for the first message.
        Scene {
            store: &[
                ("claudius.community.nick", "ada-lovelace"),
                ("claudius.community.notifications.enabled", "1"),
                ("claudius.community.consent", "yes"),
            ],
            data: stub_community,
            ..page("community", "/community", "community-message-m1")
        },
        // ---- the Customize shots (T07b3): the spec's "customize feature"
        // block (its last; here before the chat shots), then the
        // customizations gallery in site/index.html's order
        // (customization-showcase.spec.ts's previews and the
        // per-customization specs). Only the closed drawer is drawn: see
        // the section's docs.
        // The management page, its guided tour dismissed.
        Scene {
            store: &[CUSTOMIZE_HELP_SEEN],
            missing: Some(NO_CUSTOMIZE_PAGE),
            ..page("customize-list", "/customize", "customize-screen")
        },
        // The rail's wand tile, closed, beside a feature request in
        // progress (the spec's overlay over the stale tab's transcript,
        // which covered the status line and the session header: T07b3e).
        Scene {
            act: pin_pipeline_clock,
            status_line: false,
            session_header: false,
            ..chat_shot(
                "customize-drawer-closed",
                chat_pipeline_request,
                "customizations-drawer-button",
            )
        },
        // The tile clicked: the drawer's popover.
        Scene {
            missing: Some(NO_DRAWER),
            ..page("customize-drawer-open", "/", "customizations-drawer")
        },
        // `graph.screenshot()`: the DAG alone, at the spec's 1600 x 1000.
        Scene {
            missing: Some(NO_CUSTOMIZATION_PAGE),
            ..page(
                "customization-pipeline-graph",
                "/pipeline",
                "pipeline-graph",
            )
        },
        // 1600 x 1000.
        Scene {
            missing: Some(NO_CUSTOMIZATION_PAGE),
            ..page("customization-database", "/database", "database-tabs")
        },
        // 1600 x 1000.
        Scene {
            missing: Some(NO_CUSTOMIZATION_PAGE),
            ..page("customization-notebooks", "/notebooks", "notebooks-page")
        },
        // Its preview's `/`, on a new session tab.
        Scene {
            missing: Some(NO_PREVIEW),
            ..page("customization-clippy", "/", "clippy")
        },
        // Its preview's Cost page over the showcase's cost fixture.
        Scene {
            missing: Some(NO_PREVIEW),
            ..page("customization-doom-hud", "/cost", "doom-hud")
        },
        // The management page in the Synthwave theme (ported:
        // `ThemeName::Synthwave`).
        Scene {
            store: &[("claudius.theme", "synthwave"), CUSTOMIZE_HELP_SEEN],
            missing: Some(NO_CUSTOMIZE_PAGE),
            ..page("customization-synthwave", "/customize", "customize-screen")
        },
        // A turn with the customized Thinking block open.
        Scene {
            missing: Some(NO_MINECRAFT),
            ..page(
                "customization-minecraft",
                "/dev/minecraft-preview",
                "minecraft-thinking-block",
            )
        },
        // `/api/docker/containers` stubbed with the spec's containers.
        Scene {
            missing: Some(NO_CUSTOMIZATION_PAGE),
            ..page("customization-docker", "/docker", "docker-containers-table")
        },
        // Its preview's `/`, the code typed, the banner up.
        Scene {
            missing: Some(NO_PREVIEW),
            ..page("customization-konami", "/", "konami")
        },
        Scene {
            missing: Some(NO_CUSTOMIZATION_PAGE),
            ..page("customization-tracker", "/tracker", "tracker-page")
        },
        // ---- the chat shots (T07b2), chat-screenshots.spec.ts's order,
        // then focus-mode.spec.ts's and goal-showcase.spec.ts's.
        // "chat — empty surface": a fresh session, nothing sent: the
        // splash's mark, greeting (at the chats' clock) and chips.
        chat_shot("chat", chat_empty, "splash-examples"),
        // "chat — todos banner": the follow-up turn done, the banner at
        // 1/3 over it.
        chat_shot("todos", chat_todos, "todos-banner-list"),
        // "chat — AskUserQuestion": the inline form under the model's
        // message, the transcript at its end as the live app's, the whole
        // card showing under the status line, with no session header, as
        // the preview has none (T07b2b1). (Without the status line too, the
        // model's line would top the transcript and pin the prompt over the
        // card.)
        Scene {
            session_header: false,
            ..chat_shot("ask-user-question", chat_ask, "ask-user-question")
        },
        // The sibling's reply collapsed, hovered: its explainer tooltip
        // with the resolved sender.
        Scene {
            hover: Some(PEER_TOGGLE),
            ..chat_shot("peer-message", chat_peer, "user-message-peer-tooltip")
        },
        // A dynamic workflow running inline, its card open.
        chat_shot("workflow", chat_workflow, "workflow-block"),
        // The focus toggle clicked twice (off → focus → zen).
        Scene {
            act: cycle_focus_twice,
            ..chat_shot("focus-mode", chat_focus, "focus-toggle-zen")
        },
        // The session header with a goal set, then achieved, stacked.
        Scene {
            frames: &GOAL_FRAMES,
            crop: Some(Crop::SessionHeader),
            ..chat_shot("goal-states", chat_goal, "goal-banner")
        },
    ]
}

// ---- the shell, as main.rs builds it over the bundled fixture -------------

/// What the shell is made over, then what [`install`] gives it once its
/// window is open (`main.rs` with `CLAUDIUS_APP_FIXTURE=builtin`: the
/// bundled shell, sessions and transcripts, the notifications center's demo
/// inbox with the sessions' unread rows; the sessions on the demo inbox's
/// clock). A chat shot's inbox is empty, as the spec's fresh HOME's
/// (T07b2a2).
pub struct Fixtures {
    pub data: Arc<dyn ShellData>,
    pub transcripts: Arc<dyn TranscriptSource>,
    pub sessions: Arc<dyn SessionsData>,
    /// The scene's `localStorage`.
    pub store: LocalStore,
    pub pages: Pages,
    /// The chat's events still held back, for the frames.
    pub held: Held,
}

/// The page data [`install`] hands the shell.
pub struct Pages {
    status: Arc<dyn StatusTarget>,
    composer: Arc<dyn ComposerTarget>,
    prompts: Arc<FixturePromptSource>,
    notifications: FixtureNotificationsData,
    workspaces: FixtureWorkspacesData,
}

/// The shell's sources for `scene`.
pub fn fixtures(scene: &Scene) -> Fixtures {
    let chat = scene.chat.map(|f| f());
    // A chat shot's strip is the spec's: its tabs in the workspace.
    let fixture = match &chat {
        Some(chat) => {
            let mut data = FixtureShellData::builtin().snapshot();
            data.open_tabs.insert(W1.to_owned(), chat.open_tabs());
            FixtureShellData::new(data)
        }
        None => FixtureShellData::builtin(),
    };
    let sessions = FixtureSessionsData::builtin().rebased(DEMO_NOW);
    // A chat shot's rail starts from the spec's empty inbox (T07b2a2): no
    // unread count on the Notifications row or the workspace tiles. The
    // page shots keep the demo inbox's tile badges.
    let notifications = match &chat {
        Some(_) => FixtureNotificationsData::new(Vec::new()),
        None => sessions.demo_notifications(),
    };
    let transcripts = FixtureTranscripts::builtin();
    // main.rs's prompt cards over the fixture: none until a chat waits.
    let prompts = FixturePromptSource::new();
    let mut held = Held::default();
    let mut peer_source = None;
    if let Some(chat) = chat {
        transcripts.insert_streaming(chat.active, &chat.log, chat.held.clone());
        held = Held {
            transcripts: Some(transcripts.clone()),
            session: chat.active,
            left: chat.held.len(),
        };
        if let Some((ask, label)) = chat.prompt {
            let target = FixturePrompts::with(chat.active, false, Some(label));
            target.event(ask);
            prompts.insert(chat.active, target);
        }
        peer_source = chat.peer_source;
    }
    let mut store = LocalStore::in_memory();
    for (key, value) in scene.store {
        store.set(key, value);
    }
    Fixtures {
        pages: Pages {
            // Following the shown session's log, as main.rs's does.
            status: FixtureShellStatus::following(fixture.clone(), transcripts.clone()),
            composer: FixtureComposer::builtin(transcripts.clone(), None),
            prompts,
            notifications,
            workspaces: fixture.workspaces_data(),
        },
        data: Arc::new(fixture),
        transcripts: Arc::new(SiteTranscripts {
            inner: transcripts,
            peer_source,
        }),
        sessions: Arc::new(sessions),
        store,
        held,
    }
}

/// Every page's data, as `main.rs` sets it over the fixture, then the
/// scene's stubs over it.
pub fn install(shell: &mut Shell, scene: &Scene, pages: Pages, cx: &mut Context<Shell>) {
    shell.set_status_target(pages.status, cx);
    shell.set_composer_target(pages.composer, cx);
    shell.set_prompt_source(pages.prompts, cx);
    shell.set_files_data(
        Arc::new(claudius_files::fixture::FixtureFilesData::builtin()),
        cx,
    );
    shell.set_git_data(Arc::new(FixtureGitData::demo()), cx);
    shell.set_mcp_data(Arc::new(claudius_mcp::fixture::FixtureMcpData::demo()), cx);
    shell.set_skills_data(
        Arc::new(claudius_skills::fixture::FixtureSkillsData::demo()),
        cx,
    );
    shell.set_cost_data(Arc::new(FixtureCostData::demo()), cx);
    shell.set_plugins_data(
        Arc::new(claudius_plugins::fixture::FixturePluginsData::demo()),
        cx,
    );
    let community: Arc<dyn CommunityData> = Arc::new(FixtureCommunityData::demo());
    shell.set_community_notifications_data(community.clone(), cx);
    shell.set_community_data(community, cx);
    shell.set_file_permissions(claudius_file_permissions::FixturePriming::demo(), cx);
    shell.set_notifications_data(Arc::new(pages.notifications), cx);
    shell.set_assets_data(
        Arc::new(claudius_assets::fixture::FixtureAssetsData::demo()),
        cx,
    );
    shell.set_release_notes_data(
        Arc::new(claudius_release_notes::fixture::FixtureReleaseNotesData::demo()),
        cx,
    );
    shell.set_workspace_page_data(
        Arc::new(FixtureWorkspacePageData::new(pages.workspaces.clone())),
        cx,
    );
    shell.set_doctor_data(
        Arc::new(claudius_doctor::fixture::FixtureDoctorData::demo()),
        cx,
    );
    shell.set_schedule_data(
        Arc::new(claudius_schedule::fixture::FixtureScheduleData::demo()),
        cx,
    );
    shell.set_workspaces_data(Arc::new(pages.workspaces), cx);
    shell.set_permissions_data(
        Arc::new(claudius_permissions::fixture::FixturePermissionsData::demo()),
        cx,
    );
    shell.set_keybindings_data(
        Arc::new(claudius_keybindings::fixture::FixtureKeybindingsData::demo()),
        cx,
    );
    shell.set_usage_data(
        Arc::new(claudius_usage::fixture::FixtureUsageData::demo()),
        cx,
    );
    shell.set_hooks_data(
        Arc::new(claudius_hooks::fixture::FixtureHooksData::demo()),
        cx,
    );
    shell.set_memory_data(
        Arc::new(claudius_memory::fixture::FixtureMemoryData::demo()),
        cx,
    );
    shell.set_agents_data(
        Arc::new(claudius_agents_page::fixture::FixtureAgentsData::demo()),
        cx,
    );
    shell.set_settings_data(
        Arc::new(claudius_settings::fixture::FixtureSettingsData::demo()),
        W1_ROOT.into(),
        cx,
    );
    if let Some(sessions) = shell.sessions_screen().cloned() {
        sessions.update(cx, |s, cx| s.set_clock(DEMO_NOW, cx));
    }
    // The Activity rail and the session header's goal row over the chat
    // shots' replayed chats, as over a live chat (T07b2a).
    shell.set_fixture_rail(cx);
    shell.set_chat_chrome_hidden(!scene.status_line, !scene.session_header, cx);
    still_scrollbars(cx);
    (scene.data)(shell, cx);
}

/// No shot shows a scrollbar, as none of the spec's does (headless
/// Chromium draws none), and none waits on the wall clock for one to go
/// (T07b2e). gpui-component shows a scrollbar for 2 s after its list
/// scrolls (a transcript's first draw at its tail counts), then fades it
/// out over 0.5 s, timed by `Instant::now()`. The shots run on the
/// simulated clock and draw nothing while they wait, so the fade only
/// starts on the frame drawn after the hold, which still shows the thumb
/// almost whole: a shot caught it whole, fading or gone with the
/// machine's load (after T07b2b's 3 s wait, whole). Its mode follows the
/// platform's "Show scroll bars" (gpui-component's
/// `system_scrollbar_mode`; gpui's headless platform says "always",
/// `Hover` on macOS). Here every scrollbar the theme drives is pinned to
/// `Scrolling` with no hold and no fade, so only a drag would show one
/// (the shots drag none; a scroll or a hover shows nothing); one that
/// sets its own mode (a thin scroller's `Always`) still shows. The pin is
/// on Base's copy of the theme, which gpui-component rebuilds on every
/// theme change (the shell applies its theme before this, a scene may
/// again), so it is put back after each.
pub fn still_scrollbars(cx: &mut App) {
    fn pin(cx: &mut App) {
        // Base's default motion, which has no fades, without its hold.
        let motion = ScrollbarMotion::default().with_idle(std::time::Duration::ZERO);
        // Read without `global_mut`, which would notify this observer again.
        let scrollbar = BaseTheme::global(cx).scrollbar;
        if scrollbar.mode() == ScrollbarMode::Scrolling && scrollbar.motion() == motion {
            return;
        }
        BaseTheme::global_mut(cx).scrollbar = scrollbar
            .with_mode(ScrollbarMode::Scrolling)
            .with_motion(motion);
        cx.refresh_windows();
    }
    pin(cx);
    cx.observe_global::<BaseTheme>(pin).detach();
}

/// Opens `scene`'s URL as a link would, the pages' clocks first pinned at
/// [`DEMO_NOW`] (T07b2e1; the sessions page's is, from [`install`]): the
/// Cost page's relative times and the chart's last day (which it fixes on
/// its first frame with data), the Community page's message times. Their
/// screens are made on the shell's first frame, which [`install`]'s caller
/// draws before this.
pub fn open(shell: &mut Shell, scene: &Scene, cx: &mut Context<Shell>) {
    if let Some(cost) = shell.cost_screen() {
        cost.update(cx, |s, _| s.set_clock(demo_now));
    }
    if let Some(community) = shell.community_screen() {
        community.update(cx, |s, _| s.set_clock(demo_now, None));
    }
    shell.open_url(scene.route, cx);
}

/// [`DEMO_NOW`] as the pages' `Date.now()`.
pub fn demo_now() -> f64 {
    DEMO_NOW
}

// ---- the spec's clicks -----------------------------------------------------

fn open_code_reviewer(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(screen) = shell.agents_screen() {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.select(AgentScope::Project, "code-reviewer");
                    Vec::new()
                },
                cx,
            )
        });
    }
}

fn open_changed_file(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(screen) = shell.git_screen().cloned() {
        screen.update(cx, |s, cx| {
            s.act(
                |p| p.select_change(Some(DiffSelection::new(VIEWER, DiffMode::Worktree))),
                cx,
            )
        });
    }
}

fn open_readme(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(screen) = shell.files_screen() {
        screen.update(cx, |s, cx| {
            s.act(cx, |p| match p.trees.first().map(|t| t.id) {
                Some(tree) => p.click_row(tree, "README.md"),
                None => Vec::new(),
            })
        });
    }
}

// ---- the spec's stubs ------------------------------------------------------

/// `/api/cost` answers [`site_cost_report`] ending on [`DEMO_NOW`]'s day
/// (the spec's ends today; the page's clock is pinned there too, [`open`]);
/// the rest of the Cost page's requests answer as for a fresh project (the
/// spec's temp HOME).
fn stub_cost(shell: &mut Shell, cx: &mut Context<Shell>) {
    let cost = FixtureCostData::empty();
    cost.set_cost(Answer::Ready(Ok(site_cost_report(DEMO_NOW))));
    shell.set_cost_data(Arc::new(cost), cx);
}

/// The spec's chat server: three rooms, and its six messages in `#general`,
/// minutes before now ([`DEMO_NOW`], the page's pinned clock).
fn stub_community(shell: &mut Shell, cx: &mut Context<Shell>) {
    let now = DEMO_NOW;
    let min = 60_000.;
    let data = FixtureCommunityData::empty("https://chat.example.test");
    data.set_rooms(Ok(vec![
        room("general", "General", Some("Welcome \u{2014} say hi")),
        room("ideas", "Ideas", Some("Half-baked thoughts welcome")),
        room("showcase", "Showcase", Some("Show what you built")),
    ]));
    let mut welcome = msg(
        "m1",
        "general",
        "claudius",
        "Welcome to the Claudius community! Say hi, share what you're building, ask anything.",
        now - 42. * min,
    );
    welcome.is_admin = true;
    data.set_messages(vec![
        welcome,
        msg(
            "m2",
            "general",
            "tehlulz",
            "Just shipped a Linear MCP server hooked up via /mcp \u{2014} Claude is creating tickets straight from the chat. Anyone else doing this?",
            now - 28. * min,
        ),
        msg(
            "m3",
            "general",
            "marina-petrova",
            "Yes! I have a tiny `/triage-bug` skill that drops a ticket with reproduction steps + suspected root cause. Game changer for the on-call rotation.",
            now - 24. * min,
        ),
        msg(
            "m4",
            "general",
            "ada-lovelace",
            "Same \u{2014} paired it with a scheduled agent that runs every morning to summarize overnight Sentry alerts. Saves us the daily standup.",
            now - 11. * min,
        ),
        msg(
            "m5",
            "general",
            "kenji",
            "Anyone got a good prompt for code review? Mine drifts into nitpicks too easily.",
            now - 6. * min,
        ),
        msg(
            "m6",
            "general",
            "marina-petrova",
            "I have a /review-pr skill \u{2014} focuses on correctness, perf, and API contracts; explicitly de-prioritises style. Happy to share.",
            now - 2. * min,
        ),
    ]);
    let data: Arc<dyn CommunityData> = Arc::new(data);
    shell.set_community_notifications_data(data.clone(), cx);
    shell.set_community_data(data, cx);
}

// ---- the chat shots --------------------------------------------------------

/// A chat shot's chat: what the spec's page shows in the chat route.
pub struct Chat {
    /// The workspace's strip (`/api/sessions/open-tabs`): each tab's
    /// session id and saved title. A tab with neither a title nor a live
    /// row is labelled by its id's first 8 characters, as the dev
    /// previews' tabs are.
    pub tabs: Vec<(&'static str, Option<&'static str>)>,
    /// The shown tab.
    pub active: &'static str,
    /// What the shown session's `/stream` replays.
    pub log: Vec<EventLine>,
    /// Its later events, held back for the [`Frame`]s.
    pub held: Vec<EventLine>,
    /// The prompt it waits on (an `ask_user_question` event) and the ask
    /// header's session label (`tabLabelFor`).
    pub prompt: Option<(Value, &'static str)>,
    /// `GET /api/sessions/peer-source`'s answer (the spec's `page.route`).
    pub peer_source: Option<Value>,
}

impl Chat {
    fn new(tabs: Vec<(&'static str, Option<&'static str>)>, active: &'static str) -> Self {
        Chat {
            tabs,
            active,
            log: Vec::new(),
            held: Vec::new(),
            prompt: None,
            peer_source: None,
        }
    }

    /// The strip as the open-tabs route answers it.
    pub fn open_tabs(&self) -> OpenTabs {
        let titles = self
            .tabs
            .iter()
            .filter_map(|(id, title)| Some(((*id).to_owned(), json!((*title)?))))
            .collect();
        OpenTabs {
            tabs: self.tabs.iter().map(|(id, _)| (*id).to_owned()).collect(),
            active_id: Some(self.active.to_owned()),
            titles,
            ..OpenTabs::default()
        }
    }
}

/// The chat's held-back events ([`Chat::held`]), landed frame by frame.
#[derive(Default)]
pub struct Held {
    transcripts: Option<Arc<FixtureTranscripts>>,
    session: &'static str,
    left: usize,
}

impl Held {
    /// Lands the next `n` held-back events on the shown session (the
    /// transcripts notify the shell); `false` when fewer are left.
    pub fn play(&mut self, n: usize) -> bool {
        let Some(t) = &self.transcripts else {
            return n == 0;
        };
        for _ in 0..n {
            if !t.advance(self.session) {
                return false;
            }
            self.left -= 1;
        }
        true
    }

    /// Events not landed yet.
    pub fn left(&self) -> usize {
        self.left
    }
}

/// The fixture's transcripts, with the peer lookup the spec stubs
/// answered; every other request fails as the fixture's do.
struct SiteTranscripts {
    inner: Arc<FixtureTranscripts>,
    peer_source: Option<Value>,
}

impl TranscriptSource for SiteTranscripts {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.inner.read(session_id, f)
    }

    fn read_since(
        &self,
        session_id: &str,
        since: Option<Revision>,
        f: &mut dyn FnMut(&ChatState, Revision, &Changed),
    ) -> bool {
        self.inner.read_since(session_id, since, f)
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }

    fn fetch(&self, req: FetchRequest) -> Option<oneshot::Receiver<FetchOutcome>> {
        match &self.peer_source {
            Some(body) if req.method == "GET" && req.url.starts_with(PEER_SOURCE_URL) => {
                let (tx, rx) = oneshot::channel();
                let _ = tx.send(FetchOutcome::Response {
                    status: 200,
                    body: body.to_string(),
                });
                Some(rx)
            }
            _ => self.inner.fetch(req),
        }
    }

    fn load_older(&self, session_id: &str) -> Option<oneshot::Receiver<()>> {
        self.inner.load_older(session_id)
    }
}

/// The peer lookup's route (`page.route("**/api/sessions/peer-source*")`).
pub const PEER_SOURCE_URL: &str = "/api/sessions/peer-source?";

/// The clock the chats' logs start on: 18 s before [`STATUS_NOW`].
pub const T0: f64 = STATUS_NOW - 18_000.;

/// The model the chats' sessions run on: the fixture status line's default
/// (`FixtureShellStatus`), which each log reports as a live stream does on
/// attach (`model_changed` with `source: "sdk"`, session.ts's subscribe),
/// so the Activity rail's session card names it as the status line does
/// (T07b2a2), with no row in the transcript (an `init` would draw "Session
/// ready").
pub const SHOT_MODEL: &str = "claude-opus-4-5";

/// A fresh session's `/stream`: bound, on [`SHOT_MODEL`] (re-reported with
/// `ready`, at its time, so the later events keep theirs), nothing older to
/// replay.
fn fresh(session: &str) -> Script {
    let mut s = Script::new(session, T0);
    s.ready()
        .wait(-1000.)
        .event(json!({"type": "model_changed", "model": SHOT_MODEL, "source": "sdk"}))
        .replay_done();
    s
}

/// chat.png's session (`/dev/chat-empty`'s tab).
pub const CHAT_SESSION: &str = "a6ef5b44-2c7d-4e19-9b3a-5f8c0d1e6a27";

/// "chat — empty surface": a fresh session, nothing sent yet.
fn chat_empty() -> Chat {
    Chat {
        log: fresh(CHAT_SESSION).lines(),
        ..Chat::new(vec![(CHAT_SESSION, None)], CHAT_SESSION)
    }
}

/// The session of todos.png, ask-user-question.png and workflow.png (the
/// dev previews' `98a3c4f1` tab).
pub const SESSION_98: &str = "98a3c4f1-6d2b-4a7e-8c15-3f9e0b7d2a64";

/// The todos as the follow-up turn leaves them (`/dev/chat-todos`'s
/// `TODOS`): one done, one in flight, one to go.
pub const TODOS: [(&str, &str); 3] = [
    ("Ship the marketing site", "completed"),
    ("Capturing marketing screenshots", "in_progress"),
    ("Push to GitHub Pages", "pending"),
];

fn todo_write(statuses: [&str; 3]) -> Value {
    let todos: Vec<Value> = TODOS
        .iter()
        .zip(statuses)
        .map(|((content, _), status)| {
            json!({"content": content, "status": status, "activeForm": content})
        })
        .collect();
    json!({ "todos": todos })
}

const TODOS_OK: &str = "Todos have been modified successfully. Ensure that you continue to use the todo list to track your progress. Please proceed with the current tasks if applicable";

/// "chat — todos banner": the spec's bootstrap turn (TodoWrite with the
/// three todos, the first in progress), then its follow-up, which marks
/// the first done and summarizes what's left in the preview's words.
fn chat_todos() -> Chat {
    let mut s = fresh(SESSION_98);
    s.user(
        "Plan the rollout of the Claudius marketing site. Track these as todos:\n  \
         - Ship the marketing site (start this one \u{2014} in progress)\n  \
         - Capture marketing screenshots\n  - Push to GitHub Pages\n\
         Use TodoWrite once with all three, then stop. No other tools, no extra text.",
    )
    .tool(
        "msg_T1",
        "toolu_T1",
        "TodoWrite",
        todo_write(["in_progress", "pending", "pending"]),
    )
    .tool_result("toolu_T1", TODOS_OK, false)
    .result()
    .user(
        "Great. Mark \u{201c}Ship the marketing site\u{201d} as done \u{2014} we just deployed it. \
         Briefly summarize what\u{2019}s left in 1-2 sentences.",
    )
    .tool(
        "msg_T2",
        "toolu_T2",
        "TodoWrite",
        todo_write(TODOS.map(|(_, status)| status)),
    )
    .tool_result("toolu_T2", TODOS_OK, false)
    .text(
        "msg_T2",
        "Done \u{2014} flipped the first todo to `completed` via `TodoWrite`. The progress bar \
         in the banner now reads **1/3**.\n\nTwo left: **capturing marketing screenshots** (in \
         flight \u{2014} running Playwright against the dev server), then **push to GitHub \
         Pages**. The page push is gated on the screenshot run finishing, so once Playwright \
         exits we\u{2019}ll have everything green.",
    )
    .result();
    Chat {
        log: s.lines(),
        ..Chat::new(vec![(SESSION_98, None)], SESSION_98)
    }
}

/// `/dev/chat-ask`'s other tab, still on the live spec's prompt.
pub const ASK_OTHER_SESSION: &str = "01c7e3b9-4a6d-4f28-9e51-7b2d8c0a3f16";

/// `/dev/chat-ask`'s `FIXTURE`: the two questions the live spec asks for.
pub fn ask_event() -> Value {
    json!({
        "type": "ask_user_question",
        "requestId": "preview-ask",
        "toolUseId": "toolu_preview_ask",
        "questions": [
            {
                "question": "Pick a styling approach for the Claudius marketing site.",
                "header": "Styling",
                "multiSelect": false,
                "options": [
                    {
                        "label": "Tailwind via CDN (Recommended)",
                        "description": "Drop a <script> in the head; tailwindcss-jit serves utility classes at runtime. Zero build step, lightning iteration, the bundle stays in the browser cache after first hit."
                    },
                    {
                        "label": "Vanilla CSS",
                        "description": "Hand-roll a small stylesheet (~120 lines). Zero dependencies, perfect a11y story, but every new component costs a CSS pass."
                    },
                    {
                        "label": "Astro",
                        "description": "Promotes the site to a real static-site generator. Overkill for one page today, but pays off the moment the site grows beyond `index.html`."
                    }
                ]
            },
            {
                "question": "Pick a default theme to ship the site with.",
                "header": "Theme",
                "multiSelect": false,
                "options": [
                    {
                        "label": "Dark",
                        "description": "Soft warm dark. The default in-app, lowest cognitive switching cost."
                    },
                    { "label": "Light", "description": "Cream-on-white. Reads well in linked Twitter cards." },
                    {
                        "label": "Midnight",
                        "description": "Deep blue-violet. Pairs nicely with the Synthwave customization preview."
                    }
                ]
            }
        ]
    })
}

/// The ask header's session chip (`sessionLabel` in the preview).
pub const ASK_LABEL: &str = "SDK rollout plan";

/// "chat — AskUserQuestion": the request, the model's line, and the
/// question it waits on, answered inline.
fn chat_ask() -> Chat {
    let mut s = fresh(SESSION_98);
    s.user(
        "Help me decide a couple of things for the Claudius site. Ask me both at once via \
         AskUserQuestion.",
    )
    .running(true)
    .text(
        "msg_Q1",
        "Two quick choices \u{2014} I\u{2019}ll wait for your answer before scaffolding anything.",
    )
    // The stream's ask, as a live chat's transcript holds it: the turn
    // waits on it, so no working row shows over it (T07b2b).
    .event(ask_event());
    Chat {
        log: s.lines(),
        prompt: Some((ask_event(), ASK_LABEL)),
        ..Chat::new(
            vec![
                (
                    ASK_OTHER_SESSION,
                    Some("Call AskUserQuestion now with two questions"),
                ),
                (SESSION_98, None),
            ],
            SESSION_98,
        )
    }
}

/// peer-message.png's session, and its sibling's (the one that replies).
pub const PEER_SESSION: &str = "3b8d0f6e-1a2c-4e57-9d4b-8c6a2e0f1b93";
pub const PEER_SIBLING: &str = "7c41e2a9-5d3b-4f08-b1c6-93e0a2d4f817";

/// The sibling's reply (`/dev/chat-peer-message`'s `PEER_BODY`).
pub const PEER_BODY: &str = "Fine by me \u{2014} I'm only in the refund flow, nowhere near webhooks.\n\
     I'm editing `ledger/` and `migrations/0042_refunds.sql`. One ask: keep `recordPayment()`'s \
     signature as-is \u{2014} refunds call it to post the reversal entry.";

/// The reply's message, and the probe id of its collapsed header's toggle
/// (`peer-<uuid>`), which the spec hovers.
pub const PEER_UUID: &str = "peer-1";
pub const PEER_TOGGLE: &str = "peer-peer-1";

/// `/dev/chat-peer-message`'s corpus: the request, the heads-up over
/// SendMessage, the sibling's reply (a `kind: "peer"` origin), the answer.
/// The session has the title its tab saved (the server sends it on
/// attach), which the session header shows.
fn chat_peer() -> Chat {
    let mut s = fresh(PEER_SESSION);
    s.event(json!({"type": "session_title", "title": "stripe idempotency"}));
    s.user(
        "Add idempotency keys to the Stripe webhook handler \u{2014} we double-booked two \
         payments during last night's retry storm.",
    )
    .text(
        "msg_P1",
        "Another session is open in this project, so I'll tell it which files I'm about to \
         edit before I start.",
    )
    .tool(
        "msg_P1",
        "toolu_send",
        "SendMessage",
        json!({
            "to": "uds:/tmp/cc-socks/48211.sock",
            "summary": "Heads-up: editing webhooks/stripe.ts",
            "message": "Heads-up: I'm adding idempotency keys to `webhooks/stripe.ts` and a `processed_events` table. Are you editing anywhere near there?"
        }),
    )
    .tool_result(
        "toolu_send",
        r#"{"success":true,"message":"Delivered to payments-7c"}"#,
        false,
    )
    .event(json!({"type": "sdk", "message": {
        "type": "user",
        "session_id": PEER_SESSION,
        "uuid": PEER_UUID,
        "parent_tool_use_id": null,
        "message": {"role": "user", "content": PEER_BODY},
        "origin": {
            "kind": "peer",
            "from": "uds:/tmp/cc-socks/48211.sock",
            "name": "payments-7c",
            "body": PEER_BODY,
            "msg_id": "5b0f3c1e-8a2d-4c7e-9f61-2d4b8e9a7c13",
            "verifiedPeerPid": 48211
        }
    }}))
    .text(
        "msg_P2",
        "No overlap: they're in `ledger/` and the refunds migration. I'll keep the change to \
         `webhooks/stripe.ts` plus a new `migrations/0043_processed_events.sql`, and leave \
         `recordPayment()` untouched.",
    )
    .result();
    Chat {
        log: s.lines(),
        // The spec's stub: a resolved, still-running sibling hosted here.
        peer_source: Some(json!({"source": {
            "sessionId": PEER_SIBLING,
            "cwd": "/Users/you/code/payments",
            "name": "payments-7c",
            "live": true,
            "hostedHere": true,
            "workspaceId": null
        }})),
        ..Chat::new(
            vec![
                (PEER_SESSION, Some("stripe idempotency")),
                (PEER_SIBLING, Some("refund flow")),
            ],
            PEER_SESSION,
        )
    }
}

/// `/dev/chat-workflow`'s `SCRIPT`.
pub const WORKFLOW_SCRIPT: &str = "export const meta = {
  name: 'review-branch',
  description: 'Review the branch across dimensions, then adversarially verify each finding',
  phases: [
    { title: 'Review', detail: 'one agent per dimension \u{2014} correctness, security, performance' },
    { title: 'Verify', detail: 'independent skeptics try to refute each finding' },
    { title: 'Report', detail: 'rank the survivors and post inline comments' },
  ],
}
const found = await parallel(DIMENSIONS.map((d) => () => agent(d.prompt, { schema: FINDINGS })))
return await pipeline(found.flat(), verifyFinding, postComment)";

/// The running workflow's rolling status (`RUNNING_TASK.summary`).
pub const WORKFLOW_SUMMARY: &str =
    "Verify: 3 skeptics refuting a suspected auth bypass in the session middleware";

/// `/dev/chat-workflow`: the review request, the model's plan, and the
/// Workflow it started, still running (`RUNNING_TASK`: its tokens, tool
/// uses and time so far).
fn chat_workflow() -> Chat {
    let mut s = fresh(SESSION_98);
    s.user(
        "Review the auth refactor on this branch before I merge \u{2014} correctness, security, \
         and performance. Don't trust the first pass; verify anything that looks risky.",
    )
    .running(true)
    .text(
        "msg_W1",
        "On it \u{2014} running a review workflow: one agent per dimension, then an adversarial \
         pass where independent skeptics try to refute each finding before I report back.",
    )
    .tool(
        "msg_W1",
        "tu-workflow",
        "Workflow",
        json!({ "script": WORKFLOW_SCRIPT }),
    )
    .task_event(
        "task_started",
        json!({"task_id": "ws9wwsm3s", "tool_use_id": "tu-workflow", "description": "review-branch", "task_type": "local_workflow", "workflow_name": "review-branch"}),
    )
    .task_event(
        "task_progress",
        json!({"task_id": "ws9wwsm3s", "usage": {"total_tokens": 612_400, "tool_uses": 214, "duration_ms": 221_000}, "summary": WORKFLOW_SUMMARY}),
    );
    Chat {
        log: s.lines(),
        ..Chat::new(vec![(SESSION_98, None)], SESSION_98)
    }
}

/// focus-mode.spec.ts's `FAKE_SESSION_ID`.
pub const FOCUS_SESSION: &str = "f0c05f0c-0000-4000-8000-f0c05f0c0001";

/// focus-mode.spec.ts's `CONVERSATION`, event for event: two turns,
/// each a prompt, the answer and its result.
fn chat_focus() -> Chat {
    let user = |uuid: &str, text: &str| {
        json!({"type": "sdk", "message": {"type": "user", "uuid": uuid, "parent_tool_use_id": null,
            "message": {"content": [{"type": "text", "text": text}]}}})
    };
    let assistant = |uuid: &str, text: &str, output_tokens: u32| {
        json!({"type": "sdk", "message": {"type": "assistant", "uuid": uuid, "parent_tool_use_id": null,
            "message": {"model": "claude-sonnet-4-6", "content": [{"type": "text", "text": text}],
                "usage": {"input_tokens": 1200, "output_tokens": output_tokens}}}})
    };
    let result = |uuid: &str, total_cost_usd: f64, num_turns: u32| {
        json!({"type": "sdk", "message": {"type": "result", "uuid": uuid, "subtype": "success",
            "total_cost_usd": total_cost_usd, "num_turns": num_turns, "duration_ms": 1234,
            "duration_api_ms": 1234}})
    };
    let mut s = Script::new(FOCUS_SESSION, T0);
    s.event(json!({"type": "ready", "sessionId": FOCUS_SESSION}))
        .event(json!({"type": "sdk", "message": {"type": "system", "subtype": "init", "uuid": "sys-1", "model": "claude-sonnet-4-6"}}))
        .event(json!({"type": "session_title", "title": "Migrate checkout to the new payments API"}))
        .event(json!({"type": "replay_done", "hasMoreAbove": false}))
        .event(user("u1", "Refactor the checkout flow to use our new payments API."))
        .event(assistant(
            "a1",
            "Done. I moved `lib/server/checkout.ts` onto the new `PaymentsClient`: the three direct \
             Stripe calls collapsed into a single `client.charge()`, and the webhook handler now verifies \
             signatures with `PAYMENTS_WEBHOOK_SECRET`. All 14 checkout tests pass.",
            320,
        ))
        .event(result("r1", 0.21, 1))
        .event(user("u2", "Nice. Did you handle declined cards?"))
        .event(assistant(
            "a2",
            "Yes \u{2014} a declined charge now throws `CardDeclinedError` carrying the issuer's decline code, and \
             the checkout UI shows a retry prompt instead of a generic failure. I also added a regression \
             test covering the `insufficient_funds` path.",
            280,
        ))
        .event(result("r2", 0.39, 2));
    Chat {
        log: s.lines(),
        ..Chat::new(vec![(FOCUS_SESSION, None)], FOCUS_SESSION)
    }
}

/// The spec's two clicks on the focus toggle: off → focus → zen.
fn cycle_focus_twice(shell: &mut Shell, cx: &mut Context<Shell>) {
    steady_tips(shell, cx);
    shell.update_state(cx, |s| {
        s.cycle_focus();
        s.cycle_focus();
        Vec::new()
    });
}

/// goal-showcase.spec.ts's fresh session, its goal and the summary the
/// agent reports.
pub const GOAL_SESSION: &str = "c3e1a7d5-9b2f-4c68-a0e4-6d8f1b3c5a72";
pub const GOAL_TEXT: &str = "Fix the Electron app icon and build target so make electron-app works";
pub const GOAL_SUMMARY: &str = "Forced NODE_ENV=production in the build scripts and added the missing author, \
     description, and main fields to package.json, so electron-builder now produces a \
     valid Claudius.app carrying the terracotta icon.";

/// The spec's states: the goal set through the goal API, then achieved
/// through the dev broadcast (`Session.markGoalAchieved`'s event).
pub const GOAL_FRAMES: [Frame; 2] = [
    Frame {
        badge: "1",
        caption: "Setting a goal \u{2014} Claude starts working on it",
        events: 1,
        shows: "goal-banner",
    },
    Frame {
        badge: "2",
        caption: "Goal achieved \u{2014} reported by the agent",
        events: 1,
        shows: "goal-banner-achieved",
    },
];

/// goal-showcase.spec.ts: a fresh session (`/`), then the two
/// `goal_changed` events its goal API and dev broadcast send, held back
/// for [`GOAL_FRAMES`].
fn chat_goal() -> Chat {
    let mut s = fresh(GOAL_SESSION);
    let log = s.take();
    let set_at = T0 + 60_000.;
    s.event(
        json!({"type": "goal_changed", "goal": GOAL_TEXT, "achieved": false,
        "summary": null, "setAt": set_at, "achievedAt": null}),
    )
    .event(
        json!({"type": "goal_changed", "goal": GOAL_TEXT, "achieved": true,
            "summary": GOAL_SUMMARY, "setAt": set_at, "achievedAt": set_at + 600_000.}),
    );
    Chat {
        log,
        held: s.lines(),
        ..Chat::new(vec![(GOAL_SESSION, None)], GOAL_SESSION)
    }
}

/// Rests the pointer on the element the probe knows as `id` (the spec's
/// `hover`), as the platform's mouse move does; `false` when the last
/// frame didn't draw it. The probe must be on (`probe::enable`).
pub fn hover(window: &mut Window, cx: &mut App, id: &str) -> bool {
    use gpui_kit::{Modifiers, MouseMoveEvent, PlatformInput};
    let Some(at) = claudius_a11y::probe::find(window, id).and_then(|s| s.bounds) else {
        return false;
    };
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at.center(),
            pressed_button: None,
            modifiers: Modifiers::none(),
        }),
        cx,
    );
    true
}

/// What `crop` snaps in the window's last frame (logical px), from the
/// probe (`probe::enable`). The session header mounts right under the
/// chat's loading bar (3 px, transparent while idle) and over the
/// transcript (ChatSurface.tsx's mount order, `screens.rs`'s `chat`), so
/// with no banner between them it is the band from the bar's bottom to
/// the transcript's top, across the transcript; `None` when that band is
/// empty or either edge isn't drawn.
pub fn crop_bounds(window: &Window, crop: Crop) -> Option<Bounds<Pixels>> {
    use claudius_a11y::probe;
    match crop {
        Crop::SessionHeader => {
            let bar = probe::find(window, "loading-bar")?.bounds?;
            let transcript = probe::find(window, "transcript")?.bounds?;
            let top = bar.bottom();
            let height = transcript.top() - top;
            (height > Pixels::ZERO).then(|| Bounds {
                origin: gpui_kit::point(transcript.left(), top),
                size: gpui_kit::size(transcript.size.width, height),
            })
        }
    }
}

/// The spec's composite (sharp): each caption band, then its frame, under
/// one another, [`STACK_PAD`] above and below and [`STACK_GAP`] between
/// a frame and the next caption, on [`STACK_BG`], as wide as the widest
/// frame (each caption is drawn that wide, [`CAPTION_H`] tall).
pub fn stack(bands: &[(image::RgbaImage, image::RgbaImage)]) -> image::RgbaImage {
    let width = bands
        .iter()
        .map(|(_, shot)| shot.width())
        .max()
        .unwrap_or(0);
    let frames: u32 = bands
        .iter()
        .map(|(cap, shot)| cap.height() + shot.height())
        .sum();
    let gaps = STACK_GAP * (bands.len() as u32).saturating_sub(1);
    let mut out =
        image::RgbaImage::from_pixel(width, 2 * STACK_PAD + frames + gaps, image::Rgba(STACK_BG));
    let mut y = i64::from(STACK_PAD);
    for (i, (caption, shot)) in bands.iter().enumerate() {
        if i > 0 {
            y += i64::from(STACK_GAP);
        }
        image::imageops::overlay(&mut out, caption, 0, y);
        y += i64::from(caption.height());
        image::imageops::overlay(&mut out, shot, 0, y);
        y += i64::from(shot.height());
    }
    out
}

/// The composite's margins, caption band and background (`caption()`'s
/// `#0a0a0a`, its badge `#d97757` and label `#e5e5e5`, 15 px, the label
/// at `20 + badge.length * 10 + 12`).
pub const STACK_PAD: u32 = 16;
pub const STACK_GAP: u32 = 20;
pub const CAPTION_H: u32 = 48;
pub const STACK_BG: [u8; 4] = [0x0a, 0x0a, 0x0a, 0xff];
pub const CAPTION_BADGE: u32 = 0xd9_77_57;
pub const CAPTION_LABEL: u32 = 0xe5_e5_e5;

const DAY: f64 = 86_400_000.;

/// `today.setHours(0, 0, 0, 0)`: the local midnight starting `now_ms`'s
/// day.
pub fn local_midnight(now_ms: f64) -> f64 {
    use chrono::{Local, TimeZone as _};
    Local
        .timestamp_millis_opt(now_ms as i64)
        .single()
        .and_then(|d| d.date_naive().and_hms_opt(0, 0, 0))
        .and_then(|m| Local.from_local_datetime(&m).earliest())
        .map_or(now_ms, |d| d.timestamp_millis() as f64)
}

/// `Number(x.toFixed(digits))`.
fn to_fixed(x: f64, digits: usize) -> f64 {
    format!("{x:.digits$}").parse().unwrap_or(x)
}

/// `buildCostFixture()` (site-screenshots.spec.ts): the spec's hand-made,
/// deterministic 60-day report, its days ending on `now_ms`'s local day.
pub fn site_cost_report(now_ms: f64) -> CostReport {
    use chrono::{Datelike as _, Local, TimeZone as _};
    // `seed = (seed * 1664525 + 1013904223) | 0`; the product fits an f64
    // exactly, so the i64 product and its low 32 bits are JS's.
    let mut seed: i32 = 0x00c0_ffee;
    let mut rand = move || {
        seed = (i64::from(seed) * 1_664_525 + 1_013_904_223) as i32;
        f64::from((seed as u32) % 10_000) / 10_000.
    };
    let today = local_midnight(now_ms);
    let weekday = |ms: f64| {
        Local
            .timestamp_millis_opt(ms as i64)
            .single()
            .map_or(1, |d| d.weekday().num_days_from_sunday())
    };
    let mut by_day = Vec::new();
    let mut usds = Vec::new();
    for i in (0..60u32).rev() {
        let date = today - f64::from(i) * DAY;
        let dow = weekday(date);
        let age_boost = f64::from(60 - i) / 60.;
        let mut usd = 0.4 + age_boost * 4.2 + rand() * 1.6;
        if dow == 0 || dow == 6 {
            usd *= 0.35;
        }
        if [47, 38, 33, 22, 14, 6].contains(&i) {
            usd = 0.;
        }
        if i == 5 {
            usd = 9.85;
        }
        if i == 0 {
            usd = usd.max(5.4);
        }
        let input_tokens = (usd * 22_000. + rand() * 4000.).round();
        let output_tokens = (usd * 5_500. + rand() * 1500.).round();
        let usd = to_fixed(usd, 4);
        usds.push(usd);
        by_day.push(json!({
            "date": claudius_cost::format::day_key(&Local, date),
            "usd": usd,
            "inputTokens": input_tokens,
            "outputTokens": output_tokens,
        }));
    }
    let sum = |days: &[f64]| days.iter().fold(0., |s, d| s + d);
    let total_usd = sum(&usds);
    let today_usd = usds[usds.len() - 1];
    let week_usd = sum(&usds[usds.len() - 7..]);
    let month_usd = sum(&usds[usds.len() - 30..]);

    let models = ["claude-sonnet-4-6", "claude-opus-4-7", "claude-haiku-4-5"];
    let mut by_session: Vec<(f64, Value)> = (0..14u32)
        .map(|i| {
            let last_seen_age = (rand() * 35.).floor();
            let last_seen_ms = today - last_seen_age * DAY;
            let first_seen_ms = last_seen_ms - (rand() * 4. * 60. * 60. * 1000.).floor();
            let num_turns = 4. + (rand() * 26.).floor();
            let total = to_fixed(0.6 + rand() * 11.4, 3);
            let model = models[(rand() * models.len() as f64).floor() as usize];
            let row = json!({
                "sessionId": format!("{:08x}-feed-4f00-9a00-{:012x}", 0xa00 + i, 0xc000 + i),
                "firstSeenMs": first_seen_ms,
                "lastSeenMs": last_seen_ms,
                "numTurns": num_turns,
                "totalUsd": total,
                "model": model,
            });
            (last_seen_ms, row)
        })
        .collect();
    // `sort((a, b) => b.lastSeenMs - a.lastSeenMs)`, stable.
    by_session.sort_by(|a, b| b.0.total_cmp(&a.0));
    let by_session: Vec<Value> = by_session.into_iter().map(|(_, row)| row).collect();

    let model = |name: &str, share: f64, tokens: [f64; 4]| {
        json!({
            "model": name,
            "usd": to_fixed(total_usd * share, 3),
            "inputTokens": tokens[0],
            "outputTokens": tokens[1],
            "cacheReadTokens": tokens[2],
            "cacheWriteTokens": tokens[3],
        })
    };
    let by_model = vec![
        model(
            "claude-sonnet-4-6",
            0.62,
            [1_840_000., 412_000., 1_120_000., 88_000.],
        ),
        model(
            "claude-opus-4-7",
            0.31,
            [720_000., 184_000., 410_000., 36_000.],
        ),
        model(
            "claude-haiku-4-5",
            0.07,
            [360_000., 92_000., 180_000., 14_000.],
        ),
    ];
    serde_json::from_value(json!({
        "totalUsd": to_fixed(total_usd, 2),
        "todayUsd": to_fixed(today_usd, 2),
        "weekUsd": to_fixed(week_usd, 2),
        "monthUsd": to_fixed(month_usd, 2),
        "byDay": by_day,
        "bySession": by_session,
        "byModel": by_model,
        "note": "Project-local from on-disk session JSONLs.",
    }))
    .expect("the report is a CostReport")
}

// ---- the command line and the PNG -----------------------------------------

/// The example's arguments.
#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    /// Where the PNGs go, resolved against the working directory.
    pub out: PathBuf,
    /// Only the scenes whose name starts with this.
    pub only: Option<String>,
}

/// Whether `path` is in a `site/screenshots` directory: the React app's
/// gallery, which T07c switches over (macOS paths are case-insensitive).
fn in_site_screenshots(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    parts
        .windows(2)
        .any(|w| w[0].eq_ignore_ascii_case("site") && w[1].eq_ignore_ascii_case("screenshots"))
}

/// `<out-dir> [scene]`, with `cwd` the working directory. The out dir is
/// required, and is never under `site/screenshots`, either as written or
/// through a symlink.
pub fn parse_args(args: impl IntoIterator<Item = OsString>, cwd: &str) -> Result<Args, String> {
    let mut args = args.into_iter();
    let out = args
        .next()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| USAGE.to_owned())?;
    let out = out
        .into_string()
        .map_err(|o| format!("{}: the out dir isn't UTF-8", o.to_string_lossy()))?;
    let out = claudius_core::node_path::resolve(&[cwd, &out]);
    let real = std::fs::canonicalize(&out)
        .ok()
        .and_then(|p| p.to_str().map(str::to_owned));
    if in_site_screenshots(&out) || real.as_deref().is_some_and(in_site_screenshots) {
        return Err(format!(
            "{out}: site_shots doesn't write into site/screenshots (the React app's shots, \
             until T07c switches the site); pass another out dir"
        ));
    }
    let only = args.next().map(|s| s.to_string_lossy().into_owned());
    Ok(Args {
        out: PathBuf::from(out),
        only,
    })
}

/// The shot at the spec's [`VIEWPORT`]: gpui's headless window draws at 2x,
/// so its image is scaled down to the spec's 1x.
pub fn to_viewport(image: image::RgbaImage) -> image::RgbaImage {
    let (w, h) = VIEWPORT;
    if image.dimensions() == (w, h) {
        return image;
    }
    image::imageops::resize(&image, w, h, image::imageops::FilterType::CatmullRom)
}

// ---- the Customize shots (T07b3) -------------------------------------------
//
// The Customize UI (the `/customize` page, the customizations drawer, a
// customization's chat and preview) stays web-only: a customization is a
// mirror of the React/Next source previewed with `next dev`, and the user
// deferred a native model for it (U17, 2026-12-04), with the pages
// customizations publish (U14g). So the native app draws one of these
// shots, the rail's closed wand tile (no count badge: the spec's run had
// no customizations, as the bundled fixture has none), and the rest are
// marked [`Scene::missing`] with their owner.

/// The Customize page's guided tour, seen (`claudius.customize.help-seen`):
/// the spec seeds it so the shot shows the list.
pub const CUSTOMIZE_HELP_SEEN: (&str, &str) = ("claudius.customize.help-seen", "1");

const NO_CUSTOMIZE_PAGE: &str = "the native app has no Customize page (`/customize` draws the \
     placeholder): the Customize UI stays web-only, deferred by the user (U17)";

const NO_DRAWER: &str = "the rail's customizations tile takes no click and opens no drawer: the \
     drawer is the Customize UI's, which stays web-only, deferred by the user (U17)";

const NO_CUSTOMIZATION_PAGE: &str = "the pages customizations publish (Pipeline, Database, \
     Notebooks, Docker, Tracker) stay web-only with the Customize UI (U14g, deferred with \
     U17); the route draws the placeholder";

const NO_PREVIEW: &str = "a customization kept only on the machine that made it \
     (`~/.claude/.claudius/customizations/`), shot from its own `next dev` preview: the native \
     app has no customization model (U17, deferred by the user)";

const NO_MINECRAFT: &str = "the Minecraft Thinking customization, through `/dev/minecraft-preview` \
     (a React mock of its edited ThinkingBlock): the native app has no customization model \
     (U17, deferred by the user) and the route draws the placeholder";

/// customize-drawer-closed.png's tab: the session the spec finds on `/`
/// (a stale one: its overlay covers the transcript), under the saved
/// title React's shot shows on it.
pub const PIPELINE_SESSION: &str = "e4b9c2a7-3f18-4d6e-9a05-7c2d1f8b6e30";
pub const PIPELINE_TITLE: &str = "Today at 10:13 AM";

/// The overlay's request, its `<strong>` and `<code>` as markdown.
pub const PIPELINE_REQUEST: &str = "Hey \u{2014} let's build a new customization called \
     **\"Build a data pipeline\"**. Add a `/pipeline` route that renders our data pipeline as \
     a DAG: sources (Kafka, Postgres CDC, S3) flowing into ingest, then Bronze \u{2192} dbt \
     \u{2192} Silver \u{2192} Gold marts, and a Feature store. Each node should show \
     throughput, p95 latency, and a sparkline. Curved gradient edges with throughput labels on \
     them. Add a \"recent runs\" strip at the bottom \u{2014} last 24 runs per stage as \
     green/amber/red chips. Make it look really nice.";

/// The overlay's two lines of the model's.
pub const PIPELINE_PLAN: &str = "I'll mirror the Docker customization layout \u{2014} top \
     aggregate cards, the DAG, then a run-history strip. Self-contained fixture data so the \
     screenshot stays deterministic. Starting with a survey of the existing customizations to \
     match the visual language.";
pub const PIPELINE_NEXT: &str = "Good \u{2014} the Docker page has the radial-gauge + sparkline \
     pattern I want to rhyme with. Now scaffolding the route\u{2026}";

/// The overlay's tool rows: each tool, the path (the Glob's pattern) the
/// overlay's row shows, and whether it has answered (the Write is still
/// running).
pub const PIPELINE_TOOLS: [(&str, &str, bool); 3] = [
    ("Glob", "app/docker/page.tsx", true),
    ("Read", "app/docker/page.tsx", true),
    ("Write", "app/pipeline/page.tsx", false),
];

/// How long the Write has run at the snap: the chat's clock is pinned
/// there ([`pin_pipeline_clock`]), so its timer reads the same on every
/// run (the overlay's row has none, only the pulsing dot).
pub const PIPELINE_WRITE_MS: f64 = 3_000.;

/// The head of the Docker page, as the Read returns it.
const DOCKER_HEAD: &str = "     1\t\"use client\";\n     2\t\n     3\timport { useMemo } from \"react\";\n     4\timport Link from \"next/link\";\n";

/// The start of the route the Write lays down.
const PIPELINE_PAGE: &str = "\"use client\";\n\nimport { PipelineGraph } from \"./graph\";\nimport { RecentRuns } from \"./runs\";\n";

/// site-screenshots.spec.ts's overlay, replayed: the request, the plan, a
/// Glob and a Read of the Docker page, the next line, and the Write of the
/// new route still running, its turn with it ("Claude is working…"). The
/// Read and the Write name their files relative to the workspace, so their
/// rows show the overlay's paths (a row shows the path as given); a
/// Glob's row shows no pattern, the overlay's hand-written one does.
fn chat_pipeline_request() -> Chat {
    let docker = "app/docker/page.tsx";
    let mut s = fresh(PIPELINE_SESSION);
    s.user(PIPELINE_REQUEST)
        .running(true)
        .text("msg_K1", PIPELINE_PLAN)
        .tool("msg_K1", "toolu_K1", "Glob", json!({ "pattern": docker }))
        .tool_result("toolu_K1", &format!("{W1_ROOT}/{docker}"), false)
        .tool("msg_K1", "toolu_K2", "Read", json!({"file_path": docker}))
        .tool_result("toolu_K2", DOCKER_HEAD, false)
        .text("msg_K2", PIPELINE_NEXT)
        .tool(
            "msg_K2",
            "toolu_K3",
            "Write",
            json!({"file_path": "app/pipeline/page.tsx", "content": PIPELINE_PAGE}),
        );
    Chat {
        log: s.lines(),
        ..Chat::new(
            vec![(PIPELINE_SESSION, Some(PIPELINE_TITLE))],
            PIPELINE_SESSION,
        )
    }
}

/// When the Write started: the log's last event.
pub fn pipeline_write_at() -> f64 {
    chat_pipeline_request()
        .log
        .last()
        .map(|l| l.at)
        .expect("the Write")
}

/// [`steady_tips`], and the chat's clock [`PIPELINE_WRITE_MS`] into the
/// Write (the stamps' "today" with it).
fn pin_pipeline_clock(shell: &mut Shell, cx: &mut Context<Shell>) {
    steady_tips(shell, cx);
    if let Some(view) = shell.chat_view(PIPELINE_SESSION) {
        let now = pipeline_write_at() + PIPELINE_WRITE_MS;
        view.update(cx, |v, cx| v.set_now(now, cx));
    }
}
