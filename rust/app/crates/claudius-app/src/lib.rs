//! The native app shell (U04a): the window, the workspace rail, the nav
//! rail, the session tab strip and the content area, routed as the React
//! app's pages are, over a [`ShellData`](data::ShellData) source.
//!
//! [`state::ShellState`] holds the logic (routing, the redirects, the tab
//! strip, focus mode) without GPUI; [`shell::Shell`] puts it on screen and
//! runs its effects against the data source.

pub mod a11y_dump;
mod agents;
pub mod app_nap;
mod assets;
pub mod at_work;
pub mod away_recap;
mod card_host;
pub mod chat;
pub mod chat_banners;
pub mod chat_notices;
pub mod chat_surface_banners;
pub mod chat_window;
mod chrome;
mod close_all;
mod community;
mod community_notifications;
pub mod composer_host;
mod cost;
pub mod crash_log;
pub mod data;
pub mod deep_links;
mod doctor;
pub mod download;
pub mod end_composition;
pub mod engine;
mod file_permissions;
mod files;
pub mod fixture;
mod git_file;
mod hooks;
pub mod internal_links;
mod keybindings;
pub mod limits;
pub mod link_target;
pub mod live;
pub mod main_window;
mod mcp;
mod memory;
pub mod menu_bar;
pub mod motion;
#[cfg(target_os = "macos")]
pub mod native_undo;
pub mod nav;
mod notice_host;
mod notifications;
mod os_notifications;
pub mod overlays;
pub mod pane;
pub mod pane_labels;
mod permissions;
pub mod pill_host;
mod plugins;
pub mod quit;
pub mod rail;
mod rail_links;
mod release_notes;
pub mod remote;
pub mod route;
mod row_host;
mod schedule;
mod screens;
pub mod secure_entry;
pub mod sessions;
pub mod settings;
pub mod shell;
pub mod shortcuts;
pub mod single_instance;
mod skills;
pub mod smoke;
pub mod split_view;
pub mod state;
pub mod status;
pub mod store;
pub mod tab_drag;
pub mod tab_store;
pub mod tabs;
pub mod targets;
pub mod traffic_lights;
pub mod transcripts;
mod ui;
pub mod unsaved;
mod updater;
mod usage;
pub mod webview_host;
pub(crate) mod window_rail;
mod workspace_page;
mod workspaces;
pub mod zoom;

use claudius_gpui_theme::ThemeName;
use gpui_kit::App;

pub use release_notes::WhatsNewByItself;
pub use ui::VERSION_DISPLAY;

/// Initializes gpui-component, the theme (`theme` until the window reads
/// its appearance) and the shortcuts. Call once, before
/// [`shell::open_main_window`].
pub fn init(theme: ThemeName, cx: &mut App) {
    gpui_kit::init(cx);
    // The boxes' "⌘/Ctrl+Enter": the text field binds only ⌘Enter on macOS.
    // And macOS's own Ctrl+F in a text field, one character forward (GF32).
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        gpui_kit::KeyBinding::new(
            "ctrl-enter",
            gpui_kit::component::input::Enter {
                secondary: true,
                shift: false,
            },
            Some("Input"),
        ),
        gpui_kit::KeyBinding::new(
            "ctrl-f",
            gpui_kit::component::input::MoveRight,
            Some("Input"),
        ),
    ]);
    claudius_gpui_theme::init(theme, cx);
    // The menu bar's own chords go first: a shortcut on the same chord wins.
    menu_bar::bind(cx);
    shortcuts::bind(cx);
    sessions::view::bind(cx);
    claudius_files::view::bind(cx);
    claudius_git::view::bind(cx);
    cx.set_global(claudius_git::view::WindowNotice(menu_bar::quit_hud));
    cx.set_global(claudius_webview::browser::WindowNotice(|cx| {
        menu_bar::quit_hud(ThemeName::Light, cx)
    }));
    claudius_overlays::bind(cx);
    claudius_dialog::bind(cx);
    menu_bar::install(cx);
    // What the right-click menu's items do (U18c, U18c2).
    claudius_context_menu::init(cx);
    claudius_context_menu::native::set_host(claudius_context_menu::Host { chat: true }, cx);
    // Outbound link-target routing preference & U18e seam (U18d).
    link_target::init(cx);
    // Each new window opens at the app's zoom (U18a1).
    zoom::init(cx);
}
