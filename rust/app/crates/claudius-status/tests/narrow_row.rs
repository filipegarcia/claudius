//! The status line's row when it is narrower than its content (U09l), in
//! a headless GPUI window over a [`FixtureStatus`] with the seams, a
//! worktree, Compact and Clear: at 1440, 1280, 1024 and 800 px no two
//! items overlap, the workspace name and the model label give up width
//! (truncating) while every other item keeps its own, and what still
//! doesn't fit runs off the row's right edge, clipped, as CSS lays out
//! StatusLine.tsx's row (`min-width: auto`, `min-w-0`, `truncate`,
//! `shrink-0`, the `clip-path` backstop). The expected layout is CSS's
//! flex-shrink resolution ([`css_shrink`]) over the widths the same items
//! take when the row has room. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_gpui_theme::ThemeName;
use claudius_status::line::{self, RowItem};
use claudius_status::notify::Permission;
use claudius_status::picker;
use claudius_status::seams::{Mark, WorkspaceEntry};
use claudius_status::{FixtureStatus, StatusHost, StatusLineView, StatusTarget};
use gpui::{Bounds, Pixels, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const T0: f64 = 1_795_683_600_000.0;
/// The row's `px-4` and `gap-3`, the right cluster's `gap-2`.
const PAD: f32 = 16.;
const GAP: f32 = 12.;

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

fn workspace(name: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        id: "wks_demo".into(),
        name: name.into(),
        root_path: "/Users/demo/project".into(),
        mark: Mark::Letter {
            letter: "P".into(),
            color: "#d97757".into(),
        },
        defaults: json!({ "verbose": "normal", "notifications": { "enabled": true } }),
    }
}

fn host(name: &str) -> StatusHost {
    let w = workspace(name);
    StatusHost {
        workspace: Some(w.clone()),
        workspaces: vec![w].into(),
        active_id: Some("wks_demo".into()),
        cycle_focus: true,
        notifications: Some(Permission::Granted),
        tab: Some("s1".into()),
        ..StatusHost::default()
    }
}

/// U09d's Compact + Clear scene: the seams, a worktree, a cost, the
/// context chip, the done time.
fn chat(model: &str) -> Arc<FixtureStatus> {
    let chat = FixtureStatus::new("s1");
    chat.update(|s| {
        s.model = json!(model);
        s.cwd = json!("/Users/demo/project");
        s.agent_cwd = Some(json!("/Users/demo/project/.claude/worktrees/status-line"));
        s.permission_mode = Some(json!("acceptEdits"));
        s.usage = json!({ "totalCostUsd": 0.4821, "outputTokens": 18_432 });
        s.last_turn_completed_at = Some(T0 - 120_000.);
    });
    chat.reply(&picker::context_url("s1"), 200, json!({ "percentage": 62 }));
    chat.reply(
        &picker::settings_url(Some("/Users/demo/project")).unwrap(),
        200,
        json!({ "settings": {} }),
    );
    chat.reply(
        "/api/workspaces/wks_demo",
        200,
        json!({ "id": "wks_demo", "defaults": { "verbose": "normal" } }),
    );
    chat
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn open<'a>(
    app: &'a mut TestAppContext,
    chat: &Arc<FixtureStatus>,
    name: &str,
    width: f32,
) -> &'a mut VisualTestContext {
    let target: Arc<dyn StatusTarget> = chat.clone();
    let host = host(name);
    let (_view, cx) = app.add_window_view(|_, cx| {
        let mut v = StatusLineView::new(target, ThemeName::Dark, cx);
        v.set_now(T0, cx);
        v.set_host(host, cx);
        v.set_on_compact(|_, _| {}, cx);
        v.set_on_clear(|_, _| {}, cx);
        v
    });
    resize(cx, width);
    // The context poll's first reading.
    cx.executor()
        .advance_clock(Duration::from_millis(picker::CONTEXT_FIRST_POLL_MS));
    settle(cx);
    cx
}

fn resize(cx: &mut VisualTestContext, width: f32) {
    cx.simulate_resize(size(px(width), px(200.)));
    settle(cx);
}

fn bounds(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(s)
}

