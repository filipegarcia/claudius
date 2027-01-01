//! The chat route's banners and `/export` over the engine in this process
//! (a temporary HOME, the fake CLI), in a headless GPUI window (U04j,
//! U07j, U07i): `/export` of a real session saves, byte for byte, the file
//! the route returns under its `Content-Disposition` name; the status
//! line's Clear asks first (the session has messages), makes a session
//! that remembers this one and closes this one's tab; the cleared-from
//! banner's Rewind goes back to it (the chat mounts anew there); after
//! `/clear` its × forgets it; a boot the guard skips shows the
//! skipped-session notice, whose × hides it and whose "Open anyway" loads
//! the page at the skipped session, which resumes. The Rewind's push
//! through `RootPage` and the page load each remount the composer (U07o):
//! the draft still debouncing reaches its session's stored draft, the
//! toast goes. That page load also stops a Workspace page save the route
//! left in flight (U21p6b4, U21p6b6): its PATCH never goes out. macOS
//! (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "support/sessions_seed.rs"]
mod sessions_seed;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use claudius_app::chat::LiveChat;
use claudius_app::chat_banners::CLEAR_CONFIRM;
use claudius_app::data::ShellData;
use claudius_app::download::{Downloaded, SaveTo};
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::sessions::live::attachment_filename;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_client::boot_guard::BOOT_MARKER_KEY;
use claudius_gpui_theme::ThemeName;
use claudius_transport::{CookieJar, Request};
use claudius_workspace_page::page::{Field, MoveReply};
use claudius_workspace_page::{TransportWorkspacePageData, WorkspacePageData};
use claudius_workspaces_ui::WorkspacesData;
use claudius_workspaces_ui::view::move_sessions::MoveAnswer;
use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};
use gpui::{
    Entity, Focusable as _, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use world::world_with;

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

fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = f(cx) {
            return v;
        }
        if t0.elapsed() >= LIMIT {
            let seen = cx.read(|cx| {
                let s = shell.read(cx);
                let chat = s.live_chat().map(|c| {
                    let st = c.state();
                    (
                        c.workspace_id().to_owned(),
                        st.session_id.clone(),
                        st.ready,
                        st.replaying,
                        st.skipped_boot.clone(),
                    )
                });
                format!(
                    "route {:?}, chat {chat:?}, downloads {:?}",
                    s.state().route(),
                    s.downloads()
                )
            });
            panic!("timed out waiting for {what}: {seen}");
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

/// The mounted chat once it is in `ws`, bound, booted, replayed and idle,
/// and not `old`.
fn mounted(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    ws: &str,
    old: Option<&LiveChat>,
) -> Option<(LiveChat, String)> {
    cx.read(|cx| {
        let chat = shell.read(cx).live_chat()?;
        let st = chat.state();
        let id = st.session_id.clone().filter(|id| !id.is_empty())?;
        let fresh = old.is_none_or(|o| !o.ptr_eq(chat));
        (fresh && chat.workspace_id() == ws && st.ready && !st.replaying && !st.pending)
            .then(|| (chat.clone(), id))
    })
}

/// Types `text` and presses Send.
fn send(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input(text);
    settle(cx);
    let c = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
}

/// Types `text` into the composer, not sent (its draft debounces: the
/// test's clock stands still).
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

fn box_text(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        let c = shell.read(cx).composer().expect("the composer");
        c.read(cx).model().value().to_owned()
    })
}

/// The session's stored draft text (`GET /api/sessions/<id>/prompt-draft`).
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

fn toast(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let c = shell.read(cx).composer()?;
        c.read(cx).toast().map(str::to_owned)
    })
}

/// The composer on `id`, with its cleared-from.
fn composer_on(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    id: &str,
) -> Option<Option<String>> {
    cx.read(|cx| {
        let c = shell.read(cx).composer()?;
        let m = c.read(cx).model();
        (m.session_id() == Some(id)).then(|| m.cleared_from(id))
    })
}

