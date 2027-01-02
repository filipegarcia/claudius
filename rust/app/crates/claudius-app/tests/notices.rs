//! The chat route's notice panels (U04m) and the session cost cap (U07g)
//! over the fixture shell, in headless GPUI windows: each panel shows its
//! notice in ChatSurface's order above the skipped notice and the
//! composer, its × and the advisor's Re-enable act on the session, and
//! each fades after its own delay (none with the unrecognized-model
//! warning); the cap's banner shows while the session's spend is at its
//! cap, Send does nothing then, the override sends the TS's requests and
//! lifts it for the day, and the audit goes once per session. macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/fits.rs"]
mod fits;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::{Role, probe};
use claudius_app::chat_banners::{NoticeAct, NoticeKind, UNKNOWN_MODEL_WINDOW_DOCS_URL};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::{Route, WorkspacePage};
use claudius_app::shell::{Appearance, Shell};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_chat::source::TranscriptChange;
use claudius_client::effect::{Effect, FetchOutcome, FetchRequest};
use claudius_client::state::ChatState;
use claudius_composer::fixture::FixtureComposer;
use claudius_composer::{ComposerTarget, SessionCall};
use claudius_gpui_theme::ThemeName;
use claudius_ui_driver::Drive as _;
use futures::channel::{mpsc, oneshot};
use gpui::{
    Bounds, Entity, Focusable as _, KeyDownEvent, KeyUpEvent, Keystroke, Pixels, TestAppContext,
    VisualTestContext, point, px, size,
};
use serde_json::{Value, json};

/// What the test lays over every session the fixture's transcripts read:
/// the notices (a state the sink's acts run on), the cwd and the usage.
struct Overlay {
    state: ChatState,
    cwd: Value,
    usage: Value,
    /// The acts the shell sent, with the session they were for.
    acts: Vec<(String, NoticeAct)>,
    /// The effects they asked for.
    effects: Vec<Effect>,
}

struct Noticing {
    inner: Arc<FixtureTranscripts>,
    overlay: Mutex<Overlay>,
}

impl Noticing {
    fn new(inner: Arc<FixtureTranscripts>) -> Arc<Self> {
        Arc::new(Noticing {
            inner,
            overlay: Mutex::new(Overlay {
                state: ChatState::new("overlay"),
                cwd: Value::Null,
                usage: Value::Null,
                acts: Vec::new(),
                effects: Vec::new(),
            }),
        })
    }

    fn set(&self, kind: NoticeKind, v: Value) {
        let s = &mut self.overlay.lock().unwrap().state;
        match kind {
            NoticeKind::FastMode => s.fast_mode_notice = v,
            NoticeKind::ModelSwitch => s.model_switch_notice = v,
            NoticeKind::ModelChatCommand => s.chat_command_model_notice = v,
            NoticeKind::AdvisorDisabled => s.advisor_disabled_notice = v,
            NoticeKind::AutoModeOff => s.auto_mode_off_notice = v,
            NoticeKind::ModeChangeRefused => s.mode_change_refused_notice = v,
        }
    }

    fn notice(&self, kind: NoticeKind) -> Value {
        kind.of(&self.overlay.lock().unwrap().state).clone()
    }

    fn acts(&self) -> Vec<(String, NoticeAct)> {
        self.overlay.lock().unwrap().acts.clone()
    }

    /// The sink: the act runs on the overlay's state, as the live chat
    /// runs it on its own.
    fn sink(self: &Arc<Self>) -> claudius_app::chat_banners::NoticeSink {
        let me = self.clone();
        Arc::new(move |sid: &str, act: &NoticeAct| {
            let mut o = me.overlay.lock().unwrap();
            o.state.session_id = Some(sid.to_owned());
            let mut env = claudius_client::FixedEnv::new(0.0);
            let effects = act.apply(&mut o.state, &mut env);
            o.effects.extend(effects);
            o.acts.push((sid.to_owned(), act.clone()));
        })
    }
}

impl TranscriptSource for Noticing {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        let o = self.overlay.lock().unwrap();
        self.inner.read(session_id, &mut |s| {
            let mut s = s.clone();
            s.session_id = Some(session_id.to_owned());
            for k in NoticeKind::ALL {
                let v = k.of(&o.state).clone();
                match k {
                    NoticeKind::FastMode => s.fast_mode_notice = v,
                    NoticeKind::ModelSwitch => s.model_switch_notice = v,
                    NoticeKind::ModelChatCommand => s.chat_command_model_notice = v,
                    NoticeKind::AdvisorDisabled => s.advisor_disabled_notice = v,
                    NoticeKind::AutoModeOff => s.auto_mode_off_notice = v,
                    NoticeKind::ModeChangeRefused => s.mode_change_refused_notice = v,
                }
            }
            s.cwd = o.cwd.clone();
            s.usage = o.usage.clone();
            f(&s)
        })
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }
}

