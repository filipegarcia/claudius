//! The "Resume from summary" offer (U09r): ResumeFromSummaryPanel over the
//! fixture shell, above the composer where ChatSurface mounts it (:2880),
//! and the context banner's `!resumeOffer` gate (:2234). The offer shows
//! when the shown session has sat idle 70 minutes by its latest context
//! reading and holds 100k tokens (lib/shared/resume-from-summary.ts), its
//! buttons compact, keep the history or turn it off, and an answer holds
//! until new activity. Its rules are pure and tested first.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use claudius_a11y::{Toggled, probe};
use claudius_app::chat_banners::{
    self, RESUME_NEVER_TOAST, RESUME_SUMMARY_KEY, ResumeInputs, ResumeSummaryOffer,
    last_activity_at, resume_offer, resume_offer_title, resume_summary_enabled, stale_resume_offer,
};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_client::types::DisplayMessage;
use claudius_composer::SessionCall;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_settings::Scope;
use claudius_settings::fixture::FixtureSettingsData;
use claudius_status::FixtureStatus;
use claudius_status::picker::ContextSummary;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};

const MIN: f64 = 60_000.0;
/// The status line's fixed clock: every reading lands at it (`readAt`).
const NOW: f64 = 1_795_000_000_000.0;

fn msg(uuid: &str, created_at: Option<f64>, pending: bool) -> DisplayMessage {
    let mut v = json!({
        "uuid": uuid,
        "role": "assistant",
        "blocks": [{ "kind": "text", "text": "hi" }],
    });
    if let Some(at) = created_at {
        v["createdAt"] = json!(at);
    }
    if pending {
        v["pending"] = json!(true);
    }
    serde_json::from_value(v).unwrap()
}

// ------------------------------------------------------------ the rules

#[test]
fn the_pref_is_on_unless_the_store_says_false() {
    // `readSnapshot` (useResumeFromSummary.ts:19–25): `!== "false"`.
    assert!(resume_summary_enabled(None));
    assert!(resume_summary_enabled(Some("true")));
    assert!(resume_summary_enabled(Some("")));
    assert!(resume_summary_enabled(Some("False")));
    assert!(!resume_summary_enabled(Some("false")));
}

#[test]
fn last_activity_skips_pending_bubbles_and_untimed_messages() {
    // `lastActivityAt` (resume-from-summary.ts:49–61).
    assert_eq!(last_activity_at([]), None);
    let ms = [
        msg("a", Some(100.), false),
        msg("b", None, false),
        msg("c", Some(300.), false),
        msg("d", Some(200.), false),
        msg("e", Some(900.), true),
    ];
    assert_eq!(last_activity_at(&ms), Some(300.));
    assert_eq!(last_activity_at(&ms[1..2]), None);
    assert_eq!(last_activity_at(&ms[4..]), None);
    // `pending: false` counts; the newest wins wherever it sits.
    let mut e = msg("e", Some(900.), false);
    e.pending = Some(false);
    assert_eq!(last_activity_at([&ms[0], &e, &ms[2]]), Some(900.));
    // `!Number.isFinite(at)`: skipped, wherever it sits.
    let mut nan = msg("n", None, false);
    nan.created_at = Some(f64::NAN);
    let mut inf = msg("i", None, false);
    inf.created_at = Some(f64::INFINITY);
    assert_eq!(last_activity_at([&nan, &ms[0], &inf]), Some(100.));
    assert_eq!(last_activity_at([&nan]), None);
}

/// GP06: the chat's messages are read only where they can make an offer, not
/// at each draw.
#[test]
fn the_messages_are_read_only_for_a_possible_offer() {
    let reads = |i: &ResumeInputs| {
        let (mut i, mut n) = (i.clone(), 0);
        for _ in 0..10 {
            i.read_activity(|| {
                n += 1;
                Some(NOW - 135. * MIN)
            });
        }
        (n, resume_offer(&i).is_some())
    };
    assert_eq!(reads(&base()), (10, true));
    let with = |change: fn(&mut ResumeInputs)| {
        let mut i = base();
        change(&mut i);
        reads(&i)
    };
    let none = (0, false);
    assert_eq!(with(|i| i.enabled = false), none);
    assert_eq!(with(|i| i.pending = true), none);
    assert_eq!(with(|i| i.reading = None), none);
    let few = |i: &mut ResumeInputs| i.reading.as_mut().unwrap().total_tokens = Some(99_999.);
    assert_eq!(with(few), none);
}

