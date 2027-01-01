//! The Community page's AdminPanel (U16d) in the shell, over the engine in
//! this process (a temporary HOME and config dir, the fake CLI, the updater
//! off) and a fake chat server started here on 127.0.0.1 (never the real
//! one), configured as an admin install (`CLAUDIUS_CHAT_ADMIN_TOKEN` and
//! `NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL` pointing at the fake): the admin
//! check unlocking the shield, the panel's three lists through the engine's
//! `/api/community/admin/[...path]` proxy (every upstream call carrying the
//! token and the `?client=` id), then each action end to end: an
//! announcement coming back through the stream, a ban with its purge count
//! and a lift, a banned word added, refused as a duplicate and removed, a
//! channel opened and showing in the rail, compact (the proxy drops the
//! `?keep=` query, as Next's does) and clear behind their confirms, the
//! kill switch off and on again through the stream's `community_state`, and
//! the X. macOS (the CoreText text system). One test: one world per
//! process.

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
use claudius_community::admin::Field;
use claudius_community::page::CommunityPage;
use claudius_community::{CommunityData, CommunityScreen, TransportCommunityData};
use claudius_gpui_theme::ThemeName;
use claudius_transport::CookieJar;
use fake_chat::{ADMIN_TOKEN, FakeChat};
use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
use gpui_apple::AppleTextSystem;
use serde_json::{Value, json};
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

fn click(cx: &mut VisualTestContext, selector: &str) {
    let b = cx
        .debug_bounds(sel(selector))
        .unwrap_or_else(|| panic!("{selector} isn't on screen"));
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
}

fn drawn(cx: &mut VisualTestContext, selector: &str) -> bool {
    cx.debug_bounds(sel(selector)).is_some()
}

/// Settles until `f` answers over the shell's Community page.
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

fn type_admin(cx: &mut VisualTestContext, screen: &Entity<CommunityScreen>, f: Field, text: &str) {
    cx.update(|window, cx| screen.update(cx, |s, cx| s.type_admin(f, text, window, cx)));
    settle(cx);
}

/// The admin requests the fake saw since `from`: `(method, path?query,
/// body)` with the path after `/admin`.
fn admin_calls(fake: &FakeChat, from: usize) -> Vec<(String, String, String)> {
    fake.log()
        .into_iter()
        .filter(|(_, p, _)| p.starts_with("/admin/"))
        .skip(from)
        .map(|(m, p, b)| (m, p["/admin".len()..].to_owned(), b))
        .collect()
}

fn panel_of(p: Option<&CommunityPage>) -> Option<&claudius_community::admin::AdminPanel> {
    p?.chat.as_ref()?.panel.as_ref()
}

