//! The community notifications (U16c) in the shell, over the engine in this
//! process (a temporary HOME and config dir, the fake CLI, the updater off)
//! and the fake chat server on 127.0.0.1 (never the real one), with U15b's
//! recording desktop (no toast reaches the OS):
//!
//! - nothing reaches the chat server before the opt-in; after it the
//!   notifier fetches the rooms and streams every room but the one in
//!   view, then again under the nick, with the nick's DM stream;
//! - the bell turned on in the page's header (persisted);
//! - a message in another room: its badge in the rooms rail, the rail's
//!   Community tile badge and label, a toast (`#help — grace`);
//! - an incoming DM: the DM row's badge and a toast (`DM from @grace`);
//! - opening the room and the thread clears them;
//! - off the page every room is streamed: a message in the room that was
//!   in view counts; the toast's click opens `/community`;
//! - the store keeps the bell and the watermarks; the bell off: nothing
//!   counts or toasts; "Disconnect" stops the notifier's traffic.
//!
//! macOS (the CoreText text system). One test: one world per process.

#![cfg(target_os = "macos")]

#[path = "support/fake_chat.rs"]
mod fake_chat;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_community::{CommunityData, TransportCommunityData};
use claudius_gpui_theme::ThemeName;
use claudius_os_notifications::fake::RecordingDesktop;
use claudius_os_notifications::{OsDelivery, Toast};
use claudius_transport::CookieJar;
use fake_chat::FakeChat;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::Value;
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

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

