//! Table-driven scroll test for every route placed under the shell's `#screen`
//! container (`screens.rs`), headless over each page crate's demo data (U21fx2).
//!
//! Opens a short viewport so every page's content is taller than `#screen`,
//! navigates to each route, sends a pointer wheel event over `#screen` (or the
//! scrollable pane inside `#screen` for split-pane layouts), and asserts that
//! the page's content actually moves.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::{ShellData, WorkspaceList};
use claudius_app::fixture::FixtureShellData;
use claudius_app::sessions::fixture::FixtureSessionsData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_community::page::{LS_CONSENT, LS_NICK};
use claudius_gpui_theme::ThemeName;
use claudius_ui_driver::Drive as _;
use gpui::{
    AppContext as _, Bounds, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Pixels,
    ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase, VisualTestContext,
    WindowOptions, point, px, size,
};
use serde_json::json;

/// The bundled fixture's active workspace (`claudius`).
const W1: &str = "wks_3f2a9c81d0e4";
/// A session in `FixtureSessionsData::builtin()` with a multi-turn transcript.
const S1: &str = "3e9a7c41-0b2d-4e8f-8c6a-1d2e3f405162";
/// The Community demo's clock (as `claudius-community`'s own tests).
const COMMUNITY_NOW: f64 = 1_796_572_800_000.;
/// Short viewport so every page's content overflows vertically.
const SHORT_VIEWPORT: (f32, f32) = (1280., 300.);

struct Case {
    name: &'static str,
    url: String,
    /// Where to send the wheel event: `"screen"` for single-scroller pages,
    /// or the scrollable pane inside `"screen"` for split-pane pages.
    wheel_over: &'static str,
    /// An element inside the scrolled content whose `top()` must move.
    probe: &'static str,
    /// Wheel delta (`-120.` scrolls down; `+120.` scrolls up for chat-style
    /// lists that open pinned to the bottom).
    dy: f32,
    /// Viewport size (short enough that this route's content overflows).
    viewport: (f32, f32),
    /// Special shell setup needed for the route.
    mode: Mode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Default,
    /// `/welcome` redirects to `/` when any workspace exists.
    NoWorkspaces,
    /// `/community` with consent already accepted so the chat view renders.
    CommunityChat,
}

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn wheel(cx: &mut VisualTestContext, over: Bounds<Pixels>, dy: f32) {
    cx.simulate_event(ScrollEvent {
        position: over.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::Pointer,
    });
    cx.settle();
}

fn press_key(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    cx.settle();
}

fn open(
    app: &mut TestAppContext,
    mode: Mode,
    (w, h): (f32, f32),
) -> (Entity<Shell>, VisualTestContext, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let store_path = tmp.path().join("local-storage.json");
    if mode == Mode::CommunityChat {
        std::fs::write(
            &store_path,
            json!({ LS_CONSENT: "yes", LS_NICK: "linus" }).to_string(),
        )
        .unwrap();
    }
    let data: Arc<dyn ShellData> = if mode == Mode::NoWorkspaces {
        let mut fixture = FixtureShellData::builtin().snapshot();
        fixture.workspaces = WorkspaceList::default();
        fixture.open_tabs.clear();
        fixture.active_session.clear();
        Arc::new(FixtureShellData::new(fixture))
    } else {
        Arc::new(FixtureShellData::builtin())
    };
    let sessions = Arc::new(FixtureSessionsData::builtin());
    let transcripts = claudius_chat::fixture::FixtureTranscripts::builtin();
    let (handle, shell): (_, Entity<Shell>) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let mut shell = Shell::with_parts(
                        data,
                        transcripts,
                        Appearance::Fixed(ThemeName::Dark),
                        LocalStore::open(&store_path),
                        window,
                        cx,
                    )
                    .with_sessions(sessions, window, cx);
                    shell.set_settings_data(
                        Arc::new(claudius_settings::fixture::FixtureSettingsData::demo()),
                        "/Users/demo/src/claudius".into(),
                        cx,
                    );
                    let git = claudius_git::fixture::FixtureGitData::demo();
                    let mut long_diff = String::from(
                        "diff --git a/docs/old-notes.md b/docs/old-notes.md\n\
                         --- a/docs/old-notes.md\n\
                         +++ b/docs/old-notes.md\n\
                         @@ -1,30 +1,30 @@\n",
                    );
                    for i in 0..30 {
                        long_diff.push_str(&format!("-old line {i}\n+new line {i}\n"));
                    }
                    git.put_diff(
                        "docs/old-notes.md",
                        claudius_git::changes::DiffMode::Worktree,
                        &long_diff,
                    );
                    shell.set_git_data(Arc::new(git), cx);
                    shell.set_cost_data(
                        Arc::new(claudius_cost::fixture::FixtureCostData::demo()),
                        cx,
                    );
                    shell.set_assets_data(
                        Arc::new(claudius_assets::fixture::FixtureAssetsData::demo()),
                        cx,
                    );
                    shell.set_release_notes_data(
                        Arc::new(claudius_release_notes::fixture::FixtureReleaseNotesData::demo()),
                        cx,
                    );
                    shell.set_workspace_page_data(
                        Arc::new(
                            claudius_workspace_page::fixture::FixtureWorkspacePageData::demo(),
                        ),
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
                    shell.set_mcp_data(Arc::new(claudius_mcp::fixture::FixtureMcpData::demo()), cx);
                    shell.set_skills_data(
                        Arc::new(claudius_skills::fixture::FixtureSkillsData::demo()),
                        cx,
                    );
                    shell.set_workspaces_data(
                        Arc::new(claudius_workspaces_ui::fixture::FixtureWorkspacesData::demo()),
                        cx,
                    );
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
                    shell.set_plugins_data(
                        Arc::new(claudius_plugins::fixture::FixturePluginsData::demo()),
                        cx,
                    );
                    shell.set_community_data(
                        Arc::new(claudius_community::fixture::FixtureCommunityData::demo_at(
                            COMMUNITY_NOW,
                        )),
                        cx,
                    );
                    shell.set_hooks_data(
                        Arc::new(claudius_hooks::fixture::FixtureHooksData::demo()),
                        cx,
                    );
                    let memory = claudius_memory::fixture::FixtureMemoryData::demo();
                    for i in 0..8 {
                        memory.put_file(
                            claudius_memory::data::Kind::Auto,
                            &format!("extra-note-{i}.md"),
                            &format!("# Note {i}\n\nExtra memory entry for scroll test.\n"),
                            1_796_572_800_000.,
                        );
                    }
                    shell.set_memory_data(Arc::new(memory), cx);
                    shell.set_agents_data(
                        Arc::new(claudius_agents_page::fixture::FixtureAgentsData::demo()),
                        cx,
                    );
                    shell
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(w), px(h)));
    cx.settle();
    (shell, cx, tmp)
}

