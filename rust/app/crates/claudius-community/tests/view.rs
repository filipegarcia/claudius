//! The Community page in a headless window (`TestAppContext`, CoreText)
//! over the fixture: hydrating, the consent prompt and its two answers, the
//! opted-out screen, "not configured", the chat (rooms, messages, the
//! connection glyph), a send through the stream, a room switch, the empty
//! room, the rooms error, the nickname picker, the kill-switch and pinned
//! banners, the admin's members list and ban confirm, the cache write, and
//! the unmount closing the stream, and the hydrating spinner turning
//! (U16a1), and the uppercase labels' `tracking-wider` (U16d4). macOS (the
//! CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::FixedOffset;
use claudius_community::CommunityData;
use claudius_community::fixture::FixtureCommunityData;
use claudius_community::page::{LS_CONSENT, LS_MESSAGES, LS_NICK, Local};
use claudius_community::types::{Consent, Prefs};
use claudius_community::view::{CommunityEvent, CommunityScreen};
use claudius_gpui_theme::tracking::{TRACKING_WIDER, letter_spacing, tracked_width};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui::{
    AppContext as _, Entity, FontWeight, Modifiers, Pixels, TestAppContext, TestDispatcher,
    VisualTestContext, WindowOptions, px, size,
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

fn open_unsettled(app: &mut TestAppContext, data: FixtureCommunityData, local: Local) -> Ui {
    let d: Arc<dyn CommunityData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| CommunityScreen::new(d, local, cx))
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
        screen.update(cx, |s, cx| {
            s.set_clock(now, FixedOffset::east_opt(0));
            s.sync(true, ThemeName::Dark, cx)
        });
    });
    Ui {
        screen,
        data,
        events,
        cx,
    }
}

fn open(app: &mut TestAppContext, data: FixtureCommunityData, local: Local) -> Ui {
    let mut ui = open_unsettled(app, data, local);
    ui.settle();
    ui
}

fn opted_in(nick: Option<&str>) -> Local {
    Local {
        consent: Some(Consent::Yes),
        nick: nick.map(str::to_owned),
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

    fn click(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx.simulate_click(b.center(), Modifiers::none());
        self.settle();
    }

    /// How often the page asks to be drawn again while the clock runs
    /// `ms` in 10 ms steps, each drawn as a frame loop would (as
    /// claudius-chat's row_actions `redraws`, a frame a step).
    fn redraws(&mut self, ms: u64) -> usize {
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let screen = self.screen.clone();
        let sub = self.cx.update(|_, cx| {
            cx.observe(&screen, move |_, _| {
                c.fetch_add(1, Ordering::SeqCst);
            })
        });
        for _ in 0..ms / 10 {
            self.cx.executor().advance_clock(Duration::from_millis(10));
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
        drop(sub);
        count.load(Ordering::SeqCst)
    }

    fn page<T>(&mut self, f: impl FnOnce(&claudius_community::page::CommunityPage) -> T) -> T {
        self.cx
            .read(|cx| f(self.screen.read(cx).page().expect("mounted")))
    }

    fn logged(&self, what: &str) -> Vec<String> {
        self.data
            .log()
            .into_iter()
            .filter(|(w, _)| w == what)
            .map(|(_, d)| d)
            .collect()
    }

    fn stores(&self) -> Vec<(String, Option<String>)> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                CommunityEvent::Store { key, value } => Some((key.clone(), value.clone())),
                _ => None,
            })
            .collect()
    }

    fn externals(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                CommunityEvent::External(u) => Some(u.clone()),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn hydrating_then_the_consent_prompt() {
    let app = &mut app();
    let mut ui = open_unsettled(app, FixtureCommunityData::demo_at(NOW), Local::default());
    ui.draw();
    assert!(ui.drawn("community-hydrating"));
    ui.settle();
    assert!(!ui.drawn("community-hydrating"));
    assert!(ui.drawn("community-consent-prompt"));
    // Nothing went to the chat server.
    assert!(ui.logged("rooms").is_empty() && ui.logged("stream").is_empty());
    assert_eq!(ui.logged("prefs").len(), 1);
}

/// page.tsx:47-55: while the prefs load, `Loader2 h-5 w-5 animate-spin`
/// turns (1 s a turn, again and again) in the middle of the page; reduced
/// motion stills it (globals.css); once the prefs answer it is gone, and
/// nothing asks for frames any more (U16a1).
#[test]
fn the_hydrating_spinner_turns_until_the_prefs_answer() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.hold_prefs(true);
    let mut ui = open(app, data, Local::default());
    assert!(ui.drawn("community-hydrating"));
    let spin = ui.cx.debug_bounds("community-hydrating-spinner").unwrap();
    assert_eq!(spin.size, size(px(20.), px(20.)), "h-5 w-5");
    let page = ui.cx.debug_bounds("community-hydrating").unwrap();
    assert_eq!(spin.center(), page.center(), "centered");
    // It turns in the finished picture (GF836; claudius-chat's
    // `spinner_pixels.rs` sees one turn): the page isn't drawn for it.
    assert_eq!(ui.redraws(200), 0, "it draws nothing");

    ui.cx.update(|_, cx| cx.set_reduce_motion(true));
    ui.settle();
    assert!(ui.drawn("community-hydrating-spinner"));
    ui.cx.update(|_, cx| cx.set_reduce_motion(false));
    ui.settle();

    ui.data.hold_prefs(false);
    ui.settle();
    assert!(!ui.drawn("community-hydrating-spinner"));
    assert!(ui.drawn("community-consent-prompt"));
    assert_eq!(ui.redraws(200), 0);
}