/// `/api/limits` as the route answers it (limits-store.ts over one cwd),
/// every request kept; the rest goes to the fixture composer.
struct Limits {
    inner: Arc<FixtureComposer>,
    state: Mutex<Value>,
    today: Arc<Mutex<String>>,
    /// The next answer's status, when not 200.
    fail: Mutex<Option<u16>>,
    /// Audits answer 500 (and keep nothing) while set.
    fail_audits: Mutex<bool>,
    requests: Mutex<Vec<(String, String, Option<Value>)>>,
}

impl Limits {
    fn new(inner: Arc<FixtureComposer>, cap: Value, today: Arc<Mutex<String>>) -> Arc<Self> {
        Arc::new(Limits {
            inner,
            state: Mutex::new(json!({"limits": {"sessionUsd": cap}, "overrides": {}, "audit": []})),
            today,
            fail: Mutex::new(None),
            fail_audits: Mutex::new(false),
            requests: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<(String, String, Option<Value>)> {
        self.requests.lock().unwrap().clone()
    }

    fn sends(&self) -> usize {
        self.inner
            .calls()
            .iter()
            .filter(|(_, c)| matches!(c, SessionCall::Send { .. }))
            .count()
    }
}

impl ComposerTarget for Limits {
    fn read(&self, session_id: &str, f: &mut dyn FnMut(&ChatState)) -> bool {
        self.inner.read(session_id, f)
    }

    fn subscribe(&self) -> mpsc::UnboundedReceiver<TranscriptChange> {
        self.inner.subscribe()
    }

    fn call(&self, session_id: &str, call: SessionCall) -> oneshot::Receiver<Value> {
        self.inner.call(session_id, call)
    }

    fn fetch(&self, req: FetchRequest) -> oneshot::Receiver<FetchOutcome> {
        if !req.url.starts_with("/api/limits") {
            return self.inner.fetch(req);
        }
        let body = req
            .body
            .as_deref()
            .map(|b| serde_json::from_str::<Value>(b).unwrap());
        assert_eq!(
            req.headers,
            if req.method == "GET" {
                vec![]
            } else {
                vec![("Content-Type", "application/json")]
            }
        );
        self.requests
            .lock()
            .unwrap()
            .push((req.method.to_owned(), req.url.clone(), body.clone()));
        let (tx, rx) = oneshot::channel();
        if let Some(status) = self.fail.lock().unwrap().take() {
            let _ = tx.send(FetchOutcome::Response {
                status,
                body: r#"{"error":"unknown cwd"}"#.into(),
            });
            return rx;
        }
        let audit = body.as_ref().is_some_and(|b| b["action"] == "audit");
        if audit && *self.fail_audits.lock().unwrap() {
            let _ = tx.send(FetchOutcome::Response {
                status: 500,
                body: String::new(),
            });
            return rx;
        }
        let mut st = self.state.lock().unwrap();
        if let Some(b) = body {
            match b["action"].as_str() {
                Some("override") => {
                    let key = format!(
                        "session:{}:{}",
                        b["sessionId"].as_str().unwrap(),
                        self.today.lock().unwrap()
                    );
                    st["overrides"][key] = json!(true);
                }
                Some("audit") => st["audit"].as_array_mut().unwrap().push(b["event"].clone()),
                _ => panic!("unknown action {b}"),
            }
        }
        let _ = tx.send(FetchOutcome::Response {
            status: 200,
            body: st.to_string(),
        });
        rx
    }
}

fn app() -> TestAppContext {
    claudius_ui_driver::app()
}

/// The fixture shell on its chat route over the noticing transcripts and
/// `target`, the panels' clicks into the overlay.
fn open<'a>(
    app: &'a mut TestAppContext,
    notes: &Arc<Noticing>,
    target: Arc<dyn ComposerTarget>,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    // The fixture's running tab pulses at 30 fps: stilled, so the fades'
    // long clock jumps don't draw thousands of frames.
    app.update(|cx| cx.set_reduce_motion(true));
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    let transcripts: Arc<dyn TranscriptSource> = notes.clone();
    let (shell, cx) = claudius_ui_driver::window(app, size(px(1440.), px(900.)), |window, cx| {
        Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        )
    });
    let sink = notes.sink();
    shell.update(cx, |s, cx| {
        s.set_notice_sink(sink);
        s.set_composer_target(target, cx);
    });
    cx.settle();
    (shell, cx)
}

fn bound_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    cx.read(|cx| shell.read(cx).chat_tab())
        .expect("a tab on the chat route")
}

