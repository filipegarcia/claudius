//! The Community page's accessibility (U22k) through claudius-a11y's probe
//! and the keyboard, over the fixture only (no chat server): every control
//! of the chat, the direct messages and the AdminPanel is a named Button
//! (the purge box a CheckBox) with the name the React control has, Tab
//! reaches them in the DOM's order and Enter or Space presses them, a
//! disabled one is skipped, and a mouse press focuses the control it lands
//! on, the message box taking the focus back after a send and a room switch
//! (U22j2, U22k5a). macOS (the CoreText text system).
//!
//! The names' sources: `app/community/page.tsx`,
//! `components/community/{CommunityChat,RoomList,PinnedBanner,MessageList,
//! Message,Composer,MembersList,NicknameModal,DMThread,NewDMModal,
//! AdminPanel}.tsx`.

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::FixedOffset;
use claudius_a11y::{Live, Role, Toggled, probe};
use claudius_community::CommunityData;
use claudius_community::admin::Field;
use claudius_community::fixture::FixtureCommunityData;
use claudius_community::page::{CommunityPage, Local};
use claudius_community::types::Consent;
use claudius_community::view::{Badges, CommunityEvent, CommunityScreen};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, FocusHandle, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, px, size,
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
    open_in(app, data, local, (1440., 2400.))
}

/// `open` in a window of `w`×`h`, the size it has when the page mounts.
fn open_in(
    app: &mut TestAppContext,
    data: FixtureCommunityData,
    local: Local,
    (w, h): (f32, f32),
) -> Ui {
    probe::enable();
    let d: Arc<dyn CommunityData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| CommunityScreen::new(d, local, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(w), px(h)));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &CommunityEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| {
            s.set_clock(now, FixedOffset::east_opt(0));
            s.sync(true, ThemeName::Dark, cx)
        });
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

fn local(consent: Option<Consent>, nick: Option<&str>) -> Local {
    Local {
        consent,
        nick: nick.map(str::to_owned),
        ..Local::default()
    }
}

/// linus, opted in, over the demo (a member, or an admin).
fn linus(app: &mut TestAppContext, admin: bool) -> Ui {
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_admin(admin);
    open(app, data, local(Some(Consent::Yes), Some("linus")))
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

    /// `n` Tabs. The test window binds Tab in gpui-kit's root context,
    /// which needs a focused element: while nothing is focused, the first
    /// step is what the root's Tab action runs, `Window::focus_next`.
    fn tabs(&mut self, n: usize) {
        for _ in 0..n {
            if self.focused().is_none() {
                self.cx.update(|window, cx| window.focus_next(cx));
                self.settle();
            } else {
                self.keys("tab");
            }
        }
    }

    /// Shift-Tab, as [`tabs`](Self::tabs).
    fn back_tabs(&mut self, n: usize) {
        for _ in 0..n {
            if self.focused().is_none() {
                self.cx.update(|window, cx| window.focus_prev(cx));
                self.settle();
            } else {
                self.keys("shift-tab");
            }
        }
    }

    /// A key's press and release (GPUI clicks on the release).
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

    /// The drawn node with this id.
    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    /// The node of a control: its role, name and description, having
    /// checked that Tab and a press reach it.
    fn control(&mut self, id: &str) -> (Option<Role>, String, Option<String>) {
        let n = self.find(id);
        assert!(!n.disabled(), "{id} is enabled");
        assert!(n.focusable() && n.clickable(), "{id} takes Tab and a press");
        (
            n.role(),
            n.name().unwrap_or_default().to_owned(),
            n.description().map(str::to_owned),
        )
    }

    /// A disabled control's node: named, disabled, with no press.
    fn disabled(&mut self, id: &str) -> (Option<Role>, String) {
        let n = self.find(id);
        assert!(n.disabled(), "{id} is disabled");
        assert!(!n.clickable(), "{id} has no press");
        (n.role(), n.name().unwrap_or_default().to_owned())
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    fn page<T>(&mut self, f: impl FnOnce(&CommunityPage) -> T) -> T {
        self.cx
            .read(|cx| f(self.screen.read(cx).page().expect("mounted")))
    }

    fn room(&mut self) -> String {
        self.page(|p| p.chat.as_ref().unwrap().current_room.clone())
    }

    fn peer(&mut self) -> Option<String> {
        self.page(|p| p.dms().and_then(|d| d.current_peer.clone()))
    }

    fn badges(&mut self, b: Badges) {
        let screen = self.screen.clone();
        self.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.set_badges(b, cx)));
        self.settle();
    }

    fn type_message(&mut self, text: &str) {
        let screen = self.screen.clone();
        self.cx
            .update(|window, cx| screen.update(cx, |s, cx| s.type_message(text, window, cx)));
        self.settle();
    }

    fn typ(&mut self, f: Field, text: &str) {
        let screen = self.screen.clone();
        self.cx
            .update(|window, cx| screen.update(cx, |s, cx| s.type_admin(f, text, window, cx)));
        self.settle();
    }

    fn toggles(&self) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| **e == CommunityEvent::ToggleNotifications)
            .count()
    }

    fn externals(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                CommunityEvent::External(url) => Some(url.clone()),
                _ => None,
            })
            .collect()
    }

    /// The admin calls that write (`method path body`).
    fn posts(&self) -> Vec<String> {
        self.data
            .admin_log()
            .into_iter()
            .filter(|l| !l.starts_with("GET "))
            .collect()
    }
}

fn button(name: &str, description: Option<&str>) -> (Option<Role>, String, Option<String>) {
    (
        Some(Role::Button),
        name.to_owned(),
        description.map(str::to_owned),
    )
}

// ---- the opt-in screens ------------------------------------------------------

#[test]
fn the_opt_in_screens_buttons_are_named() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::demo_at(NOW), Local::default());
    assert_eq!(
        ui.control("community-consent-decline"),
        button("No thanks", None)
    );
    assert_eq!(
        ui.control("community-consent-accept"),
        button("Connect", None)
    );
    // The DOM's order: "No thanks", then "Connect"; Enter presses it.
    ui.tabs(2);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.consent()), Some(Consent::Yes));

    let app = &mut self::app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        local(Some(Consent::No), None),
    );
    assert_eq!(
        ui.control("community-reconnect"),
        button("Change my mind", None)
    );
    ui.tabs(1);
    ui.press("space");
    assert_eq!(ui.page(|p| p.consent()), None);
}

// ---- the chat ---------------------------------------------------------------------

#[test]
fn the_rail_and_the_header_are_named_buttons() {
    let app = &mut app();
    let mut ui = linus(app, true);
    // RoomList.tsx:35-58: the slug, described by the `title`.
    assert_eq!(
        ui.control("community-room-general"),
        button("general", Some("Anything Claudius \u{2014} say hi"))
    );
    assert_eq!(
        ui.control("community-room-help"),
        button("help", Some("Stuck? Ask here"))
    );
    assert_eq!(
        ui.control("community-dm-new"),
        button("New direct message", None)
    );
    // The row's text: `@peer`, then the preview.
    assert_eq!(
        ui.control("community-dm-conv-grace"),
        button(
            "@grace Great. Notes: https://claudius.network/pairing",
            None
        )
    );
    assert_eq!(
        ui.control("community-dm-conv-ada"),
        button("@ada (deleted)", None)
    );
    assert_eq!(
        ui.control("community-opt-out"),
        button("Disconnect from community", None)
    );
    assert_eq!(
        ui.control("community-nick-change"),
        button("change", Some("Change nickname"))
    );
    // The shield has no pressed or expanded state in the TS.
    assert_eq!(ui.control("community-admin-toggle"), button("Admin", None));
    let shield = ui.find("community-admin-toggle");
    assert_eq!((shield.toggled(), shield.expanded()), (None, None));
}

