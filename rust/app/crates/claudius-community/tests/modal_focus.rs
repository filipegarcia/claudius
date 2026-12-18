//! U22k5c2: when the nickname picker or the New DM modal unmounts with the
//! keyboard focus on one of its buttons (or fields) and nothing else takes
//! the focus, the dropped control's handle is blurred so focus doesn't stay
//! stranded on an unmounted handle. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;

use chrono::FixedOffset;
use claudius_community::CommunityData;
use claudius_community::fixture::FixtureCommunityData;
use claudius_community::page::{CommunityPage, Local};
use claudius_community::types::Consent;
use claudius_community::view::CommunityScreen;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const NOW: f64 = 1_796_572_800_000.;

fn now() -> f64 {
    NOW
}

struct Ui {
    screen: Entity<CommunityScreen>,
    data: FixtureCommunityData,
    cx: VisualTestContext,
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

fn open(app: &mut TestAppContext, data: FixtureCommunityData, local: Local) -> Ui {
    let d: Arc<dyn CommunityData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| CommunityScreen::new(d, local, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(2400.)));
    cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.set_clock(now, FixedOffset::east_opt(0));
            s.sync(true, ThemeName::Dark, cx)
        });
    });
    let mut ui = Ui { screen, data, cx };
    ui.settle();
    ui
}

fn local(consent: Option<Consent>, nick: Option<&str>) -> Local {
    Local {
        consent,
        nick: nick.map(str::to_owned),
        ..Local::default()
    }
}

fn linus(app: &mut TestAppContext) -> Ui {
    open(
        app,
        FixtureCommunityData::demo_at(NOW),
        local(Some(Consent::Yes), Some("linus")),
    )
}

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        self.cx.debug_bounds(sel(selector)).is_some()
    }

    fn click(&mut self, selector: &str) {
        let b = self
            .cx
            .debug_bounds(sel(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    fn page<R>(&mut self, f: impl FnOnce(&CommunityPage) -> R) -> R {
        let screen = self.screen.clone();
        self.cx
            .update(|_, cx| f(screen.read(cx).page().expect("mounted")))
    }

    fn nick(&mut self) -> Option<String> {
        self.page(|p| p.nick().map(str::to_owned))
    }

    fn peer(&mut self) -> Option<String> {
        self.page(|p| p.dms().and_then(|d| d.current_peer.clone()))
    }

    fn composer_focused(&mut self) -> bool {
        let screen = self.screen.clone();
        self.cx
            .update(|window, cx| screen.read(cx).composer_focused(window, cx))
    }
}

/// Tabbing to "Join" and pressing Enter while disconnected unmounts the
/// nickname picker while the message box is disabled: focus must be blurred
/// instead of staying stranded on Join's dropped handle.
#[test]
fn nickname_picker_join_blurs_when_disconnected() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_offline(true);
    let mut ui = open(app, data, local(Some(Consent::Yes), None));
    assert!(ui.drawn("community-nick-modal"));
    let field = ui.focused();
    assert!(field.is_some(), "the field has focus");
    ui.cx.simulate_input("linus");
    ui.settle();
    ui.keys("tab");
    let join = ui.focused();
    assert!(join.is_some() && join != field, "Tab moved focus to Join");
    ui.press("enter");
    assert_eq!(ui.nick().as_deref(), Some("linus"));
    assert!(!ui.drawn("community-nick-modal"));
    assert!(!ui.composer_focused(), "composer is disabled offline");
    assert_eq!(ui.focused(), None, "focus left with Join");
}

/// Same when the community itself is disabled (kill switch off): the message
/// box can't take focus after Join unmounts the picker.
#[test]
fn nickname_picker_join_blurs_when_community_off() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    let mut ui = open(app, data, local(Some(Consent::Yes), None));
    ui.data.push_frame(
        "general",
        json!({"type": "community_state", "enabled": false, "reason": "maintenance"}),
    );
    ui.settle();
    assert!(ui.drawn("community-nick-modal"));
    let field = ui.focused();
    assert!(field.is_some(), "the field has focus");
    ui.cx.simulate_input("linus");
    ui.settle();
    ui.keys("tab");
    let join = ui.focused();
    assert!(join.is_some() && join != field, "Tab moved focus to Join");
    ui.press("enter");
    assert_eq!(ui.nick().as_deref(), Some("linus"));
    assert!(!ui.drawn("community-nick-modal"));
    assert!(
        !ui.composer_focused(),
        "composer is disabled when community is off"
    );
    assert_eq!(ui.focused(), None, "focus left with Join");
}

/// New DM modal: closing via the Close (X) button, Cancel button, Send button,
/// or backdrop click blurs the modal's dropped handle so focus isn't stranded.
#[test]
fn new_dm_modal_blurs_focus_when_closed_from_its_controls() {
    // 1. Shift-Tab from "To" to Close (X) -> Enter.
    let app = &mut app();
    let mut ui = linus(app);
    ui.click("community-dm-new");
    assert!(ui.drawn("community-new-dm-modal"));
    let to_field = ui.focused();
    assert!(to_field.is_some(), "To field has focus");
    ui.keys("shift-tab");
    let close_btn = ui.focused();
    assert!(
        close_btn.is_some() && close_btn != to_field,
        "Shift-Tab moved focus to Close"
    );
    ui.press("enter");
    assert!(!ui.drawn("community-new-dm-modal"));
    assert_eq!(ui.focused(), None, "focus left with Close");

    // 2. Tab from "To" -> "Message" -> "Cancel" -> Enter.
    let app = &mut self::app();
    let mut ui = linus(app);
    ui.click("community-dm-new");
    ui.keys("tab");
    ui.keys("tab");
    ui.press("enter");
    assert!(!ui.drawn("community-new-dm-modal"));
    assert_eq!(ui.focused(), None, "focus left with Cancel");

    // 3. Fill fields, Tab from "To" -> "Message" -> "Cancel" -> "Send" -> Enter.
    let app = &mut self::app();
    let mut ui = linus(app);
    ui.click("community-dm-new");
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.type_new_dm("margaret", "hello", window, cx))
    });
    ui.settle();
    ui.keys("tab");
    ui.keys("tab");
    ui.keys("tab");
    ui.press("enter");
    assert!(!ui.drawn("community-new-dm-modal"));
    assert_eq!(ui.peer().as_deref(), Some("margaret"));
    assert_eq!(ui.focused(), None, "focus left with Send");

    // 4. Backdrop click while "To" field has focus.
    let app = &mut self::app();
    let mut ui = linus(app);
    ui.click("community-dm-new");
    assert!(ui.focused().is_some());
    let modal = ui
        .cx
        .debug_bounds(sel("community-new-dm-modal"))
        .expect("modal on screen");
    ui.cx.simulate_click(
        point(modal.origin.x + px(8.), modal.origin.y + px(8.)),
        Modifiers::none(),
    );
    ui.settle();
    assert!(!ui.drawn("community-new-dm-modal"));
    assert_eq!(ui.focused(), None, "focus left with To field");
}
