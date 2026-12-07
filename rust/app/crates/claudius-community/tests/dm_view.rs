//! The direct messages in a headless window (`TestAppContext`, CoreText)
//! over the fixture (U16b): the conversation list and its rows, a clicked
//! nickname opening the thread in place of the room's column, the
//! thread's send through the DM stream and its error, the back arrow and a
//! room click closing it, a stored peer reopening it, an incoming DM, the
//! unread badge seam, the New DM modal (the "+", its checks, a send that
//! opens the thread, the backdrop, the card, Cancel), and the unmount
//! closing the DM stream. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};

use chrono::FixedOffset;
use claudius_community::CommunityData;
use claudius_community::dms::{DmSent, INVALID_PEER, LS_CURRENT_PEER};
use claudius_community::fixture::{FixtureCommunityData, dm};
use claudius_community::page::{CommunityPage, Local};
use claudius_community::types::Consent;
use claudius_community::view::{CommunityEvent, CommunityScreen};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, point, px, size,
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
    events: Arc<Mutex<Vec<CommunityEvent>>>,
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
                cx.new(|cx| {
                    let mut s = CommunityScreen::new(d, local, cx);
                    s.set_clock(now, FixedOffset::east_opt(0));
                    s
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(900.)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &CommunityEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(true, ThemeName::Dark, cx));
    });
    let mut ui = Ui {
        screen,
        data,
        events,
        cx,
    };
    ui.settle();
    ui
}

fn linus(peer: Option<&str>) -> Local {
    Local {
        consent: Some(Consent::Yes),
        nick: Some("linus".into()),
        current_peer: peer.map(str::to_owned),
        ..Local::default()
    }
}

impl Ui {
    fn draw(&mut self) {
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.draw();
        }
        self.cx.run_until_parked();
    }

    fn drawn(&mut self, selector: &str) -> bool {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).is_some()
    }

    fn bounds(&mut self, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    fn click(&mut self, selector: &str) {
        let b = self.bounds(selector);
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    fn page<T>(&mut self, f: impl FnOnce(&CommunityPage) -> T) -> T {
        self.cx
            .read(|cx| f(self.screen.read(cx).page().expect("mounted")))
    }

    fn act(&mut self, f: impl FnOnce(&mut CommunityPage) + 'static) {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        f(p);
                        Vec::new()
                    },
                    cx,
                )
            })
        });
        self.settle();
    }

    fn logged(&self, what: &str) -> Vec<String> {
        self.data
            .log()
            .into_iter()
            .filter(|(w, _)| w == what)
            .map(|(_, d)| d)
            .collect()
    }

    fn stored_peer(&self) -> Vec<Option<String>> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                CommunityEvent::Store { key, value } if key == LS_CURRENT_PEER => {
                    Some(value.clone())
                }
                _ => None,
            })
            .collect()
    }

    fn peer(&mut self) -> Option<String> {
        self.page(|p| p.dms().unwrap().current_peer.clone())
    }
}

#[test]
fn the_list_and_a_clicked_nickname_open_a_thread() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::demo_at(NOW), linus(None));
    // The list, newest first: ada's (deleted) row, then grace's.
    assert!(ui.drawn("community-dm-conv-ada") && ui.drawn("community-dm-conv-grace"));
    assert!(!ui.drawn("community-dm-none"));
    assert!(
        ui.bounds("community-dm-conv-ada").origin.y < ui.bounds("community-dm-conv-grace").origin.y
    );
    assert_eq!(ui.logged("dm_conversations"), ["linus"]);
    assert_eq!(ui.logged("dm_stream"), ["linus"]);
    assert!(ui.drawn("community-room-name"));
    assert_eq!(ui.stored_peer(), [None]);
    // A nickname in the room opens the thread in the room's column.
    ui.click("community-message-nick-grace");
    assert!(ui.drawn("community-dm-thread"));
    assert!(!ui.drawn("community-room-name") && !ui.drawn("community-composer"));
    assert_eq!(ui.peer().as_deref(), Some("grace"));
    assert_eq!(ui.logged("dm_older"), [format!("linus grace {NOW}")]);
    assert!(
        ui.drawn("community-dm-d1") && ui.drawn("community-dm-d2") && ui.drawn("community-dm-d3")
    );
    assert!(!ui.drawn("community-dm-d4"));
    // 3 (< 50): the start, no Load older.
    assert!(!ui.drawn("community-dm-load-older"));
    // linus's own DM sits on the right, grace's on the left.
    let own = ui.bounds("community-dm-bubble-d2");
    let theirs = ui.bounds("community-dm-bubble-d1");
    let row = ui.bounds("community-dm-d2");
    assert_eq!(own.right(), row.right());
    assert_eq!(theirs.origin.x, row.origin.x);
    assert_eq!(ui.stored_peer(), [None, Some("grace".into())]);
    // The stream reopened for the peer (the TS's effect).
    assert_eq!(ui.logged("dm_stream"), ["linus", "linus"]);
    assert_eq!(ui.data.open_dm_streams(), ["linus"]);
}