#[test]
fn a_stale_offer_needs_70_idle_minutes_and_100k_tokens() {
    // `staleResumeOffer` (resume-from-summary.ts:67–86), at its defaults.
    let at = NOW - 70. * MIN;
    assert_eq!(
        stale_resume_offer(Some(at), Some(100_000.), NOW),
        Some(ResumeSummaryOffer {
            idle_minutes: 70.,
            tokens: 100_000.,
            last_activity_at: at,
        })
    );
    // Under either threshold, or no activity, or no clock: none.
    assert_eq!(stale_resume_offer(Some(at + 1.), Some(1e6), NOW), None);
    assert_eq!(stale_resume_offer(Some(at), Some(99_999.), NOW), None);
    assert_eq!(stale_resume_offer(None, Some(1e6), NOW), None);
    assert_eq!(stale_resume_offer(Some(at), Some(1e6), f64::NAN), None);
    // `typeof totalTokens !== "number" || !Number.isFinite(totalTokens)`.
    assert_eq!(stale_resume_offer(Some(at), None, NOW), None);
    assert_eq!(stale_resume_offer(Some(at), Some(f64::INFINITY), NOW), None);
    assert_eq!(stale_resume_offer(Some(at), Some(f64::NAN), NOW), None);
    // Days idle, in minutes.
    let o = stale_resume_offer(Some(NOW - 3. * 1440. * MIN), Some(2e5), NOW).unwrap();
    assert_eq!(o.idle_minutes, 3. * 1440.);
}

#[test]
fn the_title_names_the_age_and_the_tokens() {
    // ResumeFromSummaryPanel.tsx:46 with `formatSessionAge` /
    // `formatTokenCount` (resume-from-summary.ts:90 / :104).
    let title = |idle_minutes: f64, tokens: f64| {
        resume_offer_title(&ResumeSummaryOffer {
            idle_minutes,
            tokens,
            last_activity_at: 0.,
        })
    };
    assert_eq!(
        title(135.4, 140_000.),
        "This session is 2h 15m old and 140k tokens."
    );
    assert_eq!(
        title(70., 100_000.),
        "This session is 1h 10m old and 100k tokens."
    );
    assert_eq!(
        title(120., 1_249_999.),
        "This session is 2h old and 1.2M tokens."
    );
    assert_eq!(
        title(3. * 1440. + 250., 999_499.),
        "This session is 3d 4h old and 999k tokens."
    );
    assert_eq!(
        title(2. * 1440., 999_500.),
        "This session is 2d old and 1M tokens."
    );
}

fn base() -> ResumeInputs {
    ResumeInputs {
        enabled: true,
        session_id: Some("s1".into()),
        reading: Some(ContextSummary {
            percentage: Some(40.),
            total_tokens: Some(140_000.),
            max_tokens: None,
            auto_compact_threshold: None,
            is_auto_compact_enabled: None,
            read_at: NOW,
        }),
        last_activity_at: Some(NOW - 135. * MIN),
        ..ResumeInputs::default()
    }
}