fn case(name: &'static str, url: String, wheel_over: &'static str, probe: &'static str) -> Case {
    Case {
        name,
        url,
        wheel_over,
        probe,
        dy: -120.,
        viewport: SHORT_VIEWPORT,
        mode: Mode::Default,
    }
}

fn cases() -> Vec<Case> {
    let ws = |p: &str| format!("/{W1}/{p}");
    vec![
        case("settings", "/settings".into(), "screen", "settings-search"),
        case("sessions", ws("sessions"), "sessions-list", "session-row-0"),
        case(
            "session-detail",
            ws(&format!("sessions/{S1}")),
            "screen",
            "transcript-user-0",
        ),
        Case {
            // The Git sidebar puts `commit_box` (~210 px) below `#changes-scroll`,
            // so 420 px gives `#changes-scroll` visible height while keeping the
            // changes list taller than its scroller.
            viewport: (1280., 420.),
            ..case(
                "git",
                ws("git"),
                "change-row-staged-lib/server/git.ts",
                "change-row-staged-lib/server/git.ts",
            )
        },
        case(
            "git-file",
            ws("git/file?path=docs%2Fold-notes.md&mode=worktree"),
            "diff-rows",
            "diff-row-0",
        ),
        case("cost", ws("cost"), "screen", "cost-footer-link"),
        case("assets", ws("assets"), "screen", "assets-tile-0"),
        case(
            "release-notes",
            "/release-notes".into(),
            "screen",
            "release-notes-whats-new",
        ),
        case("workspace", ws("workspace"), "screen", "ws-page-name"),
        case("doctor", "/doctor".into(), "screen", "doctor-stats"),
        case(
            "schedule",
            ws("schedule"),
            "schedule-aside",
            "schedule-loop-5f0c2a7e-91b4-4d0e-8a3c-2e6f1d9b7c40:c7f2",
        ),
        case("mcp", ws("mcp"), "screen", "mcp-list"),
        case(
            "skills",
            ws("skills"),
            "skills-aside",
            "skill-row-project-db-migration",
        ),
        Case {
            mode: Mode::NoWorkspaces,
            ..case("welcome", "/welcome".into(), "screen", "welcome-title")
        },
        case(
            "permissions",
            ws("permissions"),
            "screen",
            "permissions-syntax",
        ),
        case(
            "keybindings",
            ws("keybindings"),
            "screen",
            "keybinding-row-0",
        ),
        case("usage", "/usage".into(), "screen", "usage-account"),
        case(
            "plugins",
            "/plugins".into(),
            "screen",
            "plugin-catalog-list",
        ),
        case(
            "community-consent",
            "/community".into(),
            "screen",
            "community-consent-accept",
        ),
        Case {
            dy: 120.,
            mode: Mode::CommunityChat,
            ..case(
                "community-chat",
                "/community".into(),
                "community-message-list",
                "community-message-nick-grace",
            )
        },
        case("hooks", ws("hooks"), "screen", "hooks-category-tool"),
        case(
            "memory",
            ws("memory"),
            "auto-row-MEMORY.md",
            "auto-row-MEMORY.md",
        ),
        case(
            "agents",
            ws("agents"),
            "agents-aside",
            "agent-row-project-code-reviewer",
        ),
    ]
}

