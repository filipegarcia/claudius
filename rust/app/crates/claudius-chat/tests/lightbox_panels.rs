//! U05h and U06e in a headless GPUI window (`TestAppContext`, CoreText): a
//! prompt's thumbnail opens its image in a lightbox that Escape, the X or a
//! click outside the image closes; the rate-limit pill and the hard hit's
//! panel count down to the reset on the clock's ticks and then say the
//! limit has reset; the panel's links and its auto-continue Cancel report
//! their actions; the Opus high-demand panel shows under its reply.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use claudius_chat::TranscriptView;
use claudius_chat::fixture::{DEMO_START_MS, EventLine, FixtureTranscripts};
use claudius_chat::rate_limit::{PURCHASE_CREDITS_URL, UPGRADE_PLAN_URL, UPGRADE_TEAM_URL};
use claudius_chat::rows::{InlinePart, Row, UserSegment};
use claudius_chat::script::{self, LIMIT_RESET_IN, Script};
use claudius_chat::view::PillAction;
use claudius_gpui_theme::ThemeName;
use gpui::{
    Entity, FollowMode, ListOffset, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    cx
}

fn open<'a>(
    app: &'a mut TestAppContext,
    src: &Arc<FixtureTranscripts>,
    height: f32,
) -> (Entity<TranscriptView>, &'a mut VisualTestContext) {
    let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
    let (view, cx) = app.add_window_view(|_, cx| {
        let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
        v.set_now(DEMO_START_MS + 3_600_000.0, cx);
        v
    });
    cx.simulate_resize(size(px(900.), px(height)));
    settle(cx);
    (view, cx)
}

fn source(lines: &[EventLine]) -> Arc<FixtureTranscripts> {
    let src = FixtureTranscripts::new();
    src.insert("s", lines);
    Arc::new(src)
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

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .is_some()
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn update<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&mut TranscriptView, &mut gpui::Context<TranscriptView>) -> R,
) -> R {
    let r = cx.update(|_, cx| view.update(cx, f));
    settle(cx);
    r
}

fn read<R>(
    view: &Entity<TranscriptView>,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&TranscriptView) -> R,
) -> R {
    cx.update(|_, cx| f(view.read(cx)))
}

/// Puts the pinned (image) prompt at the top.
fn show_image_prompt(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) {
    update(view, cx, |v, _| {
        let row = v.pinned().expect("a pinned prompt").0.row;
        v.list_state().set_follow_mode(FollowMode::Normal);
        v.list_state().scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        });
    });
}

fn zoomed(view: &Entity<TranscriptView>, cx: &mut VisualTestContext) -> Option<String> {
    read(view, cx, |v| v.lightbox())
}

// ---- U05h: the lightbox ------------------------------------------------

/// GF903: a picture is read by its bytes, whatever it is declared as, and
/// one that can't be read says so.
#[test]
fn a_thumbnail_s_bytes_say_what_it_is() {
    let turns = script::parity_turns("s", DEMO_START_MS);
    let with = |lines: &[EventLine], from: &str, to: &str| {
        let mut lines = lines.to_vec();
        for l in &mut lines {
            l.data = l.data.replace(from, to);
        }
        assert_ne!(lines, turns);
        lines
    };
    let declared = with(&turns, "image/png", "image/avif");
    let avif = with(&declared, "iVBORw0KGgo", "AAAAHGZ0eXBh");
    for (lines, shown) in [(declared, true), (avif, false)] {
        let mut app = app();
        let (view, cx) = open(&mut app, &source(&lines), 700.);
        show_image_prompt(&view, cx);
        settle(cx);
        assert_eq!(drawn(cx, "user-thumb-image"), shown);
        assert_eq!(drawn(cx, "user-thumb-broken"), !shown);
        click(cx, "user-thumb-button");
        settle(cx);
        assert_eq!(drawn(cx, "transcript-lightbox-broken"), !shown);
    }
}

