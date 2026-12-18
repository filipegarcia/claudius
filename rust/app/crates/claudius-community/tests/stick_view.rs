//! U16a1: the message list and the DM thread stick to their end as
//! MessageList.tsx:72-110 and DMThread.tsx:39-62 do, from the list's real
//! scroll offset. A `scroll` event sets the intent: "bottom" while the end
//! is under 80 px below the fold, else "reading", unless the list pinned
//! itself under 250 ms ago; a new size of the content (a new message)
//! pins the list to its end while the intent is "bottom". Each case with a
//! new message arriving, in a headless window (`TestAppContext`, CoreText)
//! over the fixture. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use chrono::FixedOffset;
use claudius_community::CommunityData;
use claudius_community::dms::Dm;
use claudius_community::fixture::{FixtureCommunityData, dm, msg};
use claudius_community::page::Local;
use claudius_community::types::Consent;
use claudius_community::view::CommunityScreen;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, Entity, Pixels, ScrollDelta, ScrollEvent, TestAppContext,
    TestDispatcher, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use serde_json::json;

const NOW: f64 = 1_796_572_800_000.;

/// The lists' `py-3`: what is below the last row at the end.
const PAD: f32 = 12.;

const LIST: &str = "community-message-list";
const THREAD: &str = "community-dm-messages";

fn now() -> f64 {
    NOW
}

struct Ui {
    screen: Entity<CommunityScreen>,
    data: FixtureCommunityData,
    cx: VisualTestContext,
    /// The messages posted so far.
    sent: u32,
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

/// The demo's rooms, forty messages in `#general` and `#help` each and
/// forty DMs from grace: every list has more than fits.
fn data() -> FixtureCommunityData {
    let data = FixtureCommunityData::demo_at(NOW);
    let mut many = Vec::new();
    for room in ["general", "help"] {
        for i in 0..40 {
            let at = NOW - 100_000. + f64::from(i);
            many.push(msg(&format!("{room}-{i:02}"), room, "ada", "a line", at));
        }
    }
    data.set_messages(many);
    data.set_dms(grace());
    data
}

/// grace's forty DMs to linus, oldest first.
fn grace() -> Vec<Dm> {
    (0..40)
        .map(|i| {
            let at = NOW - 100_000. + f64::from(i);
            dm(&format!("x{i:02}"), "grace", "linus", "hi", at)
        })
        .collect()
}

/// linus, opted in, over `data` in a 1280×600 window.
fn open(app: &mut TestAppContext, data: FixtureCommunityData) -> Ui {
    let d: Arc<dyn CommunityData> = Arc::new(data.clone());
    let local = Local {
        consent: Some(Consent::Yes),
        nick: Some("linus".into()),
        ..Local::default()
    };
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| CommunityScreen::new(d, local, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(600.)));
    cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.set_clock(now, FixedOffset::east_opt(0));
            s.sync(true, ThemeName::Dark, cx)
        });
    });
    let mut ui = Ui {
        screen,
        data,
        cx,
        sent: 0,
    };
    ui.settle();
    ui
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

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    fn click(&mut self, selector: &str) {
        let b = self.bounds(selector);
        self.cx.simulate_click(b.center(), gpui::Modifiers::none());
        self.settle();
    }

    /// How far `list`'s end is below its fold (`scrollHeight -
    /// clientHeight - scrollTop`), from where its last row, `last`, is
    /// drawn.
    fn below(&mut self, list: &str, last: &str) -> f32 {
        let end = f32::from(self.bounds(last).bottom()) + PAD;
        end - f32::from(self.bounds(list).bottom())
    }

    /// A wheel or trackpad scroll of `dy` px up over `list`.
    fn wheel(&mut self, list: &str, dy: f32) {
        let at = self.bounds(list).center();
        self.cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        });
        self.settle();
    }

    /// The clock past the last pin's 250 ms (a frame drawn again).
    fn later(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(300));
        self.settle();
    }

    /// A new message from grace in `room`: its row.
    fn post(&mut self, room: &str) -> String {
        self.sent += 1;
        let id = format!("new-{}", self.sent);
        let m = msg(&id, room, "grace", "new", NOW + f64::from(self.sent));
        self.data
            .push_frame(room, json!({"type": "message", "message": m.to_json()}));
        self.settle();
        format!("community-message-{id}")
    }

    /// A new DM from grace to linus: its row.
    fn dm_in(&mut self) -> String {
        self.sent += 1;
        let id = format!("in-{}", self.sent);
        let m = dm(&id, "grace", "linus", "new", NOW + f64::from(self.sent));
        self.data
            .push_dm_frame("linus", json!({"type": "dm", "message": m.to_json()}));
        self.settle();
        format!("community-dm-{id}")
    }
}

