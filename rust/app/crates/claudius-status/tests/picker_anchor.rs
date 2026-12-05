//! U09p. The model picker draws under whoever opened it: the TS
//! SessionCard hosts its own ModelPicker anchored to the card header
//! (`anchorRef={modelButtonRef}`, SessionCard.tsx:311), the status line
//! its chip's popover. The status line draws the chip's panel; the rail
//! draws the card's ([`StatusLineView::card_picker`]). macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_gpui_theme::ThemeName;
use claudius_status::view::{PickerAnchor, Popup};
use claudius_status::{FixtureStatus, StatusHost, StatusLineView, StatusTarget};
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::json;

#[test]
fn the_picker_opens_under_its_opener() {
    use PickerAnchor::{Card, Chip};
    // The card header and the chip: their own anchor, card or not.
    for shown in [false, true] {
        assert_eq!(PickerAnchor::for_opener(Some(Card), shown), Card);
        assert_eq!(PickerAnchor::for_opener(Some(Chip), shown), Chip);
    }
    // A bare `/model`: the card while it's on screen, else the chip.
    assert_eq!(PickerAnchor::for_opener(None, true), Card);
    assert_eq!(PickerAnchor::for_opener(None, false), Chip);
}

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

fn open(app: &mut TestAppContext) -> (Entity<StatusLineView>, &mut VisualTestContext) {
    let chat = FixtureStatus::new("s1");
    chat.update(|s| s.model = json!("claude-opus-4-5"));
    let target: Arc<dyn StatusTarget> = chat;
    let (view, cx) = app.add_window_view(|_, cx| StatusLineView::new(target, ThemeName::Dark, cx));
    cx.simulate_resize(size(px(1440.), px(700.)));
    settle(cx);
    (view, cx)
}

fn drawn(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn card_picker(view: &Entity<StatusLineView>, cx: &mut VisualTestContext) -> bool {
    view.update(cx, |v, cx| v.card_picker(cx).is_some())
}

#[gpui::test]
fn the_status_line_draws_the_chips_picker_and_hands_the_cards_to_the_rail() {
    let mut app = app();
    let (view, cx) = open(&mut app);
    // The chip's press: the status line draws it, the rail gets nothing.
    let chip = cx.debug_bounds("status-line-model").expect("the chip");
    cx.simulate_click(chip.center(), Modifiers::default());
    settle(cx);
    assert_eq!(view.read_with(cx, |v, _| v.open()), Some(Popup::Model));
    assert_eq!(
        view.read_with(cx, |v, _| v.picker_anchor()),
        PickerAnchor::Chip
    );
    assert!(drawn(cx, "model-picker-panel"));
    assert!(!card_picker(&view, cx));
    view.update(cx, |v, cx| v.close(cx));
    settle(cx);
    assert!(!card_picker(&view, cx));

    // The card's header: the rail draws it, the status line doesn't.
    view.update(cx, |v, cx| v.toggle_from_card(cx));
    settle(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.picker_anchor()),
        PickerAnchor::Card
    );
    assert!(!drawn(cx, "model-picker-panel"));
    assert!(card_picker(&view, cx));
    // Toggled again: closed.
    view.update(cx, |v, cx| v.toggle_from_card(cx));
    settle(cx);
    assert_eq!(view.read_with(cx, |v, _| v.open()), None);
    assert!(!card_picker(&view, cx));

    // Another popover open: the rail draws no picker.
    view.update(cx, |v, cx| v.toggle(Popup::Mode, cx));
    settle(cx);
    assert!(!card_picker(&view, cx));
    view.update(cx, |v, cx| v.close(cx));

    // A bare toggle with the card on screen: the card's; without it, the
    // chip's.
    view.update(cx, |v, cx| {
        v.set_host(
            StatusHost {
                card_shown: true,
                ..StatusHost::default()
            },
            cx,
        )
    });
    view.update(cx, |v, cx| v.toggle(Popup::Model, cx));
    settle(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.picker_anchor()),
        PickerAnchor::Card
    );
    assert!(card_picker(&view, cx));
    view.update(cx, |v, cx| v.close(cx));
    settle(cx);
    // The chip's own press, with the card on screen: still the chip's.
    let chip = cx.debug_bounds("status-line-model").expect("the chip");
    cx.simulate_click(chip.center(), Modifiers::default());
    settle(cx);
    assert_eq!(view.read_with(cx, |v, _| v.open()), Some(Popup::Model));
    assert_eq!(
        view.read_with(cx, |v, _| v.picker_anchor()),
        PickerAnchor::Chip
    );
    assert!(drawn(cx, "model-picker-panel"));
    view.update(cx, |v, cx| v.close(cx));
    view.update(cx, |v, cx| v.set_host(StatusHost::default(), cx));
    view.update(cx, |v, cx| v.toggle(Popup::Model, cx));
    settle(cx);
    assert_eq!(
        view.read_with(cx, |v, _| v.picker_anchor()),
        PickerAnchor::Chip
    );
    assert!(drawn(cx, "model-picker-panel"));
}
