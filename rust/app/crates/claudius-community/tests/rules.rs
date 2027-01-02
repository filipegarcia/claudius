//! The Community page's rules against the TS: the ported vitest suites
//! (`tests/unit/merge-replay-messages.test.ts`, `linkify-urls.test.ts`,
//! `community-client.test.ts`'s URL helper), the wire readers, the request
//! URLs, and the page model: the consent hook, the nick, the rooms, the
//! stream's state machine, the cache, load older, the composer, the
//! picker and the moderation calls.

use bytes::Bytes;
use chrono::FixedOffset;
use claudius_community::data::{self, request};
use claudius_community::dms::LS_CURRENT_PEER;
use claudius_community::page::{
    AdminReply, CommunityPage, Dialog, LS_CONSENT, LS_CURRENT_ROOM, LS_LEGACY_ADMIN_TOKEN, LS_NICK,
    Local, Reply, Req, RoomCache, StreamMsg, read_cache, write_cache,
};
use claudius_community::types::{
    self, ChatEvent, CommunityState, Consent, Message, NICK_ERROR, Prefs, Room, Segment,
    format_time, is_valid_nick, linkify_urls, merge_replay_messages, parse_frame,
    rewrite_nick_input, sort_members,
};
use claudius_transport::Response;
use http::HeaderMap;
use serde_json::{Value, json};

const SERVER: &str = "https://chat.example.test";
const NOW: f64 = 1_796_572_800_000.;

fn now() -> f64 {
    NOW
}

fn msg(id: &str, created_at: f64) -> Message {
    Message {
        id: id.into(),
        room_slug: "general".into(),
        nick: "alice".into(),
        body: format!("msg-{id}"),
        is_admin: false,
        created_at,
        deleted_at: None,
    }
}

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: HeaderMap::new(),
        body: Bytes::from(body.to_owned()),
    }
}

// ---- mergeReplayMessages (merge-replay-messages.test.ts) ----------------------

#[test]
fn merge_returns_incoming_when_prev_is_empty() {
    let incoming = vec![msg("a", 1.), msg("b", 2.)];
    assert_eq!(merge_replay_messages(&[], &incoming), incoming);
}

#[test]
fn merge_returns_prev_when_incoming_is_empty() {
    let prev = vec![msg("a", 1.), msg("b", 2.)];
    assert_eq!(merge_replay_messages(&prev, &[]), prev);
}

#[test]
fn merge_of_two_empties_is_empty() {
    assert!(merge_replay_messages(&[], &[]).is_empty());
}

#[test]
fn merge_server_wins_on_overlapping_ids() {
    let mut stale = msg("a", 1.);
    stale.body = "live body".into();
    let mut fresh = msg("a", 1.);
    fresh.body = String::new();
    fresh.deleted_at = Some(50.);
    let merged = merge_replay_messages(&[stale], std::slice::from_ref(&fresh));
    assert_eq!(merged, vec![fresh]);
    assert_eq!(merged[0].deleted_at, Some(50.));
}

#[test]
fn merge_keeps_prev_only_rows() {
    let prev = vec![msg("a", 1.), msg("b", 2.), msg("z", 100.)];
    let incoming = vec![msg("a", 1.), msg("b", 2.)];
    assert_eq!(merge_replay_messages(&prev, &incoming), prev);
}

#[test]
fn merge_sorts_by_created_at() {
    let merged = merge_replay_messages(&[msg("c", 30.)], &[msg("a", 10.), msg("b", 20.)]);
    let ids: Vec<_> = merged.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["a", "b", "c"]);
}

#[test]
fn merge_breaks_ties_by_id() {
    let merged = merge_replay_messages(&[msg("z", 5.)], &[msg("a", 5.), msg("m", 5.)]);
    let ids: Vec<_> = merged.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["a", "m", "z"]);
}

#[test]
fn merge_does_not_touch_its_inputs() {
    let prev = vec![msg("a", 1.)];
    let incoming = vec![msg("b", 2.)];
    let (p, i) = (prev.clone(), incoming.clone());
    let _ = merge_replay_messages(&prev, &incoming);
    assert_eq!((prev, incoming), (p, i));
}

// ---- linkifyUrls (linkify-urls.test.ts) -----------------------------------------

fn t(s: &str) -> Segment {
    Segment::Text(s.into())
}
fn u(s: &str) -> Segment {
    Segment::Url(s.into())
}

/// cc-parity-2.1.353-cjk-url-boundary.test.ts: CJK text glued to the port
/// ends the URL there.
#[test]
fn linkify_splits_cjk_text_off_the_port() {
    assert_eq!(
        linkify_urls("\u{898b}\u{3066} http://localhost:3000\u{3067}\u{52d5}\u{304f}"),
        [
            t("\u{898b}\u{3066} "),
            u("http://localhost:3000"),
            t("\u{3067}\u{52d5}\u{304f}")
        ]
    );
    // The scan finds a later URL after a split one.
    let urls: Vec<Segment> = linkify_urls("http://localhost:3000\u{3068} http://localhost:4000")
        .into_iter()
        .filter(|s| matches!(s, Segment::Url(_)))
        .collect();
    assert_eq!(
        urls,
        [u("http://localhost:3000"), u("http://localhost:4000")]
    );
    // A full-width comma glued to the port, and CJK in a path (kept).
    assert_eq!(
        linkify_urls("http://localhost:5173\u{ff0c}ok"),
        [u("http://localhost:5173"), t("\u{ff0c}ok")]
    );
    assert_eq!(
        linkify_urls("http://localhost:3000/\u{4e2d}\u{6587}"),
        [u("http://localhost:3000/\u{4e2d}\u{6587}")]
    );
}

#[test]
fn linkify_plain_text_is_one_segment() {
    assert_eq!(linkify_urls("hello world"), [t("hello world")]);
}

#[test]
fn linkify_empty_is_empty() {
    assert!(linkify_urls("").is_empty());
}

#[test]
fn linkify_url_in_prose() {
    assert_eq!(
        linkify_urls("see https://example.com for more"),
        [t("see "), u("https://example.com"), t(" for more")]
    );
}

#[test]
fn linkify_http() {
    assert_eq!(
        linkify_urls("http://example.com"),
        [u("http://example.com")]
    );
}

#[test]
fn linkify_strips_trailing_period() {
    assert_eq!(
        linkify_urls("check https://example.com."),
        [t("check "), u("https://example.com"), t(".")]
    );
}

#[test]
fn linkify_strips_trailing_comma() {
    assert_eq!(
        linkify_urls("https://a.com, https://b.com"),
        [u("https://a.com"), t(", "), u("https://b.com")]
    );
}

