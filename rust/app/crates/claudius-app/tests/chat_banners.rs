//! The chat route's session banners and `/export` (U04j, U07j, U07i) over
//! the fixture shell, in headless GPUI windows: the skipped-session notice
//! shows over the fresh session the boot opened; `/clear` leaves the
//! cleared-from banner on the new session, whose Rewind goes back (and
//! forgets it) and whose × forgets it, and a user message hides it; the
//! header's Clear asks first when the session has messages, then makes a
//! session that remembers this one and closes this one's tab; `/export`
//! saves the route's body byte for byte under its `Content-Disposition`
//! name, into a temp folder or wherever the save panel says, and an error
//! is the chat's toast. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use claudius_app::chat_banners::CLEAR_CONFIRM;
use claudius_app::composer_host::Seam;
use claudius_app::data::ShellData;
use claudius_app::download::{Downloaded, PageResponse, SaveTo};
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::{FixtureTranscripts, parse_log};
use claudius_chat::source::TranscriptChange;
use claudius_client::boot_guard::SkippedBoot;
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget, SessionCall};
use claudius_gpui_theme::ThemeName;
use claudius_notifications::NotificationsData;
use claudius_notifications::fixture::{Call as NotificationCall, FixtureNotificationsData, row};
use futures::channel::{mpsc, oneshot};
use gpui::{
    Bounds, Entity, Focusable as _, Modifiers, Pixels, TestAppContext, TestDispatcher,
    VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

/// The fixture's transcripts, with a skipped boot on every session read
/// while one is set (the live chat's `skippedBoot`, scoped to the fresh
/// session it opened).
struct Skipping {
    inner: Arc<FixtureTranscripts>,
    skipped: Mutex<Option<String>>,
}

impl TranscriptSource for Skipping {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let skipped = self.skipped.lock().unwrap().clone();
        self.inner.read(session_id, &mut |s| match &skipped {
            Some(id) => {
                let mut s = s.clone();
                s.session_id = Some(session_id.to_owned());
                s.skipped_boot = Some(SkippedBoot {
                    id: id.clone(),
                    fresh_id: Some(session_id.to_owned()),
                });
                f(&s)
            }
            None => f(s),
        })
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }
}

/// The fixture composer, with `createNewSession()` answering a new id
/// (`fresh-1`, `fresh-2`, …), as the live chat's does.
struct NewSessions {
    inner: Arc<FixtureComposer>,
    made: AtomicUsize,
    calls: Mutex<Vec<SessionCall>>,
}

impl NewSessions {
    fn new(inner: Arc<FixtureComposer>) -> Arc<Self> {
        Arc::new(NewSessions {
            inner,
            made: AtomicUsize::new(0),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn creates(&self) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| **c == SessionCall::CreateNewSession)
            .count()
    }
}

impl ComposerTarget for NewSessions {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.inner.read(session_id, f)
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }

    fn call(&self, session_id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        self.calls.lock().unwrap().push(call.clone());
        if call != SessionCall::CreateNewSession {
            return self.inner.call(session_id, call);
        }
        let n = self.made.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(json!(format!("fresh-{n}")));
        rx
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        self.inner.fetch(req)
    }
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

/// The fixture shell on its chat route over `transcripts`, with a composer
/// over `target`.
fn open(
    app: &mut TestAppContext,
    transcripts: Arc<dyn TranscriptSource>,
    target: Arc<dyn ComposerTarget>,
) -> (Entity<Shell>, &mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(target, cx));
    settle(cx);
    (shell, cx)
}

/// The fixture shell with a composer whose `createNewSession()` answers.
fn open_clearing(
    app: &mut TestAppContext,
) -> (
    Entity<Shell>,
    Arc<FixtureTranscripts>,
    Arc<NewSessions>,
    &mut VisualTestContext,
) {
    let src = FixtureTranscripts::builtin();
    let target = NewSessions::new(FixtureComposer::builtin(src.clone(), None));
    let transcripts: Arc<dyn TranscriptSource> = src.clone();
    let (shell, cx) = open(app, transcripts, target.clone());
    (shell, src, target, cx)
}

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

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = drawn(cx, selector).unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Types `text` into the composer and presses Send.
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

fn toast(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let c = shell.read(cx).composer()?;
        c.read(cx).toast().map(str::to_owned)
    })
}

