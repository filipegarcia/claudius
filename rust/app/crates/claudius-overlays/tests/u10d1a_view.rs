//! Headless GPUI view tests for the five U10d1a slash-command overlays:
//! `StatusOverlayView`, `RenameOverlayView`, `WorktreesOverlayView`,
//! `OutputStyleOverlayView`, and `MobileQrOverlayView` (macOS / CoreText).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_overlays::data::{FAILED_TO_FETCH, OverlayData, Reply};
use claudius_overlays::fixture::FixtureOverlayData;
use claudius_overlays::mobile;
use claudius_overlays::output_style::{Body as StyleBody, LOAD_FAILED, SET_FAILED};
use claudius_overlays::status::{Account, StatusFacts};
use claudius_overlays::{
    MobileEvent, MobileQrOverlayView, OutputStyleEvent, OutputStyleOverlayView, RenameEvent,
    RenameOverlayView, StatusEvent, StatusOverlayView, WorktreesEvent, WorktreesOverlayView,
};
use gpui::{Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn init(app: &mut TestAppContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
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

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn shown(cx: &mut VisualTestContext, s: &str) -> bool {
    cx.debug_bounds(sel(s)).is_some()
}

fn click(cx: &mut VisualTestContext, s: &str) {
    let b = cx
        .debug_bounds(sel(s))
        .unwrap_or_else(|| panic!("{s} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

#[test]
fn status_overlay_renders_all_eight_rows_updates_facts_and_closes_on_escape() {
    let mut app = app();
    init(&mut app);
    let facts = StatusFacts {
        session_id: Some("sess-42".into()),
        cwd: Some("/demo".into()),
        workspace_id: None,
        model: Some("claude-opus-4-5".into()),
        permission_mode: "acceptEdits".into(),
        ready: true,
        pending: false,
        tool_count: 0,
        agent_count: 2,
        skill_count: 3,
        slash_count: 41,
        main_agent: Some("reviewer".into()),
        worktree: true,
        account: Some(Account {
            label: "Work".into(),
            drift_to: Some("Personal".into()),
        }),
    };
    let (view, cx) = app.add_window_view(move |window, cx| {
        StatusOverlayView::new(facts, ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1200.), px(900.)));
    let events = Rc::new(RefCell::new(Vec::<StatusEvent>::new()));
    let ev = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &StatusEvent, _| {
            ev.borrow_mut().push(e.clone());
        })
        .detach();
    });
    settle(cx);

    assert!(shown(cx, "status-overlay"));
    assert!(shown(cx, "status-list"));
    assert!(shown(cx, "status-account"));
    for i in 0..8 {
        assert!(shown(cx, &format!("status-row-{i}")), "row {i} shown");
    }

    // Updating facts to no account hides status-account.
    view.update(cx, |v, cx| v.set_facts(StatusFacts::default(), cx));
    settle(cx);
    assert!(!shown(cx, "status-account"));

    // Escape closes.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(*events.borrow(), vec![StatusEvent::Close]);
}

#[test]
fn rename_overlay_submit_and_cancel_flow() {
    let mut app = app();
    init(&mut app);
    let (view, cx) =
        app.add_window_view(|window, cx| RenameOverlayView::new(ThemeName::Dark, window, cx));
    cx.simulate_resize(size(px(1200.), px(900.)));
    let events = Rc::new(RefCell::new(Vec::<RenameEvent>::new()));
    let ev = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &RenameEvent, _| {
            ev.borrow_mut().push(e.clone());
        })
        .detach();
    });
    settle(cx);

    // Disabled Save click does not emit.
    click(cx, "rename-save");
    assert!(events.borrow().is_empty());

    // Type a padded title and click Save.
    cx.update(|window, cx| {
        view.update(cx, |v, cx| v.type_title("  New Name  ", window, cx));
    });
    settle(cx);
    click(cx, "rename-save");
    assert_eq!(
        *events.borrow(),
        vec![RenameEvent::Submit("New Name".into())]
    );

    // Click Cancel emits Close.
    click(cx, "rename-cancel");
    assert_eq!(
        *events.borrow(),
        vec![RenameEvent::Submit("New Name".into()), RenameEvent::Close]
    );
}

#[test]
fn worktrees_overlay_loads_refreshes_opens_and_shows_errors() {
    let mut app = app();
    init(&mut app);
    let fx = Arc::new(FixtureOverlayData::demo());
    fx.hold(true);
    let data: Arc<dyn OverlayData> = fx.clone();
    let (view, cx) = app.add_window_view(move |window, cx| {
        WorktreesOverlayView::new(Some("/demo"), data, ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1200.), px(900.)));
    let events = Rc::new(RefCell::new(Vec::<WorktreesEvent>::new()));
    let ev = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &WorktreesEvent, _| {
            ev.borrow_mut().push(e.clone());
        })
        .detach();
    });
    settle(cx);

    // While held: loading indicator is shown.
    assert!(shown(cx, "worktrees-loading"));
    assert!(!shown(cx, "worktree-0"));

    // Release: demo worktrees render.
    assert_eq!(fx.release(), 1);
    settle(cx);
    assert!(!shown(cx, "worktrees-loading"));
    assert!(shown(cx, "worktree-0"));
    assert!(shown(cx, "worktree-current-0"));
    assert!(shown(cx, "worktree-1"));

    // Clicking current worktree's disabled Open button does nothing.
    click(cx, "worktree-open-0");
    assert!(events.borrow().is_empty());

    // Clicking non-current worktree's Open button emits Open(path).
    click(cx, "worktree-open-1");
    assert_eq!(
        *events.borrow(),
        vec![WorktreesEvent::Open(
            "/demo/.claude/worktrees/search-ui".into()
        )]
    );

    // Refresh with an error shows worktrees-error over the existing list.
    fx.hold(false);
    fx.set_worktrees(Err(FAILED_TO_FETCH.into()));
    click(cx, "worktrees-refresh");
    assert!(shown(cx, "worktrees-error"));
    assert!(shown(cx, "worktree-0"));

    // Refresh with empty list shows worktrees-empty and clears error.
    fx.set_worktrees(Ok(Reply::json_ok(&json!({"worktrees": []}))));
    click(cx, "worktrees-refresh");
    assert!(!shown(cx, "worktrees-error"));
    assert!(shown(cx, "worktrees-empty"));

    // Escape closes.
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(events.borrow().last(), Some(&WorktreesEvent::Close));
}

