//! The community notifications' rules (U16c), against
//! `lib/client/use-community-notifications.ts` and the cache helpers of
//! `community-messages-cache.ts`: the mount (the bell, the watermarks, the
//! legacy floor, the nick's seed), the consent gate and its hydration, the
//! rooms poll and the fanout's streams, the watermark guard, the cache
//! writes, the bell's gate, our own and the viewed room's messages, the
//! toasts (live only), `room_replaced` / `message_deleted`, the DMs, the
//! counts, and the persisted JSON.

use claudius_community::fixture::{msg, room};
use claudius_community::notify::{
    BODY_MAX, CacheOp, CommunityNotify, IncomingDm, LS_ENABLED, LS_LAST_SEEN_BY_ROOM,
    LS_LEGACY_LAST_SEEN, NotifyLocal, NotifyReply, NotifyReq, NotifyToast, is_community_tag,
    parse_incoming_dm, read_watermarks, truncate, write_watermarks,
};
use claudius_community::page::{LS_CONSENT, RoomCache, StreamMsg};
use claudius_community::types::{Consent, Message, Prefs};
use indexmap::IndexMap;
use serde_json::{Value, json};

const NOW: f64 = 1_796_572_800_000.;
const SERVER: &str = "http://127.0.0.1:9";

fn now() -> f64 {
    NOW
}

fn later() -> f64 {
    NOW + 60_000.
}

fn local(consent: Option<Consent>, enabled: bool, nick: Option<&str>) -> NotifyLocal {
    NotifyLocal {
        consent,
        enabled: enabled.then(|| "1".to_owned()),
        nick: nick.map(str::to_owned),
        ..NotifyLocal::default()
    }
}

fn mount(l: NotifyLocal) -> (CommunityNotify, Vec<NotifyReq>) {
    CommunityNotify::mount_with_clock(SERVER, l, now)
}

/// Mounted, consented, the rooms answered: returns the model and the
/// stream ids by room.
fn live(enabled: bool, nick: Option<&str>) -> (CommunityNotify, Vec<(u64, String)>) {
    let (mut n, out) = mount(local(Some(Consent::Yes), enabled, nick));
    let poll = out
        .iter()
        .find_map(|r| match r {
            NotifyReq::StartRooms { poll } => Some(*poll),
            _ => None,
        })
        .expect("the rooms poll starts");
    let out = n.reply(NotifyReply::Rooms(
        poll,
        Ok(vec![
            room("general", "#general", None),
            room("help", "#help", None),
        ]),
    ));
    (n, streams_of(&out))
}

fn streams_of(out: &[NotifyReq]) -> Vec<(u64, String)> {
    out.iter()
        .filter_map(|r| match r {
            NotifyReq::OpenStream { stream, room, .. } => Some((*stream, room.clone())),
            _ => None,
        })
        .collect()
}

fn stream_of(streams: &[(u64, String)], room: &str) -> u64 {
    streams.iter().find(|(_, r)| r == room).unwrap().0
}

fn frame(v: Value) -> StreamMsg {
    StreamMsg::Message(v.to_string())
}

fn message_frame(m: &Message) -> StreamMsg {
    frame(json!({"type": "message", "message": m.to_json()}))
}

fn replay_frame(room: &str, ms: &[Message]) -> StreamMsg {
    let list: Vec<Value> = ms.iter().map(Message::to_json).collect();
    frame(json!({"type": "replay", "roomSlug": room, "messages": list, "pinnedMessageId": null}))
}