#[test]
fn connect_opens_the_chat() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::demo_at(NOW), Local::default());
    ui.click("community-consent-accept");
    assert!(ui.drawn("community-page"));
    assert!(
        ui.stores()
            .contains(&(LS_CONSENT.into(), Some("yes".into())))
    );
    assert!(
        ui.logged("put_prefs")
            .contains(&r#"{"consent":"yes"}"#.to_owned())
    );
    assert_eq!(ui.logged("stream"), ["general "]);
    assert!(ui.drawn("community-room-general") && ui.drawn("community-room-showcase"));
    assert!(ui.drawn("community-message-m1"));
    assert!(ui.drawn("community-connected"));
    // No nick yet: the picker is over the page.
    assert!(ui.drawn("community-nick-modal"));
}

#[test]
fn no_thanks_then_change_my_mind() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::demo_at(NOW), Local::default());
    ui.click("community-consent-decline");
    assert!(ui.drawn("community-opted-out"));
    assert!(
        ui.logged("put_prefs")
            .contains(&r#"{"consent":"no"}"#.to_owned())
    );
    ui.click("community-reconnect");
    assert!(ui.drawn("community-consent-prompt"));
    assert!(ui.stores().contains(&(LS_CONSENT.into(), None)));
    assert!(
        ui.logged("put_prefs")
            .contains(&r#"{"consent":null}"#.to_owned())
    );
}

#[test]
fn the_server_choice_skips_the_prompt() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_prefs(Some(Prefs {
        consent: Some(Consent::Yes),
        nick: Some("grace".into()),
    }));
    let mut ui = open(app, data, Local::default());
    assert!(ui.drawn("community-page"));
    // The nick came from the settings too: no picker.
    assert!(!ui.drawn("community-nick-modal"));
    assert!(
        ui.stores()
            .contains(&(LS_NICK.into(), Some("grace".into())))
    );
    assert_eq!(
        ui.page(|p| p.nick().map(str::to_owned)),
        Some("grace".into())
    );
}

#[test]
fn not_configured() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::empty(""), opted_in(Some("ada")));
    assert!(ui.drawn("community-empty-state"));
    assert!(ui.logged("rooms").is_empty() && ui.logged("stream").is_empty());
}

#[test]
fn the_chat_sends_through_the_stream() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        opted_in(Some("linus")),
    );
    assert!(ui.drawn("community-page"));
    assert!(!ui.drawn("community-nick-modal"));
    assert_eq!(ui.logged("stream"), ["general linus"]);
    // linus's own rows have no DM button; others' do.
    assert!(ui.drawn("community-message-nick-grace"));
    assert!(!ui.drawn("community-message-nick-linus"));
    // The deleted row's placeholder.
    assert!(ui.drawn("community-message-deleted"));
    let screen = ui.screen.clone();
    ui.cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.type_message("  hello there ", window, cx))
    });
    ui.settle();
    ui.click("community-send");
    assert_eq!(ui.logged("send"), ["general linus hello there"]);
    let (n, value) = ui.page(|p| {
        let c = p.chat.as_ref().unwrap();
        (c.messages.len(), c.composer.value.clone())
    });
    assert_eq!(n, 7);
    assert_eq!(value, "");
    let text = ui.cx.read(|cx| screen.read(cx).composer_text(cx));
    assert_eq!(text.as_deref(), Some(""));
    assert!(ui.drawn("community-message-sent-1"));
}

