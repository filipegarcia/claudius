//! The Community page in a headless window (`TestAppContext`, CoreText)
//! over the fixture: hydrating, the consent prompt and its two answers, the
//! opted-out screen, "not configured", the chat (rooms, messages, the
//! connection glyph), a send through the stream, a room switch, the empty
//! room, the rooms error, the nickname picker, the kill-switch and pinned
//! banners, the admin's members list and ban confirm, the cache write, and
//! the unmount closing the stream. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::FixedOffset;
use claudius_community::CommunityData;
use claudius_community::fixture::FixtureCommunityData;
use claudius_community::page::{LS_CONSENT, LS_MESSAGES, LS_NICK, Local};
use claudius_community::types::{Consent, Prefs};
use claudius_community::view::{CommunityEvent, CommunityScreen};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext,
    WindowOptions, px, size,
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