#[test]
fn linkify_keeps_balanced_parens() {
    assert_eq!(
        linkify_urls("see https://en.wikipedia.org/wiki/Foo_(bar) and elsewhere"),
        [
            t("see "),
            u("https://en.wikipedia.org/wiki/Foo_(bar)"),
            t(" and elsewhere")
        ]
    );
}

#[test]
fn linkify_strips_dangling_paren() {
    assert_eq!(
        linkify_urls("(see https://example.com)"),
        [t("(see "), u("https://example.com"), t(")")]
    );
}

#[test]
fn linkify_ignores_other_schemes() {
    assert_eq!(
        linkify_urls("javascript:alert(1) and mailto:x@y.z"),
        [t("javascript:alert(1) and mailto:x@y.z")]
    );
}

#[test]
fn linkify_keeps_query_and_fragment() {
    let url = "https://example.com/a/b?x=1&y=2#section";
    assert_eq!(
        linkify_urls(&format!("go to {url} now")),
        [t("go to "), u(url), t(" now")]
    );
}

#[test]
fn linkify_across_newlines() {
    assert_eq!(
        linkify_urls("a https://a.com\nb https://b.com"),
        [t("a "), u("https://a.com"), t("\nb "), u("https://b.com")]
    );
}

#[test]
fn linkify_needs_a_word_boundary() {
    assert_eq!(linkify_urls("foohttps://x.com"), [t("foohttps://x.com")]);
}

#[test]
fn linkify_edges() {
    // `[^\s<>]+` stops at `<` / `>`; several trailing marks go; a bare
    // scheme isn't a URL; a non-word character before it is a boundary.
    assert_eq!(
        linkify_urls("<https://a.com>"),
        [t("<"), u("https://a.com"), t(">")]
    );
    assert_eq!(
        linkify_urls("https://a.com/x?!"),
        [u("https://a.com/x"), t("?!")]
    );
    assert_eq!(linkify_urls("https:// x"), [t("https:// x")]);
    assert_eq!(
        linkify_urls("é(https://a.b)"),
        [t("é("), u("https://a.b"), t(")")]
    );
    assert_eq!(
        linkify_urls("x https://a.b\u{a0}y"),
        [t("x "), u("https://a.b"), t("\u{a0}y")]
    );
    // The match runs to the whitespace: `http://.` is all punctuation
    // after the scheme, so only the scheme is left (kept as the URL).
    assert_eq!(
        linkify_urls("go http://. now"),
        [t("go "), u("http://"), t(". now")]
    );
}

// ---- withCommunityClientParam and the URLs (community-client.test.ts) ----------

#[test]
fn the_native_client_is_the_desktop_app() {
    let id = data::native_client();
    let version = claudius_core::community::claudius_version();
    assert_eq!(
        id,
        format!(
            "claudius/electron-{}:{version}",
            claudius_core::community::platform_label(claudius_core::tcc_protected::platform())
        )
    );
}

