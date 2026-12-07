//! The community notifications (U16c) in a headless window
//! (`TestAppContext`, CoreText) over the fixture: the page's side (the
//! bell and its event, the rooms' badges and `99+`, the DM rows' badges
//! from the notifier's counts, the provider's `EMPTY` without one, the
//! notifier's cache writes landing in the page's cache and the store), and
//! [`CommunityNotifier`] running the hook over the fixture's streams (the
//! consent gate, the fanout skipping the room in view, a live message's
//! count, cache write and toast, the chat's unmount, the DM stream).
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::FixedOffset;
use claudius_community::fixture::{FixtureCommunityData, msg};
use claudius_community::notifier::{ChatInView, NotifierHost};
use claudius_community::notify::{CacheOp, LS_ENABLED, NotifyLocal, NotifyToast};
use claudius_community::page::{LS_MESSAGES, Local};
use claudius_community::types::Consent;
use claudius_community::view::{Badges, CommunityEvent, CommunityScreen, badge_label};
use claudius_community::{CommunityData, CommunityNotifier, NotifierEvent};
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

struct Ui {
    screen: Entity<CommunityScreen>,
    events: Arc<Mutex<Vec<CommunityEvent>>>,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext, data: FixtureCommunityData, local: Local) -> Ui {
    let d: Arc<dyn CommunityData> = Arc::new(data);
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
    let mut ui = Ui { screen, events, cx };
    ui.settle();
    ui
}

fn linus() -> Local {
    Local {
        consent: Some(Consent::Yes),
        nick: Some("linus".into()),
        ..Local::default()
    }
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

    fn badges(&mut self, b: Badges) {
        let screen = self.screen.clone();
        self.cx
            .update(|_, cx| screen.update(cx, |s, cx| s.set_badges(b, cx)));
        self.settle();
    }

    fn events(&self) -> Vec<CommunityEvent> {
        self.events.lock().unwrap().clone()
    }
}

fn counts(pairs: &[(&str, u32)]) -> HashMap<String, u32> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
}

// ---- the page's side -------------------------------------------------------------

#[test]
fn without_a_notifier_the_bell_is_off_and_nothing_is_badged() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::demo_at(NOW), linus());
    assert!(ui.drawn("community-notifications-toggle"));
    assert!(ui.drawn("community-bell-off"));
    assert!(!ui.drawn("community-bell-on"));
    assert!(!ui.drawn("community-room-unread-help"));
    // The bell asks the host; without a notifier nothing happens to it.
    ui.click("community-notifications-toggle");
    assert_eq!(
        ui.events().last(),
        Some(&CommunityEvent::ToggleNotifications)
    );
    assert!(ui.drawn("community-bell-off"));
}

#[test]
fn the_badges_draw_on_the_rooms_and_the_dm_rows() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::demo_at(NOW), linus());
    ui.badges(Badges {
        enabled: true,
        unread_by_room: counts(&[("help", 3), ("showcase", 120), ("general", 0)]),
        unread_by_peer: counts(&[("grace", 2)]),
    });
    assert!(ui.drawn("community-bell-on"));
    assert!(ui.drawn("community-room-unread-help"));
    assert!(ui.drawn("community-room-unread-showcase"));
    assert!(!ui.drawn("community-room-unread-general"));
    // The DM counts reach the page model (U16b's seam) and its rows.
    let peers = ui.cx.read(|cx| {
        ui.screen
            .read(cx)
            .page()
            .unwrap()
            .chat
            .as_ref()
            .unwrap()
            .dms
            .unread_by_peer
            .clone()
    });
    assert_eq!(peers, counts(&[("grace", 2)]));
    assert!(ui.drawn("community-dm-unread-grace"));
    // Cleared: gone.
    ui.badges(Badges::default());
    assert!(!ui.drawn("community-room-unread-help"));
    assert!(!ui.drawn("community-dm-unread-grace"));
    assert!(ui.drawn("community-bell-off"));
}

#[test]
fn badge_labels_cap_at_99() {
    assert_eq!(badge_label(1), "1");
    assert_eq!(badge_label(99), "99");
    assert_eq!(badge_label(100), "99+");
}