#[test]
fn a_send_error_shows_under_the_composer() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_send_error(Some("rate limited"));
    let mut ui = open(app, data, opted_in(Some("linus")));
    let screen = ui.screen.clone();
    ui.cx
        .update(|window, cx| screen.update(cx, |s, cx| s.type_message("again", window, cx)));
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.press_enter(cx)));
    ui.settle();
    let (err, value) = ui.page(|p| {
        let c = p.chat.as_ref().unwrap();
        (c.composer.err.clone(), c.composer.value.clone())
    });
    assert_eq!(err.as_deref(), Some("rate limited"));
    assert_eq!(value, "again");
}

#[test]
fn switching_rooms() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        opted_in(Some("linus")),
    );
    ui.click("community-room-help");
    assert_eq!(ui.logged("stream"), ["general linus", "help linus"]);
    assert_eq!(ui.data.open_streams(), ["help"]);
    assert!(ui.drawn("community-no-messages"));
    assert!(
        ui.stores()
            .contains(&("claudius.community.currentRoom".into(), Some("help".into())))
    );
    // Each room's first connect backfilled once (6 and 0 rows: both
    // under a page, so both rooms reached their start).
    assert_eq!(ui.logged("older").len(), 2);
    assert!(!ui.drawn("community-load-older"));
    ui.click("community-room-general");
    assert!(ui.drawn("community-message-m1"));
}

#[test]
fn load_older_shows_while_there_may_be_more() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_offline(true);
    let mut ui = open(app, data, opted_in(Some("linus")));
    // Not connected: no backfill yet, the button shows, the glyph is off.
    assert!(ui.drawn("community-load-older"));
    assert!(ui.drawn("community-disconnected"));
    assert!(ui.drawn("community-no-messages"));
    ui.click("community-load-older");
    assert_eq!(ui.logged("older").len(), 1);
    // The demo room has 6 (< 50): the start is reached.
    assert!(!ui.drawn("community-load-older"));
    assert!(ui.drawn("community-message-m1"));
}

#[test]
fn the_rooms_error() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_rooms(Err("HTTP 502".into()));
    let mut ui = open(app, data, opted_in(Some("linus")));
    assert!(ui.drawn("community-rooms-error"));
    assert!(!ui.drawn("community-room-general"));
    // The header falls back to the slug.
    assert_eq!(
        ui.page(|p| p.chat.as_ref().unwrap().room_name()),
        "#general"
    );
}

#[test]
fn the_nickname_picker() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::demo_at(NOW), opted_in(None));
    assert!(ui.drawn("community-nick-modal"));
    let screen = ui.screen.clone();
    ui.cx
        .update(|window, cx| screen.update(cx, |s, cx| s.type_nick("root", window, cx)));
    ui.settle();
    ui.click("community-nick-join");
    assert!(ui.drawn("community-nick-error"));
    ui.cx
        .update(|window, cx| screen.update(cx, |s, cx| s.type_nick("ada lovelace", window, cx)));
    ui.settle();
    assert!(!ui.drawn("community-nick-error"));
    ui.click("community-nick-join");
    assert!(!ui.drawn("community-nick-modal"));
    assert!(
        ui.stores()
            .contains(&(LS_NICK.into(), Some("ada-lovelace".into())))
    );
    assert!(
        ui.logged("put_prefs")
            .contains(&r#"{"nick":"ada-lovelace"}"#.to_owned())
    );
    // The stream reopened under the nick.
    assert_eq!(ui.logged("stream").last().unwrap(), "general ada-lovelace");
    // "change" brings it back.
    ui.click("community-nick-change");
    assert!(ui.drawn("community-nick-modal"));
    assert!(
        ui.logged("put_prefs")
            .contains(&r#"{"nick":null}"#.to_owned())
    );
}

#[test]
fn the_banners() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        opted_in(Some("linus")),
    );
    assert!(!ui.drawn("community-offline-banner") && !ui.drawn("community-pinned-banner"));
    ui.data.push_frame(
        "general",
        json!({"type": "community_state", "enabled": false, "reason": null}),
    );
    ui.data.push_frame(
        "general",
        json!({"type": "message_pinned", "roomSlug": "general", "id": "m2"}),
    );
    ui.settle();
    assert!(ui.drawn("community-offline-banner"));
    assert!(ui.drawn("community-pinned-banner"));
    assert!(ui.drawn("community-pinned-nick"));
    // Not an admin: no unpin.
    assert!(!ui.drawn("community-unpin"));
    assert!(!ui.page(|p| p.can_type()));
}