/// A notice of each kind, as the hook makes them.
fn sample(kind: NoticeKind, uuid: &str) -> Value {
    match kind {
        NoticeKind::FastMode => json!({"uuid": uuid, "kind": "cooldown", "reason": "pending"}),
        NoticeKind::ModelSwitch => {
            json!({"uuid": uuid, "attempted": "claude-x", "error": "Model not available"})
        }
        NoticeKind::ModelChatCommand => {
            json!({"uuid": uuid, "model": "claude-fable-5", "reason": "chat_command"})
        }
        NoticeKind::AdvisorDisabled => json!({"uuid": uuid, "previousAdvisor": "claude-opus-4-8",
                                             "newModel": "claude-fable-5"}),
        NoticeKind::AutoModeOff => json!({"uuid": uuid, "model": "Haiku 4.5"}),
        NoticeKind::ModeChangeRefused => json!({"uuid": uuid, "requested": "bypassPermissions",
                                               "mode": "default", "reason": "disabled by policy"}),
    }
}

fn fixture() -> (Arc<Noticing>, Arc<FixtureComposer>) {
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    (Noticing::new(src), fx)
}

#[test]
fn the_panels_show_in_chat_surface_s_order_and_dismiss() {
    let mut app = app();
    let (notes, fx) = fixture();
    let (shell, cx) = open(&mut app, &notes, fx);
    let tab = bound_tab(&shell, cx);
    for k in NoticeKind::ALL {
        assert!(cx.try_bounds(k.pane()).is_none(), "{k:?} without a notice");
    }
    for k in NoticeKind::ALL {
        notes.set(k, sample(k, "1"));
    }
    cx.settle();
    // ChatSurface.tsx:2635–2659, one under the other, above the composer.
    let mut last: Option<Bounds<Pixels>> = None;
    for k in NoticeKind::ALL {
        let b = cx
            .try_bounds(k.pane())
            .unwrap_or_else(|| panic!("{k:?} on screen"));
        assert!(b.size.height < px(40.), "{k:?} one line at 1440 px: {b:?}");
        if let Some(prev) = last {
            assert!(prev.bottom() <= b.top(), "{k:?} under the one before");
        }
        // The muted detail shows at 1440 px (`sm:inline`).
        assert!(
            cx.try_bounds(k.detail_selector()).is_some(),
            "{k:?}'s detail"
        );
        last = Some(b);
    }
    let composer = cx.try_bounds("composer").expect("the composer");
    assert!(last.unwrap().bottom() <= composer.top());
    // The × sits at the row's right (`ml-auto`), after Re-enable.
    let advisor = cx.try_bounds("advisor-disabled-notice").unwrap();
    let re = cx.try_bounds("advisor-disabled-notice-re-enable").unwrap();
    let x = cx.try_bounds("advisor-disabled-notice-dismiss").unwrap();
    assert!(re.left() > advisor.left() + px(400.));
    assert!(x.left() >= re.right());

    // Each × runs its own dismiss; the others stay.
    for (i, k) in NoticeKind::ALL.into_iter().enumerate() {
        cx.click(k.dismiss_selector());
        assert_eq!(
            notes.acts().last().cloned(),
            Some((tab.clone(), NoticeAct::Dismiss(k)))
        );
        assert!(cx.try_bounds(k.pane()).is_none(), "{k:?} dismissed");
        for later in &NoticeKind::ALL[i + 1..] {
            assert!(cx.try_bounds(later.pane()).is_some(), "{later:?} stays");
        }
    }
    assert_eq!(notes.acts().len(), 6);
}

