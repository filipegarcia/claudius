//! The chat route's status line (U09a) in a headless GPUI window over the
//! engine in this process (a temporary HOME, the fake CLI): it mounts on
//! top of the live chat, picking a permission mode from its menu reaches
//! the server, the server's own `mode_changed` (another tab's change)
//! comes back to the trigger, a turn runs the working label, and the model
//! picker lists the session's models over the chat's transport. The seams
//! (U09c): copy session ID, blocking the session's notifications, saving
//! the verbosity, the agent list, and (U09g) a new session from the session
//! picker leaves the old session's model list out of a bare `/fast`'s claim.
//! U09d / U09h: an advisor from the open model picker reaches the server,
//! Escape closes the picker, a bare `/advisor` opens it, and the header's
//! Compact runs `/compact`.
//! U04l: the user's `prefersReducedMotion` is read for the chat's cwd.
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_gpui_theme::ThemeName;
use claudius_settings::data::TransportSettingsData;
use claudius_settings::{Scope, SettingsData};
use claudius_status::line::{Status, StatusLineModel};
use claudius_status::view::Popup;
use claudius_transport::CookieJar;
use claudius_transport::Request;
use gpui::{
    Entity, Focusable as _, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use world::{World, slow_turn, world};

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
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&Shell, &gpui::App) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = cx.read(|cx| f(shell.read(cx), cx)) {
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The status line as it draws now.
fn line(s: &Shell, cx: &gpui::App) -> Option<StatusLineModel> {
    s.status_view()?.read(cx).model()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// A request to the engine as another page would make it.
fn fetch(w: &World, ws: &str, req: Request) -> Value {
    let t = w.data.page(ws);
    let res = w
        .backend
        .handle()
        .block_on(async move { t.fetch(req).await })
        .unwrap();
    assert_eq!(res.status, 200, "{}", res.text());
    serde_json::from_str(&res.text()).unwrap()
}

#[test]
fn the_status_line_runs_over_the_in_process_engine() {
    let w = world(test_bins::fake_claude(), &["Alpha"]);
    let ws = w.workspaces[0].id.clone();
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    // U04l: the user's `prefersReducedMotion` on (through the engine's
    // settings route, into the temp HOME).
    let settings: Arc<dyn SettingsData> = Arc::new(TransportSettingsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let root = w.workspaces[0].root_path.clone();
    w.backend
        .handle()
        .block_on(settings.save(Scope::User, &root, json!({ "prefersReducedMotion": true })))
        .unwrap();
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    // Read before the chat mounts: the launch cwd isn't a workspace (the
    // route answers 400), so only the chat's cwd reads it.
    shell.update(cx, |s, cx| {
        s.set_reduced_motion_sources(None, Some(settings.clone()), "/nonexistent".into(), cx)
    });

    // ── boot: the status line on top of the chat, idle in default mode
    let sid = wait(cx, &shell, "the session ready", |s, _| {
        let st = s.live_chat()?.state();
        (st.ready && !st.pending).then_some(st.session_id.clone()?)
    });
    let m = wait(cx, &shell, "the status line", line);
    wait(cx, &shell, "reduced motion from the chat's cwd", |_, cx| {
        cx.reduce_motion().then_some(())
    });
    assert_eq!(m.status, Status::Idle);
    assert_eq!(m.mode.meta.mode, "default");
    for sel in [
        "status-line",
        "mode-selector-trigger",
        "status-line-dot-idle",
        "transcript",
    ] {
        assert!(cx.debug_bounds(sel).is_some(), "{sel}");
    }
    let top = |cx: &mut VisualTestContext, sel: &'static str| cx.debug_bounds(sel).unwrap().top();
    assert!(
        top(cx, "status-line") < top(cx, "transcript"),
        "the status line is above the transcript"
    );

    // ── a mode from the menu reaches the server
    click(cx, "mode-selector-trigger");
    assert!(cx.debug_bounds("mode-selector-menu").is_some());
    click(cx, "mode-selector-option-plan");
    assert!(cx.debug_bounds("mode-selector-menu").is_none(), "closed");
    let mode_url = format!("/api/sessions/{sid}/mode");
    world::wait_for("the server in plan mode", LIMIT, || {
        let v = fetch(&w, &ws, Request::get(mode_url.clone()));
        (v["mode"] == "plan").then_some(())
    });
    wait(cx, &shell, "the trigger on plan", |s, cx| {
        (line(s, cx)?.mode.meta.mode == "plan").then_some(())
    });

    // ── another tab's change: the server's `mode_changed` comes back
    let body = json!({ "mode": "acceptEdits" }).to_string();
    fetch(&w, &ws, Request::post(mode_url.clone()).json(body));
    wait(cx, &shell, "the trigger on acceptEdits", |s, cx| {
        let st = s.live_chat()?.state();
        let on = st.permission_mode.as_ref().and_then(Value::as_str) == Some("acceptEdits");
        (on && line(s, cx)?.mode.meta.mode == "acceptEdits").then_some(())
    });
    assert!(
        cx.debug_bounds("mode-selector-label").is_some(),
        "wide: labelled"
    );

    // ── a turn: the working label, then idle with the done time
    w.input(&ws, &sid, &slow_turn(1500));
    wait(cx, &shell, "working", |s, cx| {
        let m = line(s, cx)?;
        (m.status == Status::Working && m.label == "Working" && m.elapsed.is_some()).then_some(())
    });
    assert!(cx.debug_bounds("status-line-dot-working").is_some());
    assert!(cx.debug_bounds("status-line-elapsed").is_some());
    wait(cx, &shell, "idle after the turn", |s, cx| {
        let m = line(s, cx)?;
        (m.status == Status::Idle && m.done_at.is_some()).then_some(())
    });
    assert!(cx.debug_bounds("status-line-done").is_some());

    // ── the model picker lists the session's models over the transport
    let model = cx.read(|cx| line(shell.read(cx), cx).and_then(|m| m.model));
    assert_eq!(
        model.map(|m| m.model),
        Some("fake-model".into()),
        "the chip"
    );
    click(cx, "status-line-model");
    wait(cx, &shell, "the model list", |s, cx| {
        let v = s.status_view()?;
        match v.read(cx).models() {
            claudius_status::picker::ModelList::Loaded(l) => {
                l.iter().any(|m| m.value == "fake-model").then_some(())
            }
            _ => None,
        }
    });
    assert!(cx.debug_bounds("model-picker-option-fake-model").is_some());

    // ── U09d: an advisor picked in the open picker reaches the server
    // (`POST /api/sessions/<id>/advisor {model}`); the picker stays open
    assert!(
        cx.debug_bounds("model-picker-advisor-none-current")
            .is_some()
    );
    click(cx, "model-picker-advisor-claude-opus-4-8");
    let advisor_url = format!("/api/sessions/{sid}/advisor");
    world::wait_for("the advisor on the server", LIMIT, || {
        let v = fetch(&w, &ws, Request::get(advisor_url.clone()));
        (v["model"] == "claude-opus-4-8").then_some(())
    });
    wait(cx, &shell, "the row checked", |s, _| {
        (s.live_chat()?.state().advisor_model.as_deref() == Some("claude-opus-4-8")).then_some(())
    });
    assert!(
        cx.debug_bounds("model-picker-advisor-claude-opus-4-8-current")
            .is_some()
    );
    assert!(
        cx.debug_bounds("model-picker-panel").is_some(),
        "still open"
    );
    let status = cx.read(|cx| shell.read(cx).status_view().unwrap());
    // Escape closes it.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(cx.debug_bounds("model-picker-panel").is_none());

    // ── a bare `/advisor` opens the picker (SessionCard's
    // `OPEN_ADVISOR_PICKER_EVENT` listener: the card is mounted)
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    settle(cx);
    cx.simulate_input("/advisor");
    settle(cx);
    let c = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    wait(cx, &shell, "the picker open from /advisor", |s, cx| {
        (s.status_view()?.read(cx).open() == Some(Popup::Model)).then_some(())
    });
    assert!(cx.debug_bounds("model-picker-advisor-section").is_some());
    // Again with it open: `setPickerOpen(true)` leaves it open.
    cx.simulate_input("/advisor");
    settle(cx);
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    settle(cx);
    wait(cx, &shell, "the box sent", |s, cx| {
        s.composer()?
            .read(cx)
            .model()
            .value()
            .is_empty()
            .then_some(())
    });
    assert_eq!(status.read_with(cx, |v, _| v.open()), Some(Popup::Model));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(cx.debug_bounds("model-picker-panel").is_none());

    // ── U09h: the header's Compact sends `/compact` as the composer does
    // (the server's slash pill, the CLI gets the text), latched until the
    // turn it ran ends
    // The press's own notify shows the latch on: `simulate_click` drains
    // the executor, and the fake CLI can finish the turn (and release the
    // latch) inside that, so a read after the click races it.
    let latched = Rc::new(Cell::new(false));
    let seen = latched.clone();
    let watch = cx.update(|_, cx| {
        cx.observe(&status, move |v, cx| {
            if v.read(cx).compacting() {
                seen.set(true);
            }
        })
    });
    let b = cx.debug_bounds("status-line-compact").expect("Compact");
    cx.simulate_click(b.center(), Modifiers::none());
    assert!(latched.get(), "latched on the press");
    drop(watch);
    wait(cx, &shell, "the compaction ran and ended", |s, cx| {
        let st = s.live_chat()?.state();
        let pill = format!("{:?}", st.system_entries).contains("Running /compact");
        let echoed = format!("{:?}", st.messages).contains("echo:/compact");
        let done = !s.status_view()?.read(cx).compacting();
        (pill && echoed && !st.pending && done).then_some(())
    });

    // ── U09c: copy session ID writes the (test platform's) clipboard
    click(cx, "status-line-copy");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()),
        Some(sid.clone())
    );

    // ── the notification menu: blocking the session reaches the server
    click(cx, "session-notify-trigger");
    wait(cx, &shell, "the prefs read", |s, cx| {
        let v = s.status_view()?;
        (!v.read(cx).notify_model().snooze_disabled).then_some(())
    });
    click(cx, "session-notify-block");
    let prefs_url = format!("/api/sessions/{sid}/notification-prefs");
    world::wait_for("the session blocked on the server", LIMIT, || {
        let v = fetch(&w, &ws, Request::get(prefs_url.clone()));
        (v["blocked"] == true).then_some(())
    });
    status.update(cx, |v, cx| v.close(cx));
    settle(cx);

    // ── the verbosity: saved to the workspace's defaults and cached
    click(cx, "verbose-selector");
    click(cx, "verbose-option-compact");
    let ws_url = format!("/api/workspaces/{ws}");
    world::wait_for("verbose in the workspace defaults", LIMIT, || {
        let v = fetch(&w, &ws, Request::get(ws_url.clone()));
        (v["defaults"]["verbose"] == "compact").then_some(())
    });
    let cached = cx.read(|cx| {
        shell
            .read(cx)
            .store()
            .get(&format!("claudius.verbose.{ws}"))
            .map(str::to_owned)
    });
    assert_eq!(cached.as_deref(), Some("compact"));

    // ── the agent picker lists the session's agents over the transport
    click(cx, "status-line-agent");
    wait(cx, &shell, "the agent list", |s, cx| {
        s.status_view()?.read(cx).agents().map(|_| ())
    });
    assert!(cx.debug_bounds("agent-picker-default").is_some());
    status.update(cx, |v, cx| v.close(cx));
    settle(cx);

    // ── U09g: a new session from the session picker; the list loaded for
    // the old one doesn't count for it, so a bare `/fast` is claimed.
    click(cx, "session-picker-button");
    click(cx, "session-picker-new");
    let fresh = wait(cx, &shell, "the new session", |s, _| {
        let st = s.live_chat()?.state();
        let id = st.session_id.clone()?;
        (st.ready && id != sid).then_some(id)
    });
    wait(cx, &shell, "the line on the new session", |s, cx| {
        let v = s.status_view()?;
        (v.read(cx).props()?.session_id.as_deref() == Some(fresh.as_str())).then_some(())
    });
    let (claims, loaded_for) = cx.read(|cx| {
        let v = status.read(cx);
        (v.claims_fast(), v.fast_models().and_then(|f| f.0.clone()))
    });
    assert_eq!(loaded_for.as_deref(), Some(sid.as_str()));
    assert!(claims, "unknown for the new session: claimed");

    w.shutdown();
}
