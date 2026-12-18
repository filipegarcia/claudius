//! U16c1: the hidden-window gate (`document.hidden`) on the room and the
//! DM peer in view, in the shell over the engine in this process (a
//! temporary HOME and config dir, the fake CLI, the updater off), the fake
//! chat server on 127.0.0.1 (never the real one) and U15b's recording
//! desktop (no toast reaches the OS). CommunityChat.tsx:81-115 tells the
//! hook `setViewingRoom(visible ? currentRoom : null)` and
//! `setViewingPeer(visible ? currentPeer : null)` on each
//! `visibilitychange`:
//!
//! - shown: a message in the room in view and a DM from the peer in view
//!   neither count nor toast (use-community-notifications.ts:516-519 and
//!   :669-674; the room in view isn't even streamed, :595);
//! - hidden: the window is hidden the way the platform hides it (gpui's
//!   `simulate_visibility_change`, the `observe_window_visibility` path
//!   the shell listens on), and nothing is drawn from then on, as macOS
//!   draws no frame for a hidden window. The notifier is told "viewing
//!   nothing" all the same, streams the room too, and the message and the
//!   DM both count and toast;
//! - shown again: the room's and the peer's counts clear (`setViewingRoom`
//!   / `setViewingPeer`, :419-444) and they stop counting.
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
use claudius_community::notify::CommunityNotify;
use claudius_community::page::CommunityPage;
use claudius_community::{CommunityData, TransportCommunityData};
use claudius_gpui_theme::ThemeName;
use claudius_os_notifications::fake::RecordingDesktop;
use claudius_os_notifications::{OsDelivery, Toast};
use claudius_transport::CookieJar;
use fake_chat::FakeChat;
use gpui::{
    Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, WindowVisibility, px,
    size,
};
use gpui_apple::AppleTextSystem;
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

/// Settles (drawing) until `f` answers (the engine and the fake server
/// work on their own threads).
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

/// As [`wait`], drawing nothing: the window is hidden.
fn pump<T>(
    cx: &mut VisualTestContext,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        cx.run_until_parked();
        if let Some(v) = f(cx) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The notifier's model (`useCommunityNotificationsState`).
fn notify<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    f: impl FnOnce(&CommunityNotify) -> T,
) -> T {
    cx.read(|cx| {
        let n = shell.read(cx).community_notifier().expect("the notifier");
        f(n.read(cx).model().expect("mounted"))
    })
}

/// What the notifier was told is in view: the room, the peer.
fn in_view(cx: &mut VisualTestContext, shell: &Entity<Shell>) -> (Option<String>, Option<String>) {
    notify(cx, shell, |m| {
        (
            m.viewing_room().map(str::to_owned),
            m.viewing_peer().map(str::to_owned),
        )
    })
}

fn room_unread(cx: &mut VisualTestContext, shell: &Entity<Shell>, room: &str) -> u32 {
    notify(cx, shell, |m| {
        m.unread_by_room().get(room).copied().unwrap_or(0)
    })
}

fn peer_unread(cx: &mut VisualTestContext, shell: &Entity<Shell>, peer: &str) -> u32 {
    notify(cx, shell, |m| {
        m.unread_by_peer().get(peer).copied().unwrap_or(0)
    })
}

/// The Community page's model.
fn page<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    f: impl FnOnce(&CommunityPage) -> T,
) -> T {
    cx.read(|cx| {
        let screen = shell.read(cx).community_screen().expect("the page");
        f(screen.read(cx).page().expect("mounted"))
    })
}

/// The room's messages on the page hold `body`.
fn in_room(cx: &mut VisualTestContext, shell: &Entity<Shell>, body: &str) -> bool {
    page(cx, shell, |p| {
        p.chat
            .as_ref()
            .is_some_and(|c| c.messages.iter().any(|m| m.body == body))
    })
}

/// The open DM thread on the page holds `body`.
fn in_thread(cx: &mut VisualTestContext, shell: &Entity<Shell>, body: &str) -> bool {
    page(cx, shell, |p| {
        p.dms()
            .is_some_and(|d| d.messages.iter().any(|m| m.body == body))
    })
}

fn titles(desk: &RecordingDesktop) -> Vec<String> {
    desk.toasts().into_iter().map(|t: Toast| t.title).collect()
}

