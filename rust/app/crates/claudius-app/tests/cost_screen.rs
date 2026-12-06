//! The Cost route (U14a) in the shell: `/<ws>/cost` draws claudius-cost's
//! screen over the workspace's `rootPath` (no placeholder), its Chat link
//! goes through the shell's history, and leaving the route unmounts the
//! page. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_cost::CostData;
use claudius_cost::fixture::{Call, FixtureCostData};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";

struct Ui {
    shell: Entity<Shell>,
    cost: FixtureCostData,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext) -> Ui {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let cost = FixtureCostData::demo();
    let data: Arc<dyn CostData> = Arc::new(cost.clone());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(ThemeName::Dark), window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_cost_data(data, cx)));
    let mut ui = Ui { shell, cost, cx };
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

    fn open_url(&mut self, url: &str) {
        let shell = self.shell.clone();
        self.cx
            .update(|_, cx| shell.update(cx, |s, cx| s.open_url(url, cx)));
        self.settle();
    }

    fn route(&mut self) -> Route {
        self.cx
            .read(|cx| self.shell.read(cx).state().route().clone())
    }
}

#[test]
fn the_cost_route_draws_the_cost_page() {
    let mut app = app();
    let mut ui = open(&mut app);
    assert!(ui.cost.calls().is_empty(), "nothing asked off the route");
    ui.open_url(&format!("/{W1}/cost"));
    assert_eq!(
        ui.route(),
        Route::Workspace {
            id: W1.into(),
            page: WorkspacePage::Cost
        }
    );
    assert!(ui.drawn("cost-screen"));
    assert!(ui.drawn("cost-tile-total"));
    assert!(!ui.drawn("placeholder"));
    let root = ui.cx.read(|cx| {
        ui.shell
            .read(cx)
            .state()
            .workspaces()
            .iter()
            .find(|w| w.id == W1)
            .map(|w| w.root_path.clone())
            .expect("W1")
    });
    assert_eq!(
        ui.cost.calls(),
        vec![
            Call::Cost(root.clone()),
            Call::PriceStatus,
            Call::Loops(root)
        ]
    );
    // "← Chat" goes to `/` through the shell's history.
    let b = ui.cx.debug_bounds("cost-back").expect("the Chat link");
    ui.cx.simulate_click(b.center(), Modifiers::none());
    ui.settle();
    assert!(matches!(
        ui.route(),
        Route::Workspace {
            page: WorkspacePage::Chat { .. },
            ..
        }
    ));
    assert!(!ui.drawn("cost-tile-total"));
    let page_gone = ui.cx.read(|cx| {
        ui.shell
            .read(cx)
            .cost_screen()
            .is_some_and(|s| s.read(cx).page().is_none())
    });
    assert!(page_gone, "leaving the route unmounts the page");
}