#[test]
fn re_enable_turns_the_advisor_back_on() {
    let mut app = app();
    let (notes, fx) = fixture();
    let (shell, cx) = open(&mut app, &notes, fx);
    let tab = bound_tab(&shell, cx);
    notes.set(
        NoticeKind::AdvisorDisabled,
        sample(NoticeKind::AdvisorDisabled, "1"),
    );
    cx.settle();
    cx.click("advisor-disabled-notice-re-enable");
    assert_eq!(
        notes.acts(),
        [(
            tab.clone(),
            NoticeAct::ReEnableAdvisor("claude-opus-4-8".into())
        )]
    );
    // `reEnableAdvisor`: the notice goes and the advisor route gets it.
    assert!(notes.notice(NoticeKind::AdvisorDisabled).is_null());
    assert!(cx.try_bounds("advisor-disabled-notice").is_none());
    let o = notes.overlay.lock().unwrap();
    let posts: Vec<_> = o
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Fetch(r) => Some((r.method, r.url.clone(), r.body.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        posts,
        [(
            "POST",
            format!("/api/sessions/{tab}/advisor"),
            Some(r#"{"model":"claude-opus-4-8"}"#.to_owned())
        )]
    );
    assert_eq!(o.state.advisor_model.as_deref(), Some("claude-opus-4-8"));
}

#[test]
fn each_panel_fades_after_its_delay() {
    let mut app = app();
    let (notes, fx) = fixture();
    let (shell, cx) = open(&mut app, &notes, fx);
    let advance = |cx: &mut VisualTestContext, ms: u64| cx.advance(Duration::from_millis(ms));
    for (kind, ms) in [
        (NoticeKind::FastMode, 8_000),
        (NoticeKind::ModelSwitch, 8_000),
        (NoticeKind::ModelChatCommand, 8_000),
        (NoticeKind::AdvisorDisabled, 20_000),
        (NoticeKind::AutoModeOff, 8_000),
        (NoticeKind::ModeChangeRefused, 10_000),
    ] {
        notes.set(kind, sample(kind, "a"));
        cx.settle();
        assert_eq!(cx.read(|cx| shell.read(cx).notice_fades()), [kind]);
        advance(cx, ms - 1);
        assert!(
            cx.try_bounds(kind.pane()).is_some(),
            "{kind:?} before {ms} ms"
        );
        advance(cx, 1);
        assert!(cx.try_bounds(kind.pane()).is_none(), "{kind:?} at {ms} ms");
        assert_eq!(
            notes.acts().last().map(|a| &a.1),
            Some(&NoticeAct::Dismiss(kind))
        );
        assert!(cx.read(|cx| shell.read(cx).notice_fades()).is_empty());
    }

    // A new notice (a new uuid) starts its own timer (the effect's deps).
    let k = NoticeKind::FastMode;
    notes.set(k, sample(k, "b"));
    cx.settle();
    advance(cx, 5_000);
    notes.set(k, sample(k, "c"));
    cx.settle();
    advance(cx, 5_000);
    assert!(cx.try_bounds(k.pane()).is_some(), "the new notice's 8 s");
    advance(cx, 3_000);
    assert!(cx.try_bounds(k.pane()).is_none());
    assert_eq!(notes.acts().len(), 7);

    // The chat-command switch with its unrecognized-model warning stays.
    let warned = json!({"uuid": "w", "model": "claude-x-9", "reason": "chat_command",
                        "unrecognizedModelWarning": "Unknown model."});
    notes.set(NoticeKind::ModelChatCommand, warned);
    cx.settle();
    assert!(cx.read(|cx| shell.read(cx).notice_fades()).is_empty());
    advance(cx, 9_000);
    assert!(cx.try_bounds("model-chat-command-notice").is_some());
    assert!(cx.try_bounds("model-unrecognized-warning").is_some());
    // Its link opens the docs.
    let text = cx
        .try_bounds("model-unrecognized-warning-text")
        .expect("the warning's text");
    cx.click(point(text.right() - px(12.), text.center().y));
    assert_eq!(
        cx.opened_url().as_deref(),
        Some(UNKNOWN_MODEL_WINDOW_DOCS_URL)
    );
    assert_eq!(notes.acts().len(), 7, "the link isn't the ×");

    // Off the chat route no timer runs; back on it, the panel starts anew.
    let k = NoticeKind::AutoModeOff;
    notes.set(k, sample(k, "d"));
    cx.settle();
    advance(cx, 6_000);
    let ws = cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .active_workspace()
            .unwrap()
            .id
            .clone()
    });
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws, WorkspacePage::Git), cx)
    });
    cx.settle();
    assert!(cx.read(|cx| shell.read(cx).notice_fades()).is_empty());
    advance(cx, 9_000);
    assert!(!notes.notice(k).is_null(), "nothing faded off the chat");
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws, WorkspacePage::Chat { session: None }), cx)
    });
    cx.settle();
    advance(cx, 7_999);
    assert!(cx.try_bounds(k.pane()).is_some());
    advance(cx, 1);
    assert!(cx.try_bounds(k.pane()).is_none());

    // A timer that fires before a render saw its notice replaced leaves the
    // new one alone (React runs the old effect's cleanup first).
    let k = NoticeKind::ModeChangeRefused;
    notes.set(k, sample(k, "e"));
    cx.settle();
    let acts = notes.acts().len();
    cx.executor().advance_clock(Duration::from_millis(9_999));
    notes.set(k, sample(k, "f"));
    cx.executor().advance_clock(Duration::from_millis(1));
    assert_eq!(
        notes.acts().len(),
        acts,
        "the old timer dismissed the new notice"
    );
    cx.settle();
    assert!(cx.try_bounds(k.pane()).is_some());
}