#[test]
fn the_admin_view() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_admin(true);
    let mut ui = open(app, data, opted_in(Some("linus")));
    assert!(ui.drawn("community-members-list"));
    assert!(ui.drawn("community-member-linus") && ui.drawn("community-member-ada"));
    assert_eq!(ui.logged("presence"), ["general"]);
    assert!(ui.drawn("community-admin-toggle"));
    ui.click("community-admin-toggle");
    assert!(ui.page(|p| p.chat.as_ref().unwrap().admin_open));
    // The poll comes back after 15 s.
    ui.cx.executor().advance_clock(Duration::from_secs(15));
    ui.settle();
    assert_eq!(ui.logged("presence").len(), 2);
    // Ban: the confirm, then the call.
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(
                |p| {
                    p.ask_ban("ada");
                    Vec::new()
                },
                cx,
            )
        })
    });
    ui.settle();
    assert!(ui.drawn("community-dialog"));
    ui.click("community-confirm-ok");
    // (the open AdminPanel's own fetches are GETs)
    let posts: Vec<String> = ui
        .logged("admin")
        .into_iter()
        .filter(|l| !l.starts_with("GET "))
        .collect();
    assert_eq!(
        posts,
        [r#"POST /bans {"kind":"nick","value":"ada","purgeMessages":true}"#]
    );
    assert!(!ui.drawn("community-dialog"));
}

/// GF181: a moderation call that fails once the page was left still says so.
#[test]
fn a_failed_pin_is_told_after_the_page_was_left() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_admin(true);
    data.admin_db(|db| {
        db.errors
            .push(("POST /messages/m1/pin".into(), "no".into()));
    });
    let mut ui = open(app, data, opted_in(Some("linus")));
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.act(|p| p.pin_message("m1"), cx);
            s.sync(false, ThemeName::Dark, cx);
        })
    });
    ui.settle();
    assert_eq!(ui.logged("admin").len(), 1, "{:?}", ui.logged("admin"));
    let events = ui.events.lock().unwrap();
    assert!(
        events.contains(&CommunityEvent::Alert("Pin failed: no".into())),
        "{events:?}"
    );
}

#[test]
fn the_cache_is_written_and_unmount_closes() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        opted_in(Some("linus")),
    );
    assert_eq!(ui.data.open_streams(), ["general"]);
    assert!(!ui.stores().iter().any(|(k, _)| k == LS_MESSAGES));
    ui.cx.executor().advance_clock(Duration::from_millis(500));
    ui.settle();
    let cache = ui
        .stores()
        .into_iter()
        .rev()
        .find(|(k, _)| k == LS_MESSAGES)
        .and_then(|(_, v)| v)
        .expect("the cache write");
    let back = claudius_community::page::read_cache(&cache);
    assert_eq!(back["general"].messages.len(), 6);
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(false, ThemeName::Dark, cx)));
    ui.settle();
    assert!(ui.data.open_streams().is_empty());
    assert!(!ui.drawn("community-page"));
    // Back: the cached room paints at once; one new stream.
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(true, ThemeName::Dark, cx)));
    ui.settle();
    assert_eq!(ui.data.open_streams(), ["general"]);
    assert!(ui.drawn("community-message-m1"));
}

// ---- U16b1: the `title` tooltips ----------------------------------------------------

/// U16b1's five `title`s, as the TS spells them.
const TITLES: [&str; 5] = [
    "New direct message", // CommunityChat.tsx:266
    "Back to channels",   // DMThread.tsx:85
    "Close",              // NewDMModal.tsx:78
    "Change nickname",    // CommunityChat.tsx:367
    "Admin",              // CommunityChat.tsx:400
];

impl Ui {
    /// Rests the pointer on `selector`'s center past GPUI's tooltip delay
    /// (500 ms).
    fn hover(&mut self, selector: &str) {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't on screen"));
        self.cx
            .simulate_mouse_move(b.center(), None, Modifiers::default());
        self.settle();
        self.cx.executor().advance_clock(Duration::from_millis(600));
        self.settle();
    }

    /// Which of [`TITLES`] are drawn as a tooltip now (the view's `tip`
    /// tags each `tooltip: {text}`).
    fn tooltips(&mut self) -> Vec<&'static str> {
        TITLES
            .into_iter()
            .filter(|t| self.drawn(&format!("tooltip: {t}")))
            .collect()
    }
}