#[test]
fn the_unread_counts_are_read_with_the_room_and_the_conversation() {
    let app = &mut app();
    let mut ui = linus(app, false);
    ui.badges(Badges {
        enabled: true,
        unread_by_room: HashMap::from([("help".to_owned(), 3)]),
        unread_by_peer: HashMap::from([("grace".to_owned(), 2)]),
    });
    // The pill's `aria-label` (RoomList.tsx:51).
    assert_eq!(
        ui.control("community-room-help").1,
        "help 3 unread",
        "the room"
    );
    assert_eq!(ui.control("community-room-general").1, "general");
    assert_eq!(
        ui.control("community-dm-conv-grace").1,
        "@grace 2 Great. Notes: https://claudius.network/pairing"
    );
}

#[test]
fn the_bell_says_whether_notifications_are_on() {
    let app = &mut app();
    let mut ui = linus(app, false);
    let off = "Notifications: off (click to enable). Messages still appear in channels when you open them.";
    let on = "Notifications: on (click to mute \u{2014} silences badges and OS toasts)";
    assert_eq!(
        ui.control("community-notifications-toggle"),
        button(off, None)
    );
    assert_eq!(
        ui.find("community-notifications-toggle").toggled(),
        Some(Toggled::False)
    );
    ui.badges(Badges {
        enabled: true,
        ..Badges::default()
    });
    assert_eq!(
        ui.control("community-notifications-toggle"),
        button(on, None)
    );
    assert_eq!(
        ui.find("community-notifications-toggle").toggled(),
        Some(Toggled::True)
    );
}

#[test]
fn a_message_s_nickname_and_its_moderation_buttons_are_named() {
    let app = &mut app();
    let mut ui = linus(app, true);
    assert_eq!(
        ui.control("community-message-nick-grace"),
        button("grace", Some("Direct message grace"))
    );
    assert_eq!(ui.control("community-pin-m1"), button("Pin", None));
    assert_eq!(ui.control("community-ban-m1"), button("Ban ada", None));
    assert_eq!(ui.control("community-delete-m1"), button("Delete", None));
    // An admin's message has no ban button (Message.tsx:142).
    assert!(ui.drawn("community-pin-m4") && !ui.drawn("community-ban-m4"));
    assert_eq!(
        ui.control("community-member-ada"),
        button("ada", Some("Direct message ada"))
    );
    // The pinned one: "Already pinned", disabled; the banner's nick and X.
    ui.data.push_frame(
        "general",
        json!({"type": "message_pinned", "roomSlug": "general", "id": "m1"}),
    );
    ui.settle();
    assert_eq!(
        ui.disabled("community-pin-m1"),
        (Some(Role::Button), "Already pinned".to_owned())
    );
    assert_eq!(
        ui.control("community-pinned-nick"),
        button("ada", Some("Direct message ada"))
    );
    assert_eq!(ui.control("community-unpin"), button("Unpin", None));
}

#[test]
fn send_and_load_older_are_disabled_as_in_the_ts() {
    let app = &mut app();
    let mut ui = linus(app, false);
    // An empty box (Composer.tsx:119).
    assert_eq!(
        ui.disabled("community-send"),
        (Some(Role::Button), "Send (Enter)".to_owned())
    );
    ui.type_message("hello");
    assert_eq!(ui.control("community-send"), button("Send (Enter)", None));

    let app = &mut self::app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_offline(true);
    let mut ui = open(app, data, local(Some(Consent::Yes), Some("linus")));
    assert_eq!(
        ui.control("community-load-older"),
        button("Load older messages", None)
    );
}

#[test]
fn the_offline_banner_is_an_alert() {
    let app = &mut app();
    let mut ui = linus(app, false);
    ui.data.push_frame(
        "general",
        json!({"type": "community_state", "enabled": false, "reason": null}),
    );
    ui.settle();
    let banner = ui.find("community-offline-banner");
    assert_eq!(banner.role(), Some(Role::Alert));
    assert_eq!(banner.live(), Some(Live::Assertive));
    // Spoken: macOS reads an alert's value (GF927).
    let said = banner.value().unwrap();
    assert!(
        said.starts_with("Community is currently offline. "),
        "{said}"
    );
}

#[test]
fn the_nickname_picker_s_join_is_a_button() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        local(Some(Consent::Yes), None),
    );
    assert_eq!(ui.control("community-nick-join"), button("Join", None));
    // No nickname: no DMs, so the "+" is disabled (CommunityChat.tsx:265).
    assert_eq!(
        ui.disabled("community-dm-new"),
        (Some(Role::Button), "New direct message".to_owned())
    );
}

// ---- the keyboard -------------------------------------------------------------

/// A member's chat, the DOM's order (CommunityChat.tsx): the rooms, the DM
/// "+", the conversations, "Disconnect from community", then the header's
/// "change" and bell, then the messages' nicknames.
#[test]
fn tab_walks_the_chat_in_the_dom_s_order() {
    // 2: the second room.
    let app = &mut app();
    let mut ui = linus(app, false);
    assert_eq!(ui.room(), "general");
    ui.tabs(2);
    ui.press("enter");
    assert_eq!(ui.room(), "help");

    // 4: the DM "+" (after the three rooms).
    let app = &mut self::app();
    let mut ui = linus(app, false);
    ui.tabs(4);
    ui.press("enter");
    assert!(ui.drawn("community-new-dm-modal"));

    // 5 and 6: the conversations, newest first (ada, grace).
    let app = &mut self::app();
    let mut ui = linus(app, false);
    ui.tabs(6);
    ui.press("space");
    assert_eq!(ui.peer().as_deref(), Some("grace"));

    // 8: "change" (7 is "Disconnect from community").
    let app = &mut self::app();
    let mut ui = linus(app, false);
    ui.tabs(8);
    ui.press("enter");
    assert!(ui.drawn("community-nick-modal"));

    // 9: the bell.
    let app = &mut self::app();
    let mut ui = linus(app, false);
    ui.tabs(9);
    assert_eq!(ui.toggles(), 0);
    ui.press("space");
    assert_eq!(ui.toggles(), 1);

    // 10: the first message's nickname (ada).
    let app = &mut self::app();
    let mut ui = linus(app, false);
    ui.tabs(10);
    ui.press("enter");
    assert_eq!(ui.peer().as_deref(), Some("ada"));

    // 7: "Disconnect from community".
    let app = &mut self::app();
    let mut ui = linus(app, false);
    ui.tabs(7);
    ui.press("enter");
    assert_eq!(ui.page(|p| p.consent()), Some(Consent::No));
}

/// U22j2: a mouse press focuses the pressed control, as Chromium focuses a
/// pressed `<button>`. U22k5a: the message box takes the focus back once a
/// room's stream opens (`disabled` flips, Composer.tsx:54-57) and after
/// every send (:76-79).
#[test]
fn a_mouse_press_focuses_the_control_and_the_box_takes_it_back() {
    let app = &mut app();
    let mut ui = linus(app, false);
    // The box has the focus on arrival (U22k5b); a click there keeps it.
    let field = ui.focused();
    assert!(field.is_some(), "the box took the focus");
    ui.click("community-composer");
    assert_eq!(ui.focused(), field);
    // The bell takes it, and Space presses it again.
    ui.click("community-notifications-toggle");
    assert_eq!(ui.toggles(), 1);
    let bell = ui.focused();
    assert!(bell.is_some() && bell != field, "the bell has it");
    ui.press("space");
    assert_eq!(ui.toggles(), 2);
    // Another room takes it, and the box takes it back as the room's
    // stream opens.
    ui.click("community-room-help");
    assert_eq!(ui.room(), "help");
    assert_eq!(ui.focused(), field, "back in the box");
    // The room already shown: nothing flips, so it keeps the focus.
    ui.click("community-room-help");
    let room = ui.focused();
    assert!(room.is_some() && room != field, "the room has it");
    // Send takes it, and the box takes it back once the send settles.
    ui.type_message("hello");
    ui.click("community-send");
    assert_eq!(composer_text(&mut ui), "", "sent");
    assert_eq!(ui.focused(), field, "back in the box after a send");
    // A refused send too, its text kept.
    ui.data.set_send_error(Some("rate limited"));
    ui.type_message("again");
    ui.click("community-send");
    assert_eq!(composer_text(&mut ui), "again");
    assert_eq!(ui.focused(), field, "back in the box after a refused send");
    // A disabled control (the empty box's Send) takes the press's focus as
    // its place, and no click (T07b2d6).
    ui.type_message("");
    ui.click("community-send");
    assert_ne!(ui.focused(), field);
    assert_eq!(composer_text(&mut ui), "");
}