/// The composer's session and its cleared-from.
fn composer_on(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> (Option<String>, Option<String>) {
    cx.read(|cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let m = c.read(cx).model();
        let id = m.session_id().map(str::to_owned);
        let from = id.as_deref().and_then(|i| m.cleared_from(i));
        (id, from)
    })
}

fn workspace(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .active_workspace()
            .unwrap()
            .id
            .clone()
    })
}

fn bound_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| shell.read(cx).chat_tab())
        .expect("a tab on the chat route")
}

fn tabs(shell: &Entity<Shell>, cx: &mut VisualTestContext, ws: &str) -> Vec<String> {
    cx.read(|cx| shell.read(cx).state().strip(ws).unwrap().tabs().to_vec())
}

/// The chat binds the session `createNewSession()` made (the live chat
/// does; over the fixture the strip follows by hand).
fn chat_binds(shell: &Entity<Shell>, cx: &mut VisualTestContext, ws: &str, id: &str) {
    let (ws, id) = (ws.to_owned(), id.to_owned());
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.session_created(&ws, &id))
    });
    settle(cx);
}

/// `b` is under `a`.
fn below(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    a.bottom() <= b.top()
}

#[test]
fn the_skipped_notice_shows_over_the_fresh_session() {
    let mut app = app();
    let src = FixtureTranscripts::builtin();
    let skipping = Arc::new(Skipping {
        inner: src.clone(),
        skipped: Mutex::new(None),
    });
    let fx = FixtureComposer::builtin(src, None);
    let (_shell, cx) = open(&mut app, skipping.clone(), fx);
    assert!(drawn(cx, "chat-session").is_some());
    assert!(
        drawn(cx, "skipped-session-notice").is_none(),
        "no skip, no notice"
    );

    *skipping.skipped.lock().unwrap() = Some("0123456789abcdef-skipped".into());
    settle(cx);
    let notice = drawn(cx, "skipped-session-notice").expect("the notice");
    let open = drawn(cx, "skipped-session-open-anyway").expect("Open anyway");
    let dismiss = drawn(cx, "skipped-session-dismiss").expect("the ×");
    // A row: Open anyway pushed right (`ml-auto`), the × last.
    assert!(
        open.left() > notice.left() + px(400.),
        "{open:?} in {notice:?}"
    );
    assert!(dismiss.left() >= open.right());
    assert!(
        notice.size.height < px(40.),
        "one line at 1440 px: {notice:?}"
    );
    // Above the composer (ChatSurface mounts it before the message list).
    let composer = drawn(cx, "composer").expect("the composer");
    assert!(below(notice, composer));

    // An empty id is no notice (`if (!sessionId) return null`).
    *skipping.skipped.lock().unwrap() = Some(String::new());
    settle(cx);
    assert!(drawn(cx, "skipped-session-notice").is_none());
}

#[test]
fn clear_leaves_the_banner_whose_rewind_goes_back() {
    let mut app = app();
    let (shell, _src, target, cx) = open_clearing(&mut app);
    let ws = workspace(&shell, cx);
    let old = bound_tab(&shell, cx);
    assert!(drawn(cx, "cleared-from-banner").is_none());

    send(&shell, cx, "/clear");
    assert_eq!(target.creates(), 1);
    assert_eq!(
        toast(&shell, cx).as_deref(),
        Some("New session \u{2014} /rewind to return")
    );
    // `/clear` leaves the old tab (only the header's Clear closes it).
    assert!(tabs(&shell, cx, &ws).contains(&old));
    chat_binds(&shell, cx, &ws, "fresh-1");
    assert_eq!(
        composer_on(&shell, cx),
        (Some("fresh-1".into()), Some(old.clone()))
    );
    let banner = drawn(cx, "cleared-from-banner").expect("the banner");
    assert!(drawn(cx, "cleared-from-banner-rewind").is_some());
    assert!(drawn(cx, "cleared-from-banner-dismiss").is_some());
    assert!(below(banner, drawn(cx, "composer").unwrap()));

    // Rewind: back to the old session through the router, forgotten; the
    // toast it shows (ChatSurface.tsx:2681) is ChatSurface's state
    // (`setToast`, :1156), which the push through `RootPage` unmounts
    // (U07o): a new composer, no toast.
    click(cx, "cleared-from-banner-rewind");
    let route = cx.read(|cx| shell.read(cx).state().route().clone());
    assert_eq!(
        route,
        Route::page(
            &ws,
            WorkspacePage::Chat {
                session: Some(old.clone())
            }
        )
    );
    assert_eq!(bound_tab(&shell, cx), old);
    assert_eq!(composer_on(&shell, cx), (Some(old.clone()), None));
    assert_eq!(toast(&shell, cx), None);
    assert!(drawn(cx, "cleared-from-banner").is_none());
    // Back on the new session: still forgotten.
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab("fresh-1"))
    });
    settle(cx);
    assert_eq!(composer_on(&shell, cx), (Some("fresh-1".into()), None));
    assert!(drawn(cx, "cleared-from-banner").is_none());
    assert_eq!(target.creates(), 1, "nothing more reached the session");
}