/// A list that mounts is at its end (the observer's first call,
/// MessageList.tsx:105-111); a scroll that leaves it 79 px from it keeps
/// "bottom" (`distance < 80`, :100), nothing moves it until a message
/// comes, and the message takes it to its new end.
#[test]
fn just_under_80_px_from_the_end_a_new_message_pins_the_list() {
    let app = &mut app();
    let mut ui = open(app, data());
    let last = "community-message-general-39";
    assert_eq!(ui.below(LIST, last), 0., "mounted at its end");
    ui.later();
    ui.wheel(LIST, 79.);
    assert_eq!(ui.below(LIST, last), 79.);
    // Frames go by, nothing new: the list stays where the scroll left it.
    ui.later();
    assert_eq!(ui.below(LIST, last), 79., "no pin without a new size");
    let new = ui.post("general");
    assert_eq!(ui.below(LIST, &new), 0., "the new message: the new end");
}

/// At 80 px from the end, and past it: "reading". A new message leaves
/// the rows where they were, itself below the fold.
#[test]
fn at_and_past_80_px_from_the_end_a_new_message_moves_nothing() {
    for dy in [80., 120.] {
        let app = &mut app();
        let mut ui = open(app, data());
        let last = "community-message-general-39";
        ui.later();
        ui.wheel(LIST, dy);
        assert_eq!(ui.below(LIST, last), dy);
        let was = ui.bounds(last);
        let new = ui.post("general");
        assert_eq!(ui.bounds(last), was, "{dy} px: the rows stay");
        assert!(ui.below(LIST, &new) > dy, "{dy} px: the new one below");
        // A scroll back to the end: the next one pins it again.
        ui.wheel(LIST, -1000.);
        let newer = ui.post("general");
        assert_eq!(ui.below(LIST, &newer), 0., "{dy} px, then back");
    }
}

/// `if (performance.now() - lastPinAt < 250) return` (:98): a scroll right
/// after a pin is the pin's own and keeps "bottom"; the same scroll later
/// is the reader's.
#[test]
fn a_scroll_within_250_ms_of_a_pin_keeps_the_list_at_its_end() {
    let app = &mut app();
    let mut ui = open(app, data());
    ui.later();
    let new = ui.post("general");
    assert_eq!(ui.below(LIST, &new), 0.);
    // The clock hasn't moved since that pin.
    ui.wheel(LIST, 200.);
    assert_eq!(ui.below(LIST, &new), 200.);
    let newer = ui.post("general");
    assert_eq!(ui.below(LIST, &newer), 0., "the pin's own scroll");

    ui.later();
    ui.wheel(LIST, 200.);
    let was = ui.bounds(&newer);
    let newest = ui.post("general");
    assert_eq!(ui.bounds(&newer), was, "past 250 ms: reading");
    assert!(ui.below(LIST, &newest) > 200.);
}

/// A shorter window leaves the list where it was: no `scroll` event, and
/// the content's size is the same (`overflowAnchor: none`, :117). The
/// intent is still "bottom", so the next message pins it. A taller window
/// clamps a list read 150 px up to its end: a `scroll` event, "bottom".
#[test]
fn a_resized_window_moves_the_list_only_as_a_browser_does() {
    let app = &mut app();
    let mut ui = open(app, data());
    let last = "community-message-general-39";
    ui.later();
    ui.cx.simulate_resize(size(px(1280.), px(500.)));
    ui.settle();
    assert_eq!(ui.below(LIST, last), 100., "where it was");
    let new = ui.post("general");
    assert_eq!(ui.below(LIST, &new), 0., "still \"bottom\"");

    ui.later();
    ui.wheel(LIST, 150.);
    ui.cx.simulate_resize(size(px(1280.), px(700.)));
    ui.settle();
    assert_eq!(ui.below(LIST, &new), 0., "clamped to its end");
    let newer = ui.post("general");
    assert_eq!(ui.below(LIST, &newer), 0., "and \"bottom\" again");
}