/// Shift-Tab from the box walks the last message's moderation buttons
/// backwards: Delete, Ban, Pin. A pinned message's Pin is disabled, so the
/// third stop is the message before's Delete instead.
#[test]
fn tab_skips_a_disabled_control() {
    let app = &mut app();
    let mut ui = linus(app, true);
    ui.click("community-composer");
    ui.back_tabs(3);
    ui.press("enter");
    assert_eq!(ui.posts(), ["POST /messages/m6/pin "], "Pin on m6");

    let app = &mut self::app();
    let mut ui = linus(app, true);
    ui.data.push_frame(
        "general",
        json!({"type": "message_pinned", "roomSlug": "general", "id": "m6"}),
    );
    ui.settle();
    assert!(ui.find("community-pin-m6").disabled());
    ui.click("community-composer");
    ui.back_tabs(3);
    ui.press("enter");
    assert_eq!(
        ui.posts(),
        ["POST /messages/m4/delete "],
        "m6's Pin was skipped: Delete on m4"
    );
}

// ---- the direct messages ------------------------------------------------------

#[test]
fn the_dm_thread_s_controls() {
    let app = &mut app();
    let mut ui = linus(app, false);
    ui.click("community-dm-conv-grace");
    assert!(ui.drawn("community-dm-thread"));
    assert_eq!(
        ui.control("community-dm-back"),
        button("Back to channels", None)
    );
    // DMThread.tsx:155-162: no `title`, no `aria-label`: mirrored, unnamed.
    let (role, name) = ui.disabled("community-dm-send");
    assert_eq!((role, name.as_str()), (Some(Role::Button), ""));
    let screen = ui.screen.clone();
    ui.cx
        .update(|window, cx| screen.update(cx, |s, cx| s.type_dm("hi", window, cx)));
    ui.settle();
    assert_eq!(ui.control("community-dm-send"), button("", None));
    // The thread's header has only the back arrow (DMThread.tsx:80-98),
    // so it is the 8th stop: 3 rooms, "+", 2 conversations, "Disconnect".
    // From the top: the press focused the conversation (U22j2), so blur.
    let app = &mut self::app();
    let mut ui = linus(app, false);
    ui.click("community-dm-conv-grace");
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    ui.tabs(8);
    ui.press("enter");
    assert_eq!(ui.peer(), None, "back to the channels");
}

/// U22k7b. NewDMModal.tsx sets aria-modal but neither it nor CommunityChat
/// intercepts Tab or makes the rest of the page inert. Crossing either
/// edge of the card returns to the chat without dismissing the card.
#[test]
fn tab_leaves_the_new_dm_card_in_both_directions() {
    for filled in [false, true] {
        let app = &mut app();
        let mut ui = linus(app, false);
        ui.cx.update(|window, cx| window.blur(cx));
        ui.settle();
        ui.tabs(1);
        let first = ui.focused().expect("first chat stop");
        ui.back_tabs(1);
        let last = ui.focused().expect("last chat stop");
        assert_ne!(first, last);

        ui.click("community-dm-new");
        let screen = ui.screen.clone();
        if filled {
            ui.cx.update(|window, cx| {
                screen.update(cx, |s, cx| s.type_new_dm("margaret", "hello", window, cx))
            });
            ui.settle();
        }
        assert!(
            ui.cx
                .update(|window, cx| screen.read(cx).new_dm_peer_focused(window, cx))
        );
        ui.back_tabs(2); // Close, then out of the card.
        assert_eq!(ui.focused(), Some(last));
        assert!(ui.drawn("community-new-dm-modal"));
        // Close, To, Message, Cancel, Send (only when enabled), then out.
        ui.tabs(if filled { 6 } else { 5 });
        assert_eq!(ui.focused(), Some(first));
        assert!(ui.drawn("community-new-dm-modal"));
    }
}

#[test]
fn the_new_dm_modal_is_a_modal_dialog_with_named_buttons() {
    let app = &mut app();
    let mut ui = linus(app, false);
    ui.click("community-dm-new");
    let modal = ui.find("community-new-dm-modal");
    assert_eq!(modal.role(), Some(Role::Dialog));
    assert!(modal.modal());
    // No name in the TS (NewDMModal.tsx:58-63).
    assert_eq!(modal.name(), None);
    assert_eq!(ui.control("community-new-dm-close"), button("Close", None));
    assert_eq!(
        ui.control("community-new-dm-cancel"),
        button("Cancel", None)
    );
    assert_eq!(
        ui.disabled("community-new-dm-send"),
        (Some(Role::Button), "Send".to_owned())
    );
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.type_new_dm("margaret", "hello", window, cx))
    });
    ui.settle();
    assert_eq!(ui.control("community-new-dm-send"), button("Send", None));
    // Shift-Tab from the To field (focused as it opens) is the X.
    ui.keys("shift-tab");
    ui.press("enter");
    assert!(!ui.drawn("community-new-dm-modal"));
}

// ---- the AdminPanel -------------------------------------------------------------

fn panel(app: &mut TestAppContext) -> Ui {
    let mut ui = linus(app, true);
    ui.click("community-admin-toggle");
    assert!(ui.drawn("community-admin-panel"));
    ui
}

#[test]
fn the_admin_panel_s_buttons_are_named() {
    let app = &mut app();
    let mut ui = panel(app);
    assert_eq!(
        ui.control("community-admin-close"),
        button("Close admin panel", None)
    );
    assert_eq!(
        ui.control("community-admin-disable"),
        button("Kill switch \u{2014} disable community", None)
    );
    assert_eq!(
        ui.control("community-admin-clear"),
        button("Clear all messages", None)
    );
    assert_eq!(
        ui.control("community-admin-compact"),
        button("Compact", None)
    );
    assert_eq!(
        ui.control("community-admin-members-refresh"),
        button("Refresh", None)
    );
    assert_eq!(
        ui.control("community-admin-member-dm-ada"),
        button("Direct message ada", None)
    );
    assert_eq!(
        ui.control("community-admin-ban-lift-1"),
        button("Lift ban", None)
    );
    assert_eq!(
        ui.control("community-admin-word-remove-free crypto"),
        button("Remove", None)
    );
}

/// U22k4: the admin panel's text fields, as the editors gpui-component
/// draws name them: the keep field by its `aria-label`
/// (AdminPanel.tsx:547), the others by their placeholders.
#[test]
fn the_admin_panel_s_fields_are_named() {
    let app = &mut app();
    let mut ui = panel(app);
    let names: Vec<String> = ui.cx.update(|window, _| {
        probe::fields(window)
            .iter()
            .map(|f| f.name().unwrap_or_default().to_owned())
            .collect()
    });
    assert_eq!(
        names,
        [
            "reason shown to users (optional)",
            "Announcement\u{2026}",
            "slug (e.g. announcements)",
            "display name (e.g. #announcements)",
            "description (optional)",
            "keep most-recent N messages",
            "alice",
            "reason (optional)",
            "word or phrase",
            // The chat's own box, under the panel (Composer.tsx:92-112).
            "Say something. Enter to send, Shift+Enter for newline.",
        ],
        "top to bottom"
    );
    let keep = ui
        .cx
        .update(|window, _| probe::field(window, "keep most-recent N messages"))
        .expect("the keep field");
    assert_eq!(keep.role(), Some(Role::TextInput));
}