#[test]
fn the_offer_gates_as_chat_surface_does() {
    // ChatSurface.tsx:2210–2229.
    let (offer, key) = resume_offer(&base()).expect("a stale, big, idle session");
    assert_eq!(offer.tokens, 140_000.);
    // `${session.sessionId}:${resumeOfferCandidate.lastActivityAt}`.
    assert_eq!(key, "s1:1794991900000");
    type Gate = (&'static str, fn(&mut ResumeInputs));
    let gated: [Gate; 10] = [
        ("the pref off", |i| i.enabled = false),
        ("no session", |i| i.session_id = None),
        ("an empty session id", |i| {
            i.session_id = Some(String::new())
        }),
        ("replaying", |i| i.replaying = true),
        ("mid-turn", |i| i.pending = true),
        ("another tab writes", |i| i.read_only = true),
        ("compacting", |i| i.compacting = true),
        ("settling", |i| i.settling = true),
        ("no reading", |i| i.reading = None),
        ("no activity", |i| i.last_activity_at = None),
    ];
    for (why, f) in gated {
        let mut i = base();
        f(&mut i);
        assert_eq!(resume_offer(&i), None, "{why}");
    }
    // Answered for this key: hidden; another key (new activity): shown.
    let answered = ResumeInputs {
        answered: Some(key.clone()),
        ..base()
    };
    assert_eq!(resume_offer(&answered), None);
    let moved = ResumeInputs {
        last_activity_at: Some(NOW - 90. * MIN),
        ..answered
    };
    let (_, key2) = resume_offer(&moved).expect("new activity, stale again");
    assert_eq!(key2, "s1:1794994600000");
    // The reading's own percentage plays no part; its tokens do.
    let mut i = base();
    i.reading = Some(ContextSummary {
        percentage: None,
        total_tokens: Some(140_000.),
        max_tokens: None,
        auto_compact_threshold: None,
        is_auto_compact_enabled: None,
        read_at: NOW,
    });
    assert!(resume_offer(&i).is_some());
    i.reading = Some(ContextSummary {
        total_tokens: None,
        max_tokens: None,
        ..i.reading.unwrap()
    });
    assert_eq!(resume_offer(&i), None);
}

// ---------------------------------------------------------- on screen

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

struct Open<'a> {
    shell: Entity<Shell>,
    chat: Arc<FixtureStatus>,
    fx: Arc<FixtureComposer>,
    cx: &'a mut VisualTestContext,
}

/// The fixture shell on its chat route with the status line (its chat
/// idle, its last message `idle_min` before [`NOW`]) and a composer, the
/// status line's clock at [`NOW`]; the first context reading (1.5 s in)
/// reads `tokens` at `pct`%.
fn open<'a>(app: &'a mut TestAppContext, idle_min: f64, tokens: f64, pct: f64) -> Open<'a> {
    open_with(app, idle_min, reading_body(tokens, pct))
}

/// [`open`], the first reading's body as given.
fn open_with<'a>(app: &'a mut TestAppContext, idle_min: f64, body: Value) -> Open<'a> {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let chat = status.chat().clone();
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_parts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            LocalStore::in_memory(),
            window,
            cx,
        );
        shell.set_status_target(status, cx);
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx.clone(), cx));
    settle(cx);
    let status = cx.read(|cx| shell.read(cx).status_view().expect("the status line"));
    status.update(cx, |v, cx| v.set_now(NOW, cx));
    chat.update(|s| {
        assert!(
            !s.replaying,
            "FixtureShellStatus::state_for clears replaying"
        );
        s.pending = false;
        s.messages = vec![
            Arc::new(msg("m1", Some(NOW - (idle_min + 5.) * MIN), false)),
            Arc::new(msg("m2", Some(NOW - idle_min * MIN), false)),
        ];
    });
    reply(&shell, &chat, cx, body);
    settle(cx);
    advance(cx, 1_500);
    Open {
        shell,
        chat,
        fx,
        cx,
    }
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

fn advance(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    settle(cx);
}

fn reading_body(tokens: f64, pct: f64) -> Value {
    json!({ "percentage": pct, "totalTokens": tokens, "maxTokens": 200_000 })
}

/// What the shown session's next context poll answers.
fn reply(shell: &Entity<Shell>, chat: &FixtureStatus, cx: &mut VisualTestContext, body: Value) {
    let tab = cx.read(|cx| shell.read(cx).chat_tab().expect("a tab"));
    chat.reply(&claudius_status::picker::context_url(&tab), 200, body);
}