#[test]
fn request_urls() {
    let client = "claudius/electron-mac:0.3.1.0";
    let enc = "claudius%2Felectron-mac%3A0.3.1.0";
    assert_eq!(
        request::rooms_url(SERVER, client),
        format!("{SERVER}/rooms?client={enc}")
    );
    assert_eq!(
        request::stream_url(SERVER, "general", Some("ada"), client),
        format!("{SERVER}/rooms/general/stream?nick=ada&client={enc}")
    );
    assert_eq!(
        request::stream_url(SERVER, "a b/c", None, client),
        format!("{SERVER}/rooms/a%20b%2Fc/stream?client={enc}")
    );
    assert_eq!(
        request::stream_url(SERVER, "general", Some(""), client),
        format!("{SERVER}/rooms/general/stream?client={enc}")
    );
    assert_eq!(
        request::older_url(SERVER, "general", 1_700_000_000_123., client),
        format!("{SERVER}/rooms/general/messages?before=1700000000123&limit=50&client={enc}")
    );
    assert_eq!(
        request::send_url(SERVER, "help", client),
        format!("{SERVER}/rooms/help/messages?client={enc}")
    );
    assert_eq!(
        request::send_body("ada", "hi \"there\""),
        r#"{"nick":"ada","body":"hi \"there\""}"#
    );
    assert_eq!(
        request::presence("a b").url,
        "/api/community/admin/rooms/a%20b/presence"
    );
    let a = request::admin("POST", "/bans", Some(&json!({"kind": "nick"})));
    assert_eq!(a.url, "/api/community/admin/bans");
    assert_eq!(
        a.headers,
        vec![("Content-Type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(a.body.as_deref(), Some(&br#"{"kind":"nick"}"#[..]));
    let d = request::admin("POST", "/messages/x/delete", None);
    assert!(d.headers.is_empty() && d.body.is_none());
    let p = request::put_prefs(&json!({"consent": null}));
    assert_eq!(p.method, "PUT");
    assert_eq!(p.url, "/api/community/prefs");
    assert_eq!(p.body.as_deref(), Some(&br#"{"consent":null}"#[..]));
}

#[test]
fn the_server_url_drops_trailing_slashes() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let app: std::sync::Arc<dyn claudius_transport::Transport> = std::sync::Arc::new(
        claudius_transport::RemoteTransport::new("http://127.0.0.1:9").unwrap(),
    );
    let d =
        data::TransportCommunityData::new(app.clone(), rt.handle().clone(), "https://x.test///");
    assert_eq!(
        claudius_community::CommunityData::server_url(&d),
        "https://x.test"
    );
    let d = data::TransportCommunityData::new(app, rt.handle().clone(), "");
    assert_eq!(claudius_community::CommunityData::server_url(&d), "");
}

// ---- the readers ---------------------------------------------------------------

#[test]
fn readers() {
    assert_eq!(data::read_rooms(&res(502, "x")), Err("HTTP 502".into()));
    assert_eq!(
        data::read_rooms(&res(
            200,
            r##"{"rooms":[{"slug":"g","name":"#g","description":null,"pinnedMessageId":null},3]}"##
        )),
        Ok(vec![Room {
            slug: "g".into(),
            name: Some("#g".into()),
            description: None
        }])
    );
    assert!(
        data::read_rooms(&res(200, "nope"))
            .unwrap_err()
            .contains("JSON")
    );
    assert_eq!(data::read_send(&res(201, "")), Ok(()));
    assert_eq!(
        data::read_send(&res(429, r#"{"error":"rate limited"}"#)),
        Err("rate limited".into())
    );
    assert_eq!(data::read_send(&res(500, "<html>")), Err("HTTP 500".into()));
    assert_eq!(
        data::read_send(&res(400, r#"{"error":null}"#)),
        Err("HTTP 400".into())
    );
    assert_eq!(
        data::read_send(&res(400, r#"{"error":7}"#)),
        Err("7".into())
    );
    assert_eq!(
        data::read_older(&res(200, r#"{"messages":[]}"#)),
        Ok(Vec::new())
    );
    assert_eq!(
        data::read_older(&res(200, r#"{}"#)),
        Err("Cannot read properties of undefined (reading 'length')".into())
    );
    assert_eq!(
        data::read_older(&res(404, r#"{"error":"no room"}"#)),
        Err("no room".into())
    );
    assert_eq!(
        data::read_presence(&res(200, r#"{"nicks":["a","b"]}"#)),
        Some(vec!["a".into(), "b".into()])
    );
    assert_eq!(data::read_presence(&res(200, r#"{"nicks":"a"}"#)), None);
    assert_eq!(data::read_presence(&res(403, r#"{"nicks":[]}"#)), None);
    assert!(data::read_admin_check(&res(200, r#"{"configured":true}"#)));
    assert!(!data::read_admin_check(&res(
        200,
        r#"{"configured":false}"#
    )));
    assert!(!data::read_admin_check(&res(500, r#"{"configured":true}"#)));
    assert!(!data::read_admin_check(&res(200, "x")));
    assert_eq!(
        data::read_prefs(&res(200, r#"{"consent":"yes","nick":"ada"}"#)),
        Some(Prefs {
            consent: Some(Consent::Yes),
            nick: Some("ada".into())
        })
    );
    assert_eq!(
        data::read_prefs(&res(200, r#"{"consent":"maybe","nick":""}"#)),
        Some(Prefs::default())
    );
    assert_eq!(data::read_prefs(&res(500, "{}")), None);
    assert_eq!(data::read_admin(&res(200, "{}")), AdminReply::Ok);
    assert_eq!(
        data::read_admin(&res(502, r#"{"error":"upstream"}"#)),
        AdminReply::Failed("upstream".into())
    );
}

// ---- nicks, frames, time, members -------------------------------------------------

#[test]
fn nick_rules() {
    for ok in [
        "ada",
        "a",
        "ada_lovelace-1",
        "  ada  ",
        "x".repeat(20).as_str(),
        "Admin1",
    ] {
        assert!(is_valid_nick(ok), "{ok}");
    }
    for bad in [
        "",
        " ",
        "ada lovelace",
        "ada!",
        &"x".repeat(21),
        "admin",
        "ROOT",
        "Mod",
        "é",
    ] {
        assert!(!is_valid_nick(bad), "{bad}");
    }
    assert_eq!(rewrite_nick_input("ada  love\tlace "), "ada-love-lace-");
    assert_eq!(rewrite_nick_input(&"y".repeat(25)), "y".repeat(20));
}

#[test]
fn frames() {
    assert_eq!(parse_frame("not json"), None);
    assert_eq!(parse_frame("5"), None);
    assert_eq!(parse_frame("null"), None);
    let f = parse_frame(r#"{"type":"message_unpinned","roomSlug":"help"}"#).unwrap();
    assert!(!f.applies_to("general") && f.applies_to("help"));
    let f = parse_frame(r#"{"type":"message_unpinned","roomSlug":null}"#).unwrap();
    assert!(!f.applies_to("general"));
    let f = parse_frame(r#"{"type":"community_state","enabled":false,"reason":""}"#).unwrap();
    assert!(f.applies_to("anything"));
    assert_eq!(
        f.event,
        ChatEvent::CommunityState(CommunityState {
            enabled: false,
            reason: None
        })
    );
    assert_eq!(
        parse_frame(r#"{"type":"mystery"}"#).unwrap().event,
        ChatEvent::Other
    );
    assert_eq!(parse_frame(r#"{"type":"message"}"#), None);
    let f = parse_frame(r#"{"type":"replay","roomSlug":"g","messages":[{"id":"a","createdAt":5,"deletedAt":null}],"pinnedMessageId":"a"}"#).unwrap();
    match f.event {
        ChatEvent::Replay { messages, pinned } => {
            assert_eq!(messages.len(), 1);
            assert_eq!(messages[0].created_at, 5.);
            assert!(!messages[0].is_deleted());
            assert_eq!(pinned.as_deref(), Some("a"));
        }
        e => panic!("{e:?}"),
    }
    // A message without `deletedAt` is live (`!= null`).
    let m = types::message_of(&json!({"id": "x"})).unwrap();
    assert!(!m.is_deleted());
    assert!(m.created_at.is_nan());
}

#[test]
fn time_labels() {
    let utc = FixedOffset::east_opt(0).unwrap();
    assert_eq!(format_time(NOW, NOW - 59_999., &utc), "now");
    assert_eq!(format_time(NOW, NOW - 60_000., &utc), "1m");
    assert_eq!(format_time(NOW, NOW - 3_599_999., &utc), "59m");
    assert_eq!(format_time(NOW, NOW - 3_600_000., &utc), "1h");
    assert_eq!(format_time(NOW, NOW - 86_399_999., &utc), "23h");
    // 2026-12-05 16:00 UTC, and a morning one.
    assert_eq!(format_time(NOW, NOW - 86_400_000., &utc), "Dec 5, 04:00 PM");
    assert_eq!(
        format_time(
            NOW,
            NOW - 86_400_000. * 3. - 7. * 3_600_000. - 55. * 60_000.,
            &utc
        ),
        "Dec 3, 08:05 AM"
    );
    assert_eq!(format_time(NOW, f64::NAN, &utc), "Invalid Date");
    // A future timestamp is "now".
    assert_eq!(format_time(NOW, NOW + 5_000_000., &utc), "now");
}

#[test]
fn members_order() {
    let m = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        sort_members(&m(&["zed", "Bob", "ada", "me"]), Some("ME")),
        m(&["me", "ada", "Bob", "zed"])
    );
    // ICU root collation: `_` < `-` < digits < letters.
    assert_eq!(
        sort_members(&m(&["a1", "a-b", "a_b", "ab"]), None),
        m(&["a_b", "a-b", "a1", "ab"])
    );
    // Default `localeCompare` is non-numeric (`"u10"` < `"u2"`).
    assert_eq!(
        sort_members(&m(&["u2", "u10", "u1"]), None),
        m(&["u1", "u10", "u2"])
    );
    // Diacritics sort with their base letter (secondary weight): e < é < f, a < ä < b.
    assert_eq!(
        sort_members(&m(&["caff", "café", "cafe"]), None),
        m(&["cafe", "café", "caff"])
    );
    assert_eq!(
        sort_members(&m(&["b", "Ä", "a", "é", "e", "f"]), None),
        m(&["a", "Ä", "b", "e", "é", "f"])
    );
    // Mixed case with accents: lowercased before collation, so `"eclair"` < `"Éclair"` < `"eclat"`.
    assert_eq!(
        sort_members(&m(&["eclat", "Éclair", "eclair"]), None),
        m(&["eclair", "Éclair", "eclat"])
    );
    // Own nick floats first even with accented/mixed case.
    assert_eq!(
        sort_members(&m(&["ada", "éva", "bob"]), Some("ÉVA")),
        m(&["éva", "ada", "bob"])
    );
    // Case-only ties compare equal after lowercasing; stable sort preserves input order.
    assert_eq!(
        sort_members(&m(&["Bob", "bob", "ada"]), None),
        m(&["ada", "Bob", "bob"])
    );
    assert_eq!(
        sort_members(&m(&["bob", "Bob", "ada"]), None),
        m(&["ada", "bob", "Bob"])
    );
    // Canonical equivalence: NFC `"é"` and NFD `"e\u{0301}"` collate equal (stable order).
    assert_eq!(
        sort_members(&m(&["caf\u{00e9}", "cafe\u{0301}", "cafe"]), None),
        m(&["cafe", "caf\u{00e9}", "cafe\u{0301}"])
    );
}

// ---- the cache ------------------------------------------------------------------

#[test]
fn cache_round_trip_and_cap() {
    let mut cache = indexmap::IndexMap::new();
    let messages: Vec<Message> = (0..205).map(|i| msg(&format!("m{i}"), i as f64)).collect();
    cache.insert(
        "general".to_owned(),
        RoomCache {
            messages,
            pinned_id: Some("m3".into()),
            has_more: false,
        },
    );
    let json = write_cache(&cache);
    let back = read_cache(&json);
    let g = &back["general"];
    assert_eq!(g.messages.len(), 200);
    assert_eq!(g.messages[0].id, "m5");
    assert_eq!(g.pinned_id.as_deref(), Some("m3"));
    assert!(!g.has_more);
    // Light validation: bad entries dropped, odd fields defaulted.
    let back =
        read_cache(r#"{"a":{"messages":[],"pinnedId":3,"hasMore":"x"},"b":{"messages":{}},"c":5}"#);
    assert_eq!(back.len(), 1);
    assert_eq!(
        back["a"],
        RoomCache {
            messages: vec![],
            pinned_id: None,
            has_more: true
        }
    );
    assert!(read_cache("[]").is_empty());
    assert!(read_cache("nope").is_empty());
}

// ---- the page: consent ------------------------------------------------------------

fn mount(local: Local) -> (CommunityPage, Vec<Req>) {
    let (mut p, out) = CommunityPage::mount(SERVER, local);
    p.set_clock(now);
    (p, out)
}

fn yes(nick: Option<&str>) -> Local {
    Local {
        consent: Some(Consent::Yes),
        nick: nick.map(str::to_owned),
        ..Local::default()
    }
}

fn store(key: &'static str, value: Option<&str>) -> Req {
    Req::Store {
        key,
        value: value.map(str::to_owned),
    }
}

#[test]
fn a_first_visit_asks_and_sends_nothing_to_the_chat_server() {
    let (mut p, out) = mount(Local::default());
    assert_eq!(out, [store(LS_LEGACY_ADMIN_TOKEN, None), Req::ConsentPrefs]);
    assert!(!p.hydrated && p.chat.is_none());
    // The server has no choice either: hydrated, still asking.
    assert!(
        p.reply(Reply::ConsentPrefs(Some(Prefs::default())))
            .is_empty()
    );
    assert!(p.hydrated && p.consent().is_none());
}

#[test]
fn a_failed_consent_read_still_hydrates() {
    let (mut p, _) = mount(Local::default());
    assert!(p.reply(Reply::ConsentPrefs(None)).is_empty());
    assert!(p.hydrated && p.consent().is_none() && p.chat.is_none());
}

#[test]
fn a_fresh_device_adopts_the_servers_choice() {
    let (mut p, _) = mount(Local::default());
    let out = p.reply(Reply::ConsentPrefs(Some(Prefs {
        consent: Some(Consent::Yes),
        nick: None,
    })));
    assert_eq!(out[0], store(LS_CONSENT, Some("yes")));
    assert!(out.contains(&Req::AdminCheck) && out.contains(&Req::NickPrefs));
    assert!(p.chat.is_some() && p.hydrated);
    // No PUT back.
    assert!(!out.iter().any(|r| matches!(r, Req::PutPrefs(_))));
}

#[test]
fn a_local_choice_is_synced_up_never_down() {
    let (mut p, _) = mount(Local {
        consent: Some(Consent::No),
        ..Local::default()
    });
    assert_eq!(
        p.reply(Reply::ConsentPrefs(Some(Prefs::default()))),
        [Req::PutPrefs(json!({"consent": "no"}))]
    );
    // A server "yes" doesn't override a local "no".
    let (mut p, _) = mount(Local {
        consent: Some(Consent::No),
        ..Local::default()
    });
    assert!(
        p.reply(Reply::ConsentPrefs(Some(Prefs {
            consent: Some(Consent::Yes),
            nick: None
        })))
        .is_empty()
    );
    assert_eq!(p.consent(), Some(Consent::No));
}

#[test]
fn accept_decline_reset() {
    let (mut p, _) = mount(Local::default());
    let out = p.accept();
    assert_eq!(out[0], store(LS_CONSENT, Some("yes")));
    assert_eq!(out.last(), Some(&Req::PutPrefs(json!({"consent": "yes"}))));
    assert!(out.iter().any(|r| matches!(r, Req::OpenStream { .. })));
    assert!(p.chat.is_some());
    let out = p.decline();
    assert_eq!(
        out,
        [
            store(LS_CONSENT, Some("no")),
            Req::CloseStream,
            Req::PutPrefs(json!({"consent": "no"}))
        ]
    );
    assert!(p.chat.is_none());
    assert_eq!(
        p.reset(),
        [
            store(LS_CONSENT, None),
            Req::PutPrefs(json!({"consent": null}))
        ]
    );
    assert_eq!(p.consent(), None);
}

// ---- the page: the chat -------------------------------------------------------------

fn stream_of(out: &[Req]) -> Option<(u64, String, Option<String>)> {
    out.iter().rev().find_map(|r| match r {
        Req::OpenStream { stream, room, nick } => Some((*stream, room.clone(), nick.clone())),
        _ => None,
    })
}

fn frame(v: Value) -> StreamMsg {
    StreamMsg::Message(v.to_string())
}

#[test]
fn the_chat_mounts_with_its_requests_in_the_hooks_order() {
    let (p, out) = mount(yes(Some("ada")));
    let (stream, room, nick) = stream_of(&out).unwrap();
    // `useDMs`' effects after `useCommunity`'s (U16b).
    let dm_list = out
        .iter()
        .find_map(|r| match r {
            Req::DmConversations { ticket, .. } => Some(*ticket),
            _ => None,
        })
        .unwrap();
    let dm_stream = out
        .iter()
        .find_map(|r| match r {
            Req::OpenDmStream { stream, .. } => Some(*stream),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        out,
        [
            store(LS_LEGACY_ADMIN_TOKEN, None),
            Req::ConsentPrefs,
            Req::AdminCheck,
            Req::NickPrefs,
            store(LS_CURRENT_ROOM, Some("general")),
            Req::Rooms { ticket: 1 },
            Req::OpenStream {
                stream,
                room: room.clone(),
                nick: nick.clone()
            },
            Req::PersistCache,
            Req::DmConversations {
                ticket: dm_list,
                nick: "ada".into()
            },
            store(LS_CURRENT_PEER, None),
            Req::OpenDmStream {
                stream: dm_stream,
                nick: "ada".into()
            },
        ]
    );
    assert_eq!((room.as_str(), nick.as_deref()), ("general", Some("ada")));
    let c = p.chat.as_ref().unwrap();
    assert!(c.configured && !c.connected && c.has_more && c.messages.is_empty());
}

#[test]
fn the_last_room_and_its_cache_come_back() {
    let mut local = yes(Some("ada"));
    local.current_room = Some("help".into());
    local.cache.insert(
        "help".into(),
        RoomCache {
            messages: vec![msg("h1", 1.)],
            pinned_id: Some("h1".into()),
            has_more: false,
        },
    );
    let (p, out) = mount(local);
    let c = p.chat.as_ref().unwrap();
    assert_eq!(c.current_room, "help");
    assert_eq!(c.messages.len(), 1);
    assert_eq!(c.pinned_id.as_deref(), Some("h1"));
    assert!(!c.has_more);
    assert_eq!(stream_of(&out).unwrap().1, "help");
    // An empty stored room is "general".
    let mut local = yes(None);
    local.current_room = Some(String::new());
    let (p, out) = mount(local);
    assert_eq!(p.chat.unwrap().current_room, "general");
    assert_eq!(stream_of(&out).unwrap().2, None);
}

#[test]
fn not_configured_opens_nothing() {
    let (mut p, out) = CommunityPage::mount("", yes(Some("ada")));
    assert!(!p.chat.as_ref().unwrap().configured);
    assert!(
        !out.iter()
            .any(|r| matches!(r, Req::Rooms { .. } | Req::OpenStream { .. }))
    );
    // Send refuses at once.
    p.type_message("hi");
    assert!(p.send().is_empty());
    let c = p.chat.as_ref().unwrap();
    assert_eq!(
        c.composer.err.as_deref(),
        Some("chat server not configured")
    );
    assert!(!c.composer.busy);
    assert_eq!(c.composer.value, "hi");
    assert!(p.load_older().is_empty());
}

fn connected(nick: Option<&str>) -> (CommunityPage, u64) {
    let (p, s, _) = connected_backfilling(nick);
    (p, s)
}

/// Mounted, the rooms in, the stream open: the auto backfill's ticket.
fn connected_backfilling(nick: Option<&str>) -> (CommunityPage, u64, u64) {
    let (mut p, out) = mount(yes(nick));
    let (s, ..) = stream_of(&out).unwrap();
    p.reply(Reply::Rooms(
        1,
        Ok(vec![
            Room {
                slug: "general".into(),
                name: Some("General".into()),
                description: Some("Say hi".into()),
            },
            Room {
                slug: "help".into(),
                name: None,
                description: None,
            },
        ]),
    ));
    let out = p.reply(Reply::Stream(s, StreamMsg::Open));
    // Empty room on connect: the auto backfill fires, before the replay.
    let ticket = match out.as_slice() {
        [
            Req::Older {
                before,
                room,
                ticket,
            },
        ] if *before == NOW && room == "general" => *ticket,
        o => panic!("{o:?}"),
    };
    (p, s, ticket)
}

fn older_ticket(p: &mut CommunityPage) -> Option<u64> {
    p.load_older().into_iter().find_map(|r| match r {
        Req::Older { ticket, .. } => Some(ticket),
        _ => None,
    })
}

#[test]
fn rooms_and_their_names() {
    let (mut p, _) = connected(Some("ada"));
    let c = p.chat.as_ref().unwrap();
    assert_eq!(c.room_name(), "General");
    assert_eq!(c.room_description(), "Say hi");
    p.select_room("help");
    let c = p.chat.as_ref().unwrap();
    assert_eq!(c.room_name(), "#help");
    assert_eq!(c.room_description(), "");
    p.select_room("nowhere");
    assert_eq!(p.chat.as_ref().unwrap().room_name(), "#nowhere");
    // A rooms error is shown (a stale ticket is dropped).
    assert!(p.reply(Reply::Rooms(99, Err("HTTP 500".into()))).is_empty());
    assert_eq!(p.chat.as_ref().unwrap().rooms_error, None);
    p.reply(Reply::Rooms(1, Err("Failed to fetch".into())));
    assert_eq!(
        p.chat.as_ref().unwrap().rooms_error.as_deref(),
        Some("Failed to fetch")
    );
    assert_eq!(p.chat.as_ref().unwrap().rooms.len(), 2);
}

#[test]
fn the_stream_reducer() {
    let (mut p, s) = connected(Some("ada"));
    let replay = json!({
        "type": "replay", "roomSlug": "general",
        "messages": [
            {"id": "a", "roomSlug": "general", "nick": "bob", "body": "hi", "isAdmin": false, "createdAt": 10, "deletedAt": null},
            {"id": "b", "roomSlug": "general", "nick": "ada", "body": "yo", "isAdmin": false, "createdAt": 20, "deletedAt": null}
        ],
        "pinnedMessageId": "a"
    });
    p.reply(Reply::Stream(s, frame(replay)));
    let c = p.chat.as_ref().unwrap();
    assert_eq!(c.messages.len(), 2);
    assert_eq!(c.pinned_message().unwrap().body, "hi");
    // Another room's frame is filtered out.
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "message_unpinned", "roomSlug": "help"})),
    ));
    assert_eq!(p.chat.as_ref().unwrap().pinned_id.as_deref(), Some("a"));
    // A live message, then the same again (deduped).
    let live = json!({"type": "message", "message": {"id": "c", "roomSlug": "general", "nick": "cy", "body": "new", "createdAt": 30}});
    p.reply(Reply::Stream(s, frame(live.clone())));
    p.reply(Reply::Stream(s, frame(live)));
    assert_eq!(p.chat.as_ref().unwrap().messages.len(), 3);
    // Deleted: the body blanked, the time kept or now; unpinned if pinned.
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "message_deleted", "roomSlug": "general", "id": "a"})),
    ));
    let c = p.chat.as_ref().unwrap();
    assert_eq!(c.messages[0].body, "");
    assert_eq!(c.messages[0].deleted_at, Some(NOW));
    assert_eq!(c.pinned_id, None);
    // One already deleted keeps its time (`m.deletedAt ?? Date.now()`).
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "message", "message": {"id": "d", "roomSlug": "general", "nick": "cy", "body": "", "createdAt": 40, "deletedAt": 35}})),
    ));
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "message_deleted", "roomSlug": "general", "id": "d"})),
    ));
    let c = p.chat.as_ref().unwrap();
    assert_eq!(c.messages[3].id, "d");
    assert_eq!(c.messages[3].deleted_at, Some(35.));
    // Pinned / unpinned.
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "message_pinned", "roomSlug": "general", "id": "b"})),
    ));
    assert_eq!(p.chat.as_ref().unwrap().pinned_id.as_deref(), Some("b"));
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "message_unpinned", "roomSlug": "general"})),
    ));
    assert_eq!(p.chat.as_ref().unwrap().pinned_id, None);
    // The kill switch, and back.
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "community_state", "enabled": false, "reason": "maintenance"})),
    ));
    let c = p.chat.as_ref().unwrap();
    assert_eq!(
        c.community_state,
        CommunityState {
            enabled: false,
            reason: Some("maintenance".into())
        }
    );
    assert!(c.composer_disabled());
    assert_eq!(p.composer_placeholder(), "Disconnected\u{2026}");
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "community_state", "enabled": true, "reason": null})),
    ));
    assert!(!p.chat.as_ref().unwrap().composer_disabled());
    // A replay merges (the live rows stay); room_replaced replaces.
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "replay", "roomSlug": "general", "messages": [], "pinnedMessageId": null})),
    ));
    assert_eq!(p.chat.as_ref().unwrap().messages.len(), 4);
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "room_replaced", "roomSlug": "general", "messages": [], "pinnedMessageId": null})),
    ));
    let c = p.chat.as_ref().unwrap();
    assert!(c.messages.is_empty() && !c.has_more);
    // Bad frames and an old stream's events are ignored.
    p.reply(Reply::Stream(s, StreamMsg::Message("{oops".into())));
    p.reply(Reply::Stream(s + 1000, StreamMsg::Error));
    assert!(p.chat.as_ref().unwrap().connected);
    // An error disconnects (the browser reconnects; open reconnects).
    p.reply(Reply::Stream(s, StreamMsg::Error));
    assert!(!p.chat.as_ref().unwrap().connected);
    assert_eq!(p.composer_placeholder(), "Disconnected\u{2026}");
    p.reply(Reply::Stream(s, StreamMsg::Open));
    assert!(p.chat.as_ref().unwrap().connected);
}

