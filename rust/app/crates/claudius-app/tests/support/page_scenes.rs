//! The native pages inside the full shell (U36): every page's route over
//! the bundled shell fixture and each page crate's demo data, the chat
//! route with the status line and composer (U36e), plus U24's
//! new-workspace form and tile menu open over the chat. Shared by
//! `examples/pages_shell_shots.rs` (the PNGs) and `tests/pages_shell.rs`
//! (the same scenes headless), each `#[path]`-including this file.

// Each includer reads a different part (the example never reads `root`).
#![allow(dead_code)]

use std::sync::Arc;

use claudius_app::data::{ShellData, WorkspaceList};
use claudius_app::fixture::FixtureShellData;
use claudius_app::shell::Shell;
use claudius_app::status::FixtureShellStatus;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::ComposerTarget;
use claudius_composer::fixture::FixtureComposer;
use claudius_status::StatusTarget;
use gpui_kit::Context;

/// The bundled fixture's first (and active) workspace, `claudius`.
pub const W1: &str = "wks_3f2a9c81d0e4";

/// The window the app opens (`open_main_window`).
pub const DEFAULT_SIZE: (f32, f32) = (1280., 820.);

/// The narrowest window: the desktop app's `minWidth` / `minHeight`
/// (electron/main.ts:575). The native window sets no minimum of its own;
/// below 1024 px (`lg`) the workspace rail is the drawer's.
pub const NARROW_SIZE: (f32, f32) = (800., 600.);

/// Where the tile menu opens: over the first workspace tile, as a
/// right-click there (the menu opens at the pointer).
pub const TILE_POINT: (f32, f32) = (28., 60.);

/// What a scene does once its route is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Nothing: the page as it loads.
    Page,
    /// The rail's "+ New workspace": the form over the shell.
    NewWorkspace,
    /// A right-click on the first workspace tile (in the drawer, below
    /// `lg`).
    TileMenu,
}

/// One shot: a name, the URL to open, what to do then, and the selector
/// of the element that must be drawn (the page's root, or the dialog's).
pub struct Scene {
    pub name: &'static str,
    pub url: String,
    pub act: Act,
    pub root: String,
}

fn page(name: &'static str, url: String, root: &str) -> Scene {
    Scene {
        name,
        url,
        act: Act::Page,
        root: root.into(),
    }
}

/// Every scene, in the order of the brief's list.
pub fn scenes() -> Vec<Scene> {
    let ws = |p: &str| format!("/{W1}/{p}");
    vec![
        // U36e: the chat route with both the status line and the composer.
        page("chat", format!("/{W1}"), "composer"),
        page("skills", ws("skills"), "skills-screen"),
        page("agents", ws("agents"), "agents-screen"),
        page("hooks", ws("hooks"), "hooks-screen"),
        page("memory", ws("memory"), "memory-screen"),
        page("permissions", ws("permissions"), "permissions-screen"),
        page("keybindings", ws("keybindings"), "keybindings-screen"),
        page("schedule", ws("schedule"), "schedule-screen"),
        page("workspace", ws("workspace"), "workspace-page"),
        page("assets", ws("assets"), "assets-screen"),
        page("usage", "/usage".into(), "usage-screen"),
        page("plugins", "/plugins".into(), "plugins-screen"),
        page(
            "release-notes",
            "/release-notes".into(),
            "release-notes-screen",
        ),
        page("welcome", "/welcome".into(), "welcome-splash"),
        page("doctor", "/doctor".into(), "doctor-screen"),
        // The Settings page's root has no selector; its search box heads it.
        page("settings", "/settings".into(), "settings-search"),
        Scene {
            name: "new-workspace",
            url: format!("/{W1}"),
            act: Act::NewWorkspace,
            root: "ws-form".into(),
        },
        Scene {
            name: "tile-menu",
            url: format!("/{W1}"),
            act: Act::TileMenu,
            root: format!("workspace-context-menu-{W1}"),
        },
    ]
}

/// The shell's data for `scene`: the bundled fixture, without workspaces
/// for `/welcome` (it redirects to `/` once one exists).
pub fn shell_data(scene: &Scene) -> Arc<dyn ShellData> {
    if scene.url == "/welcome" {
        let mut fixture = FixtureShellData::builtin().snapshot();
        fixture.workspaces = WorkspaceList::default();
        fixture.open_tabs.clear();
        fixture.active_session.clear();
        Arc::new(FixtureShellData::new(fixture))
    } else {
        Arc::new(FixtureShellData::builtin())
    }
}