/// The row's flex items, left to right, by selector, with whether each
/// may shrink (StatusLine.tsx:321–533).
fn left_items(deprecated: bool) -> Vec<(&'static str, RowItem)> {
    vec![
        ("status-line-workspace", RowItem::Workspace),
        ("status-line-sep-workspace", RowItem::Separator),
        ("status-line-dot-idle", RowItem::Dot),
        ("session-picker-button", RowItem::SessionPicker),
        ("status-line-worktree", RowItem::Worktree),
        ("status-line-sep-session", RowItem::Separator),
        ("status-line-text", RowItem::Label),
        ("status-line-sep-label", RowItem::Separator),
        if deprecated {
            ("status-line-model-deprecated", RowItem::DeprecatedModel)
        } else {
            ("status-line-model", RowItem::Model)
        },
        ("status-line-sep-model", RowItem::Separator),
        ("status-line-agent", RowItem::Agent),
        ("status-line-right", RowItem::Right),
    ]
}

/// The right cluster's items, left to right (`gap-2`).
const RIGHT: [&str; 10] = [
    "status-line-cost",
    "status-line-context",
    "status-line-compact",
    "status-line-clear",
    "session-notify-trigger",
    "status-line-copy",
    "focus-toggle",
    "verbose-selector",
    "mode-selector-trigger",
    "status-line-done",
];

/// CSS's flex-shrink resolution for a nowrap row (css-flexbox-1 §9.7):
/// the negative free space goes to the items that may shrink in
/// proportion to `flex-shrink × base size` (all `flex-shrink: 1` here),
/// each clamped at its minimum, refreezing until no item violates.
/// `items`: (base, min); `None` min: doesn't shrink. Returns the widths.
fn css_shrink(container: f32, gaps: f32, items: &[(f32, Option<f32>)]) -> Vec<f32> {
    let mut out: Vec<f32> = items.iter().map(|(b, _)| *b).collect();
    let mut frozen: Vec<bool> = items.iter().map(|(_, m)| m.is_none()).collect();
    loop {
        let used: f32 = out
            .iter()
            .zip(&frozen)
            .map(|(w, f)| if *f { *w } else { 0. })
            .sum();
        let unfrozen_base: f32 = items
            .iter()
            .zip(&frozen)
            .filter(|(_, f)| !**f)
            .map(|((b, _), _)| *b)
            .sum();
        let free = container - gaps - used - unfrozen_base;
        if free >= 0. || unfrozen_base == 0. {
            for (i, (b, _)) in items.iter().enumerate() {
                if !frozen[i] {
                    out[i] = *b;
                }
            }
            return out;
        }
        let mut violated = false;
        for (i, (b, m)) in items.iter().enumerate() {
            if frozen[i] {
                continue;
            }
            let target = b + free * b / unfrozen_base;
            let min = m.unwrap_or(0.);
            if target < min {
                out[i] = min;
                frozen[i] = true;
                violated = true;
            } else {
                out[i] = target;
            }
        }
        if !violated {
            return out;
        }
    }
}

#[test]
fn css_shrink_takes_from_the_shrinkable_items_by_their_size() {
    // No shortfall: nothing shrinks.
    assert_eq!(
        css_shrink(100., 0., &[(40., Some(0.)), (30., None)]),
        vec![40., 30.]
    );
    // 30 short over bases 40 and 20: 20 and 10 off.
    assert_eq!(
        css_shrink(100., 10., &[(40., Some(0.)), (20., Some(0.)), (60., None)]),
        vec![20., 10., 60.]
    );
    // A minimum freezes its item; the rest takes the remainder.
    assert_eq!(
        css_shrink(100., 10., &[(40., Some(30.)), (20., Some(0.)), (60., None)]),
        vec![30., 0., 60.]
    );
}