#[test]
fn the_thread_sends_through_the_stream() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        linus(Some("grace")),
    );
    assert!(ui.drawn("community-dm-thread"));
    assert!(ui.drawn("community-dm-d3"));
    let screen = ui.screen.clone();
    ui.cx
        .update(|window, cx| screen.update(cx, |s, cx| s.type_dm("  see you then ", window, cx)));
    ui.settle();
    ui.click("community-dm-send");
    assert_eq!(ui.logged("dm_send"), ["linus grace see you then"]);
    assert!(ui.drawn("community-dm-dm-sent-1"));
    let text = ui.cx.read(|cx| screen.read(cx).dm_text(cx));
    assert_eq!(text.as_deref(), Some(""));
    // The echo refreshed the list.
    assert_eq!(ui.logged("dm_conversations").len(), 2);
    // Enter sends too.
    ui.cx
        .update(|window, cx| screen.update(cx, |s, cx| s.type_dm("again", window, cx)));
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.press_dm_enter(cx)));
    ui.settle();
    assert!(ui.drawn("community-dm-dm-sent-2"));
}

#[test]
fn a_dm_send_error_shows_under_the_box() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_dm_send_reply(Some(DmSent::Failed("nick banned".into())));
    let mut ui = open(app, data, linus(Some("grace")));
    let screen = ui.screen.clone();
    ui.cx
        .update(|window, cx| screen.update(cx, |s, cx| s.type_dm("hello", window, cx)));
    ui.settle();
    assert!(!ui.drawn("community-dm-error"));
    ui.click("community-dm-send");
    assert!(ui.drawn("community-dm-error"));
    let text = ui.cx.read(|cx| screen.read(cx).dm_text(cx));
    assert_eq!(text.as_deref(), Some("hello"));
}

#[test]
fn back_a_row_and_a_room_switch_threads() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        linus(Some("grace")),
    );
    ui.click("community-dm-back");
    assert!(!ui.drawn("community-dm-thread"));
    assert!(ui.drawn("community-room-name"));
    assert_eq!(ui.stored_peer().last(), Some(&None));
    // A row opens its thread: ada's only DM was deleted.
    ui.click("community-dm-conv-ada");
    assert_eq!(ui.peer().as_deref(), Some("ada"));
    assert!(ui.drawn("community-dm-deleted-d4"));
    assert!(ui.drawn("community-dm-peer"));
    // A room closes it.
    ui.click("community-room-help");
    assert!(!ui.drawn("community-dm-thread"));
    assert_eq!(ui.peer(), None);
    assert_eq!(
        ui.page(|p| p.chat.as_ref().unwrap().current_room.clone()),
        "help"
    );
}

#[test]
fn an_empty_thread_and_an_incoming_dm() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_dms(Vec::new());
    let mut ui = open(app, data, linus(Some("margaret")));
    assert!(ui.drawn("community-dm-none"));
    assert!(ui.drawn("community-dm-empty"));
    assert!(!ui.drawn("community-dm-load-older"));
    // margaret writes: it lands in the open thread, the list refetches.
    ui.data.push_dm_frame(
        "linus",
        json!({"type": "dm", "message": dm("in-1", "margaret", "linus", "hello!", NOW - 1000.).to_json()}),
    );
    ui.settle();
    assert!(ui.drawn("community-dm-in-1"));
    assert!(!ui.drawn("community-dm-empty"));
    assert_eq!(ui.logged("dm_conversations").len(), 2);
    // A deletion turns it into the placeholder.
    ui.data
        .push_dm_frame("linus", json!({"type": "dm_deleted", "id": "in-1"}));
    ui.settle();
    assert!(ui.drawn("community-dm-deleted-in-1"));
}