#[test]
fn a_narrow_window_hides_the_details() {
    let mut app = app();
    let (notes, fx) = fixture();
    let (_shell, cx) = open(&mut app, &notes, fx);
    for k in NoticeKind::ALL {
        notes.set(k, sample(k, "1"));
    }
    cx.simulate_resize(size(px(639.), px(900.)));
    cx.settle();
    for k in NoticeKind::ALL {
        assert!(cx.try_bounds(k.pane()).is_some(), "{k:?}");
        assert!(
            cx.try_bounds(k.detail_selector()).is_none(),
            "{k:?}'s detail below sm"
        );
    }
    cx.simulate_resize(size(px(640.), px(900.)));
    cx.settle();
    for k in NoticeKind::ALL {
        assert!(
            cx.try_bounds(k.detail_selector()).is_some(),
            "{k:?}'s detail at sm"
        );
    }
}

// ---------------------------------------------------------------------------
// The cost cap (U07g)

/// What [`open_capped`] hands back: the shell, its overlay, the limits
/// route, the `todayKey()` it reads and the window.
type Capped<'a> = (
    Entity<Shell>,
    Arc<Noticing>,
    Arc<Limits>,
    Arc<Mutex<String>>,
    &'a mut VisualTestContext,
);

/// The fixture shell whose bound session is in `/proj` and spent `spent`,
/// under a cap of `cap`.
fn open_capped(app: &mut TestAppContext, cap: Value, spent: Value) -> Capped<'_> {
    let (notes, fx) = fixture();
    {
        let mut o = notes.overlay.lock().unwrap();
        o.cwd = json!("/proj");
        o.usage = json!({"totalCostUsd": spent});
    }
    let today = Arc::new(Mutex::new("2026-12-04".to_owned()));
    let limits = Limits::new(fx, cap, today.clone());
    let target: Arc<dyn ComposerTarget> = limits.clone();
    let (shell, cx) = open(app, &notes, target);
    let t = today.clone();
    shell.update(cx, |s, _| {
        s.set_limits_today(Arc::new(move || t.lock().unwrap().clone()))
    });
    cx.settle();
    (shell, notes, limits, today, cx)
}

fn send_disabled(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.read(|cx| {
        shell
            .read(cx)
            .composer()
            .expect("the composer")
            .read(cx)
            .send_disabled()
    })
}

/// Types `text` and submits it (Enter / Send).
fn type_and_send(shell: &Entity<Shell>, cx: &mut VisualTestContext, text: &str) {
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.settle();
    cx.simulate_input(text);
    cx.settle();
    let c = cx.read(|cx| shell.read(cx).composer().expect("the composer"));
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    cx.settle();
}

const URL: &str = "/api/limits?cwd=%2Fproj";

