//! The Account page (U14b) in the shell, over the engine in this process (a
//! temporary HOME and config dir, the fake CLI, the updater off): a fresh
//! machine has no profiles and no spend; the Add form's
//! pasted key writes a fake `api-key` profile into the temporary
//! `<HOME>/.claude/.claudius/accounts.json` and makes it active (its info
//! shows), Delete and its confirm remove it from the file, Refresh asks
//! again, and the routes' refusals reach the page as the TS reads them.
//! Never a real account: the store must be under the temporary root before
//! anything is written, the key is a fake, and no OAuth flow is started.
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use claudius_usage::page::{Mutation, UsagePage};
use claudius_usage::types::{AccountKind, AddAccountInput};
use claudius_usage::view::Slot;
use claudius_usage::{TransportUsageData, UsageData};
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::Value;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(sel(selector)).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers over the shell's Account page (the engine
/// works on its own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&UsagePage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).usage_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn on_disk(file: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

#[test]
fn the_account_page_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Usage"]);
    // Before anything can write: the store is the temporary HOME's.
    assert!(
        std::env::var_os("CLAUDIUS_ACCOUNTS_DIR").is_none(),
        "CLAUDIUS_ACCOUNTS_DIR would point the store at a real directory"
    );
    let store_dir = claudius_core::accounts::accounts_dir();
    assert!(
        Path::new(&store_dir).starts_with(w.root.path()),
        "the accounts store {store_dir} isn't under the test's root"
    );
    let file = Path::new(&store_dir).join("accounts.json");
    assert!(!file.exists());

    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(2400.)));
    // As main.rs does: the live Account data over the engine's transport.
    let usage = Arc::new(TransportUsageData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let usage_data: Arc<dyn UsageData> = usage.clone();
    shell.update(cx, |s, cx| s.set_usage_data(usage_data, cx));
    let t0 = Instant::now();
    loop {
        settle(cx);
        if cx.read(|cx| shell.read(cx).state().active_workspace().is_some()) {
            break;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for the workspace");
        std::thread::sleep(Duration::from_millis(20));
    }
    shell.update(cx, |s, cx| s.navigate(Route::Usage, cx));

    // ── a fresh machine: no profiles, no session, no spend
    let p = wait(cx, &shell, "the first answers", |_, p| {
        let p = p?;
        (p.accounts.is_some() && !p.loading && !p.overview.loading).then(|| p.clone())
    });
    assert!(p.profiles().is_empty());
    assert_eq!(p.active_id(), None);
    assert_eq!(p.accounts_error, None);
    // The shell's chat tab may have a live session (the fake CLI): then the
    // section describes it, else it asks for one.
    match &p.session {
        Some(first) => {
            assert!(first["id"].is_string(), "{first}");
            assert!(p.account.is_some() || p.account_error.is_some());
            assert!(drawn(cx, "usage-account-rows"));
        }
        None => {
            assert!(p.account.is_none());
            assert!(drawn(cx, "usage-account-empty"));
        }
    }
    assert_eq!(p.overview.error, None);
    let o = p.overview.data.as_ref().expect("the overview");
    assert!(o.projects.is_empty() && o.accounts.is_empty() && o.days.is_empty());
    assert_eq!(o.total_usd, 0.0);
    assert!(drawn(cx, "accounts-empty"));
    assert!(drawn(cx, "spend-overview-body"));
    assert!(!file.exists(), "a read writes nothing");

    // ── add a fake API key through the form
    click(cx, "accounts-add-btn");
    click(cx, "account-add-kind");
    click(cx, "account-add-kind-api-key");
    assert!(drawn(cx, "account-paste-form"));
    let screen = cx.read(|cx| shell.read(cx).usage_screen()).unwrap();
    cx.update(|window, cx| {
        screen.update(cx, |s, cx| {
            s.fill(Slot::Label, "Live test key", window, cx);
            s.fill(Slot::SecretApi, "fake-key-for-tests-0000", window, cx);
        })
    });
    settle(cx);
    click(cx, "account-add-submit");
    let p = wait(cx, &shell, "the new profile", |_, p| {
        let p = p?;
        (p.profiles().len() == 1 && !p.adding).then(|| p.clone())
    });
    let added = p.profiles()[0].clone();
    assert_eq!(added.label, "Live test key");
    assert_eq!(added.kind, "api-key");
    assert_eq!(added.secret_preview, "\u{2026}0000");
    assert_eq!(p.form.error, None);
    let disk = on_disk(&file);
    assert_eq!(disk["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(disk["profiles"][0]["id"], added.id.as_str());
    assert_eq!(disk["profiles"][0]["label"], "Live test key");
    assert_eq!(disk["profiles"][0]["kind"], "api-key");
    assert_eq!(disk["activeProfileId"], Value::from(p.active_id()));
    assert!(drawn(cx, &format!("account-row-{}", added.id)));
    // The first profile is the active one: its info over the (absent)
    // session's, without a network call (an API key isn't looked up).
    assert_eq!(p.active_id(), Some(added.id.as_str()));
    let p = wait(cx, &shell, "the active profile's info", |_, p| {
        let p = p?;
        p.from_profile().is_some().then(|| p.clone())
    });
    let fp = p.from_profile().unwrap();
    assert_eq!(
        (fp.label.as_str(), fp.kind.as_str()),
        ("Live test key", "api-key")
    );
    assert_eq!(
        p.account.as_ref().unwrap().api_key_source.as_deref(),
        Some("account-switcher")
    );
    assert!(drawn(cx, "usage-active-profile"));
    assert!(drawn(cx, "usage-account-rows"));
    assert!(p.auto_rotate_disabled());

    // ── Refresh: everything again, nothing written
    let before = std::fs::read_to_string(&file).unwrap();
    click(cx, "usage-refresh");
    wait(cx, &shell, "the refresh", |_, p| {
        let p = p?;
        (p.refetch == 1 && !p.loading && !p.overview.loading).then_some(())
    });
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);

    // ── delete: confirm, then the profile is gone from the file
    click(cx, &format!("account-delete-{}", added.id));
    assert!(drawn(cx, "accounts-confirm"));
    click(cx, "accounts-confirm-ok");
    wait(cx, &shell, "the removal", |cx, p| {
        let p = p?;
        (p.profiles().is_empty() && p.pending_id.is_none() && drawn(cx, "accounts-empty"))
            .then_some(())
    });
    let disk = on_disk(&file);
    assert!(disk["profiles"].as_array().unwrap().is_empty());
    assert_eq!(disk["activeProfileId"], Value::Null);

    // ── the routes' refusals, as the page reads them
    let rt = w.backend.handle();
    assert_eq!(
        rt.block_on(usage.switch("acc_missing")),
        Mutation::Refused("profile not found".into())
    );
    assert_eq!(
        rt.block_on(usage.delete("")),
        Mutation::Refused("id required".into())
    );
    let no_secret = AddAccountInput {
        label: "x".into(),
        kind: AccountKind::ApiKey,
        secret: Some(String::new()),
        bedrock: None,
    };
    assert_eq!(
        rt.block_on(usage.add(&no_secret)),
        Err("label, kind, secret required".into())
    );
    assert_eq!(rt.block_on(usage.profile("acc_missing", false)), Ok(None));
    assert_eq!(
        rt.block_on(usage.account("no-such-session")),
        Err("session not found".into())
    );
    assert!(on_disk(&file)["profiles"].as_array().unwrap().is_empty());

    // ── leaving unmounts the page
    shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
    settle(cx);
    assert!(cx.read(|cx| {
        shell
            .read(cx)
            .usage_screen()
            .unwrap()
            .read(cx)
            .page()
            .is_none()
    }));
    assert!(!drawn(cx, "usage-screen"));

    w.shutdown();
}