#[test]
fn the_load_older_button_while_there_may_be_more() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    let many = (0..60)
        .map(|i| {
            dm(
                &format!("x{i}"),
                "grace",
                "linus",
                "hi",
                NOW - 100_000. + i as f64,
            )
        })
        .collect();
    data.set_dms(many);
    let mut ui = open(app, data, linus(Some("grace")));
    assert!(ui.drawn("community-dm-load-older"));
    assert!(ui.drawn("community-dm-x59") && !ui.drawn("community-dm-x9"));
    // (the button's handler: the list sits at the bottom, the button is
    // scrolled out of the window)
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.act(CommunityPage::load_older_dms, cx)));
    ui.settle();
    assert_eq!(ui.logged("dm_older").len(), 2);
    assert!(!ui.drawn("community-dm-load-older"));
    assert_eq!(ui.page(|p| p.dms().unwrap().messages.len()), 60);
}

#[test]
fn the_unread_badge_is_u16cs_seam() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::demo_at(NOW), linus(None));
    assert!(!ui.drawn("community-dm-unread-grace"));
    ui.act(|p| {
        p.chat
            .as_mut()
            .unwrap()
            .dms
            .unread_by_peer
            .insert("grace".into(), 2);
    });
    assert!(ui.drawn("community-dm-unread-grace"));
}

#[test]
fn the_new_dm_modal() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    // The server stamps the DM a second before the page's now.
    data.set_dm_clock(|| NOW - 1000.);
    let mut ui = open(app, data, linus(None));
    ui.click("community-dm-new");
    assert!(ui.drawn("community-new-dm-modal"));
    let screen = ui.screen.clone();
    let focused = ui
        .cx
        .update(|window, cx| screen.read(cx).new_dm_peer_focused(window, cx));
    assert!(focused, "the To field has the focus");
    // A click on the card keeps it; the Send button is off while empty.
    ui.click("community-new-dm-card");
    assert!(ui.drawn("community-new-dm-modal"));
    ui.click("community-new-dm-send");
    assert!(ui.logged("dm_send").is_empty());
    // A bad nick.
    ui.cx
        .update(|window, cx| screen.update(cx, |s, cx| s.type_new_dm("root", "hi", window, cx)));
    ui.settle();
    ui.click("community-new-dm-send");
    assert!(ui.drawn("community-new-dm-error"));
    assert_eq!(
        ui.page(|p| p.dms().unwrap().new_dm.as_ref().unwrap().err.clone())
            .as_deref(),
        Some(INVALID_PEER)
    );
    // A good one: sent, closed, the thread open.
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| {
            s.type_new_dm(" margaret ", "Welcome aboard!", window, cx)
        })
    });
    ui.settle();
    ui.click("community-new-dm-send");
    assert_eq!(ui.logged("dm_send"), ["linus margaret Welcome aboard!"]);
    assert!(!ui.drawn("community-new-dm-modal"));
    assert_eq!(ui.peer().as_deref(), Some("margaret"));
    assert!(ui.drawn("community-dm-thread"));
    assert!(ui.drawn("community-dm-dm-sent-1"));
    // The backdrop closes it, and so does Cancel.
    ui.click("community-dm-new");
    let b = ui.bounds("community-new-dm-modal");
    ui.cx.simulate_click(
        point(b.origin.x + px(20.), b.origin.y + px(20.)),
        Modifiers::none(),
    );
    ui.settle();
    assert!(!ui.drawn("community-new-dm-modal"));
    ui.click("community-dm-new");
    ui.click("community-new-dm-cancel");
    assert!(!ui.drawn("community-new-dm-modal"));
    ui.click("community-dm-new");
    ui.click("community-new-dm-close");
    assert!(!ui.drawn("community-new-dm-modal"));
}

#[test]
fn no_nick_no_dms() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        Local {
            consent: Some(Consent::Yes),
            ..Local::default()
        },
    );
    assert!(ui.drawn("community-nick-modal"));
    assert!(!ui.page(|p| p.dms_configured()));
    assert!(ui.logged("dm_conversations").is_empty() && ui.logged("dm_stream").is_empty());
    assert!(ui.drawn("community-dm-none"));
}

#[test]
fn unmount_closes_the_dm_stream() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        linus(Some("grace")),
    );
    assert_eq!(ui.data.open_dm_streams(), ["linus"]);
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(false, ThemeName::Dark, cx)));
    ui.settle();
    assert!(ui.data.open_dm_streams().is_empty());
    // Back: the thread the store remembered.
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(true, ThemeName::Dark, cx)));
    ui.settle();
    assert!(ui.drawn("community-dm-thread"));
    assert_eq!(ui.peer().as_deref(), Some("grace"));
}