#[test]
fn the_admin_panel_s_gated_buttons_follow_their_fields() {
    let app = &mut app();
    let mut ui = panel(app);
    let off = |name: &str| (Some(Role::Button), name.to_owned());
    // Empty fields: disabled (AdminPanel.tsx:455, :499, :699, :769).
    assert_eq!(
        ui.disabled("community-admin-announce-send"),
        off("Send announcement")
    );
    assert_eq!(
        ui.disabled("community-admin-channel-create"),
        off("Open channel")
    );
    assert_eq!(ui.disabled("community-admin-ban-add"), off("Add ban"));
    assert_eq!(ui.disabled("community-admin-word-add"), off("Add"));
    ui.typ(Field::AnnounceBody, "Maintenance at noon");
    ui.typ(Field::Slug, "news");
    ui.typ(Field::Name, "#news");
    ui.typ(Field::BanValue, "troll");
    ui.typ(Field::Word, "spam");
    assert_eq!(
        ui.control("community-admin-announce-send"),
        button("Send announcement", None)
    );
    assert_eq!(
        ui.control("community-admin-channel-create"),
        button("Open channel", None)
    );
    assert_eq!(
        ui.control("community-admin-ban-add"),
        button("Add ban", None)
    );
    assert_eq!(ui.control("community-admin-word-add"), button("Add", None));
}

/// U22h1: neither of the panel's `<select>`s has a `<label>` (nor an
/// `aria-label` or a `title`): "Post as admin"'s room (AdminPanel.tsx:
/// 434-444, under an `<h3>`) and the ban's kind (:665-672). So no
/// `Spec::label`: each ComboBox and its ListBox stay unnamed, as Chromium
/// leaves them; the value is the selected option's text.
#[test]
fn the_admin_panel_s_selects_have_no_name() {
    let app = &mut app();
    let mut ui = panel(app);
    for (id, value) in [
        ("community-admin-room", "#general"),
        ("community-admin-ban-kind", "nick"),
    ] {
        let t = ui.find(id);
        assert_eq!(
            (t.role(), t.name(), t.value(), t.expanded()),
            (Some(Role::ComboBox), None, Some(value), Some(false)),
            "{id}"
        );
        ui.click(id);
        assert_eq!(ui.find(id).expanded(), Some(true), "{id}");
        let list = ui.find(&format!("{id}-list"));
        assert_eq!(
            (list.role(), list.name()),
            (Some(Role::ListBox), None),
            "{id}"
        );
        ui.click(id);
        assert_eq!(ui.find(id).expanded(), Some(false), "{id}");
    }
}

#[test]
fn the_purge_box_is_a_checkbox_with_its_state() {
    let app = &mut app();
    let mut ui = panel(app);
    let (role, name, _) = ui.control("community-admin-ban-purge");
    assert_eq!(role, Some(Role::CheckBox));
    assert_eq!(name, "Also delete this user\u{2019}s previous messages");
    // Checked by default (AdminPanel.tsx's `banPurge`).
    assert_eq!(
        ui.find("community-admin-ban-purge").toggled(),
        Some(Toggled::True)
    );
    ui.click("community-admin-ban-purge");
    assert_eq!(
        ui.find("community-admin-ban-purge").toggled(),
        Some(Toggled::False)
    );
}

#[test]
fn the_kill_switch_s_button_follows_the_community_s_state() {
    let app = &mut app();
    let mut ui = panel(app);
    assert!(ui.drawn("community-admin-disable") && !ui.drawn("community-admin-enable"));
    ui.data.push_frame(
        "general",
        json!({"type": "community_state", "enabled": false, "reason": null}),
    );
    ui.settle();
    assert!(!ui.drawn("community-admin-disable"));
    assert_eq!(
        ui.control("community-admin-enable"),
        button("Re-enable community", None)
    );
}

/// The panel is the last aside (CommunityChat.tsx:507), so Shift-Tab from
/// the top wraps to its end: the last word's Remove, then the one before.
#[test]
fn the_admin_panel_s_last_buttons_are_the_last_tab_stops() {
    let app = &mut app();
    let mut ui = panel(app);
    assert!(ui.drawn("community-admin-word-buy followers"));
    // From nothing focused (the message box has the focus on arrival,
    // U22k5b).
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    ui.back_tabs(1);
    ui.press("enter");
    assert!(
        !ui.drawn("community-admin-word-buy followers"),
        "the last word was removed"
    );
    assert!(ui.drawn("community-admin-word-free crypto"));
}

/// U22k2: Tab scrolls the control it focuses into the message list, as a
/// browser does, and the list, which follows its bottom, doesn't pull it
/// back out.
#[test]
fn tab_scrolls_the_focused_control_into_the_message_list() {
    let app = &mut app();
    let mut ui = linus(app, true);
    // A short window: the list has 260 px and sits at its bottom, the
    // first messages above the fold.
    ui.cx.simulate_resize(size(px(1100.), px(400.)));
    ui.settle();
    let area = ui.find("community-message-list").bounds.unwrap();
    let at = |ui: &mut Ui, id: &str| ui.find(id).bounds.unwrap();
    let inside =
        |b: gpui::Bounds<gpui::Pixels>| b.top() >= area.top() && b.bottom() <= area.bottom();
    let last = at(&mut ui, "community-delete-m6");
    assert!(inside(last));
    assert!(at(&mut ui, "community-message-nick-mod-team").top() < area.top());

    // Shift-Tab from the box, presses and releases: m6's three buttons
    // and m4's two are in view, and the list stays at its bottom.
    ui.click("community-composer");
    for _ in 0..5 {
        ui.press("shift-tab");
    }
    assert_eq!(
        at(&mut ui, "community-delete-m6"),
        last,
        "nothing to show yet"
    );
    // The sixth is m4's nickname, above the fold: its start comes to the
    // area's start and stays there over the next frames.
    ui.press("shift-tab");
    let nick = at(&mut ui, "community-message-nick-mod-team");
    assert_eq!(nick.top(), area.top());
    ui.settle();
    assert_eq!(at(&mut ui, "community-message-nick-mod-team"), nick);
    ui.press("enter");
    assert_eq!(
        ui.peer().as_deref(),
        Some("mod-team"),
        "the control Tab focused is the one that was shown"
    );
}

/// A click on a control in the list presses it and scrolls nothing (U22k2
/// acts on Tab only).
#[test]
fn a_click_in_the_message_list_does_not_scroll_it() {
    let app = &mut app();
    let mut ui = linus(app, true);
    ui.cx.simulate_resize(size(px(1100.), px(400.)));
    ui.settle();
    let before = ui.find("community-pin-m4").bounds.unwrap();
    ui.cx.simulate_click(before.center(), Modifiers::none());
    ui.settle();
    assert_eq!(ui.posts(), ["POST /messages/m4/pin "], "the click landed");
    assert_eq!(
        ui.find("community-delete-m6").bounds.unwrap().top(),
        262.0.into()
    );
}

// ---- U22k7: every Tab stop of the admin panel ---------------------------------

/// How many Tabs (or Shift-Tabs) bring the focus back to where the first
/// one put it; 121 when it never comes back.
fn lap(ui: &mut Ui, back: bool) -> usize {
    let step = |ui: &mut Ui| {
        if back {
            ui.back_tabs(1)
        } else {
            ui.tabs(1)
        }
        ui.focused()
    };
    let first = step(ui);
    (1..=120).find(|_| step(ui) == first).unwrap_or(121)
}