#[test]
fn the_admin_panel_runs_over_the_engine_proxy_and_a_local_chat_server() {
    // The fake first, on its own runtime, so the install's admin variables
    // are set before any engine thread exists.
    let fake_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let fake = fake_rt.block_on(FakeChat::start());
    {
        let mut c = fake.chat.lock().unwrap();
        c.bans.push(json!({"id": 1, "kind": "nick", "value": "spammer42", "reason": "link spam", "createdAt": 1_700_000_000_000u64}));
        c.next_ban = 1;
        c.words
            .push(json!({"word": "free crypto", "addedAt": 1_700_000_000_000u64}));
        c.messages.push(json!({
            "id": "troll-1", "roomSlug": "general", "nick": "troll", "body": "buy followers",
            "isAdmin": false, "createdAt": 1_700_000_002_000u64, "deletedAt": null,
        }));
    }
    // SAFETY: one test in this process, before the engine and the app start
    // any thread that reads the environment.
    unsafe {
        std::env::set_var("NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL", &fake.url);
        std::env::set_var("CLAUDIUS_CHAT_ADMIN_TOKEN", ADMIN_TOKEN);
        std::env::set_var("NEXT_PUBLIC_CLAUDIUS_RELEASE", "test");
    }
    let w = world(test_bins::fake_claude(), &["Community"]);
    let rt = w.backend.handle();
    let mut app = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    app.update(|cx| claudius_app::init(ThemeName::Light, cx));
    let data: Arc<dyn ShellData> = w.data.clone();
    // Opted in already, with a nick.
    let store_path = w.root.path().join("local-storage.json");
    std::fs::write(
        &store_path,
        json!({"claudius.community.consent": "yes", "claudius.community.nick": "ada-lovelace"})
            .to_string(),
    )
    .unwrap();
    let store = LocalStore::open(&store_path);
    let (shell, cx) = app.add_window_view(|window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Light), store, window, cx)
    });
    cx.simulate_resize(size(px(1440.), px(2400.)));
    let community = TransportCommunityData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        rt.clone(),
        &fake.url,
    );
    let community: Arc<dyn CommunityData> = Arc::new(community);
    shell.update(cx, |s, cx| s.set_community_data(community, cx));
    shell.update(cx, |s, cx| s.navigate(Route::Community, cx));

    // ── the admin check (the engine's `admin/check`) unlocks the shield
    wait(cx, &shell, "the admin's chat", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.connected && c.is_admin && drawn(cx, "community-admin-toggle")).then_some(())
    });
    assert!(!drawn(cx, "community-admin-panel"));
    let screen = cx.read(|cx| shell.read(cx).community_screen()).unwrap();

    // ── the panel: its three lists through the proxy
    let before = admin_calls(&fake, 0).len();
    click(cx, "community-admin-toggle");
    wait(cx, &shell, "the panel's lists", |cx, p| {
        let a = panel_of(p)?;
        (a.bans.as_ref()?.len() == 1
            && a.words.as_ref()?.len() == 1
            && a.members.as_ref()?.len() == 3
            && !a.members_busy
            && drawn(cx, "community-admin-ban-1")
            && drawn(cx, "community-admin-word-free crypto")
            && drawn(cx, "community-admin-member-troll"))
        .then_some(())
    });
    let first = admin_calls(&fake, before);
    for want in [
        "/bans?client=",
        "/banned-words?client=",
        "/rooms/general/members?client=",
    ] {
        assert!(
            first
                .iter()
                .any(|(m, p, b)| m == "GET" && p.starts_with(want) && b.is_empty()),
            "{want}: {first:?}"
        );
    }
    {
        let c = fake.chat.lock().unwrap();
        assert!(!c.admin_tokens.is_empty());
        assert!(
            c.admin_tokens.iter().all(|t| t == ADMIN_TOKEN),
            "every upstream call carries the install's token"
        );
    }

    // ── an announcement: posted as admin, back through the stream
    let mark = admin_calls(&fake, 0).len();
    type_admin(cx, &screen, Field::AnnounceBody, "  Maintenance at 5  ");
    click(cx, "community-admin-announce-send");
    wait(cx, &shell, "the announcement", |_, p| {
        let c = p?.chat.as_ref()?;
        (c.messages
            .iter()
            .any(|m| m.body == "Maintenance at 5" && m.is_admin)
            && panel_of(p)?.announce_body.is_empty())
        .then_some(())
    });
    let posted = admin_calls(&fake, mark);
    let post = posted
        .iter()
        .find(|(m, p, _)| m == "POST" && p.starts_with("/messages?client="))
        .unwrap_or_else(|| panic!("{posted:?}"));
    assert_eq!(
        post.2,
        r#"{"roomSlug":"general","body":"Maintenance at 5"}"#
    );

    // ── a ban with the purge: the count, the list refetched; a lift
    type_admin(cx, &screen, Field::BanValue, "troll");
    type_admin(cx, &screen, Field::BanReason, "spam");
    let mark = admin_calls(&fake, 0).len();
    click(cx, "community-admin-ban-add");
    wait(cx, &shell, "the ban", |cx, p| {
        let a = panel_of(p)?;
        (a.bans.as_ref()?.len() == 2
            && a.purged_note().as_deref() == Some("Ban added; purged 1 previous message.")
            && drawn(cx, "community-admin-ban-purged")
            && drawn(cx, "community-admin-ban-2"))
        .then_some(())
    });
    let banned = admin_calls(&fake, mark);
    assert!(
        banned.iter().any(|(m, p, b)| m == "POST"
            && p.starts_with("/bans?client=")
            && b == r#"{"kind":"nick","value":"troll","reason":"spam","purgeMessages":true}"#),
        "{banned:?}"
    );
    let mark = admin_calls(&fake, 0).len();
    click(cx, "community-admin-ban-lift-1");
    wait(cx, &shell, "the lift", |cx, p| {
        (panel_of(p)?.bans.as_ref()?.len() == 1 && !drawn(cx, "community-admin-ban-1"))
            .then_some(())
    });
    assert!(
        admin_calls(&fake, mark)
            .iter()
            .any(|(m, p, _)| m == "DELETE" && p.starts_with("/bans/1?client="))
    );

    // ── banned words: added, refused as a duplicate (the server's error),
    // removed (the word encoded in the path)
    type_admin(cx, &screen, Field::Word, "scam link");
    click(cx, "community-admin-word-add");
    wait(cx, &shell, "the word", |cx, p| {
        (panel_of(p)?.words.as_ref()?.len() == 2 && drawn(cx, "community-admin-word-scam link"))
            .then_some(())
    });
    type_admin(cx, &screen, Field::Word, "free crypto");
    click(cx, "community-admin-word-add");
    wait(cx, &shell, "the duplicate's error", |cx, p| {
        (panel_of(p)?.word_err.as_deref() == Some("word already listed")
            && drawn(cx, "community-admin-word-error"))
        .then_some(())
    });
    let mark = admin_calls(&fake, 0).len();
    click(cx, "community-admin-word-remove-free crypto");
    wait(cx, &shell, "the removal", |_, p| {
        (panel_of(p)?.words.as_ref()?.len() == 1).then_some(())
    });
    assert!(
        admin_calls(&fake, mark)
            .iter()
            .any(|(m, p, _)| m == "DELETE" && p.starts_with("/banned-words/free%20crypto?client="))
    );

    // ── a channel: opened, in the rail after the rooms' refetch
    type_admin(cx, &screen, Field::Slug, "Release Notes");
    type_admin(cx, &screen, Field::Name, "#release-notes");
    click(cx, "community-admin-channel-create");
    wait(cx, &shell, "the new room", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.rooms.iter().any(|r| r.slug == "release-notes")
            && drawn(cx, "community-room-release-notes")
            && panel_of(p)?.channel_slug.is_empty())
        .then_some(())
    });
    assert!(fake.log().iter().any(|(m, p, b)| m == "POST"
        && p.starts_with("/admin/rooms?client=")
        && b == r##"{"slug":"release-notes","name":"#release-notes","description":null}"##));

    // ── compact and clear behind their confirms
    type_admin(cx, &screen, Field::Keep, "25");
    let mark = admin_calls(&fake, 0).len();
    click(cx, "community-admin-compact");
    assert!(drawn(cx, "community-dialog"));
    click(cx, "community-confirm-ok");
    wait(cx, &shell, "the compact", |_, p| {
        (panel_of(p)?.room_op_busy.is_none()).then_some(())
    });
    let compacted = admin_calls(&fake, mark);
    let compact = compacted
        .iter()
        .find(|(m, p, _)| m == "POST" && p.starts_with("/rooms/general/compact"))
        .unwrap_or_else(|| panic!("{compacted:?}"));
    // The proxy forwards the path, never the caller's query (the TS's
    // `path.map(encodeURIComponent)`): `keep` is the server's default.
    assert!(
        compact.1.starts_with("/rooms/general/compact?client=") && !compact.1.contains("keep"),
        "{}",
        compact.1
    );
    click(cx, "community-admin-clear");
    click(cx, "community-confirm-ok");
    wait(cx, &shell, "the clear", |_, p| {
        let c = p?.chat.as_ref()?;
        (c.messages.is_empty() && panel_of(p)?.room_op_busy.is_none()).then_some(())
    });

    // ── the kill switch: off (the stream's `community_state`), on again
    type_admin(cx, &screen, Field::KillReason, "upgrading");
    click(cx, "community-admin-disable");
    click(cx, "community-confirm-ok");
    wait(cx, &shell, "the community off", |cx, p| {
        let c = p?.chat.as_ref()?;
        (!c.community_state.enabled
            && c.community_state.reason.as_deref() == Some("upgrading")
            && drawn(cx, "community-admin-disabled-note")
            && drawn(cx, "community-offline-banner"))
        .then_some(())
    });
    assert!(fake.log().iter().any(|(m, p, b)| m == "POST"
        && p.starts_with("/admin/community/disable?client=")
        && b == r#"{"reason":"upgrading"}"#));
    click(cx, "community-admin-enable");
    wait(cx, &shell, "the community on", |cx, p| {
        let c = p?.chat.as_ref()?;
        (c.community_state.enabled && drawn(cx, "community-admin-disable")).then_some(())
    });
    assert!(fake.log().iter().any(|(m, p, b)| m == "POST"
        && p.starts_with("/admin/community/enable?client=")
        && b.is_empty()));

    // ── the X
    click(cx, "community-admin-close");
    assert!(!drawn(cx, "community-admin-panel"));
    claudius_app::store::flush(std::time::Duration::from_secs(5));
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(&store_path).unwrap()).unwrap();
    assert_eq!(stored["claudius.community.consent"], "yes");

    w.shutdown();
    drop(fake_rt);
}