/// U16b1: the header's "change" and shield, the rail's "+", the New DM
/// modal's X and the DM thread's back arrow each show their `title` as a
/// tooltip on hover, with the TS's text, one at a time.
#[test]
fn the_titles_are_tooltips() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_admin(true);
    let mut ui = open(app, data, opted_in(Some("linus")));
    assert!(ui.tooltips().is_empty(), "no hover yet");
    ui.hover("community-nick-change");
    assert_eq!(ui.tooltips(), ["Change nickname"]);
    ui.hover("community-admin-toggle");
    assert_eq!(ui.tooltips(), ["Admin"]);
    ui.hover("community-dm-new");
    assert_eq!(ui.tooltips(), ["New direct message"]);
    ui.click("community-dm-new");
    assert!(ui.drawn("community-new-dm-modal"));
    ui.hover("community-new-dm-close");
    assert_eq!(ui.tooltips(), ["Close"]);
    ui.click("community-new-dm-close");
    assert!(!ui.drawn("community-new-dm-modal"));
    ui.click("community-dm-conv-grace");
    assert!(ui.drawn("community-dm-back"));
    ui.hover("community-dm-back");
    assert_eq!(ui.tooltips(), ["Back to channels"]);
}

// ---- U16b1a: the page's other `title`s ----------------------------------------------

/// The bell's `title` while it is off (CommunityChat.tsx:376-381).
const BELL_OFF: &str =
    "Notifications: off (click to enable). Messages still appear in channels when you open them.";

/// Every `title` the chat draws for an admin over the demo (U16b1 and
/// U16b1a), as the TS spells them, so a hover is seen to open one tooltip.
const ALL_TITLES: [&str; 22] = [
    "New direct message",
    "Back to channels",
    "Close",
    "Change nickname",
    "Admin",
    BELL_OFF,
    "Anything Claudius \u{2014} say hi", // RoomList.tsx:45, a description
    "Stuck? Ask here",
    "#random", // RoomList.tsx:45, no description: the name
    "random",
    "#quiet", // an empty description: no tooltip
    "",
    "Send (Enter)",         // Composer.tsx:121
    "Direct message ada",   // Message.tsx:82, MembersList.tsx:78
    "Direct message grace", // Message.tsx:82, PinnedBanner.tsx:31
    "Pin",                  // Message.tsx:135
    "Already pinned",
    "Ban ada", // Message.tsx:146
    "Ban grace",
    "Delete", // Message.tsx:156
    "Unpin",  // PinnedBanner.tsx:44
    "You",    // MembersList.tsx:94
];

impl Ui {
    /// Which of [`ALL_TITLES`] are drawn as a tooltip now.
    fn titles_shown(&mut self) -> Vec<&'static str> {
        ALL_TITLES
            .into_iter()
            .filter(|t| self.drawn(&format!("tooltip: {t}")))
            .collect()
    }
}

/// U16b1a: the rooms (`r.description ?? r.name`), Send, a message's
/// nickname, Pin, Ban and Delete, the pinned banner's nickname and Unpin,
/// the members list's rows ("Direct message <nick>", the own row's "You")
/// and the bell each show their `title` as a tooltip on hover, with the
/// TS's text, one at a time.
#[test]
fn the_pages_other_titles_are_tooltips() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_admin(true);
    data.set_rooms(Ok(vec![
        claudius_community::fixture::room(
            "general",
            "#general",
            Some("Anything Claudius \u{2014} say hi"),
        ),
        claudius_community::fixture::room("help", "#help", Some("Stuck? Ask here")),
        claudius_community::fixture::room("random", "#random", None),
        claudius_community::fixture::room("quiet", "#quiet", Some("")),
    ]));
    let mut ui = open(app, data, opted_in(Some("linus")));
    assert!(ui.titles_shown().is_empty(), "no hover yet");
    for (selector, title) in [
        (
            "community-room-general",
            "Anything Claudius \u{2014} say hi",
        ),
        ("community-room-help", "Stuck? Ask here"),
        ("community-room-random", "#random"),
        ("community-send", "Send (Enter)"),
        ("community-message-nick-ada", "Direct message ada"),
        ("community-pin-m1", "Pin"),
        ("community-ban-m1", "Ban ada"),
        ("community-delete-m1", "Delete"),
        ("community-member-grace", "Direct message grace"),
        ("community-member-linus", "You"),
        ("community-notifications-toggle", BELL_OFF),
    ] {
        ui.hover(selector);
        assert_eq!(ui.titles_shown(), [title], "{selector}");
    }
    // `"" ?? name` is `""`: a `title` the browser doesn't show.
    ui.hover("community-room-quiet");
    assert!(ui.titles_shown().is_empty());
    // m2 pinned: the banner's nickname and Unpin, and m2's own Pin.
    ui.data.push_frame(
        "general",
        json!({"type": "message_pinned", "roomSlug": "general", "id": "m2"}),
    );
    ui.settle();
    for (selector, title) in [
        ("community-pinned-nick", "Direct message grace"),
        ("community-unpin", "Unpin"),
        ("community-pin-m2", "Already pinned"),
        ("community-ban-m2", "Ban grace"),
    ] {
        ui.hover(selector);
        assert_eq!(ui.titles_shown(), [title], "{selector}");
    }
}