#[test]
fn the_notifiers_cache_writes_reach_the_page_and_the_store() {
    let app = &mut app();
    let mut ui = open(app, FixtureCommunityData::demo_at(NOW), linus());
    let m = msg("n1", "help", "grace", "while you were away", NOW - 1000.);
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.apply_cache(
                &CacheOp::Append {
                    slug: "help".into(),
                    message: m.clone(),
                },
                cx,
            )
        })
    });
    ui.settle();
    // Opening the room shows it at once (from the cache).
    ui.click("community-room-help");
    assert!(ui.drawn("community-message-n1"));
    // Unmounted, the cache still takes writes, persisted after the debounce.
    let m2 = msg("n2", "showcase", "grace", "later", NOW - 500.);
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(false, ThemeName::Dark, cx);
            s.apply_cache(
                &CacheOp::Append {
                    slug: "showcase".into(),
                    message: m2.clone(),
                },
                cx,
            );
        })
    });
    ui.cx.executor().advance_clock(Duration::from_millis(600));
    ui.settle();
    let last = ui
        .events()
        .into_iter()
        .rev()
        .find_map(|e| match e {
            CommunityEvent::Store { key, value } if key == LS_MESSAGES => value,
            _ => None,
        })
        .expect("the cache persisted");
    let cache: serde_json::Value = serde_json::from_str(&last).unwrap();
    assert_eq!(cache["showcase"]["messages"][0]["id"], "n2");
    assert!(
        cache["help"]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == "n1")
    );
}

// ---- the notifier ------------------------------------------------------------------

struct Run {
    notifier: Entity<CommunityNotifier>,
    events: Arc<Mutex<Vec<NotifierEvent>>>,
    cx: TestAppContext,
}

fn run(app: &mut TestAppContext, data: FixtureCommunityData, local: NotifyLocal) -> Run {
    let d: Arc<dyn CommunityData> = Arc::new(data);
    let notifier = app.new(|cx| {
        let mut n = CommunityNotifier::new(d, local, cx);
        n.set_clock(now);
        n
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    app.update(|cx| {
        cx.subscribe(&notifier, move |_, ev: &NotifierEvent, _| {
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
    });
    Run {
        notifier,
        events,
        cx: app.clone(),
    }
}

impl Run {
    fn host(&mut self, host: NotifierHost) {
        let n = self.notifier.clone();
        self.cx
            .update(|cx| n.update(cx, |n, cx| n.set_host(host, cx)));
        self.cx.run_until_parked();
    }

    fn read<T>(&mut self, f: impl FnOnce(&CommunityNotifier) -> T) -> T {
        self.cx.read(|cx| f(self.notifier.read(cx)))
    }

    fn toasts(&self) -> Vec<NotifyToast> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                NotifierEvent::Toast(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    }

    fn caches(&self) -> Vec<CacheOp> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                NotifierEvent::Cache(c) => Some(c.clone()),
                _ => None,
            })
            .collect()
    }
}

fn yes() -> NotifierHost {
    NotifierHost {
        consent: Some(Consent::Yes),
        chat: None,
    }
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[test]
fn the_notifier_connects_only_with_consent() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    let local = NotifyLocal {
        nick: Some("ada".into()),
        enabled: Some("1".into()),
        ..NotifyLocal::default()
    };
    let mut r = run(app, data.clone(), local);
    r.host(NotifierHost::default());
    assert!(data.open_streams().is_empty());
    assert!(data.open_dm_streams().is_empty());
    assert!(data.log().iter().all(|(w, _)| w == "prefs"));
    r.host(yes());
    assert_eq!(sorted(data.open_streams()), ["general", "help", "showcase"]);
    assert_eq!(data.open_dm_streams(), ["ada"]);
    // Every stream is under the nick.
    assert!(
        data.log()
            .iter()
            .filter(|(w, _)| w == "stream")
            .all(|(_, d)| d.ends_with(" ada"))
    );
    // Opting out closes them.
    r.host(NotifierHost {
        consent: Some(Consent::No),
        chat: None,
    });
    assert!(data.open_streams().is_empty());
    assert!(data.open_dm_streams().is_empty());
}

#[test]
fn a_live_message_counts_toasts_and_writes_the_cache() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    let local = NotifyLocal {
        nick: Some("ada".into()),
        enabled: Some("1".into()),
        ..NotifyLocal::default()
    };
    let mut r = run(app, data.clone(), local);
    r.host(yes());
    // The demo's replays are older than the mount: nothing counted.
    assert_eq!(r.read(|n| n.unread_count()), 0);
    let m = msg("x1", "help", "grace", "anyone?", NOW + 10.);
    data.push_frame("help", json!({"type": "message", "message": m.to_json()}));
    r.cx.run_until_parked();
    assert_eq!(r.read(|n| n.unread_count()), 1);
    assert_eq!(
        r.read(|n| n.badges().unread_by_room),
        counts(&[("help", 1)])
    );
    assert_eq!(
        r.toasts(),
        [NotifyToast {
            tag: "community:x1".into(),
            title: "#help \u{2014} grace".into(),
            body: "anyone?".into()
        }]
    );
    assert_eq!(
        r.caches(),
        [CacheOp::Append {
            slug: "help".into(),
            message: m
        }]
    );
    // A DM.
    data.push_dm_frame(
        "ada",
        json!({"type": "dm", "message": {"id": "d1", "fromNick": "Grace", "toNick": "ada",
            "body": "hi", "createdAt": NOW, "deletedAt": null}}),
    );
    r.cx.run_until_parked();
    assert_eq!(r.read(|n| n.unread_count()), 2);
    assert_eq!(r.toasts()[1].title, "DM from @Grace");
    // The bell: off, persisted.
    let n = r.notifier.clone();
    r.cx.update(|cx| n.update(cx, |n, cx| n.toggle(cx)));
    r.cx.run_until_parked();
    assert!(!r.read(|n| n.enabled()));
    assert!(r.events.lock().unwrap().contains(&NotifierEvent::Store {
        key: LS_ENABLED.into(),
        value: Some("0".into())
    }));
}

