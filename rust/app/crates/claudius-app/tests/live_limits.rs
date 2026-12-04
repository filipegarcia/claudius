//! The session cost cap over the live chat (U07g), in a headless GPUI
//! window over the engine in this process (a temporary HOME, the fake
//! CLI): with `/api/limits`' session cap under what the session spent, the
//! banner shows over the composer, the breach is audited once and Enter
//! sends nothing; "Continue (override)" sets the server's override for
//! today, audits it, and the prompt then goes out. macOS (the CoreText
//! text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::state::ChatState;
use claudius_gpui_theme::ThemeName;
use claudius_transport::Request;
use gpui::{
    Entity, Focusable as _, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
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

fn transcript_has(st: &ChatState, text: &str) -> bool {
    format!("{:?}", st.messages).contains(text)
}

fn send_disabled(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.read(|cx| shell.read(cx).composer().unwrap().read(cx).send_disabled())
}

fn box_text(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        shell
            .read(cx)
            .composer()
            .unwrap()
            .read(cx)
            .model()
            .value()
            .to_owned()
    })
}

#[test]
fn the_cap_pauses_the_live_chat_until_the_override() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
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
    assert!(!send_disabled(&shell, cx));

    // A turn that costs 0.75: over the cap.
    cx.simulate_input(r#"script:{"steps":[{"$text":"spent"}],"result":{"total_cost_usd":0.75}}"#);
    cx.simulate_keystrokes("enter");
    wait(cx, "the banner", |cx| {
        cx.debug_bounds("cap-breach-banner").map(|_| ())
    });
    let facts = cx.read(|cx| shell.read(cx).cap_facts().cloned()).unwrap();
    assert_eq!((facts.cap_usd(), facts.spent_usd()), (0.5, 0.75));
    assert!(send_disabled(&shell, cx));
    // The breach's audit reached the store.
    let st = wait(cx, "the breach audit", |cx| {
        settle(cx);
        let st = limits(Request::get(url.clone()));
        (st["audit"].as_array()?.len() == 1).then_some(st)
    });
    let ev = &st["audit"][0];
    assert_eq!(
        (&ev["kind"], &ev["target"], &ev["capUsd"], &ev["spentUsd"]),
        (&json!("breach"), &json!(sid), &json!(0.5), &json!(0.75))
    );

    // Enter sends nothing while paused: the text stays in the box.
    wait(cx, "the turn over", |cx| {
        (!chat(&shell, cx)?.pending).then_some(())
    });
    cx.simulate_input("after the cap");
    cx.simulate_keystrokes("enter");
    for _ in 0..10 {
        settle(cx);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(box_text(&shell, cx), "after the cap");
    assert!(!w.stdin_log().contains("after the cap"));

    // The override: the server keeps it for today; the cap lifts.
    let b = cx
        .debug_bounds("cap-breach-override")
        .expect("the override");
    cx.simulate_click(b.center(), Modifiers::none());
    wait(cx, "the cap lifted", |cx| {
        cx.debug_bounds("cap-breach-banner").is_none().then_some(())
    });
    assert!(!send_disabled(&shell, cx));
    let st = wait(cx, "the override's audit", |cx| {
        settle(cx);
        let st = limits(Request::get(url.clone()));
        (st["audit"].as_array()?.len() == 2).then_some(st)
    });
    let key = format!("session:{sid}:{}", claudius_core::limits_store::today_key());
    assert_eq!(st["overrides"], json!({ key: true }));
    let ev = &st["audit"][1];
    assert_eq!(ev["kind"], "override");
    assert_eq!(
        ev["overrideDay"],
        json!(claudius_core::limits_store::today_key())
    );

    // Now Enter sends (from the box: the click left it, as the button
    // takes focus in the browser).
    assert_eq!(box_text(&shell, cx), "after the cap");
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().unwrap();
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.simulate_keystrokes("enter");
    wait(cx, "the echo", |cx| {
        let st = chat(&shell, cx)?;
        (transcript_has(&st, "echo:after the cap") && !st.pending).then_some(())
    });

    w.shutdown();
}