fn focus_box(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
}

fn keys(cx: &mut VisualTestContext, k: &str) {
    cx.simulate_keystrokes(k);
    settle(cx);
}

fn box_text(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| {
        let c = shell.read(cx).composer().expect("the composer");
        c.read(cx).model().value().to_owned()
    })
}

#[test]
fn the_banner_s_rewind_remounts_the_composer_after_flushing_its_draft() {
    // U07o: `router.push("/?session=…")` (ChatSurface.tsx:2680) renders
    // `RootPage` (app/page.tsx), so the chat page unmounts (another
    // segment at the root, layout-router.js:385; no router bfcache
    // without `cacheComponents`) and `RootRedirect` mounts a new one.
    // PromptInput's unmount cleanup flushes the draft still debouncing to
    // the session it was typed for (PromptInput.tsx:780-783); the new
    // mount seeds the bound session's draft (:690) on a new textarea and
    // a new Escape clock (:420); ChatSurface's toast (:1156) is gone.
    let mut app = app();
    let (shell, _src, target, cx) = open_clearing(&mut app);
    let ws = workspace(&shell, cx);
    let old = bound_tab(&shell, cx);
    send(&shell, cx, "/clear");
    chat_binds(&shell, cx, &ws, "fresh-1");
    focus_box(&shell, cx);
    cx.simulate_input("half a thought");
    keys(cx, "escape");
    assert_eq!(box_text(&shell, cx), "half a thought", "the first Escape");
    assert_eq!(target.inner.draft("fresh-1"), None, "still debouncing");

    click(cx, "cleared-from-banner-rewind");
    assert_eq!(
        target.inner.draft("fresh-1"),
        Some(json!({"text": "half a thought", "images": []}))
    );
    assert_eq!(composer_on(&shell, cx), (Some(old.clone()), None));
    assert_eq!(toast(&shell, cx), None);
    assert_eq!(box_text(&shell, cx), "", "the old session has no draft");
    focus_box(&shell, cx);
    keys(cx, "cmd-z");
    assert_eq!(box_text(&shell, cx), "", "a new textarea: nothing to undo");
    cx.simulate_input("x");
    keys(cx, "escape");
    assert_eq!(box_text(&shell, cx), "x", "a new clock: not a double");

    // Back on the new session: its flushed draft seeds the box.
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab("fresh-1"))
    });
    settle(cx);
    assert_eq!(box_text(&shell, cx), "half a thought");
}