/// The Tab stops drawn: the enabled controls and the text fields.
fn stops(ui: &mut Ui) -> usize {
    ui.cx.update(|window, _| {
        let controls = probe::all(window)
            .iter()
            .filter(|s| s.focusable() && !s.disabled())
            .count();
        controls + probe::fields(window).len()
    })
}

fn admin_texts(ui: &mut Ui) -> Vec<String> {
    let screen = ui.screen.clone();
    ui.cx.read(|cx| {
        Field::ALL
            .iter()
            .map(|f| screen.read(cx).admin_text(*f, cx).unwrap_or_default())
            .collect()
    })
}

/// A browser's Tab leaves a `<textarea>`. gpui-base's multi-line editor
/// binds Tab and Shift-Tab to indent and outdent, which kept the keyboard
/// in the DM box, the New DM body and the panel's announcement: every
/// lap ends, both ways, and passes each stop once.
#[test]
fn tab_and_shift_tab_leave_the_multi_line_fields() {
    type Scene = (&'static str, bool, &'static [&'static str], usize);
    let scenes: [Scene; 4] = [
        ("the chat", false, &[], 14),
        ("a DM thread", false, &["community-dm-conv-grace"], 10),
        ("the New DM card", false, &["community-dm-new"], 18),
        ("the admin panel", true, &["community-admin-toggle"], 57),
    ];
    for (what, admin, clicks, expected) in scenes {
        for back in [false, true] {
            let app = &mut app();
            let mut ui = linus(app, admin);
            for id in clicks {
                ui.click(id);
            }
            assert_eq!(stops(&mut ui), expected, "{what}");
            assert_eq!(lap(&mut ui, back), expected, "{what}, back: {back}");
        }
    }

    // The announcement keeps what was typed, and no indent.
    let app = &mut app();
    let mut ui = panel(app);
    let body = Field::ALL
        .iter()
        .position(|f| *f == Field::AnnounceBody)
        .unwrap();
    let slug = Field::ALL.iter().position(|f| *f == Field::Slug).unwrap();
    // From nothing focused (the message box has the focus on arrival,
    // U22k5b).
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    ui.back_tabs(22);
    ui.cx.simulate_input("a");
    // (past Send, which the text enabled)
    ui.tabs(2);
    ui.cx.simulate_input("b");
    ui.settle();
    let texts = admin_texts(&mut ui);
    assert_eq!((texts[body].as_str(), texts[slug].as_str()), ("a", "b"));
    ui.back_tabs(2);
    ui.cx.simulate_input("c");
    ui.back_tabs(1);
    ui.cx.simulate_input("d");
    ui.settle();
    let texts = admin_texts(&mut ui);
    assert_eq!(
        (texts[body].as_str(), texts[slug].as_str()),
        ("ac", "b"),
        "Shift-Tab went on to the room select"
    );
}

/// What a stop of the panel does.
#[derive(Debug, Clone, Copy)]
enum Stop {
    /// A text field: typing lands in it.
    Types(Field),
    /// Enter sends this request.
    Sends(&'static str),
    /// Enter opens the confirm that starts so.
    Asks(&'static str),
    /// Enter opens the DM with this member.
    Dms(&'static str),
    /// Space opens this select.
    Opens(&'static str),
    Purge,
    /// One's own row: `onSelectNick` refuses one's own nickname.
    OwnRow,
    Close,
}

/// AdminPanel.tsx:348-810, top to bottom, with every gated button enabled
/// (an announcement, a slug and a name, a ban value and a word typed).
const PANEL: [Stop; 30] = [
    Stop::Close,                                // :355
    Stop::Types(Field::KillReason),             // :384
    Stop::Asks("Disable the community"),        // :391
    Stop::Opens("community-admin-room"),        // :434
    Stop::Types(Field::AnnounceBody),           // :445
    Stop::Sends("POST /messages "),             // :452
    Stop::Types(Field::Slug),                   // :470
    Stop::Types(Field::Name),                   // :484
    Stop::Types(Field::Desc),                   // :490
    Stop::Sends("POST /rooms "),                // :496
    Stop::Asks("Hard-delete EVERY message"),    // :526
    Stop::Types(Field::Keep),                   // :536
    Stop::Asks("Trim #general"),                // :549
    Stop::Sends("GET /rooms/general/members "), // :571
    Stop::OwnRow,                               // :643, a row each
    Stop::Dms("ada"),
    Stop::Dms("mod-team"),
    Stop::Dms("grace"),
    Stop::Dms("lurker"),
    Stop::Opens("community-admin-ban-kind"), // :665
    Stop::Types(Field::BanValue),            // :673
    Stop::Types(Field::BanReason),           // :680
    Stop::Purge,                             // :687
    Stop::Sends("POST /bans "),              // :696
    Stop::Sends("DELETE /bans/1 "),          // :733, a ban each
    Stop::Sends("DELETE /bans/2 "),
    Stop::Types(Field::Word),                           // :756
    Stop::Sends("POST /banned-words "),                 // :766
    Stop::Sends("DELETE /banned-words/free%20crypto "), // :795, a word each
    Stop::Sends("DELETE /banned-words/buy%20followers "),
];

/// Every Tab stop of the panel, in the TS's order. The panel is the last
/// aside (CommunityChat.tsx:507), so its n-th stop from the end is the
/// n-th Shift-Tab from the top; each stop is told by what it does.
#[test]
fn tab_walks_the_admin_panel_in_the_dom_s_order() {
    walk_panel(0..10);
}

/// The same, in three tests that run side by side.
#[test]
fn tab_walks_the_admin_panel_s_middle() {
    walk_panel(10..20);
}

#[test]
fn tab_walks_the_admin_panel_s_end() {
    walk_panel(20..PANEL.len());
}

fn walk_panel(part: std::ops::Range<usize>) {
    for (i, stop) in PANEL.iter().enumerate().skip(part.start).take(part.len()) {
        let app = &mut app();
        let mut ui = panel(app);
        let before = stops(&mut ui);
        ui.typ(Field::AnnounceBody, "hi");
        ui.typ(Field::Slug, "x");
        ui.typ(Field::Name, "X");
        ui.typ(Field::BanValue, "bob");
        ui.typ(Field::Word, "spam");
        // Send, Create channel, Add ban and Add (a word) are stops now.
        assert_eq!(stops(&mut ui), before + 4);
        ui.cx.update(|window, cx| window.blur(cx));
        ui.settle();
        let texts = admin_texts(&mut ui);
        let sent = ui.data.admin_log().len();
        let purge = ui.find("community-admin-ban-purge").toggled();
        ui.back_tabs(PANEL.len() - i);

        // (before any typing: a select takes letters as a type-ahead)
        if let Stop::Opens(id) = stop {
            assert_eq!(ui.find(id).expanded(), Some(false));
            ui.keys("space");
            assert_eq!(ui.find(id).expanded(), Some(true), "stop {i}");
            continue;
        }

        // Typing lands in the focused field, and in no other.
        ui.cx.simulate_input("q");
        ui.settle();
        let typed: Vec<Field> = Field::ALL
            .iter()
            .zip(texts.iter().zip(admin_texts(&mut ui)))
            .filter(|(_, (was, is))| *was != is)
            .map(|(f, _)| *f)
            .collect();
        if let Stop::Types(f) = stop {
            assert_eq!(typed, [*f], "stop {i}");
            continue;
        }
        assert_eq!(typed, [], "stop {i}: {stop:?}");

        ui.press("enter");
        let log = ui.data.admin_log();
        let first = log.get(sent).map(String::as_str).unwrap_or_default();
        let asked = ui
            .page(|p| {
                let dialog = p.chat.as_ref().and_then(|c| c.dialog.as_ref());
                dialog.map(|d| d.message().to_string())
            })
            .unwrap_or_default();
        let open = ui.drawn("community-admin-panel");
        let did = (
            first,
            asked.as_str(),
            ui.peer(),
            open && ui.find("community-admin-ban-purge").toggled() != purge,
            open,
        );
        let nothing = ("", "", None, false, true);
        match stop {
            Stop::Sends(request) => {
                assert!(first.starts_with(request), "stop {i}: {first:?}");
                assert_eq!(
                    ("", "", None, false, true),
                    ("", did.1, did.2, did.3, did.4)
                );
            }
            Stop::Asks(question) => {
                assert!(asked.starts_with(question), "stop {i}: {asked:?}");
                assert_eq!(
                    ("", "", None, false, true),
                    (did.0, "", did.2, did.3, did.4)
                );
            }
            Stop::Dms(nick) => {
                assert_eq!(did, ("", "", Some((*nick).to_owned()), false, true));
            }
            Stop::Purge => assert_eq!(did, ("", "", None, true, true), "stop {i}"),
            Stop::OwnRow => assert_eq!(did, nothing, "stop {i}"),
            Stop::Close => assert_eq!(did, ("", "", None, false, false), "stop {i}"),
            Stop::Types(_) | Stop::Opens(_) => unreachable!(),
        }
    }
}

// ---- U22k2a, U22k2c: the other scroll areas follow Tab's focus ---------------

fn within(b: gpui::Bounds<gpui::Pixels>, area: gpui::Bounds<gpui::Pixels>) -> bool {
    b.top() >= area.top() && b.bottom() <= area.bottom()
}

/// Where a stop of the panel is drawn: a control's node, or the frame
/// around a field.
fn stop_bounds(ui: &mut Ui, i: usize) -> Option<gpui::Bounds<gpui::Pixels>> {
    let id = match i {
        0 => "community-admin-close",
        2 => "community-admin-disable",
        5 => "community-admin-announce-send",
        9 => "community-admin-channel-create",
        10 => "community-admin-clear",
        12 => "community-admin-compact",
        13 => "community-admin-members-refresh",
        15 => "community-admin-member-dm-ada",
        16 => "community-admin-member-dm-mod-team",
        17 => "community-admin-member-dm-grace",
        18 => "community-admin-member-dm-lurker",
        22 => "community-admin-ban-purge",
        23 => "community-admin-ban-add",
        24 => "community-admin-ban-lift-1",
        25 => "community-admin-ban-lift-2",
        27 => "community-admin-word-add",
        28 => "community-admin-word-remove-free crypto",
        29 => "community-admin-word-remove-buy followers",
        _ => {
            return match PANEL[i] {
                Stop::Types(f) => ui.cx.debug_bounds(sel(f.id())),
                // The two selects and one's own row: not asserted.
                _ => None,
            };
        }
    };
    ui.find(id).bounds
}

/// The admin panel's scroll area follows Tab's focus: every stop, control
/// or text field, is inside it once Tab's release has reached it, by the
/// least (its start at the area's start, walking up). The first step, a
/// focus the test sets without a key, scrolls nothing.
#[test]
fn tab_scrolls_the_focused_control_and_field_into_the_admin_panel() {
    let app = &mut app();
    let mut ui = panel(app);
    ui.typ(Field::AnnounceBody, "hi");
    ui.typ(Field::Slug, "x");
    ui.typ(Field::Name, "X");
    ui.typ(Field::BanValue, "bob");
    ui.typ(Field::Word, "spam");
    ui.cx.update(|window, cx| window.blur(cx));
    ui.cx.simulate_resize(size(px(1440.), px(420.)));
    ui.settle();
    let area = ui.find("community-admin-scroll").bounds.unwrap();
    let last = PANEL.len() - 1;
    let below = stop_bounds(&mut ui, last).unwrap();
    assert!(
        below.top() > area.bottom(),
        "the last stop is below the fold"
    );

    // `Window::focus_prev`, no key: the last stop has the focus, and
    // stays where it was.
    ui.back_tabs(1);
    assert_eq!(stop_bounds(&mut ui, last), Some(below));

    // Shift-Tab, pressed and released, up the panel.
    let mut shown_from_outside = Vec::new();
    for i in (1..last).rev() {
        let before = stop_bounds(&mut ui, i);
        ui.press("shift-tab");
        let Some(before) = before else { continue };
        let after = stop_bounds(&mut ui, i).unwrap();
        assert!(within(after, area), "stop {i}: {after:?} in {area:?}");
        if within(before, area) {
            assert_eq!(after, before, "stop {i} was in view: nothing moves");
        } else {
            shown_from_outside.push(i);
            if i == last - 1 {
                assert_eq!(after.bottom(), area.bottom(), "from below: its end");
            } else {
                assert_eq!(after.top(), area.top(), "stop {i}, from above: its start");
            }
        }
    }
    // The fields among them (U22k2c); the others were in view already,
    // beside or under a stop shown before them. The ban's value (stop 20)
    // is among those: the fields are `py-1 text-xs` boxes, 26 px (U16d1),
    // so the area that shows the last word's button reaches it.
    let fields: Vec<Field> = shown_from_outside
        .iter()
        .filter_map(|i| match PANEL[*i] {
            Stop::Types(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(
        fields,
        [
            Field::Desc,
            Field::Name,
            Field::Slug,
            Field::AnnounceBody,
            Field::KillReason
        ]
    );
    assert_eq!(
        shown_from_outside,
        [28, 18, 17, 16, 15, 13, 12, 10, 9, 8, 7, 6, 5, 4, 2, 1]
    );
    // The focus is where the walk says: the stop before these, in the
    // panel's header, closes it.
    ui.press("shift-tab");
    ui.press("enter");
    assert!(!ui.drawn("community-admin-panel"));
}

/// The members list (MembersList.tsx:68).
#[test]
fn tab_scrolls_the_focused_member_into_the_members_list() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_admin(true);
    let mut nicks: Vec<String> = (0..40).map(|i| format!("member-{i:02}")).collect();
    nicks.push("linus".to_owned());
    data.set_presence(nicks);
    let mut ui = open(app, data, local(Some(Consent::Yes), Some("linus")));
    ui.cx.update(|window, cx| window.blur(cx));
    ui.cx.simulate_resize(size(px(1440.), px(420.)));
    ui.settle();
    let area = ui.find("community-members-scroll").bounds.unwrap();
    let at = |ui: &mut Ui, id: &str| ui.find(id).bounds.unwrap();
    let last = "community-member-member-39";
    let was = at(&mut ui, last);
    assert!(was.top() > area.bottom());
    // The list is the last aside: `focus_prev` puts the focus on its last
    // member and scrolls nothing; Tab's keys do.
    ui.back_tabs(1);
    assert_eq!(at(&mut ui, last), was);
    ui.press("shift-tab");
    let prev = at(&mut ui, "community-member-member-38");
    assert_eq!(prev.bottom(), area.bottom(), "its end to the area's end");
    ui.press("tab");
    let shown = at(&mut ui, last);
    assert_eq!(shown.bottom(), area.bottom());
    ui.press("enter");
    assert_eq!(ui.peer().as_deref(), Some("member-39"));
}

#[test]
fn only_overflowing_dm_threads_without_controls_take_tab_and_scroll() {
    for (count, body, stop) in [
        (1, "hi", false),
        (20, "https://example.org", false),
        (20, "hi", true),
    ] {
        let app = &mut app();
        let data = FixtureCommunityData::demo_at(NOW);
        data.set_dms(
            (0..count)
                .map(|i| {
                    claudius_community::fixture::dm(
                        &format!("x{i}"),
                        "grace",
                        "linus",
                        body,
                        NOW - 100_000. + i as f64,
                    )
                })
                .collect(),
        );
        let mut ui = open(app, data, local(Some(Consent::Yes), Some("linus")));
        ui.cx.simulate_resize(size(px(1100.), px(400.)));
        ui.click("community-dm-conv-grace");
        assert_eq!(
            ui.find("community-dm-messages").focusable(),
            stop,
            "{count} {body}"
        );
        if stop {
            ui.click("community-dm-composer");
            ui.press("shift-tab");
            let last = |ui: &mut Ui| ui.cx.debug_bounds("community-dm-x19").unwrap().top();
            let start = last(&mut ui);
            // Past the keyboard scroll's motion (U22k2d1m13).
            let glide = |ui: &mut Ui| {
                ui.cx
                    .executor()
                    .advance_clock(claudius_a11y::scroller::GLIDE);
                ui.settle();
            };
            ui.press("up");
            glide(&mut ui);
            assert_eq!(last(&mut ui), start + px(40.));
            ui.press("down");
            glide(&mut ui);
            assert_eq!(last(&mut ui), start);
        }
    }
}

/// The DM thread (DMThread.tsx:105), which follows its bottom as the
/// channel's list does: "Load older" at its top comes into view when
/// Shift-Tab reaches it, and the thread doesn't pull it back out.
#[test]
fn tab_scrolls_the_focused_control_into_the_dm_thread() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    let many = (0..60)
        .map(|i| {
            claudius_community::fixture::dm(
                &format!("x{i}"),
                "grace",
                "linus",
                "hi",
                NOW - 100_000. + i as f64,
            )
        })
        .collect();
    data.set_dms(many);
    let mut ui = open(app, data, local(Some(Consent::Yes), Some("linus")));
    ui.cx.simulate_resize(size(px(1100.), px(400.)));
    ui.click("community-dm-conv-grace");
    let area = ui.find("community-dm-messages").bounds.unwrap();
    assert!(!ui.find("community-dm-messages").focusable());
    let older = ui.find("community-dm-load-older").bounds.unwrap();
    assert!(
        older.bottom() < area.top(),
        "above the fold: the thread is at its end"
    );
    let asked = |ui: &Ui| {
        ui.data
            .log()
            .iter()
            .filter(|(w, _)| w == "dm_older")
            .count()
    };
    let before = asked(&ui);

    // A click in the box, then Shift-Tab's press and release.
    ui.click("community-dm-composer");
    assert_eq!(ui.find("community-dm-load-older").bounds, Some(older));
    ui.press("shift-tab");
    let shown = ui.find("community-dm-load-older").bounds.unwrap();
    assert_eq!(shown.top(), area.top(), "its start to the area's start");
    ui.settle();
    assert_eq!(ui.find("community-dm-load-older").bounds, Some(shown));
    ui.press("enter");
    assert_eq!(
        asked(&ui),
        before + 1,
        "the control Tab focused is the one shown"
    );
}

// ---- U22k5b: the message box takes the focus on arrival ------------------------

fn composer_focused(ui: &mut Ui) -> bool {
    let screen = ui.screen.clone();
    ui.cx
        .update(|window, cx| screen.read(cx).composer_focused(window, cx))
}

fn composer_text(ui: &mut Ui) -> String {
    let screen = ui.screen.clone();
    ui.cx
        .read(|cx| screen.read(cx).composer_text(cx).unwrap_or_default())
}

/// Composer.tsx:54-57: landing on the page drops the cursor in the box,
/// and what is typed goes there. A programmatic focus: the message list,
/// which has more than fits, stays where it was.
#[test]
fn the_message_box_has_the_focus_on_arrival() {
    let app = &mut app();
    let mut ui = linus(app, false);
    assert!(composer_focused(&mut ui));
    ui.cx.simulate_input("hi");
    ui.settle();
    assert_eq!(composer_text(&mut ui), "hi");

    // A short window: the list overflows and sits at its end, as it does
    // with nothing focused. Short when the page mounts: the list's first
    // pin (MessageList.tsx:105-111) takes it there; a window shortened
    // later leaves it where it was (`overflowAnchor: none`, U16a1).
    let at = |ui: &mut Ui| ui.find("community-message-list").bounds.unwrap();
    // The top of the first control in the list and the end of the last.
    let span = |ui: &mut Ui| {
        let all = ui.cx.update(|window, _| probe::all(window));
        let inside = all.iter().filter(|s| {
            let n = s.path.len();
            n > 1
                && s.path[..n - 1]
                    .iter()
                    .any(|id| id == "community-message-list")
        });
        inside
            .filter_map(|s| s.bounds)
            .fold((f32::MAX, f32::MIN), |(t, b), r| {
                (t.min(f32::from(r.top())), b.max(f32::from(r.bottom())))
            })
    };
    let app = &mut self::app();
    let mut ui = open_in(
        app,
        FixtureCommunityData::demo_at(NOW),
        local(Some(Consent::Yes), Some("linus")),
        (1440., 420.),
    );
    assert!(composer_focused(&mut ui));
    let focused = span(&mut ui);
    let list = at(&mut ui);
    assert!(focused.0 < f32::from(list.top()), "more than fits");
    assert!(focused.1 <= f32::from(list.bottom()), "at its end");
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    assert!(!composer_focused(&mut ui));
    assert_eq!(span(&mut ui), focused, "the same without the focus");
}

/// `if (!nick || disabled) return`: no focus without a nickname, nor
/// while the community is off; it comes when `nick` or `disabled` changes.
#[test]
fn the_message_box_waits_for_a_nickname_and_a_connection() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        local(Some(Consent::Yes), None),
    );
    assert!(!composer_focused(&mut ui), "no nickname");
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.act(|p| p.set_nick("linus"), cx)));
    ui.settle();
    assert!(composer_focused(&mut ui), "a nickname picked");

    // Switched off, with the focus elsewhere: the disabled box doesn't
    // take it. Back on: it has the focus again, wherever it was.
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    assert!(!composer_focused(&mut ui));
    ui.data.push_frame(
        "general",
        json!({"type": "community_state", "enabled": false, "reason": null}),
    );
    ui.settle();
    assert!(!composer_focused(&mut ui), "disabled");
    ui.tabs(1);
    assert!(!composer_focused(&mut ui));
    ui.data.push_frame(
        "general",
        json!({"type": "community_state", "enabled": true, "reason": null}),
    );
    ui.settle();
    assert!(composer_focused(&mut ui), "enabled again");

    // The same nickname and state again: no new focus.
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    ui.badges(Badges::default());
    ui.settle();
    assert!(!composer_focused(&mut ui), "only when they change");
}

/// CommunityChat.tsx:342: a DM thread replaces the room's column, so the
/// `<Composer>` is gone (and the focus with it, as a browser drops the
/// focus of a removed element); back in the room it mounts again, focused.
#[test]
fn the_message_box_has_the_focus_again_after_a_dm_thread() {
    let app = &mut app();
    let mut ui = linus(app, false);
    assert!(composer_focused(&mut ui));
    ui.click("community-dm-conv-grace");
    assert_eq!(ui.peer().as_deref(), Some("grace"));
    // The press focused the conversation's button (U22j2), not the box.
    assert!(ui.focused().is_some());
    assert!(!composer_focused(&mut ui), "the box left with its column");
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(
        composer_text(&mut ui),
        "",
        "nothing typed into a hidden box"
    );
    ui.click("community-dm-back");
    assert_eq!(ui.peer(), None);
    assert!(composer_focused(&mut ui));
}

// ---- U22k5c: the nickname picker's field takes the focus when it opens --------

/// The picker's field as drawn (named by its placeholder).
fn nick_field(ui: &mut Ui) -> Option<String> {
    ui.cx.update(|window, _| {
        probe::field(window, "e.g. ada-lovelace").map(|f| f.value().unwrap_or_default().to_owned())
    })
}

/// The picker's value, as the model holds it.
fn nick_value(ui: &mut Ui) -> String {
    ui.page(|p| p.chat.as_ref().expect("the chat").nick_modal.value.clone())
}

fn nick(ui: &mut Ui) -> Option<String> {
    ui.page(|p| p.nick().map(str::to_owned))
}

/// NicknameModal.tsx:47: the field has `autoFocus`. The picker mounts with
/// the chat while there is no nickname (CommunityChat.tsx:517-519): what is
/// typed goes into its field, rewritten as it is typed (:49-55); Tab goes
/// on to "Join" (the focus is taken once, on the mount), whose press
/// submits the `<form>` (:23-31). The message box has the focus next
/// (Composer.tsx:54-57, U22k5b).
#[test]
fn the_nickname_picker_s_field_has_the_focus_when_it_opens() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        local(Some(Consent::Yes), None),
    );
    assert!(ui.drawn("community-nick-modal"));
    assert!(ui.focused().is_some(), "the field has the focus");
    assert!(!composer_focused(&mut ui), "the box waits for a nickname");
    ui.cx.simulate_input("ada lovelace");
    ui.settle();
    assert_eq!(nick_value(&mut ui), "ada-lovelace");
    assert_eq!(nick_field(&mut ui).as_deref(), Some("ada-lovelace"));
    ui.keys("tab");
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(nick_value(&mut ui), "ada-lovelace", "Tab left the field");
    ui.press("enter");
    assert_eq!(nick(&mut ui).as_deref(), Some("ada-lovelace"), "Join");
    assert!(!ui.drawn("community-nick-modal"));
    assert!(composer_focused(&mut ui), "then the message box");
}

/// Opted in, with no chat server: "Community chat not configured"
/// (CommunityChat.tsx:201-222) has no picker, so nothing takes the focus.
#[test]
fn no_picker_and_no_focus_when_not_configured() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::empty(""),
        local(Some(Consent::Yes), None),
    );
    assert!(ui.drawn("community-empty-state"));
    assert!(!ui.drawn("community-nick-modal"));
    assert_eq!(ui.focused(), None);
}