#[test]
fn every_route_under_screen_scrolls_by_wheel_when_taller_than_viewport() {
    let mut failures = Vec::new();
    let mut default_app = app();
    let (default_shell, mut default_cx, _default_tmp) =
        open(&mut default_app, Mode::Default, SHORT_VIEWPORT);

    for case in cases() {
        let mut isolated_app;
        let _isolated_tmp;
        let mut isolated_cx;
        let (shell, cx): (Entity<Shell>, &mut VisualTestContext) = match case.mode {
            Mode::Default => (default_shell.clone(), &mut default_cx),
            mode => {
                isolated_app = app();
                let (s, c, t) = open(&mut isolated_app, mode, SHORT_VIEWPORT);
                isolated_cx = c;
                _isolated_tmp = t;
                (s, &mut isolated_cx)
            }
        };
        let (w, h) = case.viewport;
        cx.simulate_resize(size(px(w), px(h)));
        cx.update(|_, cx| shell.update(cx, |s, cx| s.open_url(&case.url, cx)));
        cx.settle();

        if cx.drawn("placeholder") {
            failures.push(format!("{}: rendered placeholder", case.name));
            continue;
        }
        if !cx.drawn(case.wheel_over) {
            failures.push(format!(
                "{}: wheel target `{}` not drawn",
                case.name, case.wheel_over
            ));
            continue;
        }
        if !cx.drawn(case.probe) {
            failures.push(format!("{}: probe `{}` not drawn", case.name, case.probe));
            continue;
        }

        let screen = cx.bounds("screen");
        let target = cx.bounds(case.wheel_over);
        assert!(
            screen.contains(&target.center()),
            "{}: wheel target `{}` ({target:?}) is outside `screen` ({screen:?})",
            case.name,
            case.wheel_over
        );
        let before = cx.bounds(case.probe);
        wheel(cx, target, case.dy);
        if !cx.drawn(case.probe) {
            // A virtualized list can scroll the top item completely out of the
            // viewport; verify it really was scrolled away rather than gone
            // for another reason by scrolling back.
            wheel(cx, target, -case.dy);
            if !cx.drawn(case.probe) {
                failures.push(format!(
                    "{}: `{}` disappeared after wheel and did not return on reverse wheel",
                    case.name, case.probe
                ));
            }
            continue;
        }
        let after = cx.bounds(case.probe);

        let moved = if case.dy < 0. {
            after.top() < before.top()
        } else {
            after.top() > before.top()
        };
        if !moved {
            failures.push(format!(
                "{}: `{}` did not move after wheel({}, over `{}`): before={:?} after={:?} screen={:?}",
                case.name, case.probe, case.dy, case.wheel_over, before.top(), after.top(), screen
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "routes that did not scroll:\n{}",
        failures.join("\n")
    );
}

/// Tabbing to an off-screen pressable control inside `#screen` scrolls
/// `#screen` to bring it into view (U22k2f).
#[test]
fn tab_scrolls_an_off_screen_focused_control_into_screen() {
    let mut app = app();
    let (shell, mut cx, _tmp) = open(&mut app, Mode::Default, SHORT_VIEWPORT);
    cx.update(|_, cx| shell.update(cx, |s, cx| s.open_url("/settings", cx)));
    cx.settle();

    assert!(cx.drawn("screen"), "screen not drawn");
    assert!(cx.drawn("scope-tab-user"), "scope-tab-user not drawn");
    assert!(
        cx.drawn("settings-chat-size-buttons"),
        "settings-chat-size-buttons not drawn"
    );

    let screen = cx.bounds("screen");
    let search_before = cx.bounds("settings-search");
    let before = cx.bounds("settings-chat-size-buttons");
    assert!(
        before.bottom() > screen.bottom(),
        "expected settings-chat-size-buttons ({before:?}) to start below #screen ({screen:?})"
    );

    // Start focus near the top of `/settings` inside `#screen`, then Tab
    // forward until `#screen` scrolls `settings-chat-size-buttons` into view.
    cx.click("scope-tab-user");
    let mut revealed = false;
    for _ in 0..25 {
        press_key(&mut cx, "tab");
        let after = cx.bounds("settings-chat-size-buttons");
        if after.top() < before.top()
            && after.top() >= screen.top()
            && after.bottom() <= screen.bottom()
        {
            revealed = true;
            break;
        }
    }
    let after = cx.bounds("settings-chat-size-buttons");
    assert!(
        revealed,
        "Tab never scrolled settings-chat-size-buttons into #screen: before={before:?} after={after:?} screen={screen:?}"
    );
    let search_after = cx.bounds("settings-search");
    assert!(
        search_after.top() < search_before.top(),
        "expected #screen to scroll settings-search up: before={search_before:?} after={search_after:?}"
    );
}