/// What the row lays out as at `width`, against CSS over the natural
/// widths (`natural`: the items' widths when the row had room).
fn check_row(cx: &mut VisualTestContext, width: f32, natural: &[f32], deprecated: bool) {
    resize(cx, width);
    let items = left_items(deprecated);
    let got: Vec<Bounds<Pixels>> = items
        .iter()
        .map(|(s, _)| bounds(cx, s).unwrap_or_else(|| panic!("{s} at {width}")))
        .collect();
    let row = bounds(cx, "status-line").unwrap();
    assert_eq!(f32::from(row.size.width), width);
    // The minimums: the chip down to its icon, the label to nothing (its
    // `truncate` span has no padding of its own).
    let spec: Vec<(f32, Option<f32>)> = items
        .iter()
        .zip(natural)
        .map(|((_, item), w)| {
            let min = match item {
                RowItem::Workspace => Some(line::WORKSPACE_CHIP_MIN_PX),
                RowItem::Model => Some(0.),
                _ => None,
            };
            assert_eq!(min.is_some(), item.shrinks(), "{item:?}");
            (*w, min)
        })
        .collect();
    let gaps = GAP * (items.len() - 1) as f32;
    let want = css_shrink(width - 2. * PAD, gaps, &spec);
    let mut x = PAD;
    for (i, ((s, item), b)) in items.iter().zip(&got).enumerate() {
        let w = f32::from(b.size.width);
        assert!(
            (w - want[i]).abs() <= 1.,
            "{s} at {width}: width {w}, CSS {}",
            want[i]
        );
        // `ml-auto` takes the room left; with none, the cluster follows.
        let left = if *item == RowItem::Right {
            x.max(width - PAD - want[i])
        } else {
            x
        };
        assert!(
            (f32::from(b.left()) - left).abs() <= 1.5,
            "{s} at {width}: left {}, CSS {left}",
            f32::from(b.left())
        );
        x = left + want[i] + GAP;
    }
    // No two items overlap.
    for pair in got.windows(2) {
        assert!(
            pair[0].right() <= pair[1].left() + px(0.5),
            "{width}: {pair:?}"
        );
    }
    let right: Vec<Bounds<Pixels>> = RIGHT
        .iter()
        .map(|s| bounds(cx, s).unwrap_or_else(|| panic!("{s} at {width}")))
        .collect();
    for pair in right.windows(2) {
        assert!(
            pair[0].right() + px(7.5) <= pair[1].left(),
            "{width}: {pair:?}"
        );
    }
}

/// Which right-cluster items are cut off at `width` (their right edge
/// past the row's, the `clip-path`).
fn clipped(cx: &mut VisualTestContext, width: f32) -> Vec<&'static str> {
    RIGHT
        .iter()
        .copied()
        .filter(|s| f32::from(bounds(cx, s).unwrap().right()) > width + 0.5)
        .collect()
}

fn naturals(cx: &mut VisualTestContext, deprecated: bool) -> Vec<f32> {
    // Room for everything: each item at its own width.
    resize(cx, 2400.);
    left_items(deprecated)
        .iter()
        .map(|(s, _)| f32::from(bounds(cx, s).unwrap().size.width))
        .collect()
}

#[gpui::test]
fn narrower_than_its_content_the_row_shrinks_the_name_and_the_model_and_clips_the_rest() {
    let mut app = app();
    let chat = chat("claude-opus-4-5");
    let cx = open(&mut app, &chat, "project", 2400.);
    let natural = naturals(cx, false);
    let name_full = f32::from(bounds(cx, "status-line-workspace-name").unwrap().size.width);
    assert!(name_full > 20., "{name_full}");
    for width in [1440., 1280., 1024.] {
        check_row(cx, width, &natural, false);
        // `WIDE_PX` (1024 px) and up keeps the right-cluster labels.
        assert!(bounds(cx, "status-line-compact-label").is_some(), "{width}");
    }
    let width_of =
        |cx: &mut VisualTestContext, s: &str| f32::from(bounds(cx, s).unwrap().size.width);
    let model_full = natural[8];
    // 1500: the name and the label each give up a share.
    resize(cx, 1500.);
    let name = width_of(cx, "status-line-workspace-name");
    assert!(name > 0. && name < name_full, "{name}");
    let model = width_of(cx, "status-line-model");
    assert!(model > 0. && model < model_full, "{model}");
    // 1440: the name is gone (the chip keeps its icon), the label
    // truncates, everything else fits.
    resize(cx, 1440.);
    assert!(width_of(cx, "status-line-workspace-name") <= 0.5);
    assert_eq!(
        width_of(cx, "status-line-workspace"),
        line::WORKSPACE_CHIP_MIN_PX
    );
    let model = width_of(cx, "status-line-model");
    assert!(model > 0. && model < model_full, "{model}");
    assert!(clipped(cx, 1440.).is_empty(), "{:?}", clipped(cx, 1440.));
    // 1280: the label is gone too, and the mode and the done time run off
    // the edge.
    resize(cx, 1280.);
    assert!(width_of(cx, "status-line-model") <= 0.5);
    assert_eq!(
        clipped(cx, 1280.),
        ["mode-selector-trigger", "status-line-done"]
    );
    // Narrower, more of the cluster goes.
    resize(cx, 1024.);
    assert_eq!(
        clipped(cx, 1024.),
        [
            "status-line-copy",
            "focus-toggle",
            "verbose-selector",
            "mode-selector-trigger",
            "status-line-done"
        ]
    );
    // Below `WIDE_PX` (1024 px), right-cluster labels collapse to icon-only.
    resize(cx, 800.);
    assert!(bounds(cx, "status-line-compact-label").is_none());
    assert!(bounds(cx, "mode-selector-label").is_none());
}