#[test]
fn a_thumbnail_click_opens_the_lightbox_and_escape_the_x_or_outside_closes_it() {
    let mut app = app();
    let src = source(&script::parity_turns("s", DEMO_START_MS));
    let (view, cx) = open(&mut app, &src, 700.);
    show_image_prompt(&view, cx);
    assert!(!drawn(cx, "transcript-lightbox"));
    let open_it = |cx: &mut VisualTestContext| {
        click(cx, "user-thumb-button");
        assert!(drawn(cx, "transcript-lightbox"));
    };
    open_it(cx);
    assert_eq!(zoomed(&view, cx).as_deref(), Some("Image #1"));
    // The click moved the window's focus there (the TS's button takes it).
    assert!(cx.update(|window, cx| view.read(cx).lightbox_focus().is_focused(window)));
    // Over the whole window, the picture in its middle, the label and X
    // in the top corners.
    let shade = cx.debug_bounds("transcript-lightbox").unwrap();
    assert_eq!(shade.size, size(px(900.), px(700.)), "{shade:?}");
    let image = cx.debug_bounds("transcript-lightbox-image").unwrap();
    assert!(image.size.width > px(0.), "the PNG is drawn: {image:?}");
    let off = image.center() - shade.center();
    assert!(off.x.abs() < px(1.) && off.y.abs() < px(1.), "{image:?}");
    let label = cx.debug_bounds("transcript-lightbox-label").unwrap();
    assert_eq!(label.origin, shade.origin + point(px(16.), px(16.)));
    let x = cx.debug_bounds("transcript-lightbox-close").unwrap();
    assert!(
        x.origin.x > shade.center().x && x.origin.y == px(16.),
        "{x:?}"
    );
    // Escape.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!drawn(cx, "transcript-lightbox"));
    assert_eq!(zoomed(&view, cx), None);
    // The X.
    open_it(cx);
    click(cx, "transcript-lightbox-close");
    assert!(!drawn(cx, "transcript-lightbox"));
    // A click on the picture keeps it; one outside it closes it.
    open_it(cx);
    click(cx, "transcript-lightbox-image");
    assert!(drawn(cx, "transcript-lightbox"));
    cx.simulate_click(
        shade.origin + point(px(40.), shade.size.height - px(40.)),
        Modifiers::default(),
    );
    settle(cx);
    assert!(!drawn(cx, "transcript-lightbox"));
    // A stray Escape with nothing open changes nothing.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(zoomed(&view, cx), None);
}

#[test]
fn opening_and_closing_the_lightbox_ask_for_a_redraw() {
    let mut app = app();
    let src = source(&script::parity_turns("s", DEMO_START_MS));
    let (view, cx) = open(&mut app, &src, 700.);
    show_image_prompt(&view, cx);
    let (uuid, thumb) = read(&view, cx, |v| {
        v.transcript().rows.iter().find_map(|r| match r {
            Row::User(u) => u.body.iter().find_map(|s| match s {
                UserSegment::Images { parts } => parts.iter().find_map(|p| match p {
                    InlinePart::Image(t) => Some((u.uuid.clone(), t.clone())),
                    InlinePart::Text(_) => None,
                }),
                _ => None,
            }),
            _ => None,
        })
    })
    .expect("an attached image");
    let notified = Rc::new(Cell::new(0));
    let seen = notified.clone();
    let _watch = cx.update(|_, cx| cx.observe(&view, move |_, _| seen.set(seen.get() + 1)));
    cx.update(|_, cx| view.update(cx, |v, cx| v.open_lightbox(&uuid, thumb, cx)));
    assert!(notified.get() >= 1, "opening redraws");
    settle(cx);
    assert!(drawn(cx, "transcript-lightbox"));
    let close = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.update(cx, |v, cx| v.close_lightbox(cx)));
    };
    notified.set(0);
    close(cx);
    assert!(notified.get() >= 1, "closing redraws");
    settle(cx);
    // Already closed: nothing to redraw.
    notified.set(0);
    close(cx);
    assert_eq!(notified.get(), 0);
}

#[test]
fn the_lightbox_covers_the_transcript_so_a_click_reaches_nothing_under_it() {
    let mut app = app();
    let src = source(&script::parity_turns("s", DEMO_START_MS));
    let (view, cx) = open(&mut app, &src, 900.);
    // At the bottom: the rate-limit pills, and the image prompt stuck on
    // top (its thumbnail opens the lightbox too).
    let chip = cx
        .debug_bounds("rate-limit-threshold")
        .expect("the warning's threshold chip");
    click(cx, "user-thumb-button");
    assert!(drawn(cx, "transcript-lightbox"));
    cx.simulate_click(chip.center(), Modifiers::default());
    settle(cx);
    assert!(
        !drawn(cx, "transcript-lightbox"),
        "the shade's click closes it"
    );
    assert_eq!(
        read(&view, cx, |v| v.pill_actions().len()),
        0,
        "the chip under the shade isn't clicked"
    );
}