// ---- U16d4: the uppercase labels' letter spacing ------------------------------

impl Ui {
    fn bounds(&mut self, selector: &str) -> gpui::Bounds<Pixels> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx
            .debug_bounds(s)
            .unwrap_or_else(|| panic!("{selector} isn't drawn"))
    }

    /// How wide `text` shapes in the window's text style, in `family` at
    /// `size` and `weight` (CoreText, the bundled faces), and the line GPUI's
    /// own text takes at `size`: what `tracking::tracked` shapes before it
    /// spaces the letters, and the line it keeps.
    fn shaped(
        &mut self,
        family: &'static str,
        size: f32,
        weight: FontWeight,
        text: &str,
    ) -> (Pixels, Pixels) {
        let text: gpui::SharedString = text.to_owned().into();
        self.cx.update(|window, _| {
            let mut style = window.text_style();
            style.font_family = family.into();
            style.font_size = px(size).into();
            style.font_weight = weight;
            let line = window.pixel_snap(
                style
                    .line_height
                    .to_pixels(px(size).into(), window.rem_size()),
            );
            let run = style.to_run(text.len());
            let width = window
                .text_system()
                .shape_line(text.clone(), px(size), &[run], None)
                .width;
            (width, line)
        })
    }
}

/// The page's `uppercase tracking-wider` labels: each one's selector, its
/// text, its face, size and weight, what its box adds round the text (a
/// badge's padding, the pin glyph and its gap), and that box's width in
/// Chromium (headless, Geist, the `letter-spacing: var(--tracking-wider)` of
/// Tailwind v4, `scratch/measure/labels.html` of the clone `par/cl-COMM4`).
const PAGE_LABELS: &[(&str, &str, &str, f32, FontWeight, f32, f32)] = &[
    // The rail's "Rooms" and "Direct messages" (CommunityChat.tsx:231,
    // :259) and the members list's header (MembersList.tsx:51), `text-xs
    // font-medium`.
    (
        "community-rooms-label",
        "ROOMS",
        fonts::SANS,
        12.,
        FontWeight::MEDIUM,
        0.,
        47.4844,
    ),
    (
        "community-dms-label",
        "DIRECT MESSAGES",
        fonts::SANS,
        12.,
        FontWeight::MEDIUM,
        0.,
        118.875,
    ),
    (
        "community-members-label",
        "MEMBERS",
        fonts::SANS,
        12.,
        FontWeight::MEDIUM,
        0.,
        63.4531,
    ),
    // A message's "admin" badge, `px-1 font-mono text-[9px]` (Message.tsx:108).
    (
        "community-message-admin-m4",
        "ADMIN",
        fonts::MONO,
        9.,
        FontWeight::NORMAL,
        8.,
        37.25,
    ),
    // "pinned", after its 10 px pin and `gap-0.5` (Message.tsx:113).
    (
        "community-message-pinned-m2",
        "PINNED",
        fonts::MONO,
        9.,
        FontWeight::NORMAL,
        12.,
        47.1094,
    ),
    // The New DM modal's "To" and "Message", `text-[11px]` (NewDMModal.tsx:83, :94).
    (
        "community-new-dm-peer-label",
        "TO",
        fonts::SANS,
        11.,
        FontWeight::NORMAL,
        0.,
        14.875,
    ),
    (
        "community-new-dm-body-label",
        "MESSAGE",
        fonts::SANS,
        11.,
        FontWeight::NORMAL,
        0.,
        55.0156,
    ),
];