#[test]
fn the_cap_pauses_send_until_the_override() {
    let mut app = app();
    let (shell, _notes, limits, today, cx) = open_capped(&mut app, json!(0.5), json!(0.75));
    let sid = bound_tab(&shell, cx);
    let reqs = limits.requests();
    // `GET /api/limits?cwd=…` on mount, then the breach's one-shot audit.
    assert_eq!(reqs[0], ("GET".into(), URL.into(), None));
    assert_eq!(reqs.len(), 2, "{reqs:?}");
    let (method, url, body) = &reqs[1];
    assert_eq!((method.as_str(), url.as_str()), ("POST", URL));
    let body = body.clone().unwrap();
    let ev = &body["event"];
    assert_eq!(body["action"], "audit");
    let keys: Vec<_> = ev.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        ["ts", "kind", "scope", "target", "capUsd", "spentUsd"]
    );
    assert_eq!(
        (
            &ev["kind"],
            &ev["scope"],
            &ev["target"],
            &ev["capUsd"],
            &ev["spentUsd"]
        ),
        (
            &json!("breach"),
            &json!("session"),
            &json!(sid),
            &json!(0.5),
            &json!(0.75)
        )
    );
    assert!(ev["ts"].as_str().unwrap().ends_with('Z'));
    // The audit's answer is the hook's state.
    let audits = cx.read(|cx| {
        shell.read(cx).limits_state().0["audit"]
            .as_array()
            .map(Vec::len)
    });
    assert_eq!(audits, Some(1));

    // The banner over the composer; Send is paused.
    let banner = cx.try_bounds("cap-breach-banner").expect("the banner");
    assert!(banner.bottom() <= cx.try_bounds("composer").unwrap().top());
    assert!(cx.try_bounds("cap-breach-override").is_some());
    let facts = cx.read(|cx| shell.read(cx).cap_facts().cloned()).unwrap();
    assert!(facts.breached && !facts.overridden);
    assert_eq!(
        claudius_app::limits::cap_banner_text(&facts).0,
        "Session spending cap reached: $0.750 of $0.50. Send is paused."
    );
    assert!(send_disabled(&shell, cx));
    type_and_send(&shell, cx, "hello");
    assert_eq!(limits.sends(), 0, "send is paused");

    // The override: `{action: "override", sessionId, on: true}`, then its
    // audit with the day; the cap lifts (on the override's own answer: the
    // audit fails here) and Send works again.
    *limits.fail_audits.lock().unwrap() = true;
    cx.click("cap-breach-override");
    let reqs = limits.requests();
    assert_eq!(reqs.len(), 4, "{reqs:?}");
    assert_eq!(
        reqs[2],
        (
            "POST".into(),
            URL.into(),
            Some(json!({"action": "override", "sessionId": sid, "on": true}))
        )
    );
    assert_eq!(
        serde_json::to_string(reqs[2].2.as_ref().unwrap()).unwrap(),
        format!(r#"{{"action":"override","sessionId":"{sid}","on":true}}"#)
    );
    let ev = reqs[3].2.as_ref().unwrap()["event"].clone();
    let keys: Vec<_> = ev.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        [
            "ts",
            "kind",
            "scope",
            "target",
            "capUsd",
            "spentUsd",
            "overrideDay"
        ]
    );
    assert_eq!(ev["kind"], "override");
    assert_eq!(ev["overrideDay"], "2026-12-04");
    assert!(cx.try_bounds("cap-breach-banner").is_none());
    *limits.fail_audits.lock().unwrap() = false;
    assert!(!send_disabled(&shell, cx));
    let c = cx.read(|cx| shell.read(cx).composer().unwrap());
    c.update_in(cx, |v, window, cx| v.submit(window, cx));
    cx.settle();
    assert_eq!(limits.sends(), 1, "the typed prompt goes out");

    // The next day the override's key is another: breached again, with no
    // second audit for this session (`auditedSessionRef`).
    *today.lock().unwrap() = "2026-12-05".into();
    cx.settle();
    assert!(cx.try_bounds("cap-breach-banner").is_some());
    assert!(send_disabled(&shell, cx));
    assert_eq!(limits.requests().len(), 4);

    // Leaving the chat unmounts it: back on it, the hook asks again and
    // the breach audits again.
    let ws = cx.read(|cx| {
        shell
            .read(cx)
            .state()
            .active_workspace()
            .unwrap()
            .id
            .clone()
    });
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws, WorkspacePage::Git), cx)
    });
    cx.settle();
    assert!(!send_disabled(&shell, cx));
    shell.update(cx, |s, cx| {
        s.navigate(Route::page(&ws, WorkspacePage::Chat { session: None }), cx)
    });
    cx.settle();
    let reqs = limits.requests();
    assert_eq!(reqs.len(), 6, "{reqs:?}");
    assert_eq!(reqs[4].0, "GET");
    assert_eq!(reqs[5].2.as_ref().unwrap()["event"]["kind"], "breach");
    assert!(cx.try_bounds("cap-breach-banner").is_some());
}

