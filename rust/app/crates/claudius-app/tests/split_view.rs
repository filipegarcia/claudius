//! Split-view chat panes (U40; `tests/e2e/split-view.spec.ts`):
//! opening/closing via right-click menu, toolbar toggle, and `⌘\`;
//! side-by-side layout with `ChatPaneHeader` and independent composers/drafts;
//! VS Code-style tab focus and routing; active-pane shortcut gating (`⌘⌥T`,
//! `⌘F`/`⌘G`, `⌘W`, composer focus); draggable `SplitDivider` with double-click
//! reset and arrow-key resize; overlays/toasts staying mounted when split
//! closes (`f903bc06`); and persistence across reload.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::pane::PaneId;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::shortcuts::ToggleSplitChat;
use claudius_app::split_view::{
    SPLIT_RATIO_DEFAULT, SPLIT_RATIO_MAX, SPLIT_RATIO_MIN, SPLIT_RATIO_STEP, SplitPaneId,
    split_session_key,
};
use claudius_app::store::{LocalStore, SPLIT_RATIO_KEY};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_ui_driver::Drive as _;
use gpui::{
    Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext,
    VisualTestContext, point, px, size,
};

const W1: &str = "wks_3f2a9c81d0e4";
const WIDTH: f32 = 1440.;

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn open_with(
    app: &mut TestAppContext,
    store: LocalStore,
) -> (Arc<FixtureShellData>, Entity<Shell>, &mut VisualTestContext) {
    let data = Arc::new(FixtureShellData::builtin());
    let dyn_data: Arc<dyn ShellData> = data.clone();
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = claudius_ui_driver::open(app, size(px(WIDTH), px(900.)), |window, cx| {
        Shell::with_parts(
            dyn_data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            store,
            window,
            cx,
        )
    });
    cx.update(|_, cx| shell.update(cx, |s, cx| s.set_composer_target(fx, cx)));
    cx.settle();
    (data, shell, cx)
}

fn open(
    app: &mut TestAppContext,
) -> (Arc<FixtureShellData>, Entity<Shell>, &mut VisualTestContext) {
    open_with(app, LocalStore::in_memory())
}

fn tabs(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace().unwrap().id.clone();
        s.strip(&ws).unwrap().tabs().to_vec()
    })
}

fn primary_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| shell.read(cx).chat_tab())
}

fn split_tab(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| shell.read(cx).split_session_id())
}