#[test]
fn a_resume_push_remounts_the_composer_and_a_tab_switch_keeps_it() {
    // `/resume <id>` is `router.push(`/?session=${args.trim()}`)`
    // (ChatSurface.tsx:1261), through `RootPage` as the Rewind; a tab
    // switch on the page keeps PromptInput (PromptInput.tsx:352).
    let mut app = app();
    let (shell, _src, _target, cx) = open_clearing(&mut app);
    let ws = workspace(&shell, cx);
    let old = bound_tab(&shell, cx);
    send(&shell, cx, "/clear");
    chat_binds(&shell, cx, &ws, "fresh-1");
    let composer = cx.read(|cx| shell.read(cx).composer().unwrap());
    composer.update(cx, |v, cx| v.show_toast("kept", cx));
    shell.update(cx, |s, cx| s.update_state(cx, |st| st.select_tab(&old)));
    settle(cx);
    shell.update(cx, |s, cx| {
        s.update_state(cx, |st| st.select_tab("fresh-1"))
    });
    settle(cx);
    assert_eq!(toast(&shell, cx).as_deref(), Some("kept"), "the same mount");
    let same = cx.read(|cx| shell.read(cx).composer().unwrap());
    assert_eq!(same, composer);

    // An Escape the old mount's clock keeps, then `/resume`.
    focus_box(&shell, cx);
    cx.simulate_input("z");
    keys(cx, "escape");
    keys(cx, "cmd-a backspace");
    send(&shell, cx, &format!("/resume {old}"));
    let route = cx.read(|cx| shell.read(cx).state().route().clone());
    assert_eq!(
        route,
        Route::page(
            &ws,
            WorkspacePage::Chat {
                session: Some(old.clone())
            }
        )
    );
    assert_eq!(composer_on(&shell, cx), (Some(old.clone()), None));
    focus_box(&shell, cx);
    cx.simulate_input("y");
    keys(cx, "escape");
    assert_eq!(box_text(&shell, cx), "y", "a new clock: not a double");
    keys(cx, "escape");
    assert_eq!(box_text(&shell, cx), "", "the clock runs");
}

#[test]
fn cleared_from_is_the_window_s_cleared_key_and_outlives_the_composer() {
    // U07k: `/clear` writes `cleared:<new id>` into the window's
    // sessionStorage (ChatSurface.tsx:1226); a composer made anew (the
    // page remounted) reads it on bind (:337); the × removes it (:2686).
    let mut app = app();
    let (shell, _src, target, cx) = open_clearing(&mut app);
    let ws = workspace(&shell, cx);
    let old = bound_tab(&shell, cx);
    send(&shell, cx, "/clear");
    chat_binds(&shell, cx, &ws, "fresh-1");
    let key = cx.read(|cx| shell.read(cx).tab_store().get("cleared:fresh-1"));
    assert_eq!(key, Some(old.clone()));

    let before = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    let target: Arc<dyn ComposerTarget> = target;
    shell.update(cx, |s, cx| s.set_composer_target(target, cx));
    settle(cx);
    let after = cx.read(|cx| shell.read(cx).composer().expect("a composer"));
    assert_ne!(before.entity_id(), after.entity_id(), "made anew");
    assert_eq!(
        composer_on(&shell, cx),
        (Some("fresh-1".into()), Some(old.clone()))
    );
    assert!(drawn(cx, "cleared-from-banner").is_some());

    click(cx, "cleared-from-banner-dismiss");
    assert!(drawn(cx, "cleared-from-banner").is_none());
    let keys = cx.read(|cx| shell.read(cx).tab_store().keys());
    assert!(!keys.iter().any(|k| k.starts_with("cleared:")), "{keys:?}");
}

#[test]
fn a_user_message_hides_the_banner_and_its_dismiss_forgets_it() {
    let mut app = app();
    let (shell, src, _target, cx) = open_clearing(&mut app);
    let ws = workspace(&shell, cx);
    let old = bound_tab(&shell, cx);
    send(&shell, cx, "/clear");
    chat_binds(&shell, cx, &ws, "fresh-1");
    assert!(drawn(cx, "cleared-from-banner").is_some());

    // The new session gets a user message: hidden, not forgotten.
    let user = |text: &str| {
        let data = json!({"type": "sdk", "message": {"session_id": "fresh-1", "type": "user",
            "message": {"role": "user", "content": text}, "parent_tool_use_id": null,
            "uuid": "u-1"}})
        .to_string();
        format!(
            "{}\n{}\n",
            json!({"at": 1, "data": json!({"type": "ready", "sessionId": "fresh-1"}).to_string()}),
            json!({"at": 2, "data": data})
        )
    };
    src.insert("fresh-1", &parse_log(&user("hello")));
    settle(cx);
    assert!(drawn(cx, "cleared-from-banner").is_none());
    assert_eq!(composer_on(&shell, cx).1, Some(old.clone()));
    // With only a `ready` (no user message) it is back.
    src.insert(
        "fresh-1",
        &parse_log(&format!(
            "{}\n",
            json!({"at": 1, "data": json!({"type": "ready", "sessionId": "fresh-1"}).to_string()})
        )),
    );
    settle(cx);
    assert!(drawn(cx, "cleared-from-banner").is_some());

    // ×: forgotten; the route and the toast stay.
    let route = cx.read(|cx| shell.read(cx).state().route().clone());
    let said = toast(&shell, cx);
    click(cx, "cleared-from-banner-dismiss");
    assert!(drawn(cx, "cleared-from-banner").is_none());
    assert_eq!(composer_on(&shell, cx), (Some("fresh-1".into()), None));
    assert_eq!(cx.read(|cx| shell.read(cx).state().route().clone()), route);
    assert_eq!(toast(&shell, cx), said);
}