#[test]
fn switching_rooms_caches_and_reopens() {
    let (mut p, s) = connected(Some("ada"));
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "replay", "roomSlug": "general", "messages": [{"id": "a", "createdAt": 1}], "pinnedMessageId": "a"})),
    ));
    p.reply(Reply::Rooms(1, Ok(vec![])));
    let out = p.select_room("help");
    assert_eq!(out[0], store(LS_CURRENT_ROOM, Some("help")));
    let (s2, room, nick) = stream_of(&out).unwrap();
    assert_eq!((room.as_str(), nick.as_deref()), ("help", Some("ada")));
    assert_ne!(s2, s);
    let c = p.chat.as_ref().unwrap();
    assert!(!c.connected && c.messages.is_empty() && c.has_more && !c.loading_older);
    assert_eq!(p.local.cache["general"].pinned_id.as_deref(), Some("a"));
    // The old stream's events are dropped now.
    p.reply(Reply::Stream(s, StreamMsg::Open));
    assert!(!p.chat.as_ref().unwrap().connected);
    // Back: painted from the cache; the same room again does nothing.
    let out = p.select_room("general");
    assert_eq!(p.chat.as_ref().unwrap().messages.len(), 1);
    let (s3, ..) = stream_of(&out).unwrap();
    assert!(p.select_room("general").is_empty());
    // Connected again: already auto-backfilled once on this mount.
    assert!(p.reply(Reply::Stream(s3, StreamMsg::Open)).is_empty());
}