fn focused(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> SplitPaneId {
    cx.read(|cx| shell.read(cx).focused_pane())
}

fn ratio(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> f64 {
    cx.read(|cx| shell.read(cx).split_ratio())
}

#[test]
fn open_split_via_context_menu_toolbar_and_shortcut_and_close_cleanly() {
    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    let ids = tabs(&shell, cx);
    assert!(ids.len() >= 3, "fixture has >= 3 tabs: {ids:?}");
    let primary_id = primary_tab(&shell, cx).expect("primary tab bound");
    let other_idx = ids.iter().position(|id| id != &primary_id).unwrap();
    let other_id = ids[other_idx].clone();

    // Initially closed.
    assert!(!cx.read(|cx| shell.read(cx).split_open()));
    assert!(!cx.drawn("split-pane"));
    assert!(!cx.drawn("split-divider"));
    assert!(cx.drawn("tabs-split-toggle"));

    // 1. Open via right-click tab → "Open in split view".
    cx.right_click(&format!("tab-{other_idx}"));
    assert!(cx.drawn("tab-menu"));
    assert!(cx.drawn("tab-menu-split"));
    cx.click("tab-menu-split");

    assert!(cx.read(|cx| shell.read(cx).split_open()));
    assert_eq!(
        primary_tab(&shell, cx).as_deref(),
        Some(primary_id.as_str())
    );
    assert_eq!(split_tab(&shell, cx).as_deref(), Some(other_id.as_str()));
    assert_eq!(focused(&shell, cx), SplitPaneId::Split);

    // Side-by-side geometry: primary on the left, divider in between, split on the right.
    let p_box = cx.bounds("chat-pane-primary");
    let d_box = cx.bounds("split-divider");
    let s_box = cx.bounds("split-pane");
    assert!(
        p_box.origin.x + p_box.size.width <= d_box.origin.x + px(1.),
        "primary left of divider: p={p_box:?} d={d_box:?}"
    );
    assert!(
        d_box.origin.x + d_box.size.width <= s_box.origin.x + px(1.),
        "divider left of split: d={d_box:?} s={s_box:?}"
    );
    assert!(
        (p_box.origin.y - s_box.origin.y).abs() < px(2.),
        "same top y: p={p_box:?} s={s_box:?}"
    );

    // Pane headers: both visible, active accent on split pane.
    assert!(cx.drawn("chat-pane-header-primary"));
    assert!(cx.drawn("chat-pane-header-split"));
    assert!(cx.drawn("chat-pane-active-split"));
    assert!(!cx.drawn("chat-pane-active-primary"));
    assert!(cx.drawn("chat-pane-close"));

    // Strip marks split tab with split indicator.
    let views = cx.read(|cx| shell.read(cx).tab_views());
    assert!(views.iter().any(|t| t.id == other_id && t.split));
    assert!(cx.drawn(&format!("tab-split-indicator-{other_idx}")));

    // 2. Toolbar split toggle closes split; tab stays open in the strip.
    cx.click("tabs-split-toggle");
    assert!(!cx.read(|cx| shell.read(cx).split_open()));
    assert!(!cx.drawn("split-pane"));
    assert_eq!(focused(&shell, cx), SplitPaneId::Primary);
    assert!(tabs(&shell, cx).contains(&other_id));

    // Clicking toggle again reopens split on the next candidate tab.
    cx.click("tabs-split-toggle");
    assert!(cx.read(|cx| shell.read(cx).split_open()));
    assert!(cx.drawn("split-pane"));

    // 3. Close via ChatPaneHeader's close button.
    cx.click("chat-pane-close");
    assert!(!cx.read(|cx| shell.read(cx).split_open()));
    assert!(!cx.drawn("split-pane"));

    // 4. Cmd+\ (ToggleSplitChat action) toggles split open and closed.
    cx.update(|window, cx| window.dispatch_action(Box::new(ToggleSplitChat), cx));
    cx.settle();
    assert!(cx.read(|cx| shell.read(cx).split_open()));
    assert!(cx.drawn("split-pane"));

    cx.update(|window, cx| window.dispatch_action(Box::new(ToggleSplitChat), cx));
    cx.settle();
    assert!(!cx.read(|cx| shell.read(cx).split_open()));
    assert!(!cx.drawn("split-pane"));
}

#[test]
fn independent_composers_and_drafts_per_pane() {
    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    let ids = tabs(&shell, cx);
    let primary_id = primary_tab(&shell, cx).unwrap();
    let split_id = ids.iter().find(|id| *id != &primary_id).unwrap().clone();

    cx.update(|_, cx| shell.update(cx, |s, cx| s.open_in_split(&split_id, cx)));
    cx.settle();

    let primary_composer = cx
        .read(|cx| shell.read(cx).composer())
        .expect("primary composer");
    let split_composer = cx
        .read(|cx| shell.read(cx).split_composer())
        .expect("split composer");
    assert_ne!(
        primary_composer.entity_id(),
        split_composer.entity_id(),
        "each pane has its own ComposerView"
    );

    // Inject a draft into the split pane's composer; primary stays empty.
    cx.update(|window, cx| {
        split_composer.update(cx, |c, cx| c.inject("draft for split", window, cx));
    });
    cx.settle();

    let split_text = cx.read(|cx| {
        split_composer
            .read(cx)
            .editor()
            .read(cx)
            .value()
            .to_string()
    });
    let primary_text = cx.read(|cx| {
        primary_composer
            .read(cx)
            .editor()
            .read(cx)
            .value()
            .to_string()
    });
    assert_eq!(split_text, "draft for split");
    assert_eq!(primary_text, "");

    // Inject a different draft into primary; split keeps its own draft.
    cx.update(|window, cx| {
        primary_composer.update(cx, |c, cx| c.inject("draft for primary", window, cx));
    });
    cx.settle();

    let split_text = cx.read(|cx| {
        split_composer
            .read(cx)
            .editor()
            .read(cx)
            .value()
            .to_string()
    });
    let primary_text = cx.read(|cx| {
        primary_composer
            .read(cx)
            .editor()
            .read(cx)
            .value()
            .to_string()
    });
    assert_eq!(split_text, "draft for split");
    assert_eq!(primary_text, "draft for primary");
}

#[test]
fn vs_code_style_tab_focus_and_routing() {
    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    let ids = tabs(&shell, cx);
    assert!(ids.len() >= 3, "need at least 3 tabs: {ids:?}");

    let id_a = primary_tab(&shell, cx).unwrap();
    let others: Vec<String> = ids.iter().filter(|id| *id != &id_a).cloned().collect();
    let id_b = others[0].clone();
    let id_c = others[1].clone();
    let idx_a = ids.iter().position(|id| id == &id_a).unwrap();
    let idx_b = ids.iter().position(|id| id == &id_b).unwrap();
    let idx_c = ids.iter().position(|id| id == &id_c).unwrap();

    // Open B in split: primary=A, split=B, focused=Split.
    cx.update(|_, cx| shell.update(cx, |s, cx| s.open_in_split(&id_b, cx)));
    cx.settle();
    assert_eq!(focused(&shell, cx), SplitPaneId::Split);

    // Clicking primary pane focuses Primary without changing tabs.
    cx.click("chat-pane-header-primary");
    assert_eq!(focused(&shell, cx), SplitPaneId::Primary);
    assert!(cx.drawn("chat-pane-active-primary"));
    assert!(!cx.drawn("chat-pane-active-split"));

    // Clicking B's tab (already visible in split) focuses Split without switching primary.
    cx.click(&format!("tab-{idx_b}"));
    assert_eq!(focused(&shell, cx), SplitPaneId::Split);
    assert_eq!(primary_tab(&shell, cx).as_deref(), Some(id_a.as_str()));
    assert_eq!(split_tab(&shell, cx).as_deref(), Some(id_b.as_str()));

    // Clicking C's tab while Split is focused opens C in Split (primary stays A).
    cx.click(&format!("tab-{idx_c}"));
    assert_eq!(focused(&shell, cx), SplitPaneId::Split);
    assert_eq!(primary_tab(&shell, cx).as_deref(), Some(id_a.as_str()));
    assert_eq!(split_tab(&shell, cx).as_deref(), Some(id_c.as_str()));

    // Clicking A's tab (already visible in primary) focuses Primary without switching split.
    cx.click(&format!("tab-{idx_a}"));
    assert_eq!(focused(&shell, cx), SplitPaneId::Primary);
    assert_eq!(primary_tab(&shell, cx).as_deref(), Some(id_a.as_str()));
    assert_eq!(split_tab(&shell, cx).as_deref(), Some(id_c.as_str()));

    // Clicking B's tab while Primary is focused opens B in Primary (split stays C).
    cx.click(&format!("tab-{idx_b}"));
    assert_eq!(focused(&shell, cx), SplitPaneId::Primary);
    assert_eq!(primary_tab(&shell, cx).as_deref(), Some(id_b.as_str()));
    assert_eq!(split_tab(&shell, cx).as_deref(), Some(id_c.as_str()));
}

#[test]
fn active_pane_gates_window_shortcuts_and_overlays_remain_mounted_on_close() {
    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    let ids = tabs(&shell, cx);
    let id_a = primary_tab(&shell, cx).unwrap();
    let id_b = ids.iter().find(|id| *id != &id_a).unwrap().clone();

    cx.update(|_, cx| shell.update(cx, |s, cx| s.open_in_split(&id_b, cx)));
    cx.settle();
    assert_eq!(focused(&shell, cx), SplitPaneId::Split);

    // 1. session.focusTitle (Cmd+Alt+T) hits split pane when split is focused.
    let before_primary = cx.read(|cx| shell.read(cx).title_edit_nonce());
    let before_split = cx.read(|cx| shell.read(cx).split_title_edit_nonce());
    cx.simulate_keystrokes("cmd-alt-t");
    cx.settle();
    assert_eq!(
        cx.read(|cx| shell.read(cx).title_edit_nonce()),
        before_primary,
        "primary pane ignored Cmd+Alt+T while split was active"
    );
    assert_eq!(
        cx.read(|cx| shell.read(cx).split_title_edit_nonce()),
        before_split + 1,
        "split pane received Cmd+Alt+T"
    );

    // 2. Cmd+F opens transcript search in the focused (split) pane.
    cx.simulate_keystrokes("cmd-f");
    cx.settle();
    assert!(cx.read(|cx| shell.read(cx).transcript_search_open()));
    assert_eq!(
        cx.read(|cx| shell.read(cx).transcript_search_pane()),
        PaneId::Split
    );

    // Move focus to Primary: Cmd+Alt+T now hits primary pane, not split.
    cx.click("chat-pane-header-primary");
    assert_eq!(focused(&shell, cx), SplitPaneId::Primary);
    cx.simulate_keystrokes("cmd-alt-t");
    cx.settle();
    assert_eq!(
        cx.read(|cx| shell.read(cx).title_edit_nonce()),
        before_primary + 1
    );
    assert_eq!(
        cx.read(|cx| shell.read(cx).split_title_edit_nonce()),
        before_split + 1
    );

    // 3. Overlays stay mounted when split view closes (f903bc06 regression guard).
    cx.update(|window, cx| shell.update(cx, |s, cx| s.open_help(None, window, cx)));
    cx.settle();
    assert!(cx.read(|cx| shell.read(cx).overlay_kind().is_some()));

    cx.update(|_, cx| shell.update(cx, |s, cx| s.close_split(cx)));
    cx.settle();
    assert!(!cx.read(|cx| shell.read(cx).split_open()));
    assert!(
        cx.read(|cx| shell.read(cx).overlay_kind().is_some()),
        "chat overlay stays mounted after closing split view"
    );
    assert!(
        cx.read(|cx| shell.read(cx).is_pane_active(SplitPaneId::Primary)),
        "primary pane is active when split is closed"
    );
}

#[test]
fn split_divider_drag_double_click_arrow_keys_and_persistence_across_reload() {
    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    let ids = tabs(&shell, cx);
    let id_a = primary_tab(&shell, cx).unwrap();
    let id_b = ids.iter().find(|id| *id != &id_a).unwrap().clone();

    cx.update(|_, cx| shell.update(cx, |s, cx| s.open_in_split(&id_b, cx)));
    cx.settle();
    assert!((ratio(&shell, cx) - SPLIT_RATIO_DEFAULT).abs() < 1e-6);

    // 1. Drag divider to ~30% of the split area.
    let area = cx.bounds("split-view-area");
    let div_box = cx.bounds("split-divider");
    let start = div_box.center();
    let target_x = area.origin.x + area.size.width * 0.3;
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        point(target_x, start.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        point(target_x, start.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.settle();

    let after_drag = ratio(&shell, cx);
    assert!(
        (after_drag - 0.3).abs() < 0.03,
        "ratio after drag to 30%: {after_drag}"
    );
    // Stored in LocalStore.
    let stored_ratio = cx.read(|cx| {
        shell
            .read(cx)
            .store()
            .get(SPLIT_RATIO_KEY)
            .map(str::to_owned)
    });
    assert!(stored_ratio.is_some());

    // Drag past left clamp edge → clamped to SPLIT_RATIO_MIN (0.2).
    let div_box = cx.bounds("split-divider");
    let start = div_box.center();
    let far_left = area.origin.x + px(1.);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        point(far_left, start.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        point(far_left, start.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    cx.settle();
    assert!((ratio(&shell, cx) - SPLIT_RATIO_MIN).abs() < 1e-6);

    // 2. Arrow keys on focused divider nudge by ±5% (clamped to [0.2, 0.8]).
    let div_box = cx.bounds("split-divider");
    cx.simulate_mouse_down(div_box.center(), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(div_box.center(), MouseButton::Left, Modifiers::none());
    cx.settle();

    cx.simulate_keystrokes("right");
    cx.settle();
    assert!(
        (ratio(&shell, cx) - (SPLIT_RATIO_MIN + SPLIT_RATIO_STEP)).abs() < 1e-6,
        "right arrow nudges +5%: {}",
        ratio(&shell, cx)
    );

    cx.simulate_keystrokes("left");
    cx.settle();
    assert!(
        (ratio(&shell, cx) - SPLIT_RATIO_MIN).abs() < 1e-6,
        "left arrow nudges -5%: {}",
        ratio(&shell, cx)
    );

    // 3. Double-click divider resets to 0.5.
    let div_box = cx.bounds("split-divider");
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: div_box.center(),
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: div_box.center(),
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    cx.settle();
    assert!(
        (ratio(&shell, cx) - SPLIT_RATIO_DEFAULT).abs() < 1e-6,
        "double-click resets ratio to 0.5: {}",
        ratio(&shell, cx)
    );

    // 4. Nudge to 0.65, then simulate reload by opening a fresh Shell with the
    // same LocalStore — both split session and ratio persist!
    cx.update(|_, cx| shell.update(cx, |s, cx| s.nudge_split_ratio(0.15, cx)));
    cx.settle();
    assert!((ratio(&shell, cx) - 0.65).abs() < 1e-6);
    assert!(ratio(&shell, cx) <= SPLIT_RATIO_MAX);

    let saved_store = cx.read(|cx| shell.read(cx).store().clone());
    assert_eq!(saved_store.get(&split_session_key(W1)), Some(id_b.as_str()));
    assert_eq!(saved_store.split_ratio(), 0.65);

    let mut reloaded_app = self::app();
    let (_, reloaded, rcx) = open_with(&mut reloaded_app, saved_store);
    assert!(rcx.read(|cx| reloaded.read(cx).split_open()));
    assert_eq!(split_tab(&reloaded, rcx).as_deref(), Some(id_b.as_str()));
    assert!((ratio(&reloaded, rcx) - 0.65).abs() < 1e-6);
    assert!(rcx.drawn("split-pane"));
    assert!(rcx.drawn("split-divider"));
}

/// GF640: a zoomed image goes with its tab (another one selected) and with
/// its split pane (closed), so no Escape is left to close it unseen.
#[test]
fn a_zoomed_image_closes_with_its_tab_and_with_its_pane() {
    let mut app = app();
    let (_, shell, cx) = open(&mut app);
    let ids = tabs(&shell, cx);
    let here = primary_tab(&shell, cx).unwrap();
    let mut others = ids.iter().filter(|id| **id != here).cloned();
    let (split, next) = (others.next().unwrap(), others.next().unwrap());
    cx.update(|_, cx| shell.update(cx, |s, cx| s.open_in_split(&split, cx)));
    cx.settle();
    let (main, side) = cx.read(|cx| {
        let s = shell.read(cx);
        (
            s.chat_view(&here).unwrap(),
            s.split_chat_view(&split).unwrap(),
        )
    });
    let zoom = |view: &Entity<claudius_chat::TranscriptView>, cx: &mut VisualTestContext| {
        view.update(cx, |v, cx| {
            v.open_markdown_lightbox("row".into(), "x.png".into(), "x".into(), cx)
        });
        cx.settle();
        assert!(cx.read(|cx| view.read(cx).lightbox().is_some()));
    };
    zoom(&side, cx);
    cx.update(|_, cx| shell.update(cx, |s, cx| s.close_split(cx)));
    cx.settle();
    assert!(cx.read(|cx| side.read(cx).lightbox().is_none()));

    zoom(&main, cx);
    cx.update(|_, cx| shell.update(cx, |s, cx| s.select_tab_routed(&next, cx)));
    cx.settle();
    assert!(cx.read(|cx| main.read(cx).lightbox().is_none()));
}