/// The shell's open question.
fn asked(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| shell.read(cx).confirm().map(|c| c.message.clone()))
}

/// GF870: the question is no system sheet, which would keep the app from
/// quitting, and the quit clears nothing.
#[test]
fn the_app_quits_with_the_clear_question_open() {
    let mut app = app();
    let (shell, _src, target, cx) = open_clearing(&mut app);
    let ws = workspace(&shell, cx);
    let old = bound_tab(&shell, cx);
    shell.update_in(cx, |s, window, cx| s.clear_session(window, cx));
    settle(cx);
    assert!(!cx.has_pending_prompt(), "a sheet");
    assert_eq!(asked(&shell, cx).as_deref(), Some(CLEAR_CONFIRM));
    for _ in 0..2 {
        cx.dispatch_action(claudius_app::menu_bar::Quit);
    }
    assert_eq!(cx.read(claudius_app::menu_bar::quit_requests), 1);
    assert_eq!(target.creates(), 0);
    assert!(tabs(&shell, cx, &ws).contains(&old));
}

/// A yes is about the chat that was shown when it was asked.
#[test]
fn a_clear_asked_for_one_chat_clears_no_other() {
    let mut app = app();
    let (shell, _src, target, cx) = open_clearing(&mut app);
    let ws = workspace(&shell, cx);
    let old = bound_tab(&shell, cx);
    shell.update_in(cx, |s, window, cx| s.clear_session(window, cx));
    settle(cx);
    chat_binds(&shell, cx, &ws, "other");
    let before = tabs(&shell, cx, &ws);
    click(cx, "confirm-yes");
    assert_eq!(target.creates(), 0);
    assert_eq!(tabs(&shell, cx, &ws), before);
    assert!(before.contains(&old));
}

#[test]
fn the_header_clear_asks_first_then_replaces_the_tab() {
    let mut app = app();
    let (shell, _src, target, cx) = open_clearing(&mut app);
    let ws = workspace(&shell, cx);
    let old = bound_tab(&shell, cx);
    let clear = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.update_in(cx, |s, window, cx| s.clear_session(window, cx));
        settle(cx);
    };

    // The demo session has messages: `confirm(...)` first; Cancel does
    // nothing.
    clear(&shell, cx);
    assert_eq!(asked(&shell, cx).as_deref(), Some(CLEAR_CONFIRM));
    click(cx, "confirm-no");
    settle(cx);
    assert_eq!(target.creates(), 0);
    assert!(tabs(&shell, cx, &ws).contains(&old));

    // OK: a new session; this tab goes without binding a neighbour.
    clear(&shell, cx);
    click(cx, "confirm-yes");
    settle(cx);
    assert_eq!(target.creates(), 1);
    assert!(!tabs(&shell, cx, &ws).contains(&old));
    let bound = cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .strip(&ws)
            .unwrap()
            .bound()
            .map(str::to_owned)
    });
    assert_eq!(
        bound,
        Some(old.clone()),
        "the chat stays until the new one binds"
    );
    assert_eq!(toast(&shell, cx), None, "only `/clear` toasts");
    chat_binds(&shell, cx, &ws, "fresh-1");
    assert_eq!(
        composer_on(&shell, cx),
        (Some("fresh-1".into()), Some(old.clone()))
    );
    assert!(drawn(cx, "cleared-from-banner").is_some());

    // No messages: no question.
    clear(&shell, cx);
    assert!(asked(&shell, cx).is_none());
    assert_eq!(target.creates(), 2);
    assert!(!tabs(&shell, cx, &ws).iter().any(|t| t == "fresh-1"));
    chat_binds(&shell, cx, &ws, "fresh-2");
    assert_eq!(
        composer_on(&shell, cx),
        (Some("fresh-2".into()), Some("fresh-1".into()))
    );
}