#[test]
fn load_older() {
    let (mut p, _, first) = connected_backfilling(Some("ada"));
    // The auto backfill is in flight: a second load is a no-op.
    assert!(p.load_older().is_empty());
    assert!(p.chat.as_ref().unwrap().loading_older);
    // A stale ticket is dropped; the real one under a page ends the room.
    p.reply(Reply::Older(first + 1000, Ok(vec![msg("x", 0.)])));
    assert!(p.chat.as_ref().unwrap().loading_older);
    p.reply(Reply::Older(first, Ok(vec![msg("o1", 1.), msg("o2", 2.)])));
    let c = p.chat.as_ref().unwrap();
    assert!(!c.loading_older && !c.has_more);
    assert_eq!(c.messages.len(), 2);
    assert!(p.load_older().is_empty());
    // A live row first, then a full page: prepended, deduped, more to come.
    let (mut p, s, first) = connected_backfilling(Some("ada"));
    let page: Vec<Message> = (0..50).map(|i| msg(&format!("p{i}"), i as f64)).collect();
    p.reply(Reply::Stream(
        s,
        frame(json!({"type": "message", "message": {"id": "p49", "createdAt": 49}})),
    ));
    p.reply(Reply::Older(first, Ok(page)));
    let c = p.chat.as_ref().unwrap();
    assert_eq!(c.messages.len(), 50);
    assert_eq!(c.messages[0].id, "p0");
    assert!(c.has_more);
    // The next page asks before the oldest.
    let reqs = p.load_older();
    let tk = match reqs.as_slice() {
        [Req::Older { before, ticket, .. }] if *before == 0. => *ticket,
        o => panic!("{o:?}"),
    };
    // A failure keeps `hasMore`.
    p.reply(Reply::Older(tk, Err("HTTP 500".into())));
    let c = p.chat.as_ref().unwrap();
    assert!(c.has_more && !c.loading_older);
    // A reply for a room left behind is dropped.
    let tk = older_ticket(&mut p).unwrap();
    p.select_room("help");
    p.reply(Reply::Older(tk, Ok(vec![msg("zz", 1.)])));
    assert!(p.chat.as_ref().unwrap().messages.is_empty());
}