#[gpui::test]
fn the_deprecated_model_chip_keeps_its_width() {
    // The end-of-life chip has no `truncate` of its own (:425): only the
    // workspace chip gives up width.
    let mut app = app();
    let chat = chat("claude-3-opus-20240229");
    let cx = open(&mut app, &chat, "project", 2400.);
    let natural = naturals(cx, true);
    for width in [1440., 1280., 1024.] {
        check_row(cx, width, &natural, true);
    }
}

#[gpui::test]
fn a_long_workspace_name_is_capped_at_14rem() {
    // `max-w-[10rem] sm:max-w-[14rem]` (:768), a viewport breakpoint.
    let mut app = app();
    let chat = chat("claude-opus-4-5");
    let name = "a workspace whose name runs on and on past any cap";
    let cx = open(&mut app, &chat, name, 2400.);
    let chip = bounds(cx, "status-line-workspace").unwrap();
    assert_eq!(f32::from(chip.size.width), 224.);
    // Under `sm` (640 px of window) the cap is 10rem.
    resize(cx, 600.);
    let chip = bounds(cx, "status-line-workspace").unwrap();
    assert!(f32::from(chip.size.width) <= 160., "{chip:?}");
}

#[test]
fn only_the_workspace_chip_and_the_model_label_shrink() {
    // `min-w-0` (StatusLine.tsx:755) and `truncate` (:448); every other
    // item keeps `min-width: auto`, the right cluster is `shrink-0`.
    use RowItem::*;
    for item in [
        Separator,
        Dot,
        SessionPicker,
        Worktree,
        Reconnecting,
        Label,
        DeprecatedModel,
        Agent,
        Account,
        Right,
    ] {
        assert!(!item.shrinks(), "{item:?}");
    }
    assert!(Workspace.shrinks());
    assert!(Model.shrinks());
}

#[test]
fn the_labels_cap_is_14rem_from_sm_and_10rem_under() {
    // `max-w-[10rem] sm:max-w-[14rem]` (:448, :768): `sm` is 640 px of
    // viewport.
    assert_eq!(line::SM_VIEWPORT_PX, 640.);
    assert_eq!(line::label_max_w(640.), 224.);
    assert_eq!(line::label_max_w(1440.), 224.);
    assert_eq!(line::label_max_w(639.), 160.);
    assert_eq!(line::label_max_w(0.), 160.);
    // The chip's floor: `px-1`, the 16 px icon and `gap-1.5`.
    assert_eq!(line::WORKSPACE_CHIP_MIN_PX, 30.);
}

#[gpui::test]
fn a_long_model_label_is_capped_at_14rem_and_truncates() {
    // `max-w-[10rem] truncate … sm:max-w-[14rem]` (:448): an id with no
    // friendly name runs past the cap.
    let mut app = app();
    let chat = chat("my-custom-fine-tuned-model-with-a-rather-long-name-v2");
    let cx = open(&mut app, &chat, "project", 2400.);
    let label = bounds(cx, "status-line-model").unwrap();
    assert_eq!(f32::from(label.size.width), 224.);
    resize(cx, 600.);
    let label = bounds(cx, "status-line-model").unwrap();
    assert!(f32::from(label.size.width) <= 160., "{label:?}");
}

/// The status line left of a 300 px neighbour (the rail).
struct Beside {
    line: gpui::Entity<StatusLineView>,
}

impl gpui::Render for Beside {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement as _, Styled as _};
        gpui::div()
            .size_full()
            .flex()
            .child(gpui::div().flex_1().min_w_0().child(self.line.clone()))
            .child(gpui::div().flex_none().w(px(300.)).h_full())
    }
}