#[test]
fn the_header_clear_marks_the_previous_session_read() {
    let mut app = app();
    let (shell, _src, _target, cx) = open_clearing(&mut app);
    let ws = workspace(&shell, cx);
    let old = bound_tab(&shell, cx);

    let fixture = FixtureNotificationsData::new(vec![]);
    let data: Arc<dyn NotificationsData> = Arc::new(fixture.clone());
    shell.update(cx, |s, cx| s.set_notifications_data(data, cx));
    settle(cx);

    let session_reads = |fixture: &FixtureNotificationsData| -> Vec<(String, String)> {
        fixture
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                NotificationCall::MarkSession { workspace, session } => Some((workspace, session)),
                _ => None,
            })
            .collect()
    };
    let unread_for = |shell: &Entity<Shell>, cx: &mut VisualTestContext, sid: &str| -> u32 {
        cx.read(|cx| {
            shell
                .read(cx)
                .notification_center()
                .and_then(|c| c.read(cx).unread().per_session(&ws).get(sid).copied())
                .unwrap_or(0)
        })
    };

    // An unread notification arrives on the active session.
    fixture.push(row(
        "n1",
        &ws,
        Some(&old),
        "session_idle",
        "Claude finished a turn",
        None,
        1.,
    ));
    settle(cx);
    assert_eq!(unread_for(&shell, cx, &old), 1);
    assert_eq!(session_reads(&fixture), vec![]);

    // Cancel on the confirmation prompt: nothing marked read.
    shell.update_in(cx, |s, window, cx| s.clear_session(window, cx));
    settle(cx);
    click(cx, "confirm-no");
    settle(cx);
    assert_eq!(unread_for(&shell, cx, &old), 1);
    assert_eq!(session_reads(&fixture), vec![]);

    // Confirmed clear: `clear_confirmed` marks `old` read immediately (even
    // before the next frame's `notifications::sync` sees the tab dropped).
    shell.update_in(cx, |s, window, cx| s.clear_session(window, cx));
    settle(cx);
    click(cx, "confirm-yes");
    cx.run_until_parked();
    assert_eq!(
        session_reads(&fixture),
        vec![(ws.clone(), old.clone())],
        "mark_session_read fires inside clear_confirmed"
    );
    settle(cx);
    assert_eq!(unread_for(&shell, cx, &old), 0);
    assert_eq!(session_reads(&fixture), vec![(ws.clone(), old.clone())]);

    // Immediate clear (no messages, no prompt): also marks the previous
    // session read and clears its unread count.
    chat_binds(&shell, cx, &ws, "fresh-1");
    fixture.push(row(
        "n2",
        &ws,
        Some("fresh-1"),
        "session_idle",
        "Claude finished a turn",
        None,
        2.,
    ));
    settle(cx);
    assert_eq!(unread_for(&shell, cx, "fresh-1"), 1);

    shell.update_in(cx, |s, window, cx| s.clear_session(window, cx));
    assert!(asked(&shell, cx).is_none());
    assert_eq!(
        session_reads(&fixture),
        vec![(ws.clone(), old.clone()), (ws.clone(), "fresh-1".into())],
        "immediate clear marks the previous session read before the next frame"
    );
    settle(cx);
    assert_eq!(unread_for(&shell, cx, "fresh-1"), 0);
    assert_eq!(
        session_reads(&fixture),
        vec![(ws, old), (workspace(&shell, cx), "fresh-1".into())]
    );
}

/// What the page fetch answers next, and the URLs it got.
#[derive(Default)]
struct Pages {
    next: Mutex<VecDeque<Result<PageResponse, String>>>,
    urls: Mutex<Vec<String>>,
}

fn attachment(name: &str, body: &[u8]) -> PageResponse {
    PageResponse {
        status: 200,
        content_disposition: Some(format!("attachment; filename=\"{name}\"").into_bytes()),
        body: body.to_vec(),
    }
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| d.map(|e| e.unwrap().path()).collect())
        .unwrap_or_default();
    out.sort();
    out
}

