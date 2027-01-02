//! The Account route (U14b) in the shell, over the fixtures: `/usage` draws
//! claudius-usage's screen (no placeholder) and mounts it once, its project
//! links and its Chat link go through the shell's history, and leaving the
//! route unmounts the page (coming back fetches again). macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_usage::UsageData;
use claudius_usage::fixture::{Answer, Call, FixtureUsageData};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const W1: &str = "wks_3f2a9c81d0e4";

struct Ui {
    shell: Entity<Shell>,
    usage: FixtureUsageData,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext) -> Ui {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let shell_data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let usage = FixtureUsageData::demo();
    let data: Arc<dyn UsageData> = Arc::new(usage.clone());
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| Shell::new(shell_data, Appearance::Fixed(ThemeName::Dark), window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(2400.)));
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_usage_data(data, cx)));
    let mut ui = Ui { shell, usage, cx };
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

    fn mounted(&mut self) -> bool {
        self.cx.read(|cx| {
            self.shell
                .read(cx)
                .usage_screen()
                .is_some_and(|s| s.read(cx).page().is_some())
        })
    }

    fn mounts(&self) -> usize {
        self.usage.count(|c| *c == Call::Overview)
    }
}

#[test]
fn the_usage_route_draws_the_account_page() {
    let mut app = app();
    let mut ui = open(&mut app);
    // Off the route only the rail's tile asks, for the account in use.
    assert_eq!(ui.usage.calls(), [Call::Accounts]);
    ui.open_url("/usage");
    assert_eq!(ui.route(), Route::Usage);
    assert!(ui.drawn("usage-screen"));
    assert!(ui.drawn("accounts-section"));
    assert!(ui.drawn("spend-overview-body"));
    assert!(!ui.drawn("placeholder"));
    assert_eq!(ui.mounts(), 1);
    // The page's and the tile's, which reads again as the page opens.
    assert_eq!(ui.usage.count(|c| *c == Call::Accounts), 3);
    assert_eq!(ui.usage.count(|c| *c == Call::Sessions), 1);

    // The page fits the content area and scrolls its body under a fixed
    // header (`<main className="… overflow-hidden">`), not the shell's.
    ui.cx.simulate_resize(size(px(1440.), px(900.)));
    ui.settle();
    let screen = ui.cx.debug_bounds("usage-screen").unwrap();
    assert!(screen.size.height <= px(900.), "{:?}", screen.size);
    let header = ui.cx.debug_bounds("usage-refresh").unwrap();
    let section = ui.cx.debug_bounds("accounts-section").unwrap();
    let usage_screen = ui.cx.read(|cx| ui.shell.read(cx).usage_screen().unwrap());
    ui.cx
        .update(|_, cx| usage_screen.update(cx, |s, _| s.scroll_to(300.)));
    ui.settle();
    assert_eq!(ui.cx.debug_bounds("usage-refresh").unwrap(), header);
    let moved = ui.cx.debug_bounds("accounts-section").unwrap();
    assert_eq!(moved.origin.y, section.origin.y - px(300.));
    ui.cx
        .update(|_, cx| usage_screen.update(cx, |s, _| s.scroll_to(0.)));
    ui.cx.simulate_resize(size(px(1440.), px(2400.)));
    ui.settle();

    // A project's link opens its workspace's Cost page.
    ui.click("spend-project-link--Users-demo-src-claudius");
    assert_eq!(
        ui.route(),
        Route::Workspace {
            id: W1.into(),
            page: WorkspacePage::Cost
        }
    );
    assert!(!ui.drawn("usage-screen"));
    assert!(!ui.mounted(), "leaving the route unmounts the page");

    // Back on the route: a new page, every fetch again.
    ui.open_url("/usage");
    assert!(ui.mounted());
    assert_eq!(ui.mounts(), 2);

    // "← Chat" goes to `/` through the shell's history.
    ui.click("usage-back");
    assert!(matches!(
        ui.route(),
        Route::Workspace {
            page: WorkspacePage::Chat { .. },
            ..
        }
    ));
    assert!(!ui.drawn("accounts-section"));
    assert!(!ui.mounted());
}

/// GF131: the rail's Account tile names the account in use, and follows a
/// switch once the page is left; a failed read keeps the name.
#[test]
fn the_account_tile_names_the_account_in_use() {
    use claudius_a11y::probe;
    probe::enable();
    let mut app = app();
    let mut ui = open(&mut app);
    let tile = |ui: &mut Ui| {
        let n = ui.cx.update(|window, _| probe::find(window, "sys-Account"));
        n.expect("the tile").name().unwrap_or_default().to_owned()
    };
    assert_eq!(tile(&mut ui), "Account \u{2014} Personal Max");
    assert!(ui.drawn("systemtile-corner-char"));
    let mut accounts = claudius_usage::fixture::demo_accounts();
    accounts.active_profile_id = Some("acc_51d0e9a2".into());
    ui.usage.set_state(accounts);
    ui.open_url("/usage");
    assert_eq!(tile(&mut ui), "Account \u{2014} Work API");
    ui.usage
        .set_accounts(Some(Answer::Ready(Err("offline".into()))));
    ui.open_url("/settings");
    assert_eq!(tile(&mut ui), "Account \u{2014} Work API");
}
