//! ContextWarningBanner over the fixture shell (U09n): it shows once the
//! context reading crosses the store's threshold, shows "Compacting…"
//! whenever the status line's `compacting` latch is on (even under the
//! threshold), and after a compaction stays hidden until a fresh reading
//! lands or 4 s pass (ChatSurface.tsx:2150–2235,
//! ContextWarningBanner.tsx). Its rules are pure and tested first.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_app::chat_banners::{
    self, BannerInputs, BannerTone, COMPACT_BLOCKED_TITLE, COMPACT_TITLE, COMPACTION_STALL_HINT,
    CONTEXT_WARNING_KEY, compact_marquee, compaction_stall_hint, context_banner,
    context_warning_pct, context_window_exceeded, format_compact_elapsed,
    should_show_context_warning,
};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_app::store::LocalStore;
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::SessionCall;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_status::FixtureStatus;
use gpui::{
    Entity, FocusHandle, Modifiers, MouseButton, TestAppContext, TestDispatcher, VisualTestContext,
    px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

// ------------------------------------------------------------ the rules

#[test]
fn the_threshold_reads_like_parse_int_and_clamps() {
    // `readSnapshot` (useContextWarning.ts:55): absent or not a number is
    // 90; `parseInt(raw, 10)`, clamped to 0..100 and rounded.
    assert_eq!(context_warning_pct(None), 90.);
    assert_eq!(context_warning_pct(Some("")), 90.);
    assert_eq!(context_warning_pct(Some("abc")), 90.);
    assert_eq!(context_warning_pct(Some("80")), 80.);
    assert_eq!(context_warning_pct(Some(" 85abc")), 85.);
    assert_eq!(context_warning_pct(Some("7.9")), 7.);
    assert_eq!(context_warning_pct(Some("-3")), 0.);
    assert_eq!(context_warning_pct(Some("150")), 100.);
    assert_eq!(context_warning_pct(Some(&"9".repeat(400))), 90.);
}

#[test]
fn the_banner_shows_from_the_threshold_and_always_over_the_window() {
    // `shouldShowContextWarning` (useContextWarning.ts:109).
    assert!(!should_show_context_warning(None, 90.));
    assert!(!should_show_context_warning(Some(f64::NAN), 0.));
    assert!(!should_show_context_warning(Some(89.9), 90.));
    assert!(should_show_context_warning(Some(90.), 90.));
    // 100 is "Never" for the soft nudge, not for an exceeded window.
    assert!(!should_show_context_warning(Some(100.), 100.));
    assert!(should_show_context_warning(Some(100.5), 100.));
    assert!(should_show_context_warning(Some(0.), 0.));
    // `isContextWindowExceeded` (context-overflow.ts:23): strictly over.
    assert!(!context_window_exceeded(100.));
    assert!(context_window_exceeded(100.01));
    assert!(!context_window_exceeded(f64::INFINITY));
}

#[test]
fn the_clock_the_bar_and_the_stall_hint() {
    // `formatElapsed` (ContextWarningBanner.tsx:23).
    assert_eq!(format_compact_elapsed(0), "0:00");
    assert_eq!(format_compact_elapsed(9), "0:09");
    assert_eq!(format_compact_elapsed(75), "1:15");
    assert_eq!(format_compact_elapsed(600), "10:00");
    // The marquee (:89): 30 cells, the 6-cell window's head one cell per
    // 150 ms, wrapping.
    let at = |ms| compact_marquee(ms).chars().collect::<Vec<_>>();
    let full = |v: &[char]| {
        v.iter()
            .enumerate()
            .filter(|(_, c)| **c == '\u{25b0}')
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
    };
    assert_eq!(at(0).len(), 30);
    assert_eq!(full(&at(0)), [0, 1, 2, 3, 4, 5]);
    assert_eq!(full(&at(149)), [0, 1, 2, 3, 4, 5]);
    assert_eq!(full(&at(150)), [1, 2, 3, 4, 5, 6]);
    assert_eq!(full(&at(150 * 27)), [0, 1, 2, 27, 28, 29]);
    assert_eq!(full(&at(150 * 30)), [0, 1, 2, 3, 4, 5]);
    assert!(at(0).iter().all(|c| *c == '\u{25b0}' || *c == '\u{25b1}'));
    // `compactionStallHint` (compaction-stall.ts:13): from 20 s.
    assert_eq!(compaction_stall_hint(19), None);
    assert_eq!(compaction_stall_hint(20), Some(COMPACTION_STALL_HINT));
}

fn inputs(percentage: Option<f64>) -> BannerInputs {
    BannerInputs {
        percentage,
        threshold: 90.,
        ..BannerInputs::default()
    }
}

#[test]
fn the_banner_mounts_on_the_warning_or_while_compacting() {
    // `(showContextWarning || compacting)` (ChatSurface.tsx:2895), with
    // `showContextWarning = !ctxSettling && !resumeOffer && …` (:2232).
    assert_eq!(context_banner(&inputs(Some(50.))), None);
    assert!(context_banner(&inputs(Some(92.))).is_some());
    let settling = BannerInputs {
        settling: true,
        ..inputs(Some(92.))
    };
    assert_eq!(context_banner(&settling), None);
    let offered = BannerInputs {
        resume_offer: true,
        ..inputs(Some(92.))
    };
    assert_eq!(context_banner(&offered), None);
    // Compacting shows it anyway, settling or not, with no reading.
    for i in [inputs(None), inputs(Some(10.)), settling] {
        let b = context_banner(&BannerInputs {
            compacting: true,
            ..i
        })
        .expect("compacting shows the banner");
        assert!(b.compacting);
        assert_eq!(b.headline, "Compacting conversation\u{2026}");
    }
}

#[test]
fn the_copy_tone_and_button_follow_the_state() {
    // ContextWarningBanner.tsx:59–133.
    let b = context_banner(&inputs(Some(91.4))).unwrap();
    assert_eq!(b.pct, 91);
    assert_eq!(b.tone, BannerTone::Amber);
    assert_eq!(b.headline, "Context window is 91% full");
    assert_eq!(
        b.note.as_deref(),
        Some("\u{2014} compact to free up space before auto-compaction kicks in.")
    );
    assert!(!b.exceeded && !b.disabled);
    assert_eq!((b.button, b.title), ("Compact", COMPACT_TITLE));
    assert_eq!((b.elapsed, b.marquee, b.stall), (None, None, None));
    // Red from a rounded 95 (`pct >= 95`); 94.5 rounds up.
    assert_eq!(
        context_banner(&inputs(Some(94.5))).unwrap().tone,
        BannerTone::Red
    );
    assert_eq!(
        context_banner(&inputs(Some(94.4))).unwrap().tone,
        BannerTone::Amber
    );
    // Exceeded reads the raw percentage: 99.5 shows "100%" but isn't.
    let b = context_banner(&inputs(Some(99.5))).unwrap();
    assert_eq!((b.pct, b.exceeded), (100, false));
    assert_eq!(b.headline, "Context window is 100% full");
    let b = context_banner(&inputs(Some(103.2))).unwrap();
    assert!(b.exceeded);
    assert_eq!(b.headline, "Context window exceeded \u{2014} 103% full");
    assert_eq!(
        b.note.as_deref(),
        Some("\u{2014} over the model's context limit; compact now to continue.")
    );
    // Mid-turn: blocked, with its title (`blocked = pending && !compacting`).
    let b = context_banner(&BannerInputs {
        pending: true,
        ..inputs(Some(92.))
    })
    .unwrap();
    assert!(b.disabled);
    assert_eq!((b.button, b.title), ("Compact", COMPACT_BLOCKED_TITLE));
    // Compacting: disabled, "Compacting…", the clock, the bar and (from
    // 20 s) the hint; a mid-turn compaction isn't "blocked".
    let b = context_banner(&BannerInputs {
        compacting: true,
        pending: true,
        elapsed_ms: 21_400,
        ..inputs(Some(97.))
    })
    .unwrap();
    assert!(b.disabled && !b.exceeded);
    assert_eq!((b.button, b.title), ("Compacting\u{2026}", COMPACT_TITLE));
    assert_eq!(b.elapsed.as_deref(), Some("0:21"));
    assert_eq!(b.marquee, Some(compact_marquee(21_400)));
    assert_eq!(b.stall, Some(COMPACTION_STALL_HINT));
    assert_eq!(b.note, None);
    assert_eq!(b.tone, BannerTone::Red);
    // `percentage ?? 0`: compacting with no reading is amber.
    let b = context_banner(&BannerInputs {
        compacting: true,
        ..inputs(None)
    })
    .unwrap();
    assert_eq!((b.pct, b.tone), (0, BannerTone::Amber));
    // Over the window while compacting: "Compacting…" comes first in the
    // copy's chain (`compacting ? … : exceeded ? …`, :99-106), no
    // exceeded note.
    let b = context_banner(&BannerInputs {
        compacting: true,
        ..inputs(Some(103.))
    })
    .unwrap();
    assert!(!b.exceeded);
    assert_eq!(b.headline, "Compacting conversation\u{2026}");
    assert_eq!(b.note, None);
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
/// idle) and a composer; the store holds `threshold` when given; the
/// first context reading (1.5 s in) reads `pct`.
fn open<'a>(app: &'a mut TestAppContext, threshold: Option<&str>, pct: f64) -> Open<'a> {
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let chat = status.chat().clone();
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let mut store = LocalStore::in_memory();
    if let Some(t) = threshold {
        store.set(CONTEXT_WARNING_KEY, t);
    }
    let (shell, cx) = app.add_window_view(|window, cx| {
        let mut shell = Shell::with_parts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        );
        shell.set_status_target(status, cx);
        shell
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    shell.update(cx, |s, cx| s.set_composer_target(fx.clone(), cx));
    settle(cx);
    chat.update(|s| s.pending = false);
    reading(&shell, &chat, cx, pct);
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

/// What the shown session's next context poll answers.
fn reading(shell: &Entity<Shell>, chat: &FixtureStatus, cx: &mut VisualTestContext, pct: f64) {
    let tab = cx.read(|cx| shell.read(cx).chat_tab().expect("a tab"));
    chat.reply(
        &claudius_status::picker::context_url(&tab),
        200,
        json!({ "percentage": pct }),
    );
}

fn failing_reading(shell: &Entity<Shell>, chat: &FixtureStatus, cx: &mut VisualTestContext) {
    let tab = cx.read(|cx| shell.read(cx).chat_tab().expect("a tab"));
    chat.reply(
        &claudius_status::picker::context_url(&tab),
        500,
        json!({ "error": "no" }),
    );
}

fn shown(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

/// Which banner is drawn (`None`: no banner).
fn banner(cx: &mut VisualTestContext) -> Option<&'static str> {
    [
        "context-warning-banner",
        "context-warning-banner-exceeded",
        "context-warning-banner-compacting",
    ]
    .into_iter()
    .find(|s| shown(cx, s))
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(b.center(), Modifiers::default());
    settle(cx);
}

fn compacting(o: &mut Open) -> bool {
    o.cx.read(|cx| {
        o.shell
            .read(cx)
            .status_view()
            .unwrap()
            .read(cx)
            .compacting()
    })
}

/// The session's next `compact_boundary` (compaction done).
fn boundary(chat: &FixtureStatus) {
    chat.update(|s| {
        let n = s.system_entries.len();
        s.system_entries.push(
            serde_json::from_value(json!({
                "uuid": format!("cb-{n}"),
                "afterMessageUuid": "m1",
                "kind": "compact_boundary",
                "label": "Compacted",
            }))
            .unwrap(),
        )
    });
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

#[test]
fn compacting_shows_the_banner_under_the_threshold_with_its_clock() {
    let mut app = app();
    let mut o = open(&mut app, None, 38.);
    assert_eq!(banner(o.cx), None, "38% is under the default 90");
    click(o.cx, "status-line-compact");
    assert!(compacting(&mut o));
    assert_eq!(banner(o.cx), Some("context-warning-banner-compacting"));
    assert!(shown(o.cx, "context-warning-compact-disabled"));
    assert!(shown(o.cx, "context-warning-marquee"));
    assert!(shown(o.cx, "context-warning-spin"));
    assert!(!shown(o.cx, "compaction-stall-hint"));
    let inputs =
        o.cx.read(|cx| chat_banners::banner_inputs(o.shell.read(cx), cx));
    assert_eq!(inputs.map(|i| i.elapsed_ms), Some(0));
    // The clock runs on the 150 ms tick (the stall hint's 20 s is the
    // rule's, tested above).
    advance(o.cx, 450);
    let inputs =
        o.cx.read(|cx| chat_banners::banner_inputs(o.shell.read(cx), cx))
            .unwrap();
    assert_eq!(inputs.elapsed_ms, 450, "{inputs:?}");
    // A boundary ends it; at 38% the banner goes.
    boundary(&o.chat);
    settle(o.cx);
    assert!(!compacting(&mut o));
    assert_eq!(banner(o.cx), None);
    // The next compaction's clock opens at 0:00.
    click(o.cx, "status-line-compact");
    let inputs =
        o.cx.read(|cx| chat_banners::banner_inputs(o.shell.read(cx), cx))
            .unwrap();
    assert!(inputs.compacting);
    assert_eq!(inputs.elapsed_ms, 0);
}

#[test]
fn the_banner_compacts_and_waits_for_a_fresh_reading() {
    let mut app = app();
    let mut o = open(&mut app, None, 95.);
    assert_eq!(banner(o.cx), Some("context-warning-banner"));
    // Its button is `startCompaction`: the page's `/compact`.
    click(o.cx, "context-warning-compact");
    assert_eq!(sends(&o.fx), ["/compact"]);
    assert!(compacting(&mut o));
    assert_eq!(banner(o.cx), Some("context-warning-banner-compacting"));
    // A press on it now does nothing more.
    click(o.cx, "context-warning-compact-disabled");
    assert_eq!(sends(&o.fx), ["/compact"]);
    // Done: still 96% by the next reading, but the banner waits for it.
    reading(&o.shell, &o.chat, o.cx, 96.);
    boundary(&o.chat);
    settle(o.cx);
    assert!(!compacting(&mut o));
    let settling =
        o.cx.read(|cx| o.shell.read(cx).status_view().unwrap().read(cx).settling());
    assert!(settling);
    assert_eq!(banner(o.cx), None);
    // The watcher re-polls 1.5 s after the end (not its 30 s idle beat).
    advance(o.cx, 1_400);
    assert_eq!(banner(o.cx), None);
    advance(o.cx, 100);
    assert_eq!(banner(o.cx), Some("context-warning-banner"));
}

#[test]
fn with_no_fresh_reading_the_settle_ends_after_4_s() {
    let mut app = app();
    let mut o = open(&mut app, None, 92.);
    click(o.cx, "context-warning-compact");
    assert!(compacting(&mut o));
    // The re-poll fails: the last reading stays (92%).
    failing_reading(&o.shell, &o.chat, o.cx);
    boundary(&o.chat);
    settle(o.cx);
    assert_eq!(banner(o.cx), None);
    advance(o.cx, 3_900);
    assert_eq!(banner(o.cx), None);
    advance(o.cx, 100);
    assert_eq!(banner(o.cx), Some("context-warning-banner"));
}

#[test]
fn the_threshold_comes_from_the_store() {
    // "Never" (100) hides the soft nudge at 99%…
    let mut app = app();
    let o = open(&mut app, Some("100"), 99.);
    assert_eq!(banner(o.cx), None);
    // …but not an exceeded window (a turn starting re-polls 1.5 s in).
    reading(&o.shell, &o.chat, o.cx, 103.);
    o.chat.update(|s| s.pending = true);
    settle(o.cx);
    advance(o.cx, 1_500);
    assert_eq!(banner(o.cx), Some("context-warning-banner-exceeded"));
    // A lower threshold shows it earlier.
    let mut app2 = self::app();
    let o2 = open(&mut app2, Some("80"), 81.);
    assert_eq!(banner(o2.cx), Some("context-warning-banner"));
}

#[test]
fn mid_turn_the_banner_s_button_is_blocked() {
    let mut app = app();
    let o = open(&mut app, None, 95.);
    o.chat.update(|s| s.pending = true);
    settle(o.cx);
    assert_eq!(banner(o.cx), Some("context-warning-banner"));
    click(o.cx, "context-warning-compact-disabled");
    assert!(sends(&o.fx).is_empty());
}

/// The focus a middle-button press on `selector` leaves: GPUI focuses a
/// focusable element on any button's press and only a left press clicks,
/// so this names a pressable's own focus handle without running it.
fn press_focus(cx: &mut VisualTestContext, selector: &'static str) -> Option<FocusHandle> {
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_mouse_down(b.center(), MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(b.center(), MouseButton::Middle, Modifiers::none());
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// Tab or Shift-Tab (what gpui-kit's `Root` binds them to) from `from`.
fn step_from(cx: &mut VisualTestContext, from: &FocusHandle, back: bool) -> Option<FocusHandle> {
    cx.update(|window, cx| {
        window.focus(from, cx);
        if back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
    });
    settle(cx);
    cx.update(|window, cx| window.focused(cx))
}

/// `<button disabled={compacting || blocked}>` (ContextWarningBanner.tsx
/// :156) is no Tab stop (T07b2d6): mid-turn Tab passes the banner's
/// button by, and stops on it again once the turn ends.
#[test]
fn the_blocked_compact_button_leaves_the_tab_order() {
    let mut app = app();
    let o = open(&mut app, None, 95.);
    let button = press_focus(o.cx, "context-warning-compact").expect("the button is focusable");
    let before = step_from(o.cx, &button, true).expect("a stop before it");
    let after = step_from(o.cx, &button, false).expect("a stop after it");
    assert_ne!(before, button);
    assert_eq!(step_from(o.cx, &before, false), Some(button.clone()));

    o.chat.update(|s| s.pending = true);
    settle(o.cx);
    assert!(shown(o.cx, "context-warning-compact-disabled"));
    assert_eq!(
        step_from(o.cx, &before, false),
        Some(after.clone()),
        "Tab passes it by"
    );
    assert_eq!(
        step_from(o.cx, &after, true),
        Some(before.clone()),
        "and so does Shift-Tab"
    );

    o.chat.update(|s| s.pending = false);
    settle(o.cx);
    assert!(shown(o.cx, "context-warning-compact"));
    assert_eq!(step_from(o.cx, &before, false), Some(button));
}