#[test]
fn the_lightbox_goes_with_its_prompt() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user_with_image("See ", script::THUMB_PNG_B64, " please.");
    s.text("msg_1", "Looking.");
    let history = s.take();
    s.text("msg_2", "Still looking.");
    let src = FixtureTranscripts::new();
    src.insert_streaming("s", &history, s.lines());
    let src = Arc::new(src);
    let (view, cx) = open(&mut app, &src, 700.);
    click(cx, "user-thumb-button");
    assert_eq!(zoomed(&view, cx).as_deref(), Some("Image #1"));
    // The transcript moves on: the prompt is still there, so is the image.
    assert!(src.advance("s"));
    settle(cx);
    assert!(drawn(cx, "transcript-lightbox"));
    // The prompt goes (another history, with another prompt): the
    // lightbox with it.
    let mut other = Script::new("s", DEMO_START_MS);
    other.ready().replay_done();
    other.text("msg_9", "Another history.");
    other.user("Another prompt.");
    src.insert("s", &other.lines());
    settle(cx);
    assert_eq!(zoomed(&view, cx), None);
    assert!(!drawn(cx, "transcript-lightbox"));
}

#[test]
fn escape_closes_only_the_lightbox_of_the_window_it_was_pressed_in() {
    let mut app = app();
    let src = source(&script::parity_turns("s", DEMO_START_MS));
    let window = |app: &mut TestAppContext| {
        let source: Arc<dyn claudius_chat::TranscriptSource> = src.clone();
        let w = app.add_window(|_, cx| {
            let mut v = TranscriptView::new(source, "s", ThemeName::Dark, cx);
            v.set_now(DEMO_START_MS + 3_600_000.0, cx);
            v
        });
        let view = w.entity(app).expect("the view");
        let mut cx = VisualTestContext::from_window(w.into(), app);
        cx.simulate_resize(size(px(900.), px(700.)));
        settle(&mut cx);
        (view, cx)
    };
    let (one, mut cx1) = window(&mut app);
    let (two, mut cx2) = window(&mut app);
    for (view, cx) in [(&one, &mut cx1), (&two, &mut cx2)] {
        show_image_prompt(view, cx);
        click(cx, "user-thumb-button");
        assert!(zoomed(view, cx).is_some());
    }
    cx2.simulate_keystrokes("escape");
    settle(&mut cx2);
    settle(&mut cx1);
    assert_eq!(zoomed(&two, &mut cx2), None);
    assert!(zoomed(&one, &mut cx1).is_some(), "the other window's stays");
    cx1.simulate_keystrokes("escape");
    settle(&mut cx1);
    assert_eq!(zoomed(&one, &mut cx1), None);
}

// ---- U06e: the countdown and the panels -------------------------------

/// When [`script::limit_turns`]' limit resets, in ms.
const RESET_MS: f64 = DEMO_START_MS + LIMIT_RESET_IN * 1000.0;

fn limits(extra: serde_json::Value) -> Arc<FixtureTranscripts> {
    source(&script::limit_turns("s", DEMO_START_MS, extra))
}

/// The panel's and the pill's countdowns: whether each line shows `text`.
fn countdowns(cx: &mut VisualTestContext, text: &str) -> (bool, bool) {
    (
        drawn(cx, &format!("rate-limit-hit-countdown:{text}")),
        drawn(cx, &format!("rate-limit-pill-countdown:{text}")),
    )
}