fn live(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> LiveChat {
    cx.read(|cx| shell.read(cx).live_chat().cloned())
        .expect("a live chat")
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

/// The marker `markBootAttempt` leaves for `id` on page load `load`.
fn marker(id: &str, load: f64) -> String {
    serde_json::json!({ "id": id, "at": claudius_core::now_ms(), "load": load }).to_string()
}

/// The Workspace page's requests over the engine, except the move: it
/// answers ok (nothing moved, no request) once the test opens its gate, so
/// the save stays in flight as long as the test needs.
struct HeldMove {
    inner: TransportWorkspacePageData,
    gate: Mutex<Option<oneshot::Receiver<()>>>,
}

impl WorkspacePageData for HeldMove {
    fn workspaces(&self) -> Arc<dyn WorkspacesData> {
        self.inner.workspaces()
    }

    fn move_sessions(&self, _id: &str, _to: &str) -> BoxFuture<'static, MoveReply> {
        let gate = self.gate.lock().unwrap().take();
        async move {
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            MoveReply::Answered {
                ok: true,
                status: 200,
                body: serde_json::json!({ "moved": 0 }),
            }
        }
        .boxed()
    }

    fn read_by_kind(&self, workspace_id: &str, kind: &str) -> BoxFuture<'static, ()> {
        self.inner.read_by_kind(workspace_id, kind)
    }
}