/// CommunityChat.tsx:454 draws one unkeyed `<MessageList>` for every
/// room: a room switch keeps the list mounted, its intent and its
/// `scrollTop`. Read 120 px up in `#general`, `#help` (cached, as long)
/// shows at the same offset, and its new message doesn't move it.
#[test]
fn a_room_switch_keeps_the_list_s_intent() {
    let app = &mut app();
    let mut ui = open(app, data());
    ui.click("community-room-help");
    ui.click("community-room-general");
    let last = "community-message-general-39";
    assert_eq!(ui.below(LIST, last), 0.);
    ui.later();
    ui.wheel(LIST, 120.);
    ui.click("community-room-help");
    let help = "community-message-help-39";
    assert_eq!(ui.below(LIST, help), 120., "the same offset");
    let was = ui.bounds(help);
    ui.post("help");
    assert_eq!(ui.bounds(help), was, "still reading");
}

/// The route left and come back (the screen isn't drawn in between): a
/// new page, a new MessageList, at its end.
#[test]
fn a_page_mounted_again_has_its_list_at_its_end() {
    let app = &mut app();
    let mut ui = open(app, data());
    let last = "community-message-general-39";
    ui.later();
    ui.wheel(LIST, 120.);
    assert_eq!(ui.below(LIST, last), 120.);
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(false, ThemeName::Dark, cx);
            s.sync(true, ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(ui.below(LIST, last), 0.);
}

/// CommunityChat.tsx:341-343: a DM thread takes the room's list's place,
/// so a list or a thread that comes back mounts anew, at its end and
/// "bottom", whatever was read in it before.
#[test]
fn a_list_or_a_thread_that_comes_back_is_at_its_end() {
    let app = &mut app();
    let mut ui = open(app, data());
    let last = "community-message-general-39";
    let thread_last = "community-dm-x39";
    ui.later();
    ui.wheel(LIST, 120.);
    ui.click("community-dm-conv-grace");
    assert_eq!(ui.below(THREAD, thread_last), 0.);
    ui.later();
    ui.wheel(THREAD, 120.);

    ui.click("community-room-general");
    assert_eq!(ui.below(LIST, last), 0., "the list, mounted again");
    ui.later();
    let new = ui.post("general");
    assert_eq!(ui.below(LIST, &new), 0., "and \"bottom\"");
    // The thread again, its page in before its first frame (no empty
    // frame to clamp the offset to the top): at its end all the same.
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    let out = p.open_dm(Some("grace".into()));
                    p.chat.as_mut().unwrap().dms.messages = grace();
                    out
                },
                cx,
            )
        })
    });
    ui.settle();
    assert_eq!(ui.below(THREAD, thread_last), 0., "the thread again");
}

/// DMThread.tsx:39-62, the same rule: the thread opens at its end, 79 px
/// up a DM pins it, 80 px up one doesn't.
#[test]
fn the_dm_thread_sticks_to_its_end_by_the_same_rule() {
    let app = &mut app();
    let mut ui = open(app, data());
    ui.click("community-dm-conv-grace");
    let last = "community-dm-x39";
    assert_eq!(ui.below(THREAD, last), 0., "opened at its end");
    ui.later();
    ui.wheel(THREAD, 79.);
    assert_eq!(ui.below(THREAD, last), 79.);
    ui.later();
    assert_eq!(ui.below(THREAD, last), 79., "no pin without a new size");
    let new = ui.dm_in();
    assert_eq!(ui.below(THREAD, &new), 0.);

    ui.later();
    ui.wheel(THREAD, 80.);
    let was = ui.bounds(&new);
    let newer = ui.dm_in();
    assert_eq!(ui.bounds(&new), was, "reading");
    assert!(ui.below(THREAD, &newer) > 80.);
}