#[test]
fn the_countdowns_tick_to_the_reset_then_the_panel_says_it_has_reset() {
    let mut app = app();
    let (view, cx) = open(&mut app, &limits(json!({})), 1100.);
    update(&view, cx, |v, cx| {
        v.follow_executor_clock(RESET_MS - 3_000.0, cx)
    });
    assert!(drawn(cx, "rate-limit-hit-panel"));
    assert!(read(&view, cx, |v| v.ticking()));
    assert_eq!(countdowns(cx, "00m 03s"), (true, true));
    let t0 = read(&view, cx, |v| v.ticks());
    for left in ["00m 02s", "00m 01s"] {
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx);
        assert_eq!(countdowns(cx, left), (true, true), "{left}");
    }
    // Before the reset: the plan's next steps, and no reset notice.
    assert!(drawn(cx, "rate-limit-hit-link:Upgrade your plan"));
    assert!(!drawn(cx, "rate-limit-reset-notice"));
    // The reset: both countdowns go (a rejection), the panel and the pill
    // say the limit has reset instead of their next steps.
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx);
    assert!(!drawn(cx, "rate-limit-hit-countdown"));
    assert!(!drawn(cx, "rate-limit-pill-countdown"));
    assert!(drawn(cx, "rate-limit-reset-notice"));
    assert!(drawn(cx, "rate-limit-pill-reset-notice"));
    assert!(!drawn(cx, "rate-limit-hit-link:Upgrade your plan"));
    assert_eq!(read(&view, cx, |v| v.ticks()), t0 + 3);
    // Nothing changes from here: the tick stops.
    assert!(!read(&view, cx, |v| v.ticking()));
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_secs(1));
        settle(cx);
    }
    assert_eq!(read(&view, cx, |v| v.ticks()), t0 + 3);
    // Setting the clock re-asks at once: back before the reset restarts
    // the tick, past it stops it again.
    update(&view, cx, |v, cx| v.set_now(RESET_MS - 5_000.0, cx));
    assert_eq!(countdowns(cx, "00m 05s"), (true, true));
    assert!(read(&view, cx, |v| v.ticking()));
    update(&view, cx, |v, cx| v.set_now(RESET_MS, cx));
    assert!(!read(&view, cx, |v| v.ticking()));
}

#[test]
fn the_panel_alone_keeps_the_tick_going() {
    // The hit took the rejection's reset; a later `allowed` for the same
    // limit replaced the pill in place, so only the panel counts down.
    let mut app = app();
    let reset = DEMO_START_MS / 1000.0 + 60.0;
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Keep going.");
    s.rate_limit(json!({"status": "rejected", "rateLimitType": "five_hour", "resetsAt": reset}));
    s.limit_text(
        "msg_1",
        "You've hit your session limit \u{b7} resets 11:14am (Europe/Lisbon)",
    );
    s.result();
    s.rate_limit(json!({"status": "allowed", "rateLimitType": "five_hour"}));
    let (view, cx) = open(&mut app, &source(&s.lines()), 800.);
    update(&view, cx, |v, cx| {
        v.follow_executor_clock(reset * 1000.0 - 2_000.0, cx)
    });
    assert_eq!(countdowns(cx, "00m 02s"), (true, false));
    assert!(!drawn(cx, "rate-limit-pill-countdown:00m 02s"));
    assert!(read(&view, cx, |v| v.ticking()));
    let t0 = read(&view, cx, |v| v.ticks());
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx);
    assert_eq!(countdowns(cx, "00m 01s"), (true, false));
    assert_eq!(read(&view, cx, |v| v.ticks()), t0 + 1);
}

#[test]
fn the_countdown_formats_hours_and_days_and_a_warning_reads_available_now() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("How much is left?");
    s.text("msg_1", "Plenty.");
    let reset = DEMO_START_MS / 1000.0 + 2.0;
    s.rate_limit(
        json!({"status": "allowed_warning", "rateLimitType": "five_hour",
                        "utilization": 0.8, "resetsAt": reset}),
    );
    let (view, cx) = open(&mut app, &source(&s.lines()), 800.);
    for (before, text) in [
        (2.0 * 86_400.0 + 3.0 * 3600.0 + 5.0 * 60.0, "2d 3h 05m"),
        (3.0 * 3600.0 + 61.0, "3h 01m 01s"),
        (59.5, "00m 59s"),
    ] {
        update(&view, cx, |v, cx| v.set_now((reset - before) * 1000.0, cx));
        assert!(
            drawn(cx, &format!("rate-limit-pill-countdown:{text}")),
            "{text}"
        );
    }
    // A soft warning past its reset keeps the line: "Available now".
    update(&view, cx, |v, cx| {
        v.follow_executor_clock(reset * 1000.0 - 1_000.0, cx)
    });
    assert!(drawn(cx, "rate-limit-pill-countdown:00m 01s"));
    // The pill alone keeps the tick going.
    assert!(read(&view, cx, |v| v.ticking()));
    cx.executor().advance_clock(Duration::from_secs(1));
    settle(cx);
    assert!(drawn(cx, "rate-limit-pill-countdown:Available now"));
    assert!(!read(&view, cx, |v| v.ticking()));
}