#[test]
fn a_hidden_window_lets_the_room_and_the_peer_in_view_notify() {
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
    let store = LocalStore::open(w.root.path().join("local-storage.json"));
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(1000.)));
    let community = TransportCommunityData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        rt.clone(),
        &fake.url,
    );
    let community: Arc<dyn CommunityData> = Arc::new(community);
    let desk = RecordingDesktop::new();
    let delivery = Arc::new(OsDelivery::new(Arc::new(desk.clone()), "run"));
    // As main.rs: the delivery, the notifications, then the page.
    shell.update(cx, |s, cx| {
        s.set_os_delivery(delivery, cx);
        s.set_community_notifications_data(community.clone(), cx);
        s.set_community_data(community, cx);
        s.navigate(Route::Community, cx);
    });

    // ── opted in, a nick, the bell on, grace's thread open (#general in
    // view behind it, as `currentRoom` stays)
    wait(cx, "the consent prompt", |cx| {
        drawn(cx, "community-consent-prompt").then_some(())
    });
    click(cx, "community-consent-accept");
    let screen = wait(cx, "the page", |cx| {
        cx.read(|cx| shell.read(cx).community_screen())
    });
    wait(cx, "the nickname picker", |cx| {
        drawn(cx, "community-nick-join").then_some(())
    });
    cx.update(|window, cx| screen.update(cx, |s, cx| s.type_nick("ada lovelace", window, cx)));
    settle(cx);
    click(cx, "community-nick-join");
    wait(cx, "the notifier's DM stream under the nick", |cx| {
        notify(cx, &shell, |m| {
            (m.my_nick() == Some("ada-lovelace") && m.dm_stream_open()).then_some(())
        })
    });
    click(cx, "community-notifications-toggle");
    assert!(drawn(cx, "community-bell-on"));
    wait(cx, "grace's conversation", |cx| {
        drawn(cx, "community-dm-conv-grace").then_some(())
    });
    click(cx, "community-dm-conv-grace");
    wait(cx, "the room and the peer in view", |cx| {
        (in_view(cx, &shell) == (Some("general".into()), Some("grace".into()))).then_some(())
    });
    // The notifier streams every room but the one in view (#help only).
    assert_eq!(notify(cx, &shell, CommunityNotify::open_streams), 1);
    let toasts = titles(&desk).len();

    // ── shown: #general and grace don't count
    fake.post("general", "grace", "seen live");
    wait(cx, "the post in #general", |cx| {
        in_room(cx, &shell, "seen live").then_some(())
    });
    fake.post_dm("grace", "ada-lovelace", "seen in the thread");
    wait(cx, "the DM in the thread", |cx| {
        in_thread(cx, &shell, "seen in the thread").then_some(())
    });
    // linus, on the same DM stream after grace: once his DM counts,
    // grace's has been handled.
    fake.post_dm("linus", "ada-lovelace", "fence one");
    wait(cx, "linus's DM counted", |cx| {
        (peer_unread(cx, &shell, "linus") == 1).then_some(())
    });
    assert_eq!(peer_unread(cx, &shell, "grace"), 0);
    assert_eq!(room_unread(cx, &shell, "general"), 0);
    assert_eq!(titles(&desk)[toasts..], ["DM from @linus".to_owned()]);
    let toasts = titles(&desk).len();

    // ── hidden: no frame from here on (macOS stops a hidden window's
    // display link; gpui's tests would draw on every notify otherwise)
    let wm = notify(cx, &shell, |m| m.watermarks().get("general").copied());
    let general_streams = fake.requests("GET", "/rooms/general/stream").len();
    cx.skip_drawing();
    cx.simulate_visibility_change(WindowVisibility::Hidden);
    pump(cx, "the notifier told and #general streamed", |cx| {
        (in_view(cx, &shell) == (None, None)
            && notify(cx, &shell, CommunityNotify::open_streams) == 2
            && fake.requests("GET", "/rooms/general/stream").len() > general_streams)
            .then_some(())
    });
    // (The stream is listed when its request arrives; it's registered a
    // few instructions later.)
    std::thread::sleep(Duration::from_millis(100));
    let posted = fake.post("general", "grace", "while you were away");
    pump(cx, "the #general toast", |_| {
        titles(&desk)
            .iter()
            .skip(toasts)
            .any(|t| t == "#general \u{2014} grace")
            .then_some(())
    });
    // The live post counts once; the replay that opened the stream also
    // counts "seen live" when it is newer than the watermark #general got
    // when it came into view (the TS's quirk, mirrored: a message read in
    // the room in view isn't seen by the hook, which doesn't stream that
    // room, :595, so its replay is "new", :490-493; a replay never
    // toasts, :546).
    let seen_live = fake
        .room_frames("general")
        .iter()
        .find(|m| m["body"] == "seen live")
        .and_then(|m| m["createdAt"].as_f64())
        .unwrap();
    let replayed = u32::from(wm.is_none_or(|wm| seen_live > wm));
    assert_eq!(room_unread(cx, &shell, "general"), replayed + 1);
    assert!(posted["createdAt"].as_f64().unwrap() > seen_live);
    fake.post_dm("grace", "ada-lovelace", "ping while away");
    pump(cx, "grace's DM counted", |cx| {
        (peer_unread(cx, &shell, "grace") == 1).then_some(())
    });
    let t = desk.toasts();
    let new: Vec<&Toast> = t.iter().skip(toasts).collect();
    assert_eq!(new.len(), 2, "{new:?}");
    assert_eq!(new[0].title, "#general \u{2014} grace");
    assert_eq!(new[0].body, "while you were away");
    assert!(new[0].tag.starts_with("community:live-"), "{}", new[0].tag);
    assert_eq!(new[1].title, "DM from @grace");
    assert_eq!(new[1].body, "ping while away");
    assert!(new[1].tag.starts_with("community-dm:"), "{}", new[1].tag);
    let toasts = t.len();

    // ── shown again (still without a frame): told at once, the counts
    // clear, the room isn't streamed by the notifier again
    cx.simulate_visibility_change(WindowVisibility::Visible);
    pump(cx, "the room and the peer in view again", |cx| {
        (in_view(cx, &shell) == (Some("general".into()), Some("grace".into()))
            && notify(cx, &shell, CommunityNotify::open_streams) == 1)
            .then_some(())
    });
    assert_eq!(room_unread(cx, &shell, "general"), 0);
    assert_eq!(peer_unread(cx, &shell, "grace"), 0);
    fake.post("general", "grace", "back again");
    pump(cx, "the post in #general", |cx| {
        in_room(cx, &shell, "back again").then_some(())
    });
    fake.post_dm("grace", "ada-lovelace", "welcome back");
    fake.post_dm("linus", "ada-lovelace", "fence two");
    pump(cx, "linus's second DM counted", |cx| {
        (peer_unread(cx, &shell, "linus") == 2).then_some(())
    });
    assert!(in_thread(cx, &shell, "welcome back"));
    assert_eq!(peer_unread(cx, &shell, "grace"), 0);
    assert_eq!(room_unread(cx, &shell, "general"), 0);
    assert_eq!(titles(&desk)[toasts..], ["DM from @linus".to_owned()]);

    w.shutdown();
}