#[test]
fn the_auto_backfill_skips_a_full_cache_and_a_finished_room() {
    let mut local = yes(Some("ada"));
    local.cache.insert(
        "general".into(),
        RoomCache {
            messages: (0..50).map(|i| msg(&format!("m{i}"), i as f64)).collect(),
            pinned_id: None,
            has_more: true,
        },
    );
    local.cache.insert(
        "help".into(),
        RoomCache {
            messages: vec![],
            pinned_id: None,
            has_more: false,
        },
    );
    let (mut p, out) = mount(local);
    let (s, ..) = stream_of(&out).unwrap();
    assert!(p.reply(Reply::Stream(s, StreamMsg::Open)).is_empty());
    let out = p.select_room("help");
    let (s, ..) = stream_of(&out).unwrap();
    assert!(p.reply(Reply::Stream(s, StreamMsg::Open)).is_empty());
    // 49 cached and more to come: it fires.
    let mut local = yes(Some("ada"));
    local.cache.insert(
        "general".into(),
        RoomCache {
            messages: (0..49).map(|i| msg(&format!("m{i}"), i as f64)).collect(),
            pinned_id: None,
            has_more: true,
        },
    );
    let (mut p, out) = mount(local);
    let (s, ..) = stream_of(&out).unwrap();
    let out = p.reply(Reply::Stream(s, StreamMsg::Open));
    assert!(matches!(out.as_slice(), [Req::Older { before, .. }] if *before == 0.));
}

