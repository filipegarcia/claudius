//! The Community page (U16a) in the shell, over the engine in this process
//! (a temporary HOME and config dir, the fake CLI, the updater off) and a
//! fake chat server started here on 127.0.0.1 (rooms, history, the event
//! stream, posting; never the real one): the consent prompt, "Connect"
//! writing `communityConsent` into the user settings, the rooms and the
//! replay over the stream, the nickname written as `communityNick` and the
//! stream reopened under it, a post coming back through the stream, a
//! stream drop and its reconnect, and "Disconnect" writing the opt-out.
//! The direct messages (U16b) over the fake server's `/dms` endpoints: the
//! conversation list, a thread's first page, a send echoed through the
//! per-nick DM stream, an incoming DM, the New DM modal's server error and
//! a sent first message opening its thread, the open peer in the store.
//! Every chat-server URL carries the `?client=` id. macOS (the CoreText
//! text system). One test: one world per process.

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
use claudius_community::page::CommunityPage;
use claudius_community::{CommunityData, TransportCommunityData};
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use fake_chat::FakeChat;
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
use world::world;

const LIMIT: Duration = Duration::from_secs(30);

// ---- the window ------------------------------------------------------------------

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

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

/// Settles until `f` answers over the shell's Community page (the engine
/// and the fake server work on their own threads).
fn wait<T>(
    cx: &mut VisualTestContext,
    shell: &Entity<Shell>,
    what: &str,
    mut f: impl FnMut(&mut VisualTestContext, Option<&CommunityPage>) -> Option<T>,
) -> T {
    let t0 = Instant::now();
    loop {
        settle(cx);
        let screen = cx.read(|cx| shell.read(cx).community_screen());
        let page = screen.and_then(|s| cx.read(|cx| s.read(cx).page().cloned()));
        if let Some(v) = f(cx, page.as_ref()) {
            return v;
        }
        assert!(t0.elapsed() < LIMIT, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `~/.claude/settings.json` (the user scope, under the pinned HOME).
fn user_settings(root: &std::path::Path) -> Value {
    std::fs::read_to_string(root.join("home").join(".claude").join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

#[test]
fn the_community_page_runs_over_the_engine_and_a_local_chat_server() {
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
    // As main.rs does, with the local chat server for the canonical one
    // (and a trailing slash, which `getCommunityServerUrl` drops).
    let community = TransportCommunityData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        rt.clone(),
        &format!("{}/", fake.url),
    );
    let client = community.client().to_owned();
    assert!(client.starts_with("claudius/electron-"), "{client}");
    let enc_client = claudius_community::page::encode(&client);
    assert_eq!(community.server_url(), fake.url);
    let community: Arc<dyn CommunityData> = Arc::new(community);
    shell.update(cx, |s, cx| s.set_community_data(community, cx));
    shell.update(cx, |s, cx| s.navigate(Route::Community, cx));

    // ── first visit: the prompt, and nothing sent to the chat server
    wait(cx, &shell, "the consent prompt", |cx, p| {
        (p?.hydrated && cx.debug_bounds("community-consent-prompt").is_some()).then_some(())
    });
    assert!(fake.log().is_empty());

    // ── Connect: the opt-in in the user settings, the rooms, the replay
    click(cx, "community-consent-accept");
    wait(cx, &shell, "the replay", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.connected
            && c.messages.len() == 2
            && c.rooms.len() == 2
            && !c.has_more
            && !c.loading_older
            && cx.debug_bounds("community-message-seed-0").is_some())
        .then_some(())
    });
    // (the PUT is fire-and-forget)
    wait(cx, &shell, "the opt-in on disk", |_, _| {
        (user_settings(w.root.path())["communityConsent"] == "yes").then_some(())
    });
    assert_eq!(
        fake.requests("GET", "/rooms?"),
        [(format!("/rooms?client={enc_client}"), String::new())]
    );
    assert_eq!(
        fake.requests("GET", "/rooms/general/stream")[0].0,
        format!("/rooms/general/stream?client={enc_client}")
    );
    // The auto backfill (on connect, before the replay) asked once and
    // found the start.
    let older = fake.requests("GET", "/rooms/general/messages");
    assert_eq!(older.len(), 1, "{older:?}");
    assert!(older[0].0.contains("limit=50"), "{}", older[0].0);
    assert!(older[0].0.ends_with(&format!("&client={enc_client}")));
    // Not an admin (no token): no members list.
    assert!(cx.debug_bounds("community-members-list").is_none());

    // ── the nickname: settings and store, the stream reopened under it
    assert!(cx.debug_bounds("community-nick-modal").is_some());
    let screen = cx.read(|cx| shell.read(cx).community_screen()).unwrap();
    cx.update(|window, cx| screen.update(cx, |s, cx| s.type_nick("ada lovelace", window, cx)));
    settle(cx);
    click(cx, "community-nick-join");
    wait(cx, &shell, "the nick's stream", |_, p| {
        let c = p?.chat.as_ref()?;
        (p?.nick() == Some("ada-lovelace") && c.connected).then_some(())
    });
    // (the PUT is fire-and-forget)
    wait(cx, &shell, "the nick on disk", |_, _| {
        (user_settings(w.root.path())["communityNick"] == "ada-lovelace").then_some(())
    });
    assert!(
        fake.requests("GET", "/rooms/general/stream")
            .iter()
            .any(|(p, _)| p
                == &format!("/rooms/general/stream?nick=ada-lovelace&client={enc_client}"))
    );

    // ── a post: sent with the nick, back through the stream, the box empty
    cx.update(|window, cx| {
        screen.update(cx, |s, cx| {
            s.type_message("  hello from native ", window, cx)
        })
    });
    settle(cx);
    click(cx, "community-send");
    wait(cx, &shell, "the posted message", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.messages.iter().any(|m| m.body == "hello from native")
            && c.composer.value.is_empty()
            && !c.composer.busy
            && cx.debug_bounds("community-message-live-1").is_some())
        .then_some(())
    });
    let posts = fake.requests("POST", "/rooms/general/messages");
    assert_eq!(
        posts,
        [(
            format!("/rooms/general/messages?client={enc_client}"),
            r#"{"nick":"ada-lovelace","body":"hello from native"}"#.to_owned()
        )]
    );

    // ── the server drops the stream: disconnected, then the 200 ms
    // reconnect (the stream's `retry:`) replays and connects again
    // (a message lands meanwhile: only the new replay carries it)
    let streams_before = fake.requests("GET", "/rooms/general/stream").len();
    fake.drop_streams();
    fake.store("general", "grace", "missed while away");
    let ids = wait(cx, &shell, "the reconnect", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.connected
            && fake.requests("GET", "/rooms/general/stream").len() > streams_before
            && c.messages.iter().any(|m| m.body == "missed while away")
            && cx.debug_bounds("community-message-live-2").is_some())
        .then(|| c.messages.iter().map(|m| m.id.clone()).collect::<Vec<_>>())
    });
    assert_eq!(
        ids,
        ["seed-0", "seed-1", "live-1", "live-2"],
        "merged, nothing doubled"
    );
    let reopened = fake.requests("GET", "/rooms/general/stream");
    assert_eq!(
        reopened.last().unwrap().0,
        format!("/rooms/general/stream?nick=ada-lovelace&client={enc_client}")
    );

    // ── another room
    click(cx, "community-room-help");
    wait(cx, &shell, "#help", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.current_room == "help"
            && c.connected
            && cx.debug_bounds("community-no-messages").is_some())
        .then_some(())
    });

    // ── direct messages (U16b): the list, the per-nick stream
    wait(cx, &shell, "the DM list", |cx, p| {
        let d = p?.dms()?;
        (d.connected
            && d.conversations.len() == 1
            && cx.debug_bounds("community-dm-conv-grace").is_some())
        .then_some(())
    });
    assert!(
        fake.requests("GET", "/dms/conversations")
            .iter()
            .all(|(p, _)| p == &format!("/dms/conversations?for=ada-lovelace&client={enc_client}"))
    );
    assert_eq!(
        fake.requests("GET", "/dms/stream")[0].0,
        format!("/dms/stream?for=ada-lovelace&client={enc_client}")
    );
    // A row opens its thread: the first page.
    click(cx, "community-dm-conv-grace");
    wait(cx, &shell, "grace's thread", |cx, p| {
        let d = p?.dms()?;
        (d.current_peer.as_deref() == Some("grace")
            && !d.has_more
            && cx.debug_bounds("community-dm-dm-seed").is_some())
        .then_some(())
    });
    let page = fake.requests("GET", "/dms/conversation?");
    assert_eq!(page.len(), 1, "{page:?}");
    assert!(
        page[0]
            .0
            .starts_with("/dms/conversation?for=ada-lovelace&with=grace&before="),
        "{}",
        page[0].0
    );
    assert!(
        page[0]
            .0
            .ends_with(&format!("&limit=50&client={enc_client}"))
    );
    assert!(cx.debug_bounds("community-room-name").is_none());
    // A reply: posted, back through the DM stream, the box empty.
    cx.update(|window, cx| screen.update(cx, |s, cx| s.type_dm(" thanks grace! ", window, cx)));
    settle(cx);
    click(cx, "community-dm-send");
    wait(cx, &shell, "the DM echo", |cx, p| {
        let d = p?.dms()?;
        let t = d.thread.as_ref()?;
        (d.messages.iter().any(|m| m.body == "thanks grace!")
            && t.draft.is_empty()
            && !t.sending
            && cx.debug_bounds("community-dm-dm-live-3").is_some())
        .then_some(())
    });
    assert_eq!(
        fake.requests("POST", "/dms"),
        [(
            format!("/dms?client={enc_client}"),
            r#"{"from":"ada-lovelace","to":"grace","body":"thanks grace!"}"#.to_owned()
        )]
    );
    // grace answers: it lands in the thread, the list follows.
    fake.post_dm("grace", "ada-lovelace", "anytime");
    wait(cx, &shell, "the incoming DM", |cx, p| {
        let d = p?.dms()?;
        (d.messages.iter().any(|m| m.body == "anytime")
            && d.conversations
                .first()
                .is_some_and(|c| c.last_message.body == "anytime")
            && cx.debug_bounds("community-dm-dm-live-4").is_some())
        .then_some(())
    });
    // The New DM modal: the server's refusal, then a first message.
    click(cx, "community-dm-new");
    assert!(cx.debug_bounds("community-new-dm-modal").is_some());
    cx.update(|window, cx| {
        screen.update(cx, |s, cx| {
            s.type_new_dm("banned-bob", "hello?", window, cx)
        })
    });
    settle(cx);
    click(cx, "community-new-dm-send");
    wait(cx, &shell, "the refusal", |cx, p| {
        let m = p?.dms()?.new_dm.clone()?;
        (m.err.as_deref() == Some("nick banned")
            && !m.busy
            && cx.debug_bounds("community-new-dm-error").is_some())
        .then_some(())
    });
    cx.update(|window, cx| {
        screen.update(cx, |s, cx| s.type_new_dm("linus", "hey linus", window, cx))
    });
    settle(cx);
    click(cx, "community-new-dm-send");
    wait(cx, &shell, "linus's thread", |cx, p| {
        let d = p?.dms()?;
        (d.new_dm.is_none()
            && d.current_peer.as_deref() == Some("linus")
            // (the echo races the POST's answer: when the answer wins, the
            // peer change reopens the stream and the echo, and its list
            // refresh, are lost, as in the TS; the first page has it)
            && d.messages.iter().any(|m| m.body == "hey linus")
            && cx.debug_bounds("community-new-dm-modal").is_none())
        .then_some(())
    });
    // Every DM stream was for the nick, with the client id.
    assert!(
        fake.requests("GET", "/dms/stream")
            .iter()
            .all(|(p, _)| p == &format!("/dms/stream?for=ada-lovelace&client={enc_client}"))
    );

    // ── Disconnect: the opt-out in the settings, the opted-out screen
    click(cx, "community-opt-out");
    wait(cx, &shell, "the opted-out screen", |cx, p| {
        (p?.chat.is_none() && cx.debug_bounds("community-opted-out").is_some()).then_some(())
    });
    // (the PUT is fire-and-forget)
    wait(cx, &shell, "the opt-out on disk", |_, _| {
        (user_settings(w.root.path())["communityConsent"] == "no").then_some(())
    });
    let requests = fake.log().len();
    std::thread::sleep(Duration::from_millis(400));
    settle(cx);
    assert_eq!(
        fake.log().len(),
        requests,
        "nothing more goes to the chat server"
    );
    // The store holds the choices under the TS's keys, and (once the
    // 500 ms debounce runs out) the rooms' messages.
    cx.executor().advance_clock(Duration::from_millis(600));
    settle(cx);
    claudius_app::store::flush(std::time::Duration::from_secs(5));
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(&store_path).unwrap()).unwrap();
    assert_eq!(stored["claudius.community.consent"], "no");
    assert_eq!(stored["claudius.community.nick"], "ada-lovelace");
    assert_eq!(stored["claudius.community.currentRoom"], "help");
    assert_eq!(stored["claudius.community.currentPeer"], "linus");
    let cache: Value =
        serde_json::from_str(stored["claudius.community.messages"].as_str().unwrap()).unwrap();
    let cached: Vec<&str> = cache["general"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(cached, ["seed-0", "seed-1", "live-1", "live-2"]);
    assert_eq!(cache["general"]["hasMore"], false);
    assert_eq!(cache["help"]["messages"], json!([]));

    w.shutdown();
}