#[test]
fn the_chat_in_view_skips_its_room_clears_it_and_unmounting_resumes() {
    let app = &mut app();
    let data = FixtureCommunityData::demo_at(NOW);
    let local = NotifyLocal {
        enabled: Some("1".into()),
        ..NotifyLocal::default()
    };
    let mut r = run(app, data.clone(), local);
    r.host(yes());
    // No nick yet: no DM stream, anonymous room streams.
    assert!(data.open_dm_streams().is_empty());
    data.push_frame(
        "help",
        json!({"type": "message", "message": msg("x1", "help", "grace", "a", NOW + 10.).to_json()}),
    );
    r.cx.run_until_parked();
    assert_eq!(r.read(|n| n.unread_count()), 1);
    // The chat mounts on #help with a DM open: help clears, its stream
    // closes, the nick's DM stream opens.
    r.host(NotifierHost {
        consent: Some(Consent::Yes),
        chat: Some(ChatInView {
            nick: Some("ada".into()),
            room: Some("help".into()),
            peer: Some("grace".into()),
        }),
    });
    assert_eq!(r.read(|n| n.unread_count()), 0);
    assert_eq!(sorted(data.open_streams()), ["general", "showcase"]);
    assert_eq!(data.open_dm_streams(), ["ada"]);
    // grace's DM is in view: not counted.
    data.push_dm_frame(
        "ada",
        json!({"type": "dm", "message": {"id": "d1", "fromNick": "grace", "toNick": "ada",
            "body": "hi", "createdAt": NOW, "deletedAt": null}}),
    );
    r.cx.run_until_parked();
    assert_eq!(r.read(|n| n.unread_count()), 0);
    // The chat unmounts: nothing in view, every room streamed again, the
    // nick kept.
    r.host(yes());
    assert_eq!(sorted(data.open_streams()), ["general", "help", "showcase"]);
    assert_eq!(
        r.read(|n| n.model().unwrap().my_nick().map(str::to_owned)),
        Some("ada".into())
    );
    assert!(r.read(|n| n.model().unwrap().viewing_peer().is_none()));
}