#[test]
fn the_composer() {
    let (mut p, _) = connected(Some("ada"));
    assert_eq!(
        p.composer_placeholder(),
        "Say something. Enter to send, Shift+Enter for newline."
    );
    assert!(p.send_disabled());
    p.type_message("   ");
    assert!(p.send_disabled());
    assert!(p.send().is_empty());
    p.type_message("  hello  ");
    assert!(!p.send_disabled());
    assert_eq!(p.composer_count(), "9/2000");
    let out = p.send();
    let ticket = match out.as_slice() {
        [
            Req::Send {
                ticket,
                room,
                nick,
                body,
            },
        ] => {
            assert_eq!(
                (room.as_str(), nick.as_str(), body.as_str()),
                ("general", "ada", "hello")
            );
            *ticket
        }
        o => panic!("{o:?}"),
    };
    assert!(p.chat.as_ref().unwrap().composer.busy && p.send_disabled());
    assert!(p.send().is_empty());
    // Sent: the box clears.
    p.reply(Reply::Sent(ticket, Ok(())));
    let c = &p.chat.as_ref().unwrap().composer;
    assert!(!c.busy && c.value.is_empty() && c.err.is_none());
    // Typed on during the round trip: the new text stays.
    p.type_message("one");
    let t = match p.send().as_slice() {
        [Req::Send { ticket, .. }] => *ticket,
        o => panic!("{o:?}"),
    };
    p.type_message("one two");
    p.reply(Reply::Sent(t + 100, Ok(())));
    assert!(p.chat.as_ref().unwrap().composer.busy);
    p.reply(Reply::Sent(t, Ok(())));
    assert_eq!(p.chat.as_ref().unwrap().composer.value, "one two");
    // A refusal: its message; typing clears it.
    let t = match p.send().as_slice() {
        [Req::Send { ticket, .. }] => *ticket,
        o => panic!("{o:?}"),
    };
    p.reply(Reply::Sent(t, Err("rate limited".into())));
    let c = &p.chat.as_ref().unwrap().composer;
    assert_eq!(c.err.as_deref(), Some("rate limited"));
    assert_eq!(c.value, "one two");
    p.type_message("one two!");
    assert_eq!(p.chat.as_ref().unwrap().composer.err, None);
    // maxLength 2000 (UTF-16).
    p.type_message(&"\u{1F600}".repeat(1500));
    assert_eq!(p.composer_count(), "2000/2000");
}

#[test]
fn no_nick_no_send() {
    let (mut p, _) = connected(None);
    assert_eq!(p.composer_placeholder(), "Pick a nickname to chat\u{2026}");
    assert!(!p.can_type());
    p.type_message("hi");
    assert!(p.send().is_empty());
    assert_eq!(
        p.chat.as_ref().unwrap().composer.err.as_deref(),
        Some("pick a nickname first")
    );
}

#[test]
fn the_nick() {
    // Fresh device: the server's nick is adopted, the stream reopens with it.
    let (mut p, _) = connected(None);
    let out = p.reply(Reply::NickPrefs(Some(Prefs {
        consent: None,
        nick: Some("ada".into()),
    })));
    assert_eq!(out[0], store(LS_NICK, Some("ada")));
    assert_eq!(stream_of(&out).unwrap().2.as_deref(), Some("ada"));
    assert!(!out.iter().any(|r| matches!(r, Req::PutPrefs(_))));
    assert_eq!(p.nick(), Some("ada"));
    // A local nick the server lacks is synced up; a server one doesn't win.
    let (mut p, _) = connected(Some("bob"));
    assert_eq!(
        p.reply(Reply::NickPrefs(Some(Prefs::default()))),
        [Req::PutPrefs(json!({"nick": "bob"}))]
    );
    assert!(
        p.reply(Reply::NickPrefs(Some(Prefs {
            consent: None,
            nick: Some("eve".into())
        })))
        .is_empty()
    );
    assert!(p.reply(Reply::NickPrefs(None)).is_empty());
    assert_eq!(p.nick(), Some("bob"));
    // "change": the nick empties (null in the settings), the picker shows.
    let out = p.set_nick("");
    assert_eq!(out[0], store(LS_NICK, Some("")));
    assert_eq!(out[1], Req::PutPrefs(json!({"nick": null})));
    assert_eq!(stream_of(&out).unwrap().2, None);
    assert_eq!(p.nick(), None);
    // The picker: spaces to hyphens, the rules, then the nick.
    p.type_nick("ada lovelace!");
    assert_eq!(p.chat.as_ref().unwrap().nick_modal.value, "ada-lovelace!");
    assert!(p.submit_nick().is_empty());
    assert_eq!(
        p.chat.as_ref().unwrap().nick_modal.err.as_deref(),
        Some(NICK_ERROR)
    );
    p.type_nick("admin");
    assert_eq!(p.chat.as_ref().unwrap().nick_modal.err, None);
    assert!(p.submit_nick().is_empty());
    p.type_nick("ada-lovelace");
    let out = p.submit_nick();
    assert_eq!(out[1], Req::PutPrefs(json!({"nick": "ada-lovelace"})));
    assert_eq!(p.nick(), Some("ada-lovelace"));
    // The picker opens empty again after the next "change".
    p.set_nick("");
    assert_eq!(p.chat.as_ref().unwrap().nick_modal.value, "");
}