fn sel(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(sel(selector)).is_some()
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers (the engine and the fake server work on
/// their own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        if let Some(v) = f(cx) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn unread(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> u32 {
    cx.read(|cx| {
        shell
            .read(cx)
            .community_notifier()
            .map_or(0, |n| n.read(cx).unread_count())
    })
}

fn toasts(desk: &RecordingDesktop) -> Vec<Toast> {
    desk.toasts()
}

#[test]
fn the_community_notifications_run_app_wide_over_a_local_chat_server() {
    let w = world(test_bins::fake_claude(), &["Community"]);
    let rt = w.backend.handle();
    let fake = rt.block_on(FakeChat::start());
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    let store_path = w.root.path().join("local-storage.json");
    let store = LocalStore::open(&store_path);
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(1000.)));
    let community = TransportCommunityData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        rt.clone(),
        &fake.url,
    );
    let enc_client = claudius_community::page::encode(community.client());
    let community: Arc<dyn CommunityData> = Arc::new(community);
    let desk = RecordingDesktop::new();
    let delivery = Arc::new(OsDelivery::new(Arc::new(desk.clone()), "run"));
    // As main.rs: the delivery, the notifications, then the page.
    shell.update(cx, |s, cx| {
        s.set_os_delivery(delivery, cx);
        s.set_community_notifications_data(community.clone(), cx);
        s.set_community_data(community.clone(), cx);
        s.navigate(Route::Community, cx);
    });

    // ── before the opt-in: the notifier is mounted, nothing is sent
    wait(cx, "the consent prompt", |cx| {
        drawn(cx, "community-consent-prompt").then_some(())
    });
    assert!(cx.read(|cx| shell.read(cx).community_notifier().is_some()));
    assert!(fake.log().is_empty(), "{:?}", fake.log());
    assert!(drawn(cx, "sys-Community"));
    assert!(!drawn(cx, "community-notification-badge"));

    // ── Connect: the rooms (the page's and the notifier's), and every
    // room but the one in view streamed by the notifier
    click(cx, "community-consent-accept");
    wait(cx, "the notifier's #help stream", |_| {
        (fake.requests("GET", "/rooms?").len() == 2
            && !fake.requests("GET", "/rooms/help/stream").is_empty())
        .then_some(())
    });
    assert_eq!(
        fake.requests("GET", "/rooms/help/stream")[0].0,
        format!("/rooms/help/stream?client={enc_client}")
    );
    // general is in view: only the page streams it.
    assert_eq!(fake.requests("GET", "/rooms/general/stream").len(), 1);

    // ── the nick: the notifier's streams reopen under it, with its DM stream
    let screen = cx.read(|cx| shell.read(cx).community_screen()).unwrap();
    cx.update(|window, cx| screen.update(cx, |s, cx| s.type_nick("ada lovelace", window, cx)));
    settle(cx);
    click(cx, "community-nick-join");
    wait(cx, "the notifier's streams under the nick", |_| {
        let help = fake.requests("GET", "/rooms/help/stream");
        let dms = fake.requests("GET", "/dms/stream");
        (help.iter().any(|(p, _)| {
            p == &format!("/rooms/help/stream?nick=ada-lovelace&client={enc_client}")
        }) && dms.len() >= 2)
            .then_some(())
    });
    assert!(
        fake.requests("GET", "/dms/stream")
            .iter()
            .all(|(p, _)| p == &format!("/dms/stream?for=ada-lovelace&client={enc_client}"))
    );

    // ── the bell: off by default, on in the header, persisted
    assert!(drawn(cx, "community-bell-off"));
    click(cx, "community-notifications-toggle");
    assert!(drawn(cx, "community-bell-on"));

    // ── grace posts in #help: the room's badge, the tile's, a toast
    fake.post("help", "grace", "anyone around to help?");
    wait(cx, "the #help badge", |cx| {
        (drawn(cx, "community-room-unread-help") && drawn(cx, "community-notification-badge"))
            .then_some(())
    });
    assert_eq!(unread(cx, &shell), 1);
    let t = toasts(&desk);
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(t[0].tag.starts_with("community:live-"), "{}", t[0].tag);
    assert_eq!(t[0].title, "#help \u{2014} grace");
    assert_eq!(t[0].body, "anyone around to help?");
    assert!(!t[0].silent);
    // Nothing in general (in view) is badged.
    assert!(!drawn(cx, "community-room-unread-general"));
    // The message waits in #help's cache, shared with the page.
    let cached = cx.read(|cx| {
        screen.read(cx).local().cache.get("help").map(|c| {
            c.messages
                .iter()
                .any(|m| m.body == "anyone around to help?")
        })
    });
    assert_eq!(cached, Some(true));

    // ── grace DMs: the DM row's badge, a toast
    fake.post_dm("grace", "ada-lovelace", "psst, over here");
    wait(cx, "the DM badge", |cx| {
        drawn(cx, "community-dm-unread-grace").then_some(())
    });
    assert_eq!(unread(cx, &shell), 2);
    let t = toasts(&desk);
    assert_eq!(t.len(), 2, "{t:?}");
    assert_eq!(t[1].title, "DM from @grace");
    assert_eq!(t[1].body, "psst, over here");
    assert!(t[1].tag.starts_with("community-dm:"));

    // ── opening #help clears it; opening grace's thread clears the DM
    click(cx, "community-room-help");
    wait(cx, "#help read", |cx| {
        (!drawn(cx, "community-room-unread-help")).then_some(())
    });
    assert_eq!(unread(cx, &shell), 1);
    click(cx, "community-dm-conv-grace");
    wait(cx, "grace's thread read", |cx| {
        (!drawn(cx, "community-dm-unread-grace") && !drawn(cx, "community-notification-badge"))
            .then_some(())
    });
    assert_eq!(unread(cx, &shell), 0);
    // A DM from grace while her thread is open: not counted, not toasted.
    fake.post_dm("grace", "ada-lovelace", "you there?");
    wait(cx, "the DM in the thread", |cx| {
        let p = cx.read(|cx| screen.read(cx).page().cloned())?;
        p.dms()?
            .messages
            .iter()
            .any(|m| m.body == "you there?")
            .then_some(())
    });
    assert_eq!(unread(cx, &shell), 0);
    assert_eq!(toasts(&desk).len(), 2);

    // ── off the page: every room streamed again; a post in #help counts
    let help_streams = fake.requests("GET", "/rooms/help/stream").len();
    shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
    wait(cx, "#help streamed again", |_| {
        (fake.requests("GET", "/rooms/help/stream").len() > help_streams).then_some(())
    });
    fake.post("help", "linus", "thanks all");
    wait(cx, "the tile's badge", |cx| {
        drawn(cx, "community-notification-badge").then_some(())
    });
    assert_eq!(unread(cx, &shell), 1);
    let t = toasts(&desk);
    assert_eq!(t.len(), 3, "{t:?}");
    assert_eq!(t[2].title, "#help \u{2014} linus");
    // The toast's click: back on /community.
    let tag = t[2].tag.clone();
    shell.update(cx, |s, cx| s.os_notification_clicked(&tag, cx));
    settle(cx);
    assert!(matches!(
        cx.read(|cx| shell.read(cx).state().route().clone()),
        Route::Community
    ));

    // ── the store: the bell and the watermarks
    claudius_app::store::flush(std::time::Duration::from_secs(5));
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(&store_path).unwrap()).unwrap();
    assert_eq!(stored["claudius.community.notifications.enabled"], "1");
    let marks: Value = serde_json::from_str(
        stored["claudius.community.notifications.lastSeenByRoom"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(
        marks["help"].as_f64().unwrap() >= 1_800_000_000_000.,
        "{marks}"
    );

    // ── the next start, on the chat: a badge and a toast, and the page was
    // never made (GP27)
    {
        let data: Arc<dyn ShellData> = w.data.clone();
        let store = LocalStore::open(&store_path);
        let (shell, cx) = cx.add_window_view(|window, cx| {
            Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
        });
        let desk = RecordingDesktop::new();
        let delivery = Arc::new(OsDelivery::new(Arc::new(desk.clone()), "next"));
        let streams = fake.requests("GET", "/rooms/help/stream").len();
        shell.update(cx, |s, cx| {
            s.set_os_delivery(delivery, cx);
            s.set_community_notifications_data(community.clone(), cx);
            s.set_community_data(community, cx);
        });
        wait(cx, "the next start's #help stream", |_| {
            (fake.requests("GET", "/rooms/help/stream").len() > streams).then_some(())
        });
        fake.post("help", "grace", "good morning");
        wait(cx, "its badge and toast", |_| {
            (toasts(&desk).len() == 1).then_some(())
        });
        settle(cx);
        assert_eq!(unread(cx, &shell), 1);
        assert!(drawn(cx, "community-notification-badge"));
        assert_eq!(
            cx.read(|cx| shell.read(cx).pages_made()),
            Vec::<&str>::new()
        );
    }
    let toasted = toasts(&desk).len();

    // ── the bell off: a post neither counts nor toasts (the bell is in
    // the room's header: a room click closes the restored DM thread)
    wait(cx, "the chat again", |cx| {
        drawn(cx, "community-room-help").then_some(())
    });
    click(cx, "community-room-help");
    wait(cx, "the room's header", |cx| {
        drawn(cx, "community-notifications-toggle").then_some(())
    });
    click(cx, "community-notifications-toggle");
    assert!(drawn(cx, "community-bell-off"));
    let before = unread(cx, &shell);
    shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
    settle(cx);
    let posts = fake.log().len();
    fake.post("help", "grace", "muted?");
    wait(cx, "the muted post's watermark", |cx| {
        let stored: Value =
            serde_json::from_str(&std::fs::read_to_string(&store_path).ok()?).ok()?;
        let marks: Value = serde_json::from_str(
            stored["claudius.community.notifications.lastSeenByRoom"].as_str()?,
        )
        .ok()?;
        let _ = cx;
        (marks["help"].as_f64()? >= 1_800_000_000_000. + 6.).then_some(())
    });
    assert!(fake.log().len() >= posts);
    assert_eq!(unread(cx, &shell), before);
    assert_eq!(toasts(&desk).len(), toasted);

    // ── Disconnect: the notifier stops talking to the chat server
    shell.update(cx, |s, cx| s.navigate(Route::Community, cx));
    wait(cx, "the chat", |cx| {
        drawn(cx, "community-opt-out").then_some(())
    });
    click(cx, "community-opt-out");
    wait(cx, "the opted-out screen", |cx| {
        drawn(cx, "community-opted-out").then_some(())
    });
    settle(cx);
    let requests = fake.log().len();
    std::thread::sleep(Duration::from_millis(400));
    settle(cx);
    assert_eq!(
        fake.log().len(),
        requests,
        "nothing more to the chat server"
    );
    let n = cx.read(|cx| shell.read(cx).community_notifier()).unwrap();
    let (streams, dm) = cx.read(|cx| {
        let m = n.read(cx).model().unwrap();
        (m.open_streams(), m.dm_stream_open())
    });
    assert_eq!((streams, dm), (0, false));

    w.shutdown();
}