#[test]
fn output_style_overlay_loads_picks_and_handles_failures() {
    let mut app = app();
    init(&mut app);
    let fx = Arc::new(FixtureOverlayData::demo());
    fx.hold(true);
    let data: Arc<dyn OverlayData> = fx.clone();
    let (view, cx) = app.add_window_view(move |window, cx| {
        OutputStyleOverlayView::new("s1", data, ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1200.), px(900.)));
    let events = Rc::new(RefCell::new(Vec::<OutputStyleEvent>::new()));
    let ev = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &OutputStyleEvent, _| {
            ev.borrow_mut().push(e.clone());
        })
        .detach();
    });
    settle(cx);

    assert!(shown(cx, "output-style-loading"));
    assert_eq!(fx.release(), 1);
    settle(cx);
    assert!(!shown(cx, "output-style-loading"));
    assert!(shown(cx, "output-style-row-default"));
    assert!(shown(cx, "output-style-row-concise"));

    // Failed PATCH emits notice and re-enables rows.
    fx.hold(false);
    fx.set_style_answer(Some(Err(FAILED_TO_FETCH.into())));
    click(cx, "output-style-row-concise");
    assert_eq!(
        *events.borrow(),
        vec![OutputStyleEvent::Notice(SET_FAILED.into())]
    );
    assert_eq!(
        cx.read(|cx| view.read(cx).model().busy().map(str::to_owned)),
        None
    );

    // Successful PATCH emits Notice + Close.
    fx.set_style_answer(None);
    click(cx, "output-style-row-concise");
    assert_eq!(
        *events.borrow(),
        vec![
            OutputStyleEvent::Notice(SET_FAILED.into()),
            OutputStyleEvent::Notice("Output style set to concise".into()),
            OutputStyleEvent::Close,
        ]
    );
}

#[test]
fn output_style_overlay_failed_load_shows_empty_and_notice() {
    let mut app = app();
    init(&mut app);
    let fx = Arc::new(FixtureOverlayData::demo());
    fx.set_styles(Err(FAILED_TO_FETCH.into()));
    fx.hold(true);
    let data: Arc<dyn OverlayData> = fx.clone();
    let (view, cx) = app.add_window_view(move |window, cx| {
        OutputStyleOverlayView::new("s1", data, ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1200.), px(900.)));
    let events = Rc::new(RefCell::new(Vec::<OutputStyleEvent>::new()));
    let ev = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &OutputStyleEvent, _| {
            ev.borrow_mut().push(e.clone());
        })
        .detach();
    });
    assert_eq!(fx.release(), 1);
    settle(cx);

    assert!(shown(cx, "output-style-empty"));
    assert_eq!(cx.read(|cx| view.read(cx).model().body()), StyleBody::Empty);
    assert_eq!(
        *events.borrow(),
        vec![OutputStyleEvent::Notice(LOAD_FAILED.into())]
    );
}

#[test]
fn mobile_qr_overlay_renders_qr_opens_link_and_closes() {
    let mut app = app();
    init(&mut app);
    let (view, cx) = app.add_window_view(|window, cx| {
        MobileQrOverlayView::new(mobile::URL, ThemeName::Dark, window, cx)
    });
    cx.simulate_resize(size(px(1200.), px(900.)));
    let events = Rc::new(RefCell::new(Vec::<MobileEvent>::new()));
    let ev = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&view, move |_, e: &MobileEvent, _| {
            ev.borrow_mut().push(e.clone());
        })
        .detach();
    });
    settle(cx);

    assert!(shown(cx, "mobile-overlay"));
    assert!(shown(cx, "mobile-qr"));
    assert!(shown(cx, "mobile-link"));
    assert_eq!(
        cx.read(|cx| view.read(cx).code().map(|q| (q.version, q.size))),
        Some((3, 29))
    );

    click(cx, "mobile-link");
    assert_eq!(
        *events.borrow(),
        vec![MobileEvent::OpenLink(mobile::URL.into())]
    );

    cx.simulate_keystrokes("escape");
    settle(cx);
    assert_eq!(
        *events.borrow(),
        vec![
            MobileEvent::OpenLink(mobile::URL.into()),
            MobileEvent::Close,
        ]
    );
}