#[test]
fn select_nick() {
    let (p, _) = connected(Some("Ada"));
    assert_eq!(p.select_nick(" bob "), Some("bob".into()));
    assert_eq!(p.select_nick("ada"), None);
    assert_eq!(p.select_nick("  "), None);
    let (p, _) = connected(None);
    assert_eq!(p.select_nick("ada"), Some("ada".into()));
}

#[test]
fn admin_presence_and_moderation() {
    let (mut p, _) = connected(Some("ada"));
    // Not an admin: the calls refuse with the hook's words.
    assert!(p.delete_message("m1").is_empty());
    assert_eq!(
        p.chat.as_ref().unwrap().dialog,
        Some(Dialog::Alert(
            "Delete failed: not admin on this install".into()
        ))
    );
    p.answer_dialog(true);
    // The check says admin: the presence poll starts for the room.
    let out = p.reply(Reply::AdminCheck(true));
    let poll = match out.as_slice() {
        [Req::StartPresence { poll, room }] if room == "general" => *poll,
        o => panic!("{o:?}"),
    };
    p.reply(Reply::Presence(poll, Some(vec!["bob".into()])));
    assert_eq!(p.chat.as_ref().unwrap().members, ["bob"]);
    p.reply(Reply::Presence(poll + 99, Some(vec!["x".into()])));
    p.reply(Reply::Presence(poll, None));
    assert_eq!(p.chat.as_ref().unwrap().members, ["bob"]);
    // A room switch clears the roster and restarts the poll.
    let out = p.select_room("help");
    assert!(p.chat.as_ref().unwrap().members.is_empty());
    assert!(
        out.iter()
            .any(|r| matches!(r, Req::StartPresence { room, .. } if room == "help"))
    );
    // Delete / pin / unpin: the proxy paths.
    let t = match p.delete_message("a b").as_slice() {
        [
            Req::Admin {
                ticket,
                method: "POST",
                path,
                body: None,
            },
        ] if path == "/messages/a%20b/delete" => *ticket,
        o => panic!("{o:?}"),
    };
    p.reply(Reply::Admin(t, AdminReply::Failed("nope".into())));
    assert_eq!(
        p.chat.as_ref().unwrap().dialog,
        Some(Dialog::Alert("Delete failed: nope".into()))
    );
    p.answer_dialog(true);
    assert!(
        matches!(p.pin_message("m1").as_slice(), [Req::Admin { path, .. }] if path == "/messages/m1/pin")
    );
    let t = match p.unpin().as_slice() {
        [Req::Admin { ticket, path, .. }] if path == "/rooms/help/unpin" => *ticket,
        o => panic!("{o:?}"),
    };
    // A rejected call shows nothing.
    p.reply(Reply::Admin(t, AdminReply::Rejected));
    assert_eq!(p.chat.as_ref().unwrap().dialog, None);
    // Ban: the confirm, then the lower-cased nick with the purge.
    p.ask_ban("Troll");
    assert_eq!(
        p.chat.as_ref().unwrap().dialog.as_ref().unwrap().message(),
        "Ban \"Troll\" (nick + last-known IP) and delete all their previous messages?"
    );
    let out = p.answer_dialog(true);
    assert_eq!(
        out,
        [Req::Admin {
            ticket: match &out[0] {
                Req::Admin { ticket, .. } => *ticket,
                _ => 0,
            },
            method: "POST",
            path: "/bans".into(),
            body: Some(json!({"kind": "nick", "value": "troll", "purgeMessages": true})),
        }]
    );
    p.ask_ban("x");
    assert!(p.answer_dialog(false).is_empty());
    // The kill-switch's admin line and the admin toggle.
    p.toggle_admin();
    assert!(p.chat.as_ref().unwrap().admin_open);
    // Opting out stops the poll and the stream.
    let out = p.decline();
    assert!(out.contains(&Req::StopPresence) && out.contains(&Req::CloseStream));
}

#[test]
fn local_reads_the_store() {
    let l = Local::read(|k| match k {
        "claudius.community.consent" => Some("maybe".into()),
        "claudius.community.nick" => Some("ada".into()),
        "claudius.community.currentRoom" => Some("help".into()),
        "claudius.community.messages" => {
            Some(r#"{"help":{"messages":[],"pinnedId":null,"hasMore":false}}"#.into())
        }
        _ => None,
    });
    assert_eq!(l.consent, None);
    assert_eq!(l.nick.as_deref(), Some("ada"));
    assert_eq!(l.current_room.as_deref(), Some("help"));
    assert!(!l.cache["help"].has_more);
}

/// GF420: what is typed in a room stays in it, and so does a send's answer.
#[test]
fn each_room_has_its_own_composer() {
    let (mut p, _) = connected(Some("ada"));
    let value = |p: &CommunityPage| p.chat.as_ref().unwrap().composer.value.clone();
    p.type_message("for general");
    let sent = p.send();
    let [Req::Send { ticket, room, .. }] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(room, "general");
    p.select_room("help");
    assert_eq!(value(&p), "");
    assert!(!p.chat.as_ref().unwrap().composer.busy);
    p.type_message("for help");
    let settled = p.chat.as_ref().unwrap().composer.settled;
    p.reply(Reply::Sent(*ticket, Err("rate limited".into())));
    let c = &p.chat.as_ref().unwrap().composer;
    assert_eq!((c.err.as_deref(), c.settled), (None, settled));
    p.select_room("general");
    let c = &p.chat.as_ref().unwrap().composer;
    assert_eq!(c.value, "for general");
    assert_eq!(c.err.as_deref(), Some("rate limited"));
    assert!(!c.busy);
    p.select_room("help");
    assert_eq!(value(&p), "for help");
}