/// `ws`'s entry in the engine's `GET /api/workspaces`.
fn stored_workspace(w: &world::World, ws: &str) -> serde_json::Value {
    let page = w.data.page(ws);
    let res = w
        .backend
        .handle()
        .block_on(async move { page.fetch(Request::get("/api/workspaces")).await })
        .unwrap();
    assert_eq!(res.status, 200);
    let v: serde_json::Value = serde_json::from_slice(&res.body).unwrap();
    v["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == ws)
        .cloned()
        .unwrap()
}

#[test]
fn the_banners_and_export_over_the_live_chat() {
    // The CLI's transcripts under `<HOME>/.claude/projects`, where the
    // export reads them.
    let w = world_with(test_bins::fake_claude(), &["Alpha", "Beta"], true);
    let (w1, w2) = (w.workspaces[0].clone(), w.workspaces[1].clone());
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
    let downloads = w.root.path().join("downloads");
    std::fs::create_dir(&downloads).unwrap();
    shell.update(cx, |s, _| s.set_save_to(SaveTo::Dir(downloads.clone())));

    let (m1, s1) = wait(cx, &shell, "the boot's session", |cx| {
        mounted(&shell, cx, &w1.id, None)
    });
    wait(cx, &shell, "the composer on it", |cx| {
        composer_on(&shell, cx, &s1)
    });
    // A turn whose script writes the session's transcript as the real CLI
    // does (the fake writes none of its own), then answers.
    let dir = sessions_seed::project_dir(&w1.root_path);
    let spec = sessions_seed::Spec {
        branch: "main",
        turns: &[("hello there", "General Kenobi \u{2014} \u{1F44B}")],
        ago: Duration::ZERO,
    };
    let (text, _) = sessions_seed::transcript(&w1.root_path, 0, &spec);
    let script = serde_json::json!({
        "steps": [
            {"$fs": ["mkdir", dir.display().to_string()]},
            {"$fs": ["write", dir.join("$SESSION_ID.jsonl").display().to_string(), text]},
            {"$text": "General Kenobi"},
        ],
        "result": "done",
    });
    w.input(&w1.id, &s1, &format!("script:{script}"));
    wait(cx, &shell, "the turn", |cx| {
        let st = live(&shell, cx).state();
        let file = dir.join(format!("{s1}.jsonl"));
        (format!("{:?}", st.messages).contains("General Kenobi") && !st.pending && file.is_file())
            .then_some(())
    });

    // ── `/export`: the route's file, byte for byte, under its name
    send(&shell, cx, "/export");
    let url = format!("/api/sessions/export/{s1}");
    let saved = wait(cx, &shell, "the export saved", |cx| {
        cx.read(|cx| match shell.read(cx).downloads().last()? {
            (u, Downloaded::Saved(p)) if *u == url => Some(p.clone()),
            other => panic!("{other:?}"),
        })
    });
    let page = w.data.page(&w1.id);
    let res = w
        .backend
        .handle()
        .block_on(async move { page.fetch(Request::get(url)).await })
        .unwrap();
    assert_eq!(res.status, 200);
    let name = attachment_filename(res.headers["content-disposition"].as_bytes()).unwrap();
    assert_eq!(name, format!("claudius-session-{s1}.txt"));
    assert_eq!(saved, downloads.join(&name));
    let file = std::fs::read(&saved).unwrap();
    assert_eq!(file, res.body.to_vec());
    let text = String::from_utf8(file).unwrap();
    assert!(
        text.contains("# User\n\nhello there") && text.contains("\u{1F44B}"),
        "{text:?}"
    );

    // ── the status line's Clear: asked first (messages), then a new
    // session that remembers this one, and this tab gone
    wait(cx, &shell, "the Clear button", |cx| {
        drawn(cx, "status-line-clear").then_some(())
    });
    click(cx, "status-line-clear");
    let asked = cx.read(|cx| shell.read(cx).confirm().map(|c| c.message.clone()));
    assert_eq!(asked.as_deref(), Some(CLEAR_CONFIRM));
    click(cx, "confirm-yes");
    let s2 = wait(cx, &shell, "the cleared session", |cx| {
        let (_, id) = mounted(&shell, cx, &w1.id, None)?;
        (id != s1).then_some(id)
    });
    wait(cx, &shell, "the banner on it", |cx| {
        let from = composer_on(&shell, cx, &s2)??;
        assert_eq!(from, s1);
        drawn(cx, "cleared-from-banner").then_some(())
    });
    // In the window's storage, as the TS's `sessionStorage` (U07k).
    let key = cx.read(|cx| shell.read(cx).tab_store().get(&format!("cleared:{s2}")));
    assert_eq!(key, Some(s1.clone()));
    cx.read(|cx| {
        let tabs = shell
            .read(cx)
            .state()
            .strip(&w1.id)
            .unwrap()
            .tabs()
            .to_vec();
        assert!(!tabs.contains(&s1), "{tabs:?}");
        assert!(tabs.contains(&s2), "{tabs:?}");
    });

    // ── Rewind: the chat mounts anew on the old session, and so does the
    // composer, its draft on s2 still debouncing
    type_draft(&shell, cx, "a thought on s2");
    assert_eq!(stored_draft(&w, &w1.id, &s2), "");
    let before = live(&shell, cx);
    click(cx, "cleared-from-banner-rewind");
    let (m2, on) = wait(cx, &shell, "the rewind's mount", |cx| {
        mounted(&shell, cx, &w1.id, Some(&before))
    });
    assert_eq!(on, s1);
    assert!(!m2.ptr_eq(&m1));
    wait(cx, &shell, "the composer back on s1", |cx| {
        let from = composer_on(&shell, cx, &s1)?;
        // A new composer (U07o): ChatSurface's "Resuming previous
        // session…" toast (ChatSurface.tsx:2681) went with the page the
        // push through `RootPage` unmounted.
        assert_eq!(toast(&shell, cx), None);
        from.is_none().then_some(())
    });
    // The unmount's flush (PromptInput.tsx:780-783) reached s2.
    wait(cx, &shell, "s2's draft stored", |_| {
        (stored_draft(&w, &w1.id, &s2) == "a thought on s2").then_some(())
    });
    assert_eq!(box_text(&shell, cx), "", "s1 has no draft");
    assert!(!drawn(cx, "cleared-from-banner"));
    assert_eq!(
        cx.read(|cx| shell
            .read(cx)
            .composer()
            .unwrap()
            .read(cx)
            .model()
            .cleared_from(&s2)),
        None,
        "forgotten"
    );

    // ── `/clear`, then the banner's ×
    send(&shell, cx, "/clear");
    let s3 = wait(cx, &shell, "the /clear session", |cx| {
        let (_, id) = mounted(&shell, cx, &w1.id, None)?;
        (id != s1 && composer_on(&shell, cx, &id)?.as_deref() == Some(s1.as_str())).then_some(id)
    });
    wait(cx, &shell, "the banner", |cx| {
        drawn(cx, "cleared-from-banner").then_some(())
    });
    click(cx, "cleared-from-banner-dismiss");
    assert!(!drawn(cx, "cleared-from-banner"));
    assert_eq!(
        cx.read(|cx| shell.read(cx).live_chat().unwrap().session_id()),
        Some(s3.clone())
    );
    assert!(cx.read(|cx| {
        shell
            .read(cx)
            .composer()
            .unwrap()
            .read(cx)
            .model()
            .cleared_from(&s3)
            .is_none()
    }));

    // ── a skipped boot: a workspace round trip within 30 min of an
    // unrendered boot of s3 opens a fresh session, with the notice
    let skip = |cx: &mut VisualTestContext, of: &str, from: &LiveChat| -> (LiveChat, String) {
        let load = from.state().page_load;
        click(cx, "ws-1");
        let (away, _) = wait(cx, &shell, "the other workspace", |cx| {
            mounted(&shell, cx, &w2.id, None)
        });
        cx.read(|cx| {
            shell
                .read(cx)
                .tab_store()
                .set(BOOT_MARKER_KEY, &marker(of, load))
        });
        click(cx, "ws-0");
        let of = of.to_owned();
        wait(cx, &shell, "the skipped boot", |cx| {
            let (c, id) = mounted(&shell, cx, &w1.id, Some(&away))?;
            (id != of && c.state().skipped_boot_session().as_deref() == Some(of.as_str()))
                .then_some((c, id))
        })
    };
    let m3 = live(&shell, cx);
    let (m4, s4) = skip(cx, &s3, &m3);
    wait(cx, &shell, "the notice", |cx| {
        drawn(cx, "skipped-session-notice").then_some(())
    });
    assert!(drawn(cx, "skipped-session-open-anyway"));
    // ×: the notice goes, the fresh session stays.
    click(cx, "skipped-session-dismiss");
    wait(cx, &shell, "the notice gone", |cx| {
        let st = live(&shell, cx).state();
        (st.skipped_boot.is_none() && !drawn(cx, "skipped-session-notice")).then_some(())
    });
    assert!(live(&shell, cx).ptr_eq(&m4));

    // Skipped again (s4 this time): "Open anyway" loads the page at it.
    let (m5, s5) = skip(cx, &s4, &m4);
    assert_ne!(s5, s4);
    wait(cx, &shell, "the notice again", |cx| {
        drawn(cx, "skipped-session-notice").then_some(())
    });
    // The composer before the page load: a toast and a draft on s5 still
    // debouncing.
    let composer = cx.read(|cx| shell.read(cx).composer().unwrap());
    composer.update(cx, |v, cx| v.show_toast("before the load", cx));
    type_draft(&shell, cx, "a thought on s5");
    click(cx, "skipped-session-open-anyway");
    let (_, on) = wait(cx, &shell, "the forced mount", |cx| {
        mounted(&shell, cx, &w1.id, Some(&m5))
    });
    assert_eq!(on, s4);
    // U07o: a new document mounts a new PromptInput: `pagehide`'s flush
    // (PromptInput.tsx:789) stored s5's draft, ChatSurface's toast is
    // gone, and s4's (empty) draft seeds the box.
    wait(cx, &shell, "the composer on s4", |cx| {
        composer_on(&shell, cx, &s4).map(|_| ())
    });
    assert_eq!(toast(&shell, cx), None);
    wait(cx, &shell, "s5's draft stored", |_| {
        (stored_draft(&w, &w1.id, &s5) == "a thought on s5").then_some(())
    });
    assert_eq!(box_text(&shell, cx), "", "s4 has no draft");
    wait(cx, &shell, "no notice on the forced session", |cx| {
        let st = live(&shell, cx).state();
        (st.skipped_boot.is_none() && !drawn(cx, "skipped-session-notice")).then_some(())
    });

    // ── "Open anyway" with a Workspace page save the route left in flight
    // (U21p6b4, U21p6b6): its `location.assign` (use-session.ts:5650) loads
    // a new document, where the old page's `onSave` doesn't run on. Alpha's
    // page moves its sessions to a new root (the move held) and the route
    // goes back to the chat, which another page load left booting s4: the
    // boot skips it.
    let (gate, release) = {
        let (tx, rx) = oneshot::channel();
        (Mutex::new(Some(rx)), tx)
    };
    let page_data: Arc<dyn WorkspacePageData> = Arc::new(HeldMove {
        inner: TransportWorkspacePageData::new(
            w.backend.transport(Arc::new(CookieJar::new())),
            w.backend.handle(),
        ),
        gate,
    });
    shell.update(cx, |s, cx| s.set_workspace_page_data(page_data, cx));
    let m6 = live(&shell, cx);
    let load = m6.state().page_load;
    let route = Route::page(&w1.id, WorkspacePage::Workspace);
    shell.update(cx, |s, cx| s.navigate(route, cx));
    wait(cx, &shell, "Alpha's Workspace page", |cx| {
        drawn(cx, "ws-page-section-identity").then_some(())
    });
    let page = cx
        .read(|cx| shell.read(cx).workspace_screen())
        .expect("the page's screen");
    let moved = w.root.path().join("moved");
    std::fs::create_dir(&moved).unwrap();
    cx.update(|window, cx| {
        page.update(cx, |p, cx| {
            p.type_into(Field::Name, "Alpha Moved", window, cx);
            p.type_into(Field::Root, moved.to_str().unwrap(), window, cx);
            p.move_answer(MoveAnswer::Move, cx);
        })
    });
    cx.read(|cx| {
        shell
            .read(cx)
            .tab_store()
            .set(BOOT_MARKER_KEY, &marker(&s4, load + 1.))
    });
    let chat = Route::page(&w1.id, WorkspacePage::Chat { session: None });
    shell.update(cx, |s, cx| s.navigate(chat, cx));
    let (m7, _) = wait(cx, &shell, "the skipped boot of s4", |cx| {
        let (c, id) = mounted(&shell, cx, &w1.id, Some(&m6))?;
        (id != s4 && c.state().skipped_boot_session().as_deref() == Some(s4.as_str()))
            .then_some((c, id))
    });
    let left = |cx: &mut VisualTestContext| cx.read(|cx| page.read(cx).pages_running_off_screen());
    assert_eq!(left(cx), 1, "the save runs on after a plain leave");
    wait(cx, &shell, "the notice", |cx| {
        drawn(cx, "skipped-session-open-anyway").then_some(())
    });
    click(cx, "skipped-session-open-anyway");
    let (_, on) = wait(cx, &shell, "the forced mount", |cx| {
        mounted(&shell, cx, &w1.id, Some(&m7))
    });
    assert_eq!(on, s4);
    assert_eq!(left(cx), 0, "the page load stopped it");
    // The move answers: the save's PATCH doesn't follow.
    release.send(()).unwrap();
    settle(cx);
    assert_eq!(left(cx), 0);
    let alpha = stored_workspace(&w, &w1.id);
    assert_eq!(alpha["name"], "Alpha");
    assert_eq!(alpha["rootPath"], w1.root_path.as_str());

    w.shutdown();
}