/// U21c2: the banner's row sits in the chat column,
/// `max-w-[var(--chat-col)]` (CapBreachBanner.tsx:14), so it lines up with
/// the composer under it at the width Settings → Chat size saved.
#[test]
fn the_cap_banner_s_row_is_the_chat_column() {
    use claudius_app::settings::SettingsEvent;
    let mut app = app();
    let (shell, _notes, _limits, _today, cx) = open_capped(&mut app, json!(0.5), json!(0.75));
    let row = |cx: &mut VisualTestContext| cx.try_bounds("cap-breach-row").expect("the row");
    let frame = |cx: &mut VisualTestContext| cx.try_bounds("composer-frame").expect("the box");
    assert_eq!(row(cx).size.width, px(768.));
    assert_eq!(row(cx).left(), frame(cx).left());

    // What the Settings page's Column slider emits.
    shell.update(cx, |s, cx| {
        s.set_settings_data(
            Arc::new(claudius_settings::fixture::FixtureSettingsData::demo()),
            "/proj".into(),
            cx,
        )
    });
    cx.settle();
    let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned());
    let screen = screen.expect("the Settings page");
    screen.update(cx, |_, cx| {
        cx.emit(SettingsEvent::ChatSize {
            col: Some(40.),
            text: Some(20.),
        })
    });
    cx.settle();
    assert_eq!(row(cx).size.width, px(640.));
    assert_eq!(frame(cx).size.width, px(640.));
    assert_eq!(row(cx).left(), frame(cx).left());
}

/// U21c2a: the notice panel's row sits in the chat column,
/// `max-w-[var(--chat-col)]`, so it lines up with the composer under it at
/// the width Settings → Chat size saved.
#[test]
fn the_notice_panel_s_row_is_the_chat_column() {
    use claudius_app::settings::SettingsEvent;
    let mut app = app();
    let (notes, fx) = fixture();
    notes.set(
        NoticeKind::FastMode,
        json!({
            "kind": "enabled",
            "message": "Fast mode enabled",
            "at": 1
        }),
    );
    let target: Arc<dyn ComposerTarget> = fx;
    let (shell, cx) = open(&mut app, &notes, target);
    let row = |cx: &mut VisualTestContext| {
        cx.try_bounds("fast-mode-notice-row")
            .expect("the notice panel's row")
    };
    let frame = |cx: &mut VisualTestContext| cx.try_bounds("composer-frame").expect("the box");
    assert_eq!(row(cx).size.width, px(768.));
    assert_eq!(row(cx).left(), frame(cx).left());

    shell.update(cx, |s, cx| {
        s.set_settings_data(
            Arc::new(claudius_settings::fixture::FixtureSettingsData::demo()),
            "/proj".into(),
            cx,
        )
    });
    cx.settle();
    let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned());
    let screen = screen.expect("the Settings page");
    screen.update(cx, |_, cx| {
        cx.emit(SettingsEvent::ChatSize {
            col: Some(40.),
            text: None,
        })
    });
    cx.settle();
    assert_eq!(row(cx).size.width, px(640.));
    assert_eq!(frame(cx).size.width, px(640.));
    assert_eq!(row(cx).left(), frame(cx).left());
}

#[test]
fn under_the_cap_nothing_shows() {
    let mut app = app();
    let (shell, notes, limits, _today, cx) = open_capped(&mut app, json!(1), json!(0.25));
    assert_eq!(limits.requests().len(), 1, "the GET only");
    assert!(cx.try_bounds("cap-breach-banner").is_none());
    assert!(!send_disabled(&shell, cx));
    // The spend reaches the cap: the banner, the audit.
    notes.overlay.lock().unwrap().usage = json!({"totalCostUsd": 1});
    cx.settle();
    assert!(cx.try_bounds("cap-breach-banner").is_some());
    assert!(send_disabled(&shell, cx));
    assert_eq!(limits.requests().len(), 2);
}