#[test]
fn the_hit_panel_links_report_their_urls() {
    let mut app = app();
    let (view, cx) = open(&mut app, &limits(json!({})), 1100.);
    assert!(drawn(cx, "rate-limit-hit-resets"));
    for (sel, url) in [
        ("rate-limit-hit-link:Upgrade your plan", UPGRADE_PLAN_URL),
        ("rate-limit-hit-link:Upgrade to Team plan", UPGRADE_TEAM_URL),
    ] {
        click(cx, Box::leak(sel.to_owned().into_boxed_str()));
        assert_eq!(
            read(&view, cx, |v| v.pill_actions().last().cloned()),
            Some(PillAction::OpenUrl(url.into())),
            "{sel}"
        );
    }
    // A credits wall: the purchase link.
    let mut app2 = self::app();
    let (view, cx) = open(
        &mut app2,
        &limits(json!({"errorCode": "credits_required", "hasChargeableSavedPaymentMethod": true})),
        1100.,
    );
    assert!(!drawn(cx, "rate-limit-hit-link:Upgrade your plan"));
    click(cx, "buy-credits-link");
    assert_eq!(
        read(&view, cx, |v| v.pill_actions().last().cloned()),
        Some(PillAction::OpenUrl(PURCHASE_CREDITS_URL.into()))
    );
}

#[test]
fn auto_continue_shows_its_notice_and_cancel_asks_the_host_to_turn_it_off() {
    let mut app = app();
    let (view, cx) = open(&mut app, &limits(json!({})), 1100.);
    assert!(!drawn(cx, "auto-continue-notice"), "off by default");
    update(&view, cx, |v, cx| v.set_auto_continue(true, cx));
    assert!(drawn(cx, "auto-continue-notice"));
    click(cx, "auto-continue-cancel");
    assert_eq!(
        read(&view, cx, |v| v.pill_actions().to_vec()),
        vec![PillAction::CancelAutoContinue]
    );
    // As MessageList: the setting is only re-read when the host says so.
    assert!(drawn(cx, "auto-continue-notice"));
    update(&view, cx, |v, cx| v.set_auto_continue(false, cx));
    assert!(!drawn(cx, "auto-continue-notice"));
    // Past the reset there's nothing to continue.
    update(&view, cx, |v, cx| {
        v.set_auto_continue(true, cx);
        v.set_now(RESET_MS, cx);
    });
    assert!(!drawn(cx, "auto-continue-notice"));
}

/// The options only the draw reads (`showMessageTimestamps`,
/// `SystemPillLevers`, `autoContinueAtUsageLimit`) patch no row (U05y), so
/// each setter asks for the frame itself; setting the same value again
/// asks for nothing.
#[test]
fn an_option_only_the_draw_reads_asks_for_a_frame() {
    let mut app = app();
    let (view, cx) = open(&mut app, &limits(json!({})), 1100.);
    let notified = Rc::new(Cell::new(0));
    let seen = notified.clone();
    let _watch = cx.update(|_, cx| cx.observe(&view, move |_, _| seen.set(seen.get() + 1)));
    let levers = claudius_chat::rate_limit::Levers {
        model: Some("claude-opus-4-5".into()),
        ..Default::default()
    };
    type Set = Box<dyn Fn(&mut TranscriptView, &mut gpui::Context<TranscriptView>)>;
    let sets: [(&str, Set); 3] = [
        (
            "timestamps",
            Box::new(|v, cx| v.set_show_timestamps(false, cx)),
        ),
        (
            "levers",
            Box::new(move |v, cx| v.set_levers(levers.clone(), cx)),
        ),
        (
            "auto-continue",
            Box::new(|v, cx| v.set_auto_continue(true, cx)),
        ),
    ];
    for (name, set) in &sets {
        notified.set(0);
        cx.update(|_, cx| view.update(cx, |v, cx| set(v, cx)));
        assert!(notified.get() >= 1, "{name} redraws");
        settle(cx);
        notified.set(0);
        cx.update(|_, cx| view.update(cx, |v, cx| set(v, cx)));
        assert_eq!(notified.get(), 0, "{name} again: nothing to redraw");
    }
}