fn last_download(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> Option<(String, Downloaded)> {
    cx.read(|cx| shell.read(cx).downloads().last().cloned())
}

#[test]
fn export_saves_the_route_s_body_under_its_file_name() {
    let mut app = app();
    let (shell, _src, _target, cx) = open_clearing(&mut app);
    let sid = bound_tab(&shell, cx);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("downloads");
    std::fs::create_dir(&dir).unwrap();
    let pages = Arc::new(Pages::default());
    let p = pages.clone();
    shell.update(cx, |s, _| {
        s.set_save_to(SaveTo::Dir(dir.clone()));
        s.set_page_fetch(Arc::new(move |url| {
            p.urls.lock().unwrap().push(url.to_owned());
            let next = p.next.lock().unwrap().pop_front().expect("an answer");
            Box::pin(async move { next })
        }));
    });
    let name = format!("claudius-session-{sid}.txt");
    // Not UTF-8 everywhere: the bytes go to disk as sent.
    let body = b"User: hi\r\n\nClaude: \xe2\x80\x94 ok\n\xff\x00".to_vec();

    pages
        .next
        .lock()
        .unwrap()
        .push_back(Ok(attachment(&name, &body)));
    send(&shell, cx, "/export");
    let url = format!("/api/sessions/export/{sid}");
    assert_eq!(*pages.urls.lock().unwrap(), std::slice::from_ref(&url));
    let saved = dir.join(&name);
    assert_eq!(
        last_download(&shell, cx),
        Some((url.clone(), Downloaded::Saved(saved.clone())))
    );
    assert_eq!(std::fs::read(&saved).unwrap(), body);
    assert_eq!(toast(&shell, cx), None);
    assert!(
        cx.read(|cx| shell.read(cx).slash_seams().is_empty()),
        "no seam: it was saved"
    );

    // The route failed: its body is the toast, nothing is written.
    pages.next.lock().unwrap().push_back(Ok(PageResponse {
        status: 500,
        content_disposition: None,
        body: b"failed to export session".to_vec(),
    }));
    send(&shell, cx, "/export");
    assert_eq!(
        last_download(&shell, cx).map(|d| d.1),
        Some(Downloaded::Failed("failed to export session".into()))
    );
    assert_eq!(
        toast(&shell, cx).as_deref(),
        Some("failed to export session")
    );
    // The request itself failed.
    pages
        .next
        .lock()
        .unwrap()
        .push_back(Err("TypeError: Failed to fetch".into()));
    send(&shell, cx, "/export");
    assert_eq!(
        toast(&shell, cx).as_deref(),
        Some("TypeError: Failed to fetch")
    );
    assert_eq!(files(&dir), std::slice::from_ref(&saved));

    // The save panel: it opens in its folder; the file goes where it says.
    let panel = tmp.path().join("panel");
    std::fs::create_dir(&panel).unwrap();
    shell.update(cx, |s, _| s.set_save_to(SaveTo::Dialog(panel.clone())));
    pages
        .next
        .lock()
        .unwrap()
        .push_back(Ok(attachment(&name, &body)));
    send(&shell, cx, "/export");
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|d| {
        assert_eq!(d, panel.as_path());
        Some(panel.join("picked.txt"))
    });
    settle(cx);
    assert_eq!(
        last_download(&shell, cx).map(|d| d.1),
        Some(Downloaded::Saved(panel.join("picked.txt")))
    );
    assert_eq!(std::fs::read(panel.join("picked.txt")).unwrap(), body);
    // Cancelled: nothing saved, nothing said.
    pages
        .next
        .lock()
        .unwrap()
        .push_back(Ok(attachment(&name, &body)));
    send(&shell, cx, "/export");
    cx.simulate_new_path_selection(|_| None);
    settle(cx);
    assert_eq!(
        last_download(&shell, cx).map(|d| d.1),
        Some(Downloaded::Cancelled)
    );
    assert_eq!(toast(&shell, cx), None);
    assert_eq!(files(&panel), [panel.join("picked.txt")]);
    assert_eq!(pages.urls.lock().unwrap().len(), 5);
}

#[test]
fn export_with_nothing_to_fetch_it_over_stays_a_seam() {
    let mut app = app();
    let (shell, _src, _target, cx) = open_clearing(&mut app);
    let sid = bound_tab(&shell, cx);
    send(&shell, cx, "/export");
    assert_eq!(
        cx.read(|cx| shell.read(cx).slash_seams().to_vec()),
        [Seam::Page(format!("/api/sessions/export/{sid}"))]
    );
    assert!(cx.read(|cx| shell.read(cx).downloads().is_empty()));
}