/// The chat's transcripts (the new-workspace form and the tile menu sit
/// over the chat).
pub fn transcripts() -> Arc<dyn TranscriptSource> {
    FixtureTranscripts::builtin()
}

/// The shell fixture paired with the status line and composer targets
/// `main.rs` mounts over it (U36e), so the chat route draws the status
/// line above the transcript and the composer below it.
pub struct ShellFixtures {
    pub data: Arc<dyn ShellData>,
    pub transcripts: Arc<dyn TranscriptSource>,
    pub status: Arc<dyn StatusTarget>,
    pub composer: Arc<dyn ComposerTarget>,
}

/// Builds the shared shell, transcript, status-line and composer fixtures
/// for `scene` (U36e).
pub fn shell_fixtures(scene: &Scene) -> ShellFixtures {
    let fixture = if scene.url == "/welcome" {
        let mut f = FixtureShellData::builtin().snapshot();
        f.workspaces = WorkspaceList::default();
        f.open_tabs.clear();
        f.active_session.clear();
        FixtureShellData::new(f)
    } else {
        FixtureShellData::builtin()
    };
    let status = FixtureShellStatus::new(fixture.clone());
    let transcripts_fx = FixtureTranscripts::builtin();
    let composer = FixtureComposer::builtin(transcripts_fx.clone(), None);
    ShellFixtures {
        data: Arc::new(fixture),
        transcripts: transcripts_fx,
        status,
        composer,
    }
}

/// Mounts the fixture status line and composer targets on `shell` (U36e).
pub fn install_chat(
    shell: &mut Shell,
    status: Arc<dyn StatusTarget>,
    composer: Arc<dyn ComposerTarget>,
    cx: &mut Context<Shell>,
) {
    shell.set_status_target(status, cx);
    shell.set_composer_target(composer, cx);
}

/// Gives the shell every page's demo data, as `main.rs` does over the
/// fixture.
pub fn install(shell: &mut Shell, cx: &mut Context<Shell>) {
    shell.set_settings_data(
        Arc::new(claudius_settings::fixture::FixtureSettingsData::demo()),
        "/Users/demo/src/claudius".into(),
        cx,
    );
    shell.set_skills_data(
        Arc::new(claudius_skills::fixture::FixtureSkillsData::demo()),
        cx,
    );
    shell.set_agents_data(
        Arc::new(claudius_agents_page::fixture::FixtureAgentsData::demo()),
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
    shell.set_permissions_data(
        Arc::new(claudius_permissions::fixture::FixturePermissionsData::demo()),
        cx,
    );
    shell.set_keybindings_data(
        Arc::new(claudius_keybindings::fixture::FixtureKeybindingsData::demo()),
        cx,
    );
    shell.set_schedule_data(
        Arc::new(claudius_schedule::fixture::FixtureScheduleData::demo()),
        cx,
    );
    shell.set_workspace_page_data(
        Arc::new(claudius_workspace_page::fixture::FixtureWorkspacePageData::demo()),
        cx,
    );
    shell.set_assets_data(
        Arc::new(claudius_assets::fixture::FixtureAssetsData::demo()),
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
    shell.set_release_notes_data(
        Arc::new(claudius_release_notes::fixture::FixtureReleaseNotesData::demo()),
        cx,
    );
    shell.set_doctor_data(
        Arc::new(claudius_doctor::fixture::FixtureDoctorData::demo()),
        cx,
    );
    shell.set_workspaces_data(
        Arc::new(claudius_workspaces_ui::fixture::FixtureWorkspacesData::demo()),
        cx,
    );
}

/// Opens `scene`'s route.
pub fn open(shell: &mut Shell, scene: &Scene, cx: &mut Context<Shell>) {
    shell.open_url(&scene.url, cx);
}

/// Does `scene`'s act, once its route has drawn. `narrow`: the window is
/// below `lg`, so the tile is the drawer's.
pub fn act(shell: &mut Shell, scene: &Scene, narrow: bool, cx: &mut Context<Shell>) {
    match scene.act {
        Act::Page => {}
        Act::NewWorkspace => shell.open_new_workspace(cx),
        Act::TileMenu => {
            if narrow && !shell.drawer_open() {
                shell.toggle_drawer(cx);
            }
            shell.open_workspace_menu(W1, TILE_POINT, cx);
        }
    }
}