#[gpui::test]
fn what_runs_past_the_row_is_cut_off() {
    // `[clip-path:inset(-100vh_0_-100vh_0)]` (:321): the items past the
    // row's edge don't paint or take presses over the neighbour.
    let mut app = app();
    let chat = chat("claude-opus-4-5");
    let target: Arc<dyn StatusTarget> = chat.clone();
    let host = host("project");
    let (_beside, cx) = app.add_window_view(|_, cx| {
        let line = gpui::AppContext::new(cx, |cx| {
            let mut v = StatusLineView::new(target, ThemeName::Dark, cx);
            v.set_now(T0, cx);
            v.set_host(host, cx);
            v.set_on_compact(|_, _| {}, cx);
            v.set_on_clear(|_, _| {}, cx);
            v
        });
        Beside { line }
    });
    resize(cx, 1280. + 300.);
    cx.executor()
        .advance_clock(Duration::from_millis(picker::CONTEXT_FIRST_POLL_MS));
    settle(cx);
    assert_eq!(
        clipped(cx, 1280.),
        ["mode-selector-trigger", "status-line-done"]
    );
    let mode = bounds(cx, "mode-selector-trigger").unwrap();
    // A press on the trigger's part past the edge lands on the neighbour…
    let past = gpui::point(mode.right() - px(2.), mode.center().y);
    assert!(f32::from(past.x) > 1280., "{mode:?}");
    cx.simulate_click(past, gpui::Modifiers::default());
    settle(cx);
    assert!(bounds(cx, "mode-selector-menu").is_none());
    // …while the row's own items take theirs.
    let verbose = bounds(cx, "verbose-selector").unwrap();
    assert!(f32::from(verbose.right()) < 1280.);
}

#[gpui::test]
fn mode_selector_fits_inside_status_row_at_880px() {
    // At 1280×800 with both side rails open (112 px left + 288 px right),
    // the status row is 880 px wide. `mode-selector-trigger` must fit
    // completely inside the row so a plain click on its center opens the
    // menu instead of hitting the right rail (U21g1).
    let mut app = app();
    let chat = FixtureStatus::new("00000000-1111-2222-3333-444444444444");
    chat.update(|s| {
        s.model = json!("claude-sonnet-4-6");
        s.cwd = json!("/Users/demo/project");
        s.permission_mode = Some(json!("default"));
    });
    chat.reply(
        &picker::settings_url(Some("/Users/demo/project")).unwrap(),
        200,
        json!({ "settings": {} }),
    );
    chat.reply(
        "/api/workspaces/wks_demo",
        200,
        json!({ "id": "wks_demo", "defaults": { "verbose": "normal" } }),
    );
    let cx = open(&mut app, &chat, "Claudius", 880.);
    let row = bounds(cx, "status-line").expect("status-line");
    assert_eq!(f32::from(row.size.width), 880.);
    let trigger = bounds(cx, "mode-selector-trigger").expect("mode-selector-trigger");
    assert!(
        trigger.left() >= row.left() && trigger.right() <= row.right(),
        "mode-selector-trigger {trigger:?} must stay inside status-line {row:?}"
    );
    // A plain click on the trigger's center opens the mode menu.
    cx.simulate_click(trigger.center(), gpui::Modifiers::default());
    settle(cx);
    assert!(
        bounds(cx, "mode-selector-menu").is_some(),
        "plain click on mode-selector-trigger opens the menu"
    );

    // Even with cost and context chips present, the trigger still stays
    // inside the 880 px row.
    chat.update(|s| {
        s.usage = json!({ "totalCostUsd": 0.4821, "outputTokens": 18_432 });
    });
    chat.reply(
        &picker::context_url("00000000-1111-2222-3333-444444444444"),
        200,
        json!({ "percentage": 62 }),
    );
    cx.executor()
        .advance_clock(Duration::from_millis(picker::context_poll_delay_ms(false)));
    settle(cx);
    let row = bounds(cx, "status-line").expect("status-line");
    let trigger = bounds(cx, "mode-selector-trigger").expect("mode-selector-trigger");
    assert!(
        trigger.left() >= row.left() && trigger.right() <= row.right(),
        "mode-selector-trigger {trigger:?} must stay inside status-line {row:?} with cost+context"
    );
}