/// U16d4: the page's uppercase labels (the rail's two, the members list's,
/// a message's "admin" and "pinned", the New DM modal's two) have their
/// letters `0.05em` apart (`tracking::tracked`): each is its text's shaped
/// width plus the spacing after every letter, rounded up as GPUI's text box
/// is, so it is Chromium's width less than a pixel up, and wider than the
/// plain text. The spacing keeps the plain text's line.
#[test]
fn the_uppercase_labels_are_tracked_wider() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_admin(true);
    let mut ui = open(app, data, opted_in(Some("linus")));
    // m2 pinned; the New DM modal open over the page.
    ui.data.push_frame(
        "general",
        json!({"type": "message_pinned", "roomSlug": "general", "id": "m2"}),
    );
    ui.settle();
    ui.click("community-dm-new");
    assert!(ui.drawn("community-new-dm-modal"));
    let mut wrong = Vec::new();
    for &(selector, text, family, size, weight, chrome, chromium) in PAGE_LABELS {
        let b = ui.bounds(selector);
        let (plain, line) = ui.shaped(family, size, weight, text);
        let spacing = letter_spacing(px(size), TRACKING_WIDER);
        let want = tracked_width(plain, text.chars().count(), spacing).ceil() + px(chrome);
        if b.size.width != want {
            wrong.push(format!(
                "{selector}: {:?} wide, want {want:?}",
                b.size.width
            ));
        }
        if b.size.width <= plain.ceil() + px(chrome) {
            wrong.push(format!("{selector}: no wider than the plain {plain:?}"));
        }
        let from_chromium = f32::from(b.size.width) - chromium;
        if !(-0.05..1.).contains(&from_chromium) {
            wrong.push(format!(
                "{selector}: {:?} wide, Chromium {chromium}",
                b.size.width
            ));
        }
        // A label's box is its line; a badge's has its padding round it.
        if chrome == 0. && b.size.height != line {
            wrong.push(format!(
                "{selector}: {:?} tall, want {line:?}",
                b.size.height
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The members count (`font-mono text-[10px]`, MembersList.tsx:56-61)
/// inherits its header's `font-medium tracking-wider` (:51): the spacing
/// CSS computed at the header's 12 px, 0.6 px after each digit (U16d4a).
/// Chromium 1254 draws "5" 6.6094 px wide and "12" 13.2031 (cl-COMM4's
/// `scratch/measure/labels.out`). The weight is `note_color_pixels`'.
#[test]
fn the_members_count_takes_its_header_s_letter_spacing() {
    for (n, chromium) in [(5, 6.6094), (12, 13.2031)] {
        let app = &mut app();
        let data = FixtureCommunityData::demo_at(NOW);
        // The list is the admin's.
        data.set_admin(true);
        let mut nicks: Vec<String> = (1..n).map(|i| format!("member-{i:02}")).collect();
        nicks.push("linus".to_owned());
        data.set_presence(nicks);
        let mut ui = open(app, data, opted_in(Some("linus")));
        let text = n.to_string();
        let b = ui.bounds("community-members-count");
        let (plain, line) = ui.shaped(fonts::MONO, 10., FontWeight::MEDIUM, &text);
        let spacing = letter_spacing(px(12.), TRACKING_WIDER);
        let want = tracked_width(plain, text.chars().count(), spacing).ceil();
        assert_eq!(b.size.width, want, "{text}");
        assert!(b.size.width > plain.ceil(), "{text}: no wider than plain");
        let from_chromium = f32::from(b.size.width) - chromium;
        assert!(
            (-0.05..1.).contains(&from_chromium),
            "{text}: {:?} wide, Chromium {chromium}",
            b.size.width
        );
        assert_eq!(b.size.height, line, "{text}");
    }
}

/// U36c2n: MessageBody's `whitespace-pre-wrap break-words`
/// (MessageBody.tsx:23): a run with no break opportunity that is wider than
/// the column breaks at its edge, onto lines of its own, as Chromium's
/// `overflow-wrap: break-word` does, in a body without a URL, on a line of
/// its own under one, and after a URL on the same line. Without
/// break-words the run stays whole on one line and runs out of the column
/// (two lines, not five or more).
#[test]
fn a_run_too_long_for_the_column_breaks_at_its_edge() {
    let run = "a".repeat(400);
    let cases = [
        ("long1", format!("see {run}")),
        ("long2", format!("https://example.com/x\n{run}")),
        ("long3", format!("https://example.com/x {run}")),
    ];
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_messages(
        cases
            .iter()
            .enumerate()
            .map(|(i, (id, body))| {
                claudius_community::fixture::msg(
                    id,
                    "general",
                    "grace",
                    body,
                    NOW - 60_000. + i as f64,
                )
            })
            .collect(),
    );
    let mut ui = open(app, data, opted_in(Some("linus")));
    for (id, body) in &cases {
        let b = ui.bounds(&format!("community-message-body-{id}"));
        // 400 `a`s of Geist 14px are about 3000 px: three lines or more in
        // the column, each 24 px (`leading-6`), and the line before them.
        let lines = f32::from(b.size.height) / 24.;
        assert!(
            lines >= 4.,
            "{id} ({body:?}): {lines} lines in {:?}",
            b.size
        );
    }
}

/// U36c2w: a trailing `\n` in a message body containing a URL must not draw a
/// spurious empty 24 px line, matching Chromium's `whitespace-pre-wrap` and
/// the no-URL `TabText` path; a second trailing `\n` still keeps one blank
/// line (48 px).
#[test]
fn url_body_trailing_newline_makes_no_extra_line() {
    let cases = [
        ("url-bare", "https://example.com/x", 24.),
        ("url-trail", "https://example.com/x\n", 24.),
        ("url-double", "https://example.com/x\n\n", 48.),
        ("plain-bare", "plain", 24.),
        ("plain-trail", "plain\n", 24.),
        ("plain-double", "plain\n\n", 48.),
    ];
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_messages(
        cases
            .iter()
            .enumerate()
            .map(|(i, (id, body, _))| {
                claudius_community::fixture::msg(
                    id,
                    "general",
                    "grace",
                    body,
                    NOW - 60_000. + i as f64,
                )
            })
            .collect(),
    );
    let mut ui = open(app, data, opted_in(Some("linus")));
    for (id, body, want) in cases {
        let b = ui.bounds(&format!("community-message-body-{id}"));
        assert_eq!(
            b.size.height,
            px(want),
            "{id} ({body:?}): got {:?}, want {want} px",
            b.size.height
        );
    }
    assert_eq!(
        ui.bounds("community-message-body-url-trail").size.height,
        ui.bounds("community-message-body-url-bare").size.height,
    );
}

/// U36c2w: text after a URL flows inline with the URL rather than wrapping as
/// a separate flex item (which pushed the entire trailing text segment onto
/// line 2, turning a 2-line message into 3 lines).
#[test]
fn text_after_a_url_flows_inline_not_as_a_flex_item() {
    // 32 repetitions of "word " (~1150 px at 14px Geist) is wider than the
    // ~980 px message column on its own, yet together with the URL fits in
    // 2 lines (48 px) when flowed inline. As a flex item after the URL it
    // would wrap onto lines 2 and 3 (72 px).
    let tail = "word ".repeat(32);
    let url_body = format!("https://example.com/notes {tail}");
    let plain_body = format!("hxxps://example.com/notes {tail}");
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    data.set_messages(vec![
        claudius_community::fixture::msg(
            "url-inline",
            "general",
            "grace",
            &url_body,
            NOW - 60_000.,
        ),
        claudius_community::fixture::msg(
            "plain-inline",
            "general",
            "grace",
            &plain_body,
            NOW - 59_000.,
        ),
    ]);
    let mut ui = open(app, data, opted_in(Some("linus")));
    let url_b = ui.bounds("community-message-body-url-inline");
    let plain_b = ui.bounds("community-message-body-plain-inline");
    assert_eq!(url_b.size.height, px(48.), "inline URL body: {url_b:?}");
    assert_eq!(
        url_b.size.height, plain_b.size.height,
        "URL body ({url_b:?}) should match plain body ({plain_b:?})"
    );
    let link_b = ui.bounds("community-message-link-url-inline-0");
    assert_eq!(link_b.origin.y, url_b.origin.y);
    assert_eq!(link_b.size.height, px(24.));
    ui.click("community-message-link-url-inline-0");
    assert_eq!(ui.externals(), vec!["https://example.com/notes".to_owned()]);
}

/// `community-nav`: leaving `/community` and coming back re-fetches and draws
/// the rooms list, reconnects the stream, and restores the last-open room.
#[test]
fn leaving_and_returning_refetches_rooms_and_restores_last_room() {
    let app = &mut app();
    let mut ui = open(
        app,
        FixtureCommunityData::demo_at(NOW),
        opted_in(Some("linus")),
    );
    assert_eq!(ui.logged("rooms").len(), 1);
    assert!(ui.drawn("community-room-general"));
    assert!(ui.drawn("community-room-help"));

    // Switch to `help` before leaving.
    ui.click("community-room-help");
    assert_eq!(ui.data.open_streams(), ["help"]);

    // Leave `/community`.
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(false, ThemeName::Dark, cx)));
    ui.settle();
    assert!(ui.data.open_streams().is_empty());
    assert!(!ui.drawn("community-page"));

    // Return to `/community`: rooms are fetched and drawn again, and `help` is restored.
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.sync(true, ThemeName::Dark, cx)));
    ui.settle();
    assert_eq!(ui.logged("rooms").len(), 2);
    assert!(ui.drawn("community-page"));
    assert!(ui.drawn("community-room-general"));
    assert!(ui.drawn("community-room-help"));
    assert_eq!(ui.data.open_streams(), ["help"]);
}
