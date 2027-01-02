//! GF149: the session cap reached while the window is covered, over the
//! engine in this process (a temporary HOME, the fake CLI): macOS draws no
//! frame then, and the breach is audited all the same, once. macOS (the
//! CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use claudius_transport::Request;
use gpui::{Entity, TestAppContext, TestDispatcher, VisualTestContext, WindowVisibility, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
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

/// Settles until `f` answers, the engine working on its own threads.
fn wait<T>(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = f(cx) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn chat(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<Arc<ChatState>> {
    cx.read(|cx| shell.read(cx).live_chat().map(|c| c.state()))
}

#[test]
fn a_covered_window_records_the_breach() {
    let w = world(test_bins::fake_claude(), &["Alpha", "Beta"]);
    let ws = w.workspaces[0].id.clone();
    let cwd = w.workspaces[0].root_path.clone();
    let page = w.data.page(&ws);
    let url = claudius_app::limits::limits_url(&cwd).unwrap();
    let limits = |req: Request| -> Value {
        let t = page.clone();
        let res = w
            .backend
            .handle()
            .block_on(async move { t.fetch(req).await })
            .unwrap();
        assert_eq!(res.status, 200, "{}", res.text());
        serde_json::from_str(&res.text()).unwrap()
    };
    // The project's session cap, set as Settings → Limits sets it.
    limits(Request::new("PUT", url.clone()).json(r#"{"sessionUsd":0.5}"#));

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
    cx.simulate_resize(size(px(1440.), px(900.)));

    let sid = wait(cx, "the boot's session, ready", |cx| {
        let st = chat(&shell, cx)?;
        (st.ready && !st.pending).then(|| st.session_id.clone())?
    });
    // The hook's GET answered: a cap, nothing spent, no banner.
    wait(cx, "the limits", |cx| {
        let s = cx.read(|cx| shell.read(cx).limits_state().0.clone());
        (s["limits"]["sessionUsd"] == json!(0.5)).then_some(())
    });
    assert!(cx.debug_bounds("cap-breach-banner").is_none());

    // Another workspace's chat starts without them (GF397), and they are
    // read again on the way back.
    let other = Route::chat(&w.workspaces[1].id);
    shell.update(cx, |s, cx| s.navigate(other, cx));
    let kept = cx.read(|cx| shell.read(cx).limits_state().0.clone());
    assert_eq!(kept, Value::Null);
    wait(cx, "the other chat", |cx| {
        let st = chat(&shell, cx)?;
        (st.ready && st.session_id.as_deref() != Some(sid.as_str())).then_some(())
    });
    shell.update(cx, |s, cx| s.navigate(Route::chat(&ws), cx));
    wait(cx, "the first chat and its limits again", |cx| {
        let st = chat(&shell, cx)?;
        let s = cx.read(|cx| shell.read(cx).limits_state().0.clone());
        let here = st.ready && st.session_id.as_deref() == Some(sid.as_str());
        (here && s["limits"]["sessionUsd"] == json!(0.5)).then_some(())
    });

    // Covered from here on: no frame. `skip_drawing` leaves an empty one
    // where a real window keeps its last, so once the shell has taken the
    // focus lost with it, nothing may hold the focus: the composer looks a
    // focused element up in the frame.
    cx.skip_drawing();
    cx.simulate_visibility_change(WindowVisibility::Hidden);
    cx.run_until_parked();
    cx.update(|window, cx| window.blur(cx));
    w.input(
        &ws,
        &sid,
        r#"script:{"steps":[{"$text":"spent"}],"result":{"total_cost_usd":0.75}}"#,
    );
    let t0 = Instant::now();
    let st = loop {
        cx.run_until_parked();
        let st = limits(Request::get(url.clone()));
        if st["audit"].as_array().is_some_and(|a| !a.is_empty()) {
            break st;
        }
        assert!(
            t0.elapsed() < LIMIT,
            "timed out waiting for the breach audit"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    cx.run_until_parked();
    let ev = &st["audit"][0];
    assert_eq!(
        (&ev["kind"], &ev["target"], &ev["spentUsd"]),
        (&json!("breach"), &json!(sid), &json!(0.75))
    );
    let st = limits(Request::get(url));
    assert_eq!(st["audit"].as_array().map(Vec::len), Some(1));
    w.shutdown();
}