fn toasts(out: &[NotifyReq]) -> Vec<NotifyToast> {
    out.iter()
        .filter_map(|r| match r {
            NotifyReq::Toast(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn caches(out: &[NotifyReq]) -> Vec<CacheOp> {
    out.iter()
        .filter_map(|r| match r {
            NotifyReq::Cache(c) => Some(c.clone()),
            _ => None,
        })
        .collect()
}

fn stored(out: &[NotifyReq], key: &str) -> Option<Option<String>> {
    out.iter().rev().find_map(|r| match r {
        NotifyReq::Store { key: k, value } if *k == key => Some(value.clone()),
        _ => None,
    })
}

fn dm_stream(out: &[NotifyReq]) -> Option<(u64, String)> {
    out.iter().find_map(|r| match r {
        NotifyReq::OpenDmStream { stream, nick } => Some((*stream, nick.clone())),
        _ => None,
    })
}

fn dm_frame(id: &str, from: &str, to: &str, body: &str) -> StreamMsg {
    frame(json!({"type": "dm", "message": {
        "id": id, "fromNick": from, "toNick": to, "body": body,
        "createdAt": NOW + 1000., "deletedAt": null,
    }}))
}

// ---- the mount ---------------------------------------------------------------------

#[test]
fn the_mount_reads_the_bell_the_watermarks_and_drops_the_legacy_key() {
    let l = NotifyLocal {
        consent: None,
        enabled: Some("1".into()),
        last_seen: Some(r#"{"general":5,"bad":"x","inf":null,"help":7.5}"#.into()),
        legacy: Some("  42 ".into()),
        nick: Some("ada".into()),
    };
    let (n, out) = mount(l);
    assert!(n.enabled());
    assert_eq!(
        n.watermarks()
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect::<Vec<_>>(),
        [("general", 5.), ("help", 7.5)]
    );
    assert_eq!(n.my_nick(), Some("ada"));
    // The hydration's GET first, then the legacy key's removal; no consent:
    // nothing else.
    assert_eq!(
        out,
        [
            NotifyReq::Prefs,
            NotifyReq::Store {
                key: LS_LEGACY_LAST_SEEN,
                value: None
            }
        ]
    );
    assert!(!n.configured());
}

#[test]
fn the_bell_is_on_only_for_1() {
    for (raw, on) in [
        (Some("1"), true),
        (Some("0"), false),
        (Some("true"), false),
        (None, false),
    ] {
        let l = NotifyLocal {
            enabled: raw.map(str::to_owned),
            ..NotifyLocal::default()
        };
        assert_eq!(mount(l).0.enabled(), on, "{raw:?}");
    }
}

#[test]
fn an_empty_stored_nick_is_no_nick_and_an_empty_legacy_key_stays() {
    let l = NotifyLocal {
        nick: Some(String::new()),
        legacy: Some(String::new()),
        ..NotifyLocal::default()
    };
    let (n, out) = mount(l);
    assert_eq!(n.my_nick(), None);
    assert_eq!(out, [NotifyReq::Prefs]);
}

#[test]
fn a_legacy_floor_that_isnt_a_number_is_dropped_but_still_removed() {
    let l = NotifyLocal {
        consent: Some(Consent::Yes),
        enabled: Some("1".into()),
        legacy: Some("soon".into()),
        ..NotifyLocal::default()
    };
    let (mut n, out) = mount(l);
    assert!(stored(&out, LS_LEGACY_LAST_SEEN) == Some(None));
    let poll = match out
        .iter()
        .find(|r| matches!(r, NotifyReq::StartRooms { .. }))
    {
        Some(NotifyReq::StartRooms { poll }) => *poll,
        _ => panic!(),
    };
    let out = n.reply(NotifyReply::Rooms(
        poll,
        Ok(vec![room("help", "#help", None)]),
    ));
    let s = streams_of(&out)[0].0;
    // The floor is the mount's now: a message from before it is old.
    let out = n.reply(NotifyReply::Stream(
        s,
        message_frame(&msg("m1", "help", "grace", "hi", NOW - 1.)),
    ));
    assert!(out.is_empty());
    assert_eq!(n.unread_count(), 0);
}

#[test]
fn the_legacy_floor_is_the_watermark_of_a_room_without_one() {
    let l = NotifyLocal {
        consent: Some(Consent::Yes),
        enabled: Some("1".into()),
        legacy: Some("1000".into()),
        last_seen: Some(r#"{"general":5000}"#.into()),
        ..NotifyLocal::default()
    };
    let (mut n, out) = mount(l);
    let poll = match out
        .iter()
        .find(|r| matches!(r, NotifyReq::StartRooms { .. }))
    {
        Some(NotifyReq::StartRooms { poll }) => *poll,
        _ => panic!(),
    };
    let out = n.reply(NotifyReply::Rooms(
        poll,
        Ok(vec![
            room("general", "#general", None),
            room("help", "#help", None),
        ]),
    ));
    let s = streams_of(&out);
    let (g, h) = (stream_of(&s, "general"), stream_of(&s, "help"));
    n.reply(NotifyReply::Stream(
        g,
        replay_frame("general", &[msg("g1", "general", "x", "a", 4000.)]),
    ));
    n.reply(NotifyReply::Stream(
        h,
        replay_frame("help", &[msg("h1", "help", "x", "a", 4000.)]),
    ));
    // general's own watermark (5000) wins over the floor; help has only the
    // floor (1000).
    assert_eq!(n.unread_by_room().get("general"), None);
    assert_eq!(n.unread_by_room().get("help"), Some(&1));
}

// ---- consent, rooms, the fanout -----------------------------------------------------

#[test]
fn nothing_connects_without_consent_or_a_server() {
    let (n, out) = mount(local(Some(Consent::No), true, Some("ada")));
    assert_eq!(out, [NotifyReq::Prefs]);
    assert!(!n.configured());
    let (n, out) =
        CommunityNotify::mount_with_clock("", local(Some(Consent::Yes), true, Some("ada")), now);
    assert_eq!(out, [NotifyReq::Prefs]);
    assert!(!n.configured());
}

#[test]
fn consent_starts_the_rooms_poll_and_the_dm_stream() {
    let (n, out) = mount(local(Some(Consent::Yes), false, Some("ada")));
    assert!(n.configured());
    assert!(matches!(out[0], NotifyReq::Prefs));
    assert!(matches!(out[1], NotifyReq::StartRooms { .. }));
    assert_eq!(dm_stream(&out).map(|(_, n)| n), Some("ada".to_owned()));
    // No rooms yet: no room stream.
    assert!(streams_of(&out).is_empty());
}

#[test]
fn the_fanout_opens_one_stream_per_room_under_the_nick() {
    let (n, streams) = live(true, Some("ada"));
    assert_eq!(
        streams.iter().map(|(_, r)| r.as_str()).collect::<Vec<_>>(),
        ["general", "help"]
    );
    assert_eq!(n.open_streams(), 2);
    let (mut n, out) = mount(local(Some(Consent::Yes), true, None));
    let poll = match &out[1] {
        NotifyReq::StartRooms { poll } => *poll,
        r => panic!("{r:?}"),
    };
    let out = n.reply(NotifyReply::Rooms(
        poll,
        Ok(vec![room("help", "#help", None)]),
    ));
    assert!(matches!(
        &out[0],
        NotifyReq::OpenStream { room, nick: None, .. } if room == "help"
    ));
    // No nick: no DM stream.
    assert!(!n.dm_stream_open());
}

#[test]
fn each_rooms_answer_reopens_the_fanout_and_a_failure_keeps_it() {
    let (mut n, _) = live(true, Some("ada"));
    // The poll's id is the first ticket.
    let out = n.reply(NotifyReply::Rooms(1, Ok(vec![room("help", "#help", None)])));
    assert_eq!(out[0], NotifyReq::CloseStreams);
    assert_eq!(streams_of(&out).len(), 1);
    let out = n.reply(NotifyReply::Rooms(1, Err("HTTP 500".into())));
    assert!(out.is_empty());
    assert_eq!(n.rooms().len(), 1);
    // A stale poll's answer is dropped.
    let out = n.reply(NotifyReply::Rooms(99, Ok(vec![])));
    assert!(out.is_empty());
    assert_eq!(n.rooms().len(), 1);
}

#[test]
fn the_room_in_view_gets_no_stream_and_the_fanout_reopens_on_a_change() {
    let (mut n, _) = live(true, Some("ada"));
    let out = n.set_viewing_room(Some("general".into()));
    assert!(out.contains(&NotifyReq::CloseStreams));
    let opened: Vec<String> = streams_of(&out).into_iter().map(|(_, r)| r).collect();
    assert_eq!(opened, ["help"]);
    let out = n.set_viewing_room(None);
    let opened: Vec<String> = streams_of(&out).into_iter().map(|(_, r)| r).collect();
    assert_eq!(opened, ["general", "help"]);
}

#[test]
fn the_nick_reopens_the_streams_under_it_and_the_dm_stream() {
    let (mut n, _) = live(true, None);
    let out = n.set_my_nick(Some("ada".into()));
    assert!(out.contains(&NotifyReq::CloseStreams));
    assert!(out.iter().all(|r| !matches!(
        r,
        NotifyReq::OpenStream { nick, .. } if nick.as_deref() != Some("ada")
    )));
    assert_eq!(dm_stream(&out).map(|(_, n)| n), Some("ada".to_owned()));
    // The same nick again: nothing.
    assert!(n.set_my_nick(Some("ada".into())).is_empty());
    // "" is a change (the effect's dependency), but no nick param and no DM
    // stream.
    let out = n.set_my_nick(Some(String::new()));
    assert!(out.contains(&NotifyReq::CloseDmStream));
    assert!(
        out.iter()
            .all(|r| !matches!(r, NotifyReq::OpenStream { nick: Some(_), .. }))
    );
    assert!(!n.dm_stream_open());
}

#[test]
fn opting_out_closes_everything_and_keeps_the_counts() {
    let (mut n, streams) = live(true, Some("ada"));
    n.reply(NotifyReply::Stream(
        stream_of(&streams, "help"),
        message_frame(&msg("m1", "help", "grace", "hi", NOW + 1.)),
    ));
    assert_eq!(n.unread_count(), 1);
    let out = n.set_consent(Some(Consent::No));
    assert_eq!(
        out,
        [
            NotifyReq::StopRooms,
            NotifyReq::CloseStreams,
            NotifyReq::CloseDmStream
        ]
    );
    assert!(n.rooms().is_empty());
    assert_eq!(n.unread_count(), 1);
    // The same consent again: nothing.
    assert!(n.set_consent(Some(Consent::No)).is_empty());
}

#[test]
fn the_hydration_adopts_the_servers_consent_only_when_the_store_has_none() {
    let (mut n, _) = mount(local(None, true, Some("ada")));
    let out = n.reply(NotifyReply::Prefs(Some(Prefs {
        consent: Some(Consent::Yes),
        nick: None,
    })));
    assert_eq!(
        out[0],
        NotifyReq::Store {
            key: LS_CONSENT,
            value: Some("yes".into())
        }
    );
    assert!(matches!(out[1], NotifyReq::StartRooms { .. }));
    assert!(n.configured());
    // A local choice stands.
    let (mut n, _) = mount(local(Some(Consent::No), true, None));
    let out = n.reply(NotifyReply::Prefs(Some(Prefs {
        consent: Some(Consent::Yes),
        nick: None,
    })));
    assert!(out.is_empty());
    // Nothing on the server, or a failed GET: nothing.
    let (mut n, _) = mount(local(None, true, None));
    assert!(
        n.reply(NotifyReply::Prefs(Some(Prefs::default())))
            .is_empty()
    );
    assert!(n.reply(NotifyReply::Prefs(None)).is_empty());
    assert!(!n.configured());
}

// ---- the channel messages ---------------------------------------------------------

#[test]
fn a_live_message_is_cached_counted_and_toasted() {
    let (mut n, streams) = live(true, Some("ada"));
    let m = msg("m1", "help", "grace", "hello there", NOW + 5.);
    let out = n.reply(NotifyReply::Stream(
        stream_of(&streams, "help"),
        message_frame(&m),
    ));
    assert_eq!(
        caches(&out),
        [CacheOp::Append {
            slug: "help".into(),
            message: m.clone()
        }]
    );
    assert_eq!(
        stored(&out, LS_LAST_SEEN_BY_ROOM),
        Some(Some(format!(r#"{{"help":{}}}"#, (NOW + 5.) as u64)))
    );
    assert_eq!(
        toasts(&out),
        [NotifyToast {
            tag: "community:m1".into(),
            title: "#help \u{2014} grace".into(),
            body: "hello there".into(),
        }]
    );
    assert_eq!(n.unread_by_room().get("help"), Some(&1));
    assert_eq!(n.unread_count(), 1);
    // The cache write comes first, then the watermark, then the toast.
    assert!(matches!(out[0], NotifyReq::Cache(_)));
    assert!(matches!(out.last(), Some(NotifyReq::Toast(_))));
}

#[test]
fn a_message_at_or_before_the_watermark_is_ignored() {
    let (mut n, streams) = live(true, Some("ada"));
    let s = stream_of(&streams, "help");
    // At the mount floor exactly: not newer.
    let out = n.reply(NotifyReply::Stream(
        s,
        message_frame(&msg("m0", "help", "grace", "x", NOW)),
    ));
    assert!(out.is_empty());
    n.reply(NotifyReply::Stream(
        s,
        message_frame(&msg("m1", "help", "grace", "x", NOW + 10.)),
    ));
    let out = n.reply(NotifyReply::Stream(
        s,
        message_frame(&msg("m2", "help", "grace", "x", NOW + 10.)),
    ));
    assert!(out.is_empty());
    assert_eq!(n.unread_count(), 1);
}

#[test]
fn a_replay_counts_without_toasts_and_dedupes_by_the_watermark() {
    let (mut n, streams) = live(true, Some("ada"));
    let s = stream_of(&streams, "general");
    let ms = [
        msg("old", "general", "grace", "a", NOW - 100.),
        msg("r1", "general", "grace", "b", NOW + 1.),
        msg("r2", "general", "linus", "c", NOW + 2.),
    ];
    let out = n.reply(NotifyReply::Stream(s, replay_frame("general", &ms)));
    assert!(toasts(&out).is_empty());
    assert_eq!(caches(&out).len(), 2);
    assert_eq!(n.unread_by_room().get("general"), Some(&2));
    // The reconnect's replay of the same window: nothing new.
    let out = n.reply(NotifyReply::Stream(s, replay_frame("general", &ms)));
    assert!(out.is_empty());
    assert_eq!(n.unread_count(), 2);
}

#[test]
fn within_one_replay_each_message_meets_the_watermark_from_before_it() {
    // The handler reads the watermarks through a ref updated on render: an
    // out-of-order replay counts both.
    let (mut n, streams) = live(true, Some("ada"));
    let s = stream_of(&streams, "general");
    let ms = [
        msg("r2", "general", "grace", "b", NOW + 20.),
        msg("r1", "general", "grace", "a", NOW + 10.),
    ];
    n.reply(NotifyReply::Stream(s, replay_frame("general", &ms)));
    assert_eq!(n.unread_by_room().get("general"), Some(&2));
    assert_eq!(n.watermarks().get("general"), Some(&(NOW + 20.)));
}

#[test]
fn with_the_bell_off_messages_are_cached_and_seen_but_not_counted() {
    let (mut n, streams) = live(false, Some("ada"));
    let s = stream_of(&streams, "help");
    let m = msg("m1", "help", "grace", "hi", NOW + 5.);
    let out = n.reply(NotifyReply::Stream(s, message_frame(&m)));
    assert_eq!(caches(&out).len(), 1);
    assert!(toasts(&out).is_empty());
    assert_eq!(n.unread_count(), 0);
    assert_eq!(n.watermarks().get("help"), Some(&(NOW + 5.)));
    // Turning it on later doesn't count the silent window.
    let out = n.set_enabled(true);
    assert_eq!(
        out,
        [NotifyReq::Store {
            key: LS_ENABLED,
            value: Some("1".into())
        }]
    );
    n.reply(NotifyReply::Stream(s, replay_frame("help", &[m])));
    assert_eq!(n.unread_count(), 0);
    assert_eq!(
        n.set_enabled(false),
        [NotifyReq::Store {
            key: LS_ENABLED,
            value: Some("0".into())
        }]
    );
    assert!(!n.enabled());
}

#[test]
fn our_own_message_is_cached_and_seen_never_counted() {
    let (mut n, streams) = live(true, Some("ada"));
    let s = stream_of(&streams, "help");
    let out = n.reply(NotifyReply::Stream(
        s,
        message_frame(&msg("m1", "help", "ada", "mine", NOW + 5.)),
    ));
    assert_eq!(caches(&out).len(), 1);
    assert!(toasts(&out).is_empty());
    assert_eq!(n.unread_count(), 0);
    assert_eq!(n.watermarks().get("help"), Some(&(NOW + 5.)));
    // The nick compare is exact (case matters, as `msg.nick === myNick`).
    n.reply(NotifyReply::Stream(
        s,
        message_frame(&msg("m2", "help", "Ada", "x", NOW + 6.)),
    ));
    assert_eq!(n.unread_count(), 1);
}

#[test]
fn a_message_for_the_room_in_view_is_seen() {
    let (mut n, _) = live(true, Some("ada"));
    let out = n.set_viewing_room(Some("help".into()));
    let s = stream_of(&streams_of(&out), "general");
    // A cross-room frame on general's stream, for help (in view).
    let out = n.reply(NotifyReply::Stream(
        s,
        message_frame(&msg("m1", "help", "grace", "x", NOW + 5.)),
    ));
    assert_eq!(caches(&out).len(), 1);
    assert!(toasts(&out).is_empty());
    assert_eq!(n.unread_count(), 0);
}

#[test]
fn viewing_a_room_clears_it_and_advances_its_watermark_to_now() {
    let (mut n, streams) = live(true, Some("ada"));
    n.set_my_nick(Some("ada".into()));
    let g = stream_of(&streams, "general");
    let h = stream_of(&streams, "help");
    n.reply(NotifyReply::Stream(
        g,
        message_frame(&msg("g1", "general", "grace", "x", NOW + 5.)),
    ));
    n.reply(NotifyReply::Stream(
        h,
        message_frame(&msg("h1", "help", "grace", "x", NOW + 5.)),
    ));
    assert_eq!(n.unread_count(), 2);
    let mut n2 = n.clone();
    n2.set_viewing_room(Some("general".into()));
    assert_eq!(n2.unread_by_room().get("general"), None);
    assert_eq!(n2.unread_by_room().get("help"), Some(&1));
    // Forward only: now (behind g1's watermark) leaves it.
    assert_eq!(n2.watermarks().get("general"), Some(&(NOW + 5.)));
    // A room without one gets now.
    let (mut n3, _) = mount(local(Some(Consent::Yes), true, None));
    let out = n3.set_viewing_room(Some("x".into()));
    assert_eq!(n3.watermarks().get("x"), Some(&NOW));
    assert_eq!(
        stored(&out, LS_LAST_SEEN_BY_ROOM),
        Some(Some(r#"{"x":1796572800000}"#.into()))
    );
    // An empty slug is no room.
    let mut n4 = n.clone();
    let out = n4.set_viewing_room(Some(String::new()));
    assert!(stored(&out, LS_LAST_SEEN_BY_ROOM).is_none());
    assert_eq!(n4.unread_count(), 2);
}

#[test]
fn the_watermark_set_on_entering_lets_a_left_rooms_replay_count_again() {
    // Mirrored quirk: while a room is in view the hook has no stream for it,
    // so what arrived meanwhile is newer than the watermark set on entering,
    // and the replay after leaving counts it.
    let (mut n, _) = CommunityNotify::mount_with_clock(
        SERVER,
        local(Some(Consent::Yes), true, Some("ada")),
        now,
    );
    let out = n.reply(NotifyReply::Rooms(1, Ok(vec![room("general", "#g", None)])));
    assert_eq!(streams_of(&out).len(), 1);
    n.set_viewing_room(Some("general".into()));
    assert_eq!(n.open_streams(), 0);
    let out = n.set_viewing_room(None);
    let s = streams_of(&out)[0].0;
    n.reply(NotifyReply::Stream(
        s,
        replay_frame("general", &[msg("seen", "general", "grace", "x", later())]),
    ));
    assert_eq!(n.unread_by_room().get("general"), Some(&1));
}

#[test]
fn room_replaced_replaces_the_cache_and_clears_the_count() {
    let (mut n, streams) = live(true, Some("ada"));
    let s = stream_of(&streams, "help");
    n.reply(NotifyReply::Stream(
        s,
        message_frame(&msg("m1", "help", "grace", "x", NOW + 5.)),
    ));
    let kept = msg("k", "help", "grace", "kept", NOW - 5.);
    let out = n.reply(NotifyReply::Stream(
        s,
        frame(json!({"type": "room_replaced", "roomSlug": "help",
            "messages": [kept.to_json()], "pinnedMessageId": "k"})),
    ));
    assert_eq!(
        caches(&out),
        [CacheOp::Replace {
            slug: "help".into(),
            entry: RoomCache {
                messages: vec![kept],
                pinned_id: Some("k".into()),
                has_more: false
            }
        }]
    );
    assert_eq!(n.unread_count(), 0);
}

#[test]
fn message_deleted_marks_the_cache_and_keeps_the_count() {
    let (mut n, streams) = live(true, Some("ada"));
    let s = stream_of(&streams, "help");
    n.reply(NotifyReply::Stream(
        s,
        message_frame(&msg("m1", "help", "grace", "x", NOW + 5.)),
    ));
    let out = n.reply(NotifyReply::Stream(
        s,
        frame(json!({"type": "message_deleted", "roomSlug": "help", "id": "m1"})),
    ));
    assert_eq!(
        caches(&out),
        [CacheOp::MarkDeleted {
            slug: "help".into(),
            id: "m1".into(),
            at: NOW
        }]
    );
    assert_eq!(n.unread_count(), 1);
    // Pins, the kill switch, bad JSON, an open, an error: nothing.
    for m in [
        frame(json!({"type": "message_pinned", "roomSlug": "help", "id": "m1"})),
        frame(json!({"type": "community_state", "enabled": false})),
        StreamMsg::Message("{not json".into()),
        StreamMsg::Open,
        StreamMsg::Error,
    ] {
        assert!(n.reply(NotifyReply::Stream(s, m)).is_empty());
    }
}

#[test]
fn a_closed_streams_frames_are_dropped() {
    let (mut n, streams) = live(true, Some("ada"));
    let old = stream_of(&streams, "help");
    n.set_viewing_room(Some("general".into()));
    let out = n.reply(NotifyReply::Stream(
        old,
        message_frame(&msg("m1", "help", "grace", "x", NOW + 5.)),
    ));
    assert!(out.is_empty());
    assert_eq!(n.unread_count(), 0);
}

#[test]
fn a_long_body_is_truncated_in_the_toast() {
    let (mut n, streams) = live(true, Some("ada"));
    let body = "x".repeat(200);
    let out = n.reply(NotifyReply::Stream(
        stream_of(&streams, "help"),
        message_frame(&msg("m1", "help", "grace", &body, NOW + 5.)),
    ));
    let t = &toasts(&out)[0];
    assert_eq!(t.body, format!("{}\u{2026}", "x".repeat(BODY_MAX - 1)));
}

// ---- the DMs ---------------------------------------------------------------------

#[test]
fn an_incoming_dm_counts_by_lowercased_peer_and_is_toasted() {
    let (mut n, out) = mount(local(Some(Consent::Yes), true, Some("ada")));
    let (s, nick) = dm_stream(&out).unwrap();
    assert_eq!(nick, "ada");
    let out = n.reply(NotifyReply::DmStream(
        s,
        dm_frame("d1", "Grace", "ada", "psst"),
    ));
    assert_eq!(
        toasts(&out),
        [NotifyToast {
            tag: "community-dm:d1".into(),
            title: "DM from @Grace".into(),
            body: "psst".into()
        }]
    );
    n.reply(NotifyReply::DmStream(
        s,
        dm_frame("d2", "grace", "ada", "again"),
    ));
    assert_eq!(n.unread_by_peer().get("grace"), Some(&2));
    assert_eq!(n.unread_count(), 2);
    // No cache, no watermark for DMs.
    assert!(caches(&out).is_empty());
    assert!(stored(&out, LS_LAST_SEEN_BY_ROOM).is_none());
}

#[test]
fn our_own_dm_the_peer_in_view_and_the_bell_off_dont_count() {
    let (mut n, out) = mount(local(Some(Consent::Yes), true, Some("Ada")));
    let (s, _) = dm_stream(&out).unwrap();
    assert!(
        n.reply(NotifyReply::DmStream(
            s,
            dm_frame("d1", "ada", "grace", "mine")
        ))
        .is_empty()
    );
    assert!(n.set_viewing_peer(Some("GRACE".into())).is_empty());
    assert!(
        n.reply(NotifyReply::DmStream(
            s,
            dm_frame("d2", "grace", "ada", "x")
        ))
        .is_empty()
    );
    n.set_viewing_peer(None);
    n.set_enabled(false);
    assert!(
        n.reply(NotifyReply::DmStream(
            s,
            dm_frame("d3", "grace", "ada", "x")
        ))
        .is_empty()
    );
    assert_eq!(n.unread_count(), 0);
}

#[test]
fn viewing_a_peer_clears_its_count() {
    let (mut n, out) = mount(local(Some(Consent::Yes), true, Some("ada")));
    let (s, _) = dm_stream(&out).unwrap();
    n.reply(NotifyReply::DmStream(
        s,
        dm_frame("d1", "grace", "ada", "x"),
    ));
    n.reply(NotifyReply::DmStream(
        s,
        dm_frame("d2", "linus", "ada", "x"),
    ));
    n.set_viewing_peer(Some("Grace".into()));
    assert_eq!(n.unread_by_peer().get("grace"), None);
    assert_eq!(n.unread_by_peer().get("linus"), Some(&1));
    assert_eq!(n.viewing_peer(), Some("Grace"));
    // An empty peer clears nothing.
    n.set_viewing_peer(Some(String::new()));
    assert_eq!(n.unread_count(), 1);
}

#[test]
fn dm_frames_the_handler_throws_on_and_stale_streams_are_dropped() {
    let (mut n, out) = mount(local(Some(Consent::Yes), true, Some("ada")));
    let (s, _) = dm_stream(&out).unwrap();
    for data in [
        r#"{"type":"dm","message":{"id":"x","fromNick":7,"body":"b"}}"#,
        r#"{"type":"dm"}"#,
        r#"{"type":"dm_deleted","id":"x"}"#,
        "null",
        "{bad",
    ] {
        assert!(
            n.reply(NotifyReply::DmStream(s, StreamMsg::Message(data.into())))
                .is_empty(),
            "{data}"
        );
    }
    assert!(
        n.reply(NotifyReply::DmStream(
            s + 100,
            dm_frame("d", "grace", "ada", "x")
        ))
        .is_empty()
    );
    assert_eq!(n.unread_count(), 0);
    // A body that isn't a string: counted, not toasted.
    let out = n.reply(NotifyReply::DmStream(
        s,
        StreamMsg::Message(
            r#"{"type":"dm","message":{"id":3,"fromNick":"grace","body":5}}"#.into(),
        ),
    ));
    assert!(out.is_empty());
    assert_eq!(n.unread_count(), 1);
}

#[test]
fn parse_incoming_dm_reads_what_the_handler_reads() {
    assert_eq!(
        parse_incoming_dm(r#"{"type":"dm","message":{"id":3,"fromNick":"g","body":"b"}}"#),
        Some(IncomingDm {
            id: "3".into(),
            from_nick: "g".into(),
            body: Some("b".into())
        })
    );
    // `${undefined}`.
    assert_eq!(
        parse_incoming_dm(r#"{"type":"dm","message":{"fromNick":"g"}}"#)
            .unwrap()
            .id,
        "undefined"
    );
}

// ---- helpers ---------------------------------------------------------------------

#[test]
fn the_watermarks_json_round_trips_in_own_keys_order() {
    let mut m = IndexMap::new();
    m.insert("help".to_owned(), 1_796_572_800_001.);
    m.insert("10".to_owned(), 2.5);
    m.insert("2".to_owned(), f64::NAN);
    m.insert("a\"b".to_owned(), 0.);
    let raw = write_watermarks(&m);
    assert_eq!(raw, r#"{"2":null,"10":2.5,"help":1796572800001,"a\"b":0}"#);
    let back = read_watermarks(&raw);
    assert_eq!(
        back.iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect::<Vec<_>>(),
        [("10", 2.5), ("help", 1_796_572_800_001.), ("a\"b", 0.)]
    );
    for bad in ["[1,2]", "7", "nope", "null"] {
        assert!(read_watermarks(bad).is_empty(), "{bad}");
    }
}

#[test]
fn truncate_counts_utf16_units() {
    assert_eq!(truncate("abc", 3), "abc");
    assert_eq!(truncate("abcd", 3), "ab\u{2026}");
    // An emoji is two units: 4 units in all, cut at 2 (the pair whole).
    assert_eq!(truncate("a\u{1F600}b", 3), "a\u{2026}");
    assert_eq!(truncate("", 3), "");
}

#[test]
fn community_tags() {
    assert!(is_community_tag("community:m1"));
    assert!(is_community_tag("community-dm:d1"));
    assert!(!is_community_tag("sess/row-1"));
    assert!(!is_community_tag("/test-1-1"));
}

#[test]
fn the_cache_writes_follow_the_cache_helpers() {
    let a = msg("a", "help", "grace", "x", 1.);
    let mut cache: IndexMap<String, RoomCache> = IndexMap::new();
    // Append to a missing room: a fresh entry (`hasMore` true), persisted.
    let op = CacheOp::Append {
        slug: "help".into(),
        message: a.clone(),
    };
    assert!(op.apply(&mut cache));
    assert_eq!(
        cache["help"],
        RoomCache {
            messages: vec![a.clone()],
            pinned_id: None,
            has_more: true
        }
    );
    // The same id again: no write.
    assert!(!op.apply(&mut cache));
    cache.get_mut("help").unwrap().pinned_id = Some("a".into());
    // Deleted: body emptied, stamped, unpinned.
    let del = CacheOp::MarkDeleted {
        slug: "help".into(),
        id: "a".into(),
        at: 9.,
    };
    assert!(del.apply(&mut cache));
    let m = &cache["help"].messages[0];
    assert_eq!((m.body.as_str(), m.deleted_at), ("", Some(9.)));
    assert_eq!(cache["help"].pinned_id, None);
    // Already deleted, unknown id, unknown room: nothing.
    assert!(!del.apply(&mut cache));
    assert!(
        !CacheOp::MarkDeleted {
            slug: "help".into(),
            id: "zz".into(),
            at: 9.
        }
        .apply(&mut cache)
    );
    assert!(
        !CacheOp::MarkDeleted {
            slug: "nope".into(),
            id: "a".into(),
            at: 9.
        }
        .apply(&mut cache)
    );
    // An unpinned message's delete keeps another pin.
    let b = msg("b", "help", "grace", "y", 2.);
    CacheOp::Append {
        slug: "help".into(),
        message: b,
    }
    .apply(&mut cache);
    cache.get_mut("help").unwrap().pinned_id = Some("a".into());
    assert!(
        CacheOp::MarkDeleted {
            slug: "help".into(),
            id: "b".into(),
            at: 9.
        }
        .apply(&mut cache)
    );
    assert_eq!(cache["help"].pinned_id.as_deref(), Some("a"));
    // Replace: always a write.
    let entry = RoomCache {
        messages: vec![],
        pinned_id: None,
        has_more: false,
    };
    let rep = CacheOp::Replace {
        slug: "help".into(),
        entry: entry.clone(),
    };
    assert!(rep.apply(&mut cache));
    assert!(rep.apply(&mut cache));
    assert_eq!(cache["help"], entry);
}

#[test]
fn the_local_values_come_from_the_store_keys() {
    let l = NotifyLocal::read(|k| match k {
        "claudius.community.consent" => Some("yes".into()),
        "claudius.community.notifications.enabled" => Some("1".into()),
        "claudius.community.notifications.lastSeenByRoom" => Some("{}".into()),
        "claudius.community.notifications.lastSeen" => Some("5".into()),
        "claudius.community.nick" => Some("ada".into()),
        _ => None,
    });
    assert_eq!(
        l,
        NotifyLocal {
            consent: Some(Consent::Yes),
            enabled: Some("1".into()),
            last_seen: Some("{}".into()),
            legacy: Some("5".into()),
            nick: Some("ada".into()),
        }
    );
}

#[test]
fn an_unchanged_watermark_isnt_written_again() {
    let (mut n, _) = mount(local(Some(Consent::Yes), true, None));
    let out = n.set_viewing_room(Some("x".into()));
    assert!(stored(&out, LS_LAST_SEEN_BY_ROOM).is_some());
    // The same clock: `prev >= ts`, nothing stored.
    let out = n.set_viewing_room(Some("x".into()));
    assert!(stored(&out, LS_LAST_SEEN_BY_ROOM).is_none());
}

#[test]
fn a_watermark_out_of_f64_range_is_dropped_on_read() {
    // `JSON.parse` gives Infinity, `Number.isFinite` drops it.
    assert_eq!(
        read_watermarks(r#"{"a":1e400,"b":2}"#)
            .into_iter()
            .collect::<Vec<_>>(),
        [("b".to_owned(), 2.)]
    );
}

#[test]
fn only_a_dm_frame_counts() {
    let (mut n, out) = mount(local(Some(Consent::Yes), true, Some("ada")));
    let (s, _) = dm_stream(&out).unwrap();
    let other = json!({"type": "dm_deleted", "message": {
        "id": "d1", "fromNick": "grace", "toNick": "ada", "body": "x"}});
    assert!(n.reply(NotifyReply::DmStream(s, frame(other))).is_empty());
    assert_eq!(n.unread_count(), 0);
}