#[test]
fn a_failed_get_keeps_no_cap() {
    let mut app = app();
    let (notes, fx) = fixture();
    {
        let mut o = notes.overlay.lock().unwrap();
        o.cwd = json!("/proj");
        o.usage = json!({"totalCostUsd": 9});
    }
    let limits = Limits::new(fx, json!(1), Arc::new(Mutex::new("2026-12-04".into())));
    *limits.fail.lock().unwrap() = Some(400);
    let target: Arc<dyn ComposerTarget> = limits.clone();
    let (shell, cx) = open(&mut app, &notes, target);
    let (state, error) = cx.read(|cx| {
        let s = shell.read(cx);
        let (st, e) = s.limits_state();
        (st.clone(), e.map(str::to_owned))
    });
    assert_eq!((state, error.as_deref()), (Value::Null, Some("HTTP 400")));
    assert!(cx.try_bounds("cap-breach-banner").is_none());
    assert!(!send_disabled(&shell, cx));
    // A new cwd asks again; its answer is the state.
    notes.overlay.lock().unwrap().cwd = json!("/proj two");
    cx.settle();
    let reqs = limits.requests();
    assert_eq!(reqs.last().unwrap().1, "/api/limits?cwd=%2Fproj%20two");
    assert!(cx.try_bounds("cap-breach-banner").is_some());
    // `setState(d); setError(null)`.
    let error = cx.read(|cx| shell.read(cx).limits_state().1.map(str::to_owned));
    assert_eq!(error, None);
}

#[test]
fn notice_and_cap_controls_have_roles_names_and_keyboard_activation() {
    probe::enable();
    let mut app = app();
    let (shell, notes, limits, _today, cx) = open_capped(&mut app, json!(1), json!(1.5));
    notes.set(
        NoticeKind::AdvisorDisabled,
        sample(NoticeKind::AdvisorDisabled, "u-adv"),
    );
    notes.set(
        NoticeKind::ModelChatCommand,
        json!({
            "uuid": "u-cmd",
            "model": "claude-custom-9",
            "reason": "chat_command",
            "unrecognizedModelWarning": "Unknown model."
        }),
    );
    cx.settle();

    let check = |cx: &mut VisualTestContext, id: &str, role: Role, name: &str| {
        let n = cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("no probed node with id {id:?}"));
        assert_eq!(n.role(), Some(role), "{id}");
        assert_eq!(n.name(), Some(name), "{id}");
        assert!(n.focusable() && n.clickable(), "{id}");
    };
    check(
        cx,
        "advisor-disabled-notice-re-enable",
        Role::Button,
        "Re-enable",
    );
    check(
        cx,
        "advisor-disabled-notice-dismiss",
        Role::Button,
        "Dismiss",
    );
    check(
        cx,
        "model-chat-command-notice-dismiss",
        Role::Button,
        "Dismiss model switch notice",
    );
    let warn_link = cx
        .update(|window, _| probe::find(window, "model-unrecognized-warning-link"))
        .expect("model-unrecognized-warning-link");
    assert_eq!(warn_link.role(), Some(Role::Link));
    assert!(warn_link.name().is_some_and(|n| !n.is_empty()));
    assert!(warn_link.focusable() && warn_link.clickable());

    check(
        cx,
        "cap-breach-override",
        Role::Button,
        "Continue (override)",
    );
    assert!(send_disabled(&shell, cx));

    // Focus the composer editor, then step focus backward out of the composer
    // onto `cap-breach-override` (mounted directly above the composer) and
    // activate it with Enter.
    let editor_focus = cx.read(|cx| {
        shell
            .read(cx)
            .composer()
            .expect("composer")
            .read(cx)
            .editor()
            .read(cx)
            .focus_handle(cx)
    });
    cx.update(|window, cx| window.focus(&editor_focus, cx));
    cx.settle();
    for _ in 0..10 {
        cx.update(|window, cx| window.focus_prev(cx));
        cx.settle();
        let in_composer = cx.update(|window, _| {
            window
                .context_stack()
                .iter()
                .any(|c| c.contains(claudius_composer::view::KEY_CONTEXT))
        });
        if !in_composer {
            break;
        }
    }
    let ks = Keystroke::parse("enter").unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: ks.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke: ks });
    cx.settle();

    assert!(
        cx.try_bounds("cap-breach-banner").is_none(),
        "Enter on cap-breach-override lifts the cap"
    );
    assert!(!send_disabled(&shell, cx));
    assert!(
        limits
            .requests()
            .iter()
            .any(|(_, _, body)| body.as_ref().is_some_and(|b| b["action"] == "override"))
    );
}

/// GF602: a notice's long text wraps before its buttons.
#[test]
fn a_long_notice_stays_clear_of_its_buttons() {
    let mut app = app();
    let (notes, fx) = fixture();
    let (_shell, cx) = open(&mut app, &notes, fx);
    notes.set(
        NoticeKind::ModelSwitch,
        json!({"uuid": "1", "attempted": "claude-x", "error": fits::long_text()}),
    );
    cx.settle();
    fits::check(
        cx,
        "notice-headline",
        &[NoticeKind::ModelSwitch.dismiss_selector()],
    );
}
