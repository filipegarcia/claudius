//! The MCP page (U13a) in the shell's headless window (`TestAppContext`,
//! CoreText) over the fixtures: the nav tile opens it over the active
//! workspace's root, leaving the route unmounts it, "← Chat" goes to the
//! chat, and without data the route keeps its placeholder. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_mcp::McpData;
use claudius_mcp::fixture::{Call, FixtureMcpData};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

struct Ui {
    shell: Entity<Shell>,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext, mcp: Option<FixtureMcpData>) -> Ui {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(ThemeName::Dark), window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    if let Some(mcp) = mcp {
        let data: Arc<dyn McpData> = Arc::new(mcp);
        cx.update(|_, cx| shell.update(cx, |s, cx| s.set_mcp_data(data, cx)));
    }
    let mut ui = Ui { shell, cx };
    ui.settle();
    ui
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &'static str) -> bool {
        self.cx.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        let b = self
            .cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn route(&mut self) -> Route {
        self.cx
            .read(|cx| self.shell.read(cx).state().route().clone())
    }

    fn active_root(&mut self) -> String {
        self.cx.read(|cx| {
            self.shell
                .read(cx)
                .state()
                .active_workspace()
                .map(|w| w.root_path.clone())
                .expect("an active workspace")
        })
    }

    fn mounted_cwd(&mut self) -> Option<String> {
        let screen = self.cx.read(|cx| self.shell.read(cx).mcp_screen());
        screen.and_then(|s| {
            self.cx
                .read(|cx| s.read(cx).page().map(|p| p.cwd().to_owned()))
        })
    }
}

#[test]
fn the_mcp_tile_opens_the_page_over_the_workspace_root() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    let mut ui = open(&mut app, Some(data.clone()));
    assert_eq!(ui.mounted_cwd(), None);
    assert!(data.calls().is_empty());
    ui.click("nav-nav.mcp");
    assert!(matches!(
        ui.route(),
        Route::Workspace {
            page: WorkspacePage::Mcp,
            ..
        }
    ));
    let root = ui.active_root();
    assert_eq!(ui.mounted_cwd(), Some(root.clone()));
    assert!(ui.drawn("mcp-screen"));
    assert!(ui.drawn("mcp-list"));
    assert!(!ui.drawn("placeholder"));
    assert_eq!(
        data.calls()[..2],
        [
            Call::Sessions,
            Call::List {
                cwd: root,
                session: None
            }
        ]
    );
    // "← Chat": the chat, and the page unmounts.
    ui.click("mcp-chat-link");
    assert!(matches!(
        ui.route(),
        Route::Workspace {
            page: WorkspacePage::Chat { .. },
            ..
        }
    ));
    assert_eq!(ui.mounted_cwd(), None);
    assert!(!ui.drawn("mcp-screen"));
}

/// GF70: a connector's "Remove on claude.ai" opens outside, `/plugins` in
/// the app.
#[test]
fn a_connector_s_link_opens_outside_the_app() {
    let mut app = app();
    let data = FixtureMcpData::demo();
    data.set_status(vec![
        json!({"name": "claude.ai Linear", "status": "connected", "scope": "claudeai"}),
        json!({"name": "plugin:demo:srv", "status": "connected", "scope": "user"}),
    ]);
    let mut ui = open(&mut app, Some(data));
    ui.click("nav-nav.mcp");
    let route = ui.route();
    ui.click("mcp-remove-hint-claude.ai Linear");
    assert_eq!(
        ui.cx.opened_url().as_deref(),
        Some("https://claude.ai/customize/connectors")
    );
    assert_eq!(ui.route(), route);
    ui.click("mcp-remove-hint-plugin:demo:srv");
    assert_eq!(ui.route(), Route::Plugins);
}

#[test]
fn without_data_the_route_keeps_its_placeholder() {
    let mut app = app();
    let mut ui = open(&mut app, None);
    ui.click("nav-nav.mcp");
    assert!(ui.drawn("placeholder"));
    assert!(!ui.drawn("mcp-screen"));
}