/// U46b. The limit panels answer the engine's synthetic API error only
/// (`script::limit_text`, mock-chat.ts's `apiErrorText`: `error:
/// "rate_limit"`, model `<synthetic>`). An ordinary reply in the same
/// words, after the same rejection, stays a reply (CC 2.1.332,
/// use-session.ts `isRateLimitHitMessage`).
#[test]
fn only_the_synthetic_error_draws_a_limit_panel() {
    let limit = "You've hit your session limit \u{b7} resets 11:14am (Europe/Lisbon)";
    let credits = "Opus 4.5 requires usage credits.";
    for (prose, panel) in [
        (limit, "rate-limit-hit-panel"),
        (credits, "model-needs-credits-title"),
    ] {
        for synthetic in [false, true] {
            let mut app = app();
            let mut s = Script::new("s", DEMO_START_MS);
            s.ready().replay_done();
            s.user("Keep going.");
            s.rate_limit(json!({"status": "rejected", "rateLimitType": "five_hour",
                                "resetsAt": DEMO_START_MS / 1000.0 + 7200.0}));
            if synthetic {
                s.limit_text("msg_1", prose);
            } else {
                s.text("msg_1", prose);
            }
            s.result();
            let (_view, cx) = open(&mut app, &source(&s.lines()), 800.);
            assert_eq!(
                drawn(cx, panel),
                synthetic,
                "{prose} (synthetic: {synthetic})"
            );
            if !synthetic {
                assert!(!drawn(cx, "rate-limit-hit-panel"), "{prose}");
                assert!(!drawn(cx, "model-needs-credits-title"), "{prose}");
                assert!(!drawn(cx, "rate-limit-hit-countdown"), "{prose}");
            }
        }
    }
}

#[test]
fn a_credits_only_model_gets_its_own_panel() {
    let mut app = app();
    let mut s = Script::new("s", DEMO_START_MS);
    s.ready().replay_done();
    s.user("Use Opus.");
    s.limit_text("msg_1", "Opus 4.5 requires usage credits.");
    let (view, cx) = open(&mut app, &source(&s.lines()), 800.);
    assert!(drawn(cx, "model-needs-credits-title"));
    assert!(drawn(cx, "model-needs-credits-options"));
    assert!(drawn(cx, "model-needs-credits-switch-hint"));
    assert!(
        !drawn(cx, "rate-limit-hit-countdown"),
        "no window to count down"
    );
    assert!(!read(&view, cx, |v| v.ticking()));
    click(cx, "model-needs-credits-turn-on-link");
    assert_eq!(
        read(&view, cx, |v| v.pill_actions().last().cloned()),
        Some(PillAction::OpenUrl(PURCHASE_CREDITS_URL.into()))
    );
}

#[test]
fn a_per_model_limit_names_the_model_it_fell_back_to() {
    let mut app = app();
    let open_with = |app: &mut TestAppContext, kind: &str| {
        let mut s = Script::new("s", DEMO_START_MS);
        s.event(json!({"type": "ready", "sessionId": "s", "fallbackModel": "claude-sonnet-4-5"}));
        s.replay_done();
        s.user("Keep going on Opus.");
        s.rate_limit(json!({"status": "rejected", "rateLimitType": kind,
                            "resetsAt": DEMO_START_MS / 1000.0 + 7200.0}));
        s.limit_text(
            "msg_1",
            "You've hit your Opus limit \u{b7} resets 11:14am (Europe/Lisbon)",
        );
        s.result();
        let (_, cx) = open(app, &source(&s.lines()), 800.);
        drawn(cx, "rate-limit-hit-fallback")
    };
    assert!(open_with(&mut app, "seven_day_opus"));
    let mut app2 = self::app();
    assert!(
        !open_with(&mut app2, "seven_day"),
        "a plan-wide limit has no fallback"
    );
}

#[test]
fn the_high_demand_panel_shows_under_its_reply_only() {
    let mut app = app();
    let (view, cx) = open(&mut app, &limits(json!({})), 1100.);
    assert!(drawn(cx, "opus-high-demand-panel"));
    let flagged: Vec<bool> = read(&view, cx, |v| {
        v.transcript()
            .rows
            .iter()
            .filter_map(|r| match r {
                Row::Assistant(a) => Some(a.opus_high_demand),
                _ => None,
            })
            .collect()
    });
    assert_eq!(flagged, [false, false, true]);
    // The panel sits under the notice's reply, after the hit's panel.
    let hit = cx.debug_bounds("rate-limit-hit-panel").unwrap();
    let busy = cx.debug_bounds("opus-high-demand-panel").unwrap();
    assert!(busy.origin.y > hit.origin.y + hit.size.height);
    // A transcript without the notice: no panel, and no placeholder badge.
    let mut app2 = self::app();
    let (_, cx) = open(
        &mut app2,
        &source(&script::code_turn("s", DEMO_START_MS)),
        800.,
    );
    assert!(!drawn(cx, "opus-high-demand-panel"));
    assert!(!drawn(cx, "rate-limit-hit-panel"));
}