/// "change" (CommunityChat.tsx:364-371, `setNick("")`) mounts the picker
/// again: a new `useState(initial)`, so the field is empty, and its
/// `autoFocus` takes the focus from the message box.
#[test]
fn the_nickname_picker_opens_again_empty_and_focused() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        local(Some(Consent::Yes), None),
    );
    ui.cx.simulate_input("ada");
    ui.settle();
    ui.keys("enter");
    assert_eq!(nick(&mut ui).as_deref(), Some("ada"));
    assert!(composer_focused(&mut ui));
    ui.click("community-nick-change");
    assert_eq!(nick(&mut ui), None);
    assert!(ui.drawn("community-nick-modal"));
    assert!(!composer_focused(&mut ui), "the field took the focus");
    assert_eq!(nick_value(&mut ui), "");
    assert_eq!(nick_field(&mut ui).as_deref(), Some(""), "mounted empty");
    ui.cx.simulate_input("grace hopper");
    ui.settle();
    assert_eq!(nick_value(&mut ui), "grace-hopper");
    assert_eq!(nick_field(&mut ui).as_deref(), Some("grace-hopper"));
    ui.keys("enter");
    assert_eq!(nick(&mut ui).as_deref(), Some("grace-hopper"));
    assert!(composer_focused(&mut ui));
}