/// The next reading lands: a turn starts and ends (`useContextWatcher`
/// polls anew on each `pending` change, 1.5 s in), sooner than the idle
/// poll's 30 s, which the headless clock takes long to reach.
fn next_reading(o: &mut Open, tokens: f64, pct: f64) {
    reply(&o.shell, &o.chat, o.cx, reading_body(tokens, pct));
    poll_again(o);
}

fn poll_again(o: &mut Open) {
    o.chat.update(|s| s.pending = true);
    settle(o.cx);
    o.chat.update(|s| s.pending = false);
    settle(o.cx);
    advance(o.cx, 1_500);
}

fn shown(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn offer(o: &mut Open) -> Option<(ResumeSummaryOffer, String)> {
    o.cx.read(|cx| chat_banners::resume_inputs(o.shell.read(cx), cx))
        .as_ref()
        .and_then(resume_offer)
}

/// The offer's title as drawn (`None`: no panel).
fn drawn_title(o: &mut Open) -> Option<String> {
    if !shown(o.cx, "resume-summary-offer") {
        return None;
    }
    assert!(shown(o.cx, "resume-summary-title"));
    offer(o).map(|(offer, _)| resume_offer_title(&offer))
}

fn context_banner_shown(o: &mut Open) -> bool {
    shown(o.cx, "context-warning-banner")
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn sends(fx: &FixtureComposer) -> Vec<String> {
    fx.calls()
        .into_iter()
        .filter_map(|(_, c)| match c {
            SessionCall::Send { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn push_message(o: &mut Open, uuid: &str, at: f64) {
    o.chat
        .update(|s| s.messages.push(Arc::new(msg(uuid, Some(at), false))));
    settle(o.cx);
}

fn store_get(o: &mut Open, key: &str) -> Option<String> {
    o.cx.read(|cx| o.shell.read(cx).store().get(key).map(str::to_owned))
}

fn toast(o: &mut Open) -> Option<String> {
    o.cx.read(|cx| {
        let c = o.shell.read(cx).composer()?;
        c.read(cx).toast().map(str::to_owned)
    })
}

#[test]
fn a_stale_big_session_gets_the_offer_and_the_context_banner_steps_aside() {
    let mut app = app();
    let mut o = open(&mut app, 135., 140_000., 95.);
    assert_eq!(
        drawn_title(&mut o).as_deref(),
        Some("This session is 2h 15m old and 140k tokens.")
    );
    for b in [
        "resume-summary-compact",
        "resume-summary-continue",
        "resume-summary-never",
    ] {
        assert!(shown(o.cx, b), "{b}");
    }
    // 95% is over the default 90, but the offer carries its own Compact
    // (`!resumeOffer`, ChatSurface.tsx:2234).
    let inputs =
        o.cx.read(|cx| chat_banners::banner_inputs(o.shell.read(cx), cx))
            .unwrap();
    assert!(inputs.resume_offer);
    assert!(!context_banner_shown(&mut o));
    // The panel sits above the composer, under nothing else of the column.
    let panel = o.cx.debug_bounds("resume-summary-offer").unwrap();
    let composer = o.cx.debug_bounds("composer").map(|b| b.origin.y);
    if let Some(y) = composer {
        assert!(panel.origin.y + panel.size.height <= y + px(1.));
    }
}

#[test]
fn keeping_the_full_session_hides_it_until_new_activity() {
    let mut app = app();
    let mut o = open(&mut app, 135., 140_000., 95.);
    click(o.cx, "resume-summary-continue");
    assert_eq!(drawn_title(&mut o), None);
    // Answered: the context banner it held back shows.
    assert!(context_banner_shown(&mut o));
    // The next idle poll of the same stretch doesn't bring it back.
    next_reading(&mut o, 141_000., 95.);
    assert_eq!(drawn_title(&mut o), None);
    // A fresh message: not stale any more.
    push_message(&mut o, "m3", NOW - MIN);
    assert_eq!(drawn_title(&mut o), None);
    // Activity that is itself stale by the reading: the offer returns,
    // keyed by it.
    push_message(&mut o, "m3-replaced", NOW - 100. * MIN);
    o.chat.update(|s| {
        s.messages.retain(|m| m.uuid != "m3");
    });
    settle(o.cx);
    assert_eq!(
        drawn_title(&mut o).as_deref(),
        Some("This session is 1h 40m old and 141k tokens.")
    );
    assert!(!context_banner_shown(&mut o));
    assert!(sends(&o.fx).is_empty(), "nothing sent");
}

#[test]
fn resuming_from_a_summary_compacts() {
    let mut app = app();
    let mut o = open(&mut app, 135., 140_000., 40.);
    click(o.cx, "resume-summary-compact");
    // `startCompaction()`: the page's `/compact`, the status line latched,
    // the context banner "Compacting…" (under the threshold).
    assert_eq!(sends(&o.fx), ["/compact"]);
    assert!(o.cx.read(|cx| {
        o.shell
            .read(cx)
            .status_view()
            .unwrap()
            .read(cx)
            .compacting()
    }));
    assert_eq!(drawn_title(&mut o), None);
    assert!(shown(o.cx, "context-warning-banner-compacting"));
    // The compaction ends (a boundary) and settles (4 s at most): the
    // reading is still 140k here, but the offer was answered.
    o.chat.update(|s| {
        s.system_entries.push(
            serde_json::from_value(json!({
                "uuid": "cb-1",
                "afterMessageUuid": "m2",
                "kind": "compact_boundary",
                "label": "Compacted",
            }))
            .unwrap(),
        )
    });
    settle(o.cx);
    advance(o.cx, 4_000);
    let inputs =
        o.cx.read(|cx| chat_banners::resume_inputs(o.shell.read(cx), cx))
            .unwrap();
    assert!(!inputs.compacting && !inputs.settling, "{inputs:?}");
    assert!(inputs.reading.is_some());
    assert_eq!(drawn_title(&mut o), None);
    assert_eq!(sends(&o.fx), ["/compact"]);
}

#[test]
fn dont_ask_again_turns_it_off_and_toasts() {
    let mut app = app();
    let mut o = open(&mut app, 135., 140_000., 95.);
    let (_, key) = offer(&mut o).expect("the offer");
    click(o.cx, "resume-summary-never");
    let answered =
        o.cx.read(|cx| chat_banners::resume_inputs(o.shell.read(cx), cx))
            .and_then(|i| i.answered);
    assert_eq!(answered, Some(key));
    assert_eq!(
        store_get(&mut o, RESUME_SUMMARY_KEY).as_deref(),
        Some("false")
    );
    assert_eq!(toast(&mut o).as_deref(), Some(RESUME_NEVER_TOAST));
    assert_eq!(drawn_title(&mut o), None);
    assert!(context_banner_shown(&mut o));
    assert!(sends(&o.fx).is_empty());
    // Off: stale activity doesn't bring it back.
    push_message(&mut o, "m3", NOW - 100. * MIN);
    assert_eq!(drawn_title(&mut o), None);
    let inputs =
        o.cx.read(|cx| chat_banners::resume_inputs(o.shell.read(cx), cx))
            .unwrap();
    assert!(!inputs.enabled);
    let mut on = ResumeInputs {
        enabled: true,
        ..inputs
    };
    on.read_activity(|| Some(NOW - 100. * MIN));
    assert!(resume_offer(&on).is_some());
}

/// Settings' checkbox after "Don't ask me again" (resume-from-summary.spec.ts
/// :160-166): the shell reads the stored `"false"` into it, unchecked, and
/// checking it stores `"true"` under the key the offer reads
/// (ResumeFromSummarySection.tsx:36-50, resume-from-summary.ts).
#[test]
fn after_dont_ask_again_the_settings_checkbox_is_off_and_checking_it_stores_true() {
    probe::enable();
    let mut app = app();
    let mut o = open(&mut app, 135., 140_000., 95.);
    let data = Arc::new(FixtureSettingsData::new(HashMap::from([
        (Scope::User, json!({})),
        (Scope::Project, json!({})),
        (Scope::Local, json!({})),
    ])));
    o.shell.update(o.cx, |s, cx| {
        s.set_settings_data(data, "/launch/dir".into(), cx)
    });
    settle(o.cx);
    offer(&mut o).expect("the offer");
    click(o.cx, "resume-summary-never");
    assert_eq!(
        store_get(&mut o, RESUME_SUMMARY_KEY).as_deref(),
        Some("false")
    );
    // Tall, so that the section is on screen and can be clicked.
    o.cx.simulate_resize(size(px(1440.), px(9000.)));
    o.shell
        .update(o.cx, |s, cx| s.navigate(Route::Settings, cx));
    settle(o.cx);
    let toggle = |o: &mut Open| {
        o.cx.update(|window, _| probe::find(window, "resume-summary-toggle"))
            .expect("the checkbox is drawn")
    };
    assert_eq!(toggle(&mut o).toggled(), Some(Toggled::False));
    let b = toggle(&mut o).bounds.expect("the checkbox has bounds");
    o.cx.simulate_click(b.center(), Modifiers::default());
    settle(o.cx);
    assert_eq!(
        store_get(&mut o, RESUME_SUMMARY_KEY).as_deref(),
        Some("true")
    );
    assert_eq!(toggle(&mut o).toggled(), Some(Toggled::True));
}

#[test]
fn the_offer_waits_while_the_session_is_busy_or_another_tab_writes() {
    let mut app = app();
    let mut o = open(&mut app, 135., 140_000., 40.);
    assert!(drawn_title(&mut o).is_some());
    let gates: [fn(&mut claudius_client::state::ChatState, bool); 3] = [
        |s, on| s.pending = on,
        |s, on| s.replaying = on,
        |s, on| {
            s.holder_tab_id = Some(if on {
                json!("another-tab")
            } else {
                Value::Null
            })
        },
    ];
    for (n, gate) in gates.into_iter().enumerate() {
        o.chat.update(|s| gate(s, true));
        settle(o.cx);
        assert_eq!(drawn_title(&mut o), None, "gate {n}");
        o.chat.update(|s| gate(s, false));
        settle(o.cx);
        assert!(drawn_title(&mut o).is_some(), "gate {n} lifted");
    }
}

#[test]
fn under_100k_tokens_no_offer_until_a_reading_at_100k() {
    let mut app = app();
    let mut o = open(&mut app, 135., 99_999., 40.);
    assert_eq!(drawn_title(&mut o), None, "under 100k tokens");
    next_reading(&mut o, 100_000., 40.);
    assert_eq!(
        drawn_title(&mut o).as_deref(),
        Some("This session is 2h 15m old and 100k tokens.")
    );
}

#[test]
fn a_session_idle_under_70_minutes_gets_no_offer() {
    let mut app = app();
    let mut o = open(&mut app, 69.9, 500_000., 40.);
    assert_eq!(drawn_title(&mut o), None);
    assert!(
        o.cx.read(|cx| chat_banners::resume_inputs(o.shell.read(cx), cx))
            .is_some()
    );
}

#[test]
fn a_reading_without_a_number_of_tokens_offers_nothing() {
    // `totalTokens ?? 0` (useContextWatcher.ts:57) keeps a string, which
    // `staleResumeOffer` refuses; an absent one is 0.
    let mut app = app();
    let mut o = open_with(
        &mut app,
        135.,
        json!({ "percentage": 40, "totalTokens": "500000" }),
    );
    assert_eq!(drawn_title(&mut o), None);
    reply(&o.shell, &o.chat, o.cx, json!({ "percentage": 40 }));
    poll_again(&mut o);
    assert_eq!(drawn_title(&mut o), None);
    next_reading(&mut o, 500_000., 40.);
    assert!(drawn_title(&mut o).is_some());
}

#[test]
fn leaving_the_chat_route_forgets_the_answer() {
    let mut app = app();
    let mut o = open(&mut app, 135., 140_000., 40.);
    let (_, key) = offer(&mut o).expect("the offer");
    click(o.cx, "resume-summary-continue");
    assert_eq!(drawn_title(&mut o), None);
    let answered = |o: &mut Open| {
        o.cx.read(|cx| chat_banners::resume_inputs(o.shell.read(cx), cx))
            .and_then(|i| i.answered)
    };
    assert_eq!(answered(&mut o), Some(key));
    let chat_path = o.cx.read(|cx| o.shell.read(cx).state().route().pathname());
    o.shell.update(o.cx, |s, cx| s.open_url("/settings", cx));
    settle(o.cx);
    assert_eq!(o.cx.read(|cx| o.shell.read(cx).chat_tab()), None);
    o.shell.update(o.cx, |s, cx| s.open_url(&chat_path, cx));
    settle(o.cx);
    // ChatSurface remounted: its `resumeOfferAnswered` is gone.
    assert!(o.cx.read(|cx| o.shell.read(cx).chat_tab()).is_some());
    assert_eq!(answered(&mut o), None);
    // Another workspace's chat route is another page too, and so is the
    // way back to this one (its tabs known by then: no tab-less frame).
    let stale_again = |o: &mut Open| {
        o.chat.update(|s| {
            assert!(
                !s.replaying,
                "FixtureShellStatus::state_for clears replaying"
            );
            s.pending = false;
            s.messages = vec![Arc::new(msg("m9", Some(NOW - 135. * MIN), false))];
        });
        let status = o.cx.read(|cx| o.shell.read(cx).status_view().unwrap());
        status.update(o.cx, |v, cx| v.set_now(NOW, cx));
        next_reading(o, 140_000., 40.);
        let (_, key) = offer(o).expect("the offer again");
        click(o.cx, "resume-summary-continue");
        assert_eq!(answered(o), Some(key));
    };
    stale_again(&mut o);
    let other = o.cx.read(|cx| {
        let st = o.shell.read(cx).state();
        let active = st.active_workspace().map(|w| w.id.clone());
        st.workspaces()
            .iter()
            .map(|w| w.id.clone())
            .find(|id| Some(id) != active.as_ref())
            .expect("a second workspace")
    });
    o.shell
        .update(o.cx, |s, cx| s.open_url(&format!("/{other}"), cx));
    settle(o.cx);
    assert!(o.cx.read(|cx| o.shell.read(cx).chat_tab()).is_some());
    assert_ne!(
        o.cx.read(|cx| o.shell.read(cx).state().route().pathname()),
        chat_path
    );
    assert_eq!(answered(&mut o), None);
    stale_again(&mut o);
    o.shell.update(o.cx, |s, cx| s.open_url(&chat_path, cx));
    o.cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(o.cx.read(|cx| o.shell.read(cx).chat_tab()).is_some());
    assert_eq!(answered(&mut o), None);
}

#[test]
fn another_session_s_reading_offers_nothing() {
    // `stored.sid === sessionId ? stored.summary : null`
    // (useContextWatcher.ts:91): the chat moves to another session before
    // that session's first reading.
    let mut app = app();
    let mut o = open(&mut app, 135., 140_000., 40.);
    assert!(drawn_title(&mut o).is_some());
    o.chat
        .update(|s| s.session_id = Some("another-session".into()));
    settle(o.cx);
    let inputs =
        o.cx.read(|cx| chat_banners::resume_inputs(o.shell.read(cx), cx))
            .unwrap();
    assert_eq!(inputs.session_id.as_deref(), Some("another-session"));
    assert_eq!(inputs.reading, None);
    assert_eq!(drawn_title(&mut o), None);
}

#[test]
fn fixture_mode_starts_not_replaying_and_shows_the_offer() {
    // U09t: `FixtureShellStatus::state_for` must clear `replaying` so
    // fixture mode can surface the resume offer without a test-side override.
    let mut app = app();
    let mut o = open(&mut app, 90., 120_000., 40.);
    let inputs =
        o.cx.read(|cx| chat_banners::resume_inputs(o.shell.read(cx), cx))
            .expect("resume inputs from FixtureShellStatus");
    assert!(!inputs.replaying);
    assert_eq!(
        drawn_title(&mut o).as_deref(),
        Some("This session is 1h 30m old and 120k tokens.")
    );
}
