//! Document loads (U21p6b5) renew the window's page as `AssignUrl` does:
//! - Long-context Restart (`window.location.reload()`) remounts the chat
//!   and the composer and renews `TabPage.load` (`tab.reload()`, U04f)
//!   even while staying on the same chat route.
//! - A scheduled-run notification (`Jump::Path`, `window.location.assign`)
//!   renews `TabPage.load` and remounts the composer (`page_gone()`, U07o).
//! - A community toast (`window.location.href = "/community"`) renews
//!   `TabPage.load` and remounts the composer (`page_gone()`, U07o).
//!
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::chat::LiveChat;
use claudius_app::data::ShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::boot_guard::BOOT_MARKER_KEY;
use claudius_gpui_theme::ThemeName;
use claudius_notifications::fixture::{FixtureNotificationsData, row as notif_row};
use claudius_os_notifications::OsDelivery;
use claudius_os_notifications::fake::RecordingDesktop;
use claudius_transport::Request;
use gpui::{
    Entity, Focusable as _, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);
const NOW: f64 = 1_760_000_000_000.0;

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

fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&Shell) -> Option<T>,
) -> T {
    let deadline = Instant::now() + LIMIT;
    loop {
        settle(cx);
        if let Some(v) = cx.read(|cx| f(shell.read(cx))) {
            return v;
        }
        if Instant::now() >= deadline {
            let seen = cx.read(|cx| {
                let s = shell.read(cx);
                let chat = s.live_chat().map(|c| {
                    let st = c.state();
                    (
                        c.workspace_id().to_owned(),
                        st.session_id.clone(),
                        st.ready,
                        st.replaying,
                        st.page_load,
                    )
                });
                format!("route={:?} chat={chat:?}", s.state().route())
            });
            panic!("timed out waiting for {what}: {seen}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_for<T>(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let deadline = Instant::now() + LIMIT;
    loop {
        settle(cx);
        if let Some(v) = f(cx) {
            return v;
        }
        if Instant::now() >= deadline {
            panic!("timed out waiting for {what}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn mounted(shell: &Shell, ws: &str, old: Option<&LiveChat>) -> Option<(LiveChat, String)> {
    let chat = shell.live_chat()?;
    let st = chat.state();
    let id = st.session_id.clone().filter(|id| !id.is_empty())?;
    let fresh = old.is_none_or(|o| !o.ptr_eq(chat));
    // The session binds before the 500 ms URL writer replaces this
    // history entry. Leave each chat only once Back/Forward can resume
    // that exact session, independent of the current open tab.
    let route = Route::page(
        ws,
        WorkspacePage::Chat {
            session: Some(id.clone()),
        },
    );
    (fresh
        && chat.workspace_id() == ws
        && st.ready
        && !st.replaying
        && shell.state().route() == &route)
        .then(|| (chat.clone(), id))
}

fn type_draft(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
}

fn toast(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let c = shell.read(cx).composer()?;
        c.read(cx).toast().map(str::to_owned)
    })
}

fn stored_draft(w: &world::World, ws: &str, id: &str) -> String {
    let page = w.data.page(ws);
    let url = format!("/api/sessions/{id}/prompt-draft");
    let res = w
        .backend
        .handle()
        .block_on(async move { page.fetch(Request::get(url)).await })
        .unwrap();
    assert_eq!(res.status, 200);
    let v: serde_json::Value = serde_json::from_slice(&res.body).unwrap();
    v["text"].as_str().unwrap_or_default().to_owned()
}

fn marker(id: &str, load: f64) -> String {
    serde_json::json!({ "id": id, "at": claudius_core::now_ms(), "load": load }).to_string()
}

#[test]
fn document_loads_renew_the_page_and_remount_chat_and_composer() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let w1 = w.workspaces[0].clone();
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(
            data,
            Appearance::Fixed(ThemeName::Dark),
            LocalStore::in_memory(),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));

    let mut run = notif_row(
        "n-run",
        &w1.id,
        None,
        "scheduled_run_finished",
        "Scheduled run finished",
        None,
        NOW,
    );
    run.job_id = Some("job-1".into());
    run.run_id = Some("run-1".into());

    let delivery = Arc::new(OsDelivery::new(Arc::new(RecordingDesktop::new()), "run"));
    let notifications = Arc::new(FixtureNotificationsData::new(vec![run.clone()]));
    shell.update(cx, |s, cx| {
        s.set_os_delivery(delivery, cx);
        s.set_notifications_data(notifications, cx);
    });
    settle(cx);

    // ── initial mount on w1's chat
    let (m1, s1) = wait(cx, &shell, "the first mount", |s| mounted(s, &w1.id, None));
    let load1 = m1.state().page_load;
    wait_for(cx, "composer bound to s1", |cx| {
        cx.read(|cx| {
            let c = shell.read(cx).composer()?;
            (c.read(cx).model().session_id() == Some(s1.as_str())).then_some(())
        })
    });

    // ── 1. Long-context Restart on the SAME route: remounts the chat and
    // composer, flushes the pending draft, and renews TabPage.load.
    let route_before = cx.read(|cx| shell.read(cx).state().route().clone());
    let composer = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    composer.update(cx, |v, cx| v.show_toast("before restart", cx));
    type_draft(&shell, cx, "draft before restart");
    assert_eq!(toast(&shell, cx).as_deref(), Some("before restart"));

    shell.update(cx, |s, cx| s.restart_from_long_context(cx));
    let (m2, s2) = wait(cx, &shell, "remounted chat after restart", |s| {
        mounted(s, &w1.id, Some(&m1))
    });
    let load2 = m2.state().page_load;
    assert_eq!(s2, s1, "restart resumes the same session");
    assert!(
        load2 > load1,
        "restart renews TabPage.load: {load2} after {load1}"
    );
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        route_before,
        "route stays on the same chat route"
    );
    assert_eq!(
        toast(&shell, cx),
        None,
        "composer remounted (toast cleared)"
    );
    wait_for(cx, "draft flushed on restart", |_| {
        (stored_draft(&w, &w1.id, &s1) == "draft before restart").then_some(())
    });

    // ── 2. Scheduled-run notification (Jump::Path): renews TabPage.load
    // and remounts the composer.
    let composer = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    composer.update(cx, |v, cx| v.show_toast("before run jump", cx));
    assert_eq!(toast(&shell, cx).as_deref(), Some("before run jump"));

    shell.update(cx, |s, cx| {
        let center = s.notification_center().expect("the center");
        center.update(cx, |c, cx| c.jump(&run, cx));
    });
    settle(cx);
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(
            s.state().route(),
            &Route::page(
                &w1.id,
                WorkspacePage::Schedule {
                    job: Some("job-1".into()),
                    run: Some("run-1".into()),
                }
            )
        );
        assert!(s.live_chat().is_none(), "chat unmounted on Schedule");
        // Plant an unrendered boot marker from load2: because Jump::Path
        // called tab.reload(), returning to Chat is a new page load and the
        // boot guard skips s1.
        s.tab_store().set(BOOT_MARKER_KEY, &marker(&s1, load2));
    });
    assert_eq!(toast(&shell, cx), None, "composer remounted on run jump");

    click(cx, "nav-nav.chat");
    let (m3, s3) = wait(cx, &shell, "chat mounted after run jump", |s| {
        let (c, id) = mounted(s, &w1.id, Some(&m2))?;
        (id != s1 && c.state().skipped_boot_session().as_deref() == Some(s1.as_str()))
            .then_some((c, id))
    });
    let load3 = m3.state().page_load;
    assert!(
        load3 > load2,
        "scheduled-run notification renewed TabPage.load: {load3} after {load2}"
    );
    // Clear the skipped marker before testing the community toast.
    cx.read(|cx| shell.read(cx).tab_store().remove(BOOT_MARKER_KEY));

    // ── 3. Community toast (window.location.href = "/community"): renews
    // TabPage.load and remounts the composer.
    let composer = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    composer.update(cx, |v, cx| v.show_toast("before community toast", cx));
    assert_eq!(toast(&shell, cx).as_deref(), Some("before community toast"));

    shell.update(cx, |s, cx| {
        s.os_notification_clicked("community:live-1", cx);
    });
    settle(cx);
    cx.read(|cx| {
        let s = shell.read(cx);
        assert_eq!(s.state().route(), &Route::Community);
        assert!(s.live_chat().is_none(), "chat unmounted on Community");
        // Plant an unrendered boot marker from load3: returning to w1's Chat
        // (same workspace, so tab.visit does NOT set due) still sees a new
        // page load because the community toast called tab.reload().
        s.tab_store().set(BOOT_MARKER_KEY, &marker(&s3, load3));
    });
    assert_eq!(
        toast(&shell, cx),
        None,
        "composer remounted on community toast"
    );

    let w1_chat = Route::page(&w1.id, WorkspacePage::Chat { session: None });
    shell.update(cx, |s, cx| s.navigate(w1_chat, cx));
    let (m4, s4) = wait(cx, &shell, "chat mounted after community toast", |s| {
        let (c, id) = mounted(s, &w1.id, Some(&m3))?;
        (id != s3 && c.state().skipped_boot_session().as_deref() == Some(s3.as_str()))
            .then_some((c, id))
    });
    let load4 = m4.state().page_load;
    assert_ne!(s4, s3);
    assert!(
        load4 > load3,
        "community toast renewed TabPage.load: {load4} after {load3}"
    );
    cx.read(|cx| shell.read(cx).tab_store().remove(BOOT_MARKER_KEY));

    // ── 4a. Same-document Back/Forward (U21p6i7): navigating to Git and
    // Back stays client-side — TabPage.load is unchanged, so a boot marker
    // from load4 is NOT treated as an earlier page load.
    click(cx, "nav-nav.git");
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        Route::page(&w1.id, WorkspacePage::Git)
    );
    cx.read(|cx| {
        shell
            .read(cx)
            .tab_store()
            .set(BOOT_MARKER_KEY, &marker(&s4, load4));
    });
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
    let (m5, s5) = wait(cx, &shell, "chat mounted after same-doc back", |s| {
        mounted(s, &w1.id, Some(&m4))
    });
    assert_eq!(s5, s4, "same-document Back does not skip s4");
    assert_eq!(
        m5.state().page_load,
        load4,
        "same-document Back keeps TabPage.load unchanged"
    );
    cx.read(|cx| shell.read(cx).tab_store().remove(BOOT_MARKER_KEY));

    // ── 4b. Cross-document Back and Forward (U21p6i7): crossing back over the
    // community toast's document load (doc_after_toast -> doc_before_toast)
    // renews TabPage.load and remounts the chat (boot guard skips s3).
    // History right now ends with:
    //   [..., w1 Chat (before toast, doc A), Community (toast, doc B), w1 Chat (doc B)]
    // Back once lands on Community (same doc B).
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        Route::Community
    );
    // Plant an unrendered boot marker for s3 (the session on the pre-toast
    // Chat entry) from load4: the next Back crosses doc B -> doc A, which
    // triggers a document load (tab.reload() + page_gone()) so TabPage.load
    // renews and the boot guard skips s3.
    cx.read(|cx| {
        shell
            .read(cx)
            .tab_store()
            .set(BOOT_MARKER_KEY, &marker(&s3, load4));
    });
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.back()));
    let (m6, s6) = wait(cx, &shell, "chat mounted after cross-doc back", |s| {
        let (c, id) = mounted(s, &w1.id, Some(&m5))?;
        (id != s3 && c.state().skipped_boot_session().as_deref() == Some(s3.as_str()))
            .then_some((c, id))
    });
    let load6 = m6.state().page_load;
    assert_ne!(s6, s3);
    assert!(
        load6 > load4,
        "cross-document Back renewed TabPage.load: {load6} after {load4}"
    );
    assert_eq!(
        toast(&shell, cx),
        None,
        "cross-document Back remounted the composer"
    );

    // Forward across doc A -> doc B (to Community, then w1 Chat) renews
    // TabPage.load again.
    cx.read(|cx| shell.read(cx).tab_store().remove(BOOT_MARKER_KEY));
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.forward()));
    settle(cx);
    assert_eq!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        Route::Community
    );
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.forward()));
    let (m7, s7) = wait(cx, &shell, "chat mounted after cross-doc forward", |s| {
        mounted(s, &w1.id, Some(&m6))
    });
    assert_eq!(s7, s4, "Forward restores the post-toast session");
    assert!(
        m7.state().page_load > load6,
        "cross-document Forward renewed TabPage.load: {} after {load6}",
        m7.state().page_load
    );

    w.shutdown();
}