/// The picker leaves with the focus in its field, and the message box
/// can't take it (no connection, so it is disabled): the focus goes with
/// the field, as a browser drops a removed element's; nothing keeps it.
#[test]
fn the_focus_leaves_with_the_nickname_picker() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_offline(true);
    let mut ui = open(app, data, local(Some(Consent::Yes), None));
    assert!(ui.drawn("community-nick-modal"));
    assert!(ui.focused().is_some(), "the field has the focus");
    ui.cx.simulate_input("linus");
    ui.settle();
    ui.keys("enter");
    assert_eq!(nick(&mut ui).as_deref(), Some("linus"));
    assert!(!ui.drawn("community-nick-modal"));
    assert!(!composer_focused(&mut ui), "disabled");
    assert_eq!(ui.focused(), None, "the focus left with the field");
}

// ---- U22k1: links inside a message's text -------------------------------------

/// A URL inside a channel or DM message is a `Role::Link` control named by
/// its URL, reachable by Tab in DOM order, and activated by Enter, Space, or
/// a mouse click (which focuses it, U22j2).
#[test]
fn message_links_are_named_tab_stops_that_open_urls() {
    let app = &mut app();
    let mut ui = linus(app, false);
    assert_eq!(
        ui.control("community-message-link-m2-0"),
        (
            Some(Role::Link),
            "https://claudius.network/notes".to_owned(),
            None,
        )
    );
    assert_eq!(
        ui.find("community-message-link-m2-0").url(),
        Some("https://claudius.network/notes")
    );
    // A mouse click opens the URL and focuses the link, as Chromium focuses
    // a pressed `<a href>` (U22j2).
    let field = ui.focused();
    assert!(field.is_some());
    ui.click("community-message-link-m2-0");
    assert_eq!(ui.externals(), ["https://claudius.network/notes"]);
    let link = ui.focused();
    assert!(link.is_some() && link != field, "the link has it");

    // Tab walks from the top past the rail (7), header (2), m1's nick (1),
    // m2's nick (1), then m2's link (12th stop); Enter and Space both open it.
    let app = &mut self::app();
    let mut ui = linus(app, false);
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    ui.tabs(12);
    ui.press("enter");
    assert_eq!(ui.externals(), ["https://claudius.network/notes"]);
    ui.press("space");
    assert_eq!(
        ui.externals(),
        [
            "https://claudius.network/notes",
            "https://claudius.network/notes",
        ]
    );

    // DM thread messages share `message_body`: d3's link is also a Role::Link
    // Tab stop (after 7 rail stops and the Back button: 9th stop).
    let app = &mut self::app();
    let mut ui = linus(app, false);
    ui.click("community-dm-conv-grace");
    assert_eq!(
        ui.control("community-message-link-d3-0"),
        (
            Some(Role::Link),
            "https://claudius.network/pairing".to_owned(),
            None,
        )
    );
    assert_eq!(
        ui.find("community-message-link-d3-0").url(),
        Some("https://claudius.network/pairing")
    );
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    ui.tabs(9);
    ui.press("enter");
    assert_eq!(ui.externals(), ["https://claudius.network/pairing"]);
}

/// Multiple URLs in a single message (including across lines) each get their
/// own `Role::Link` node and Tab stop in order.
#[test]
fn multiple_links_in_one_message_each_get_a_tab_stop() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_messages(vec![claudius_community::fixture::msg(
        "m-multi",
        "general",
        "ada",
        "Check https://one.example and https://two.example.\nAlso https://three.example!",
        NOW - 60_000.,
    )]);
    let mut ui = open(app, data, local(Some(Consent::Yes), Some("linus")));
    for (i, url) in [
        "https://one.example",
        "https://two.example",
        "https://three.example",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            ui.control(&format!("community-message-link-m-multi-{i}")),
            (Some(Role::Link), (*url).to_owned(), None)
        );
    }
    // From blur: 7 rail + 2 header + 1 nick = 10 stops before the first link.
    ui.cx.update(|window, cx| window.blur(cx));
    ui.settle();
    ui.tabs(11);
    ui.press("enter");
    ui.tabs(1);
    ui.press("space");
    ui.tabs(1);
    ui.press("enter");
    assert_eq!(
        ui.externals(),
        [
            "https://one.example",
            "https://two.example",
            "https://three.example",
        ]
    );
}
