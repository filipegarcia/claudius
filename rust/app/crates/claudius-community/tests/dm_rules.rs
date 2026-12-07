//! The direct messages' rules against the TS (U16b): the wire readers
//! (`lib/shared/community.ts`'s DM types as use-dms.ts reads them), the
//! request URLs, and the model: `useDMs`' effects (the conversation list,
//! the persisted peer, the thread's first page, the per-nick stream),
//! `setCurrentPeer`, `loadOlder`, the stream's frames, `sendDm` from the
//! thread (`DMThread.tsx`) and from `NewDMModal.tsx`, and how the room view
//! and a clicked nickname reach them (`CommunityChat.tsx`).

use bytes::Bytes;
use claudius_community::data::{read_dm_conversations, read_dm_older, read_dm_send};
use claudius_community::dms::{
    self, ConversationSummary, Dm, DmEvent, DmSent, EMPTY_BODY, INVALID_PEER, LS_CURRENT_PEER,
    NewDm, SELF_DM, conversations_of, dm_of, parse_dm_frame,
};
use claudius_community::page::{CommunityPage, Local, Reply, Req, StreamMsg};
use claudius_community::types::Consent;
use claudius_transport::Response;
use http::HeaderMap;
use serde_json::{Value, json};

const SERVER: &str = "https://chat.example.test";
const NOW: f64 = 1_796_572_800_000.;
const CLIENT: &str = "claudius/electron-darwin:1.2.3";

fn now() -> f64 {
    NOW
}

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: HeaderMap::new(),
        body: Bytes::from(body.to_owned()),
    }
}

fn dm(id: &str, from: &str, to: &str, at: f64) -> Dm {
    Dm {
        id: id.into(),
        from_nick: from.into(),
        to_nick: to.into(),
        body: format!("body-{id}"),
        created_at: at,
        deleted_at: None,
    }
}

fn frame(v: Value) -> StreamMsg {
    StreamMsg::Message(v.to_string())
}

// ---- the wire -----------------------------------------------------------------------

#[test]
fn a_dm_reads_as_leniently_as_the_cast() {
    let d = dm_of(&json!({
        "id": "x", "fromNick": "ada", "toNick": "linus", "body": "hi",
        "createdAt": 5, "deletedAt": null,
    }))
    .unwrap();
    assert_eq!(d, {
        let mut d = dm("x", "ada", "linus", 5.);
        d.body = "hi".into();
        d
    });
    assert!(!d.is_deleted());
    // Missing fields: empty strings, NaN time; a deletedAt number counts.
    let d = dm_of(&json!({"deletedAt": 0})).unwrap();
    assert_eq!((d.id.as_str(), d.from_nick.as_str()), ("", ""));
    assert!(d.created_at.is_nan() && d.is_deleted());
    assert!(dm_of(&json!("x")).is_none());
    // The wire order back.
    assert_eq!(
        dm("a", "b", "c", 1.).to_json().to_string(),
        r#"{"id":"a","fromNick":"b","toNick":"c","body":"body-a","createdAt":1.0,"deletedAt":null}"#
    );
}

#[test]
fn the_conversation_list_answer() {
    let v = json!({"conversations": [
        {"peerNick": "grace", "lastMessage": {"id": "1", "fromNick": "grace", "toNick": "me", "body": "yo", "createdAt": 2, "deletedAt": null}},
        {"peerNick": "ada"},
        7,
    ]});
    let list = conversations_of(&v).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].peer_nick, "grace");
    assert_eq!(list[0].last_message.body, "yo");
    // No lastMessage: an empty DM.
    assert_eq!(list[1].peer_nick, "ada");
    assert_eq!(list[1].last_message.body, "");
    // `if (data)`: a falsy body leaves the list; so does a non-array.
    assert!(conversations_of(&json!(null)).is_none());
    assert!(conversations_of(&json!(0)).is_none());
    assert!(conversations_of(&json!({})).is_none());
    assert!(conversations_of(&json!({"conversations": {}})).is_none());
    assert_eq!(
        conversations_of(&json!({"conversations": []})),
        Some(vec![])
    );
    // `if (!r.ok) return null`, and a JSON failure is the catch.
    assert!(read_dm_conversations(&res(500, r#"{"conversations":[]}"#)).is_none());
    assert!(read_dm_conversations(&res(200, "nope")).is_none());
    assert_eq!(
        read_dm_conversations(&res(200, r#"{"conversations":[]}"#)),
        Some(vec![])
    );
}

fn summary(body: &str, deleted_at: Option<f64>) -> ConversationSummary {
    let mut last = dm("1", "a", "b", 1.);
    last.body = body.into();
    last.deleted_at = deleted_at;
    ConversationSummary {
        peer_nick: "a".into(),
        last_message: last,
    }
}

#[test]
fn a_rows_preview() {
    assert_eq!(summary("hello", None).preview(), "hello");
    // `deletedAt ?` is truthiness: 0 (and NaN) aren't deleted.
    assert_eq!(summary("", Some(5.)).preview(), "(deleted)");
    assert_eq!(summary("kept", Some(0.)).preview(), "kept");
    assert_eq!(summary("kept", Some(f64::NAN)).preview(), "kept");
    // `preview || " "`, on one line.
    assert_eq!(summary("", None).preview(), " ");
    assert_eq!(summary("a\nb\tc", None).preview(), "a b c");
}

#[test]
fn the_streams_frames() {
    let m = json!({"id": "1", "fromNick": "ada", "toNick": "me", "body": "hi", "createdAt": 3, "deletedAt": null});
    match parse_dm_frame(&json!({"type": "dm", "message": m}).to_string()) {
        Some(DmEvent::Dm(d)) => assert_eq!((d.id.as_str(), d.body.as_str()), ("1", "hi")),
        o => panic!("{o:?}"),
    }
    assert_eq!(
        parse_dm_frame(r#"{"type":"dm_deleted","id":"1"}"#),
        Some(DmEvent::Deleted(Some("1".into())))
    );
    assert_eq!(
        parse_dm_frame(r#"{"type":"dm_deleted","id":1}"#),
        Some(DmEvent::Deleted(None))
    );
    assert_eq!(parse_dm_frame(r#"{"type":"hello"}"#), Some(DmEvent::Other));
    assert_eq!(parse_dm_frame("7"), Some(DmEvent::Other));
    // What the handler's `try` swallows.
    assert_eq!(parse_dm_frame("nope"), None);
    assert_eq!(parse_dm_frame("null"), None);
    assert_eq!(parse_dm_frame(r#"{"type":"dm"}"#), None);
    assert_eq!(
        parse_dm_frame(r#"{"type":"dm","message":{"id":"1","toNick":"me"}}"#),
        None
    );
    assert_eq!(
        parse_dm_frame(r#"{"type":"dm","message":{"id":"1","fromNick":"ada"}}"#),
        None
    );
}

#[test]
fn a_thread_page_and_a_send_are_read_as_the_hook_does() {
    // `j.error ?? \`HTTP ${r.status}\``.
    assert_eq!(
        read_dm_older(&res(400, r#"{"error":"bad before"}"#)),
        Err("bad before".into())
    );
    assert_eq!(read_dm_older(&res(502, "<html>")), Err("HTTP 502".into()));
    assert_eq!(
        read_dm_older(&res(200, r#"{"messages":[{"id":"a"}]}"#))
            .unwrap()
            .len(),
        1
    );
    assert!(read_dm_older(&res(200, r#"{}"#)).is_err());
    assert!(read_dm_older(&res(200, "nope")).is_err());
    assert_eq!(read_dm_send(&res(200, r#"{"ok":true}"#)), DmSent::Ok);
    assert_eq!(
        read_dm_send(&res(429, r#"{"error":"slow down"}"#)),
        DmSent::Failed("slow down".into())
    );
    assert_eq!(
        read_dm_send(&res(500, "")),
        DmSent::Failed("HTTP 500".into())
    );
}

#[test]
fn the_request_urls() {
    let enc_client = "claudius%2Felectron-darwin%3A1.2.3";
    assert_eq!(
        dms::url::conversations(SERVER, "ada lovelace", CLIENT),
        format!("{SERVER}/dms/conversations?for=ada%20lovelace&client={enc_client}")
    );
    assert_eq!(
        dms::url::conversation(SERVER, "ada", "li&nus", 1_796_572_800_000.5, CLIENT),
        format!(
            "{SERVER}/dms/conversation?for=ada&with=li%26nus&before=1796572800000.5&limit=50&client={enc_client}"
        )
    );
    assert_eq!(
        dms::url::stream(SERVER, "ada", CLIENT),
        format!("{SERVER}/dms/stream?for=ada&client={enc_client}")
    );
    assert_eq!(
        dms::url::send(SERVER, CLIENT),
        format!("{SERVER}/dms?client={enc_client}")
    );
    assert_eq!(
        dms::url::send_body("ada", "linus", "hi \"there\""),
        r#"{"from":"ada","to":"linus","body":"hi \"there\""}"#
    );
}

// ---- the model: mount and effects ------------------------------------------------------

fn local(nick: Option<&str>, peer: Option<&str>) -> Local {
    Local {
        consent: Some(Consent::Yes),
        nick: nick.map(str::to_owned),
        current_peer: peer.map(str::to_owned),
        ..Local::default()
    }
}

fn mount(l: Local) -> (CommunityPage, Vec<Req>) {
    CommunityPage::mount_with_clock(SERVER, l, now)
}

/// The DM requests among `out`, in order.
fn dm_reqs(out: &[Req]) -> Vec<Req> {
    out.iter()
        .filter(|r| {
            matches!(
                r,
                Req::DmConversations { .. }
                    | Req::DmOlder { .. }
                    | Req::DmSend { .. }
                    | Req::OpenDmStream { .. }
                    | Req::CloseDmStream
                    | Req::Store {
                        key: LS_CURRENT_PEER,
                        ..
                    }
            )
        })
        .cloned()
        .collect()
}

fn list_ticket(out: &[Req]) -> Option<u64> {
    out.iter().find_map(|r| match r {
        Req::DmConversations { ticket, .. } => Some(*ticket),
        _ => None,
    })
}

fn older_ticket(out: &[Req]) -> Option<(u64, f64)> {
    out.iter().find_map(|r| match r {
        Req::DmOlder { ticket, before, .. } => Some((*ticket, *before)),
        _ => None,
    })
}

fn dm_stream(out: &[Req]) -> Option<u64> {
    out.iter().rev().find_map(|r| match r {
        Req::OpenDmStream { stream, .. } => Some(*stream),
        _ => None,
    })
}

fn send_ticket(out: &[Req]) -> Option<u64> {
    out.iter().find_map(|r| match r {
        Req::DmSend { ticket, .. } => Some(*ticket),
        _ => None,
    })
}

fn store_peer(v: Option<&str>) -> Req {
    Req::Store {
        key: LS_CURRENT_PEER,
        value: v.map(str::to_owned),
    }
}

fn dms(p: &CommunityPage) -> &dms::Dms {
    p.dms().expect("the chat is mounted")
}

#[test]
fn the_stored_peer_reopens_its_thread_in_the_hooks_order() {
    let (p, out) = mount(local(Some("linus"), Some("grace")));
    let d = dm_reqs(&out);
    let (list, (older, before), stream) = (
        list_ticket(&d).unwrap(),
        older_ticket(&d).unwrap(),
        dm_stream(&d).unwrap(),
    );
    assert_eq!(
        d,
        [
            Req::DmConversations {
                ticket: list,
                nick: "linus".into()
            },
            store_peer(Some("grace")),
            Req::DmOlder {
                ticket: older,
                nick: "linus".into(),
                peer: "grace".into(),
                before
            },
            Req::OpenDmStream {
                stream,
                nick: "linus".into()
            },
        ]
    );
    // Nothing shown yet: `Date.now()` is the first page's bound.
    assert_eq!(before, NOW);
    let d = dms(&p);
    assert_eq!(d.current_peer.as_deref(), Some("grace"));
    assert!(d.thread.is_some() && d.loading_older && d.has_more && !d.connected);
    assert!(p.dms_configured());
}

#[test]
fn no_stored_peer_removes_the_key_and_shows_the_room() {
    let (p, out) = mount(local(Some("linus"), Some("")));
    let d = dm_reqs(&out);
    assert!(d.contains(&store_peer(None)));
    assert!(older_ticket(&d).is_none());
    assert!(dms(&p).current_peer.is_none() && dms(&p).thread.is_none());
    // `Local::read` takes the key.
    let l = Local::read(|k| (k == LS_CURRENT_PEER).then(|| "ada".to_owned()));
    assert_eq!(l.current_peer.as_deref(), Some("ada"));
}

#[test]
fn without_a_nick_nothing_goes_out_and_the_first_page_is_spent() {
    let (mut p, out) = mount(local(None, Some("grace")));
    // Not configured: no list, no stream, no page (loadOlder answers
    // "not configured"), but the peer counts as loaded.
    assert_eq!(dm_reqs(&out), [store_peer(Some("grace"))]);
    assert!(!p.dms_configured());
    assert!(dms(&p).thread.is_some());
    // The nick arrives: the list and the stream, and no first page (the
    // TS's autoLoadedFor already holds the peer).
    let out = p.set_nick("linus");
    let d = dm_reqs(&out);
    assert!(list_ticket(&d).is_some() && dm_stream(&d).is_some());
    assert!(older_ticket(&d).is_none());
    // "Load older messages" fetches it by hand.
    assert!(older_ticket(&p.load_older_dms()).is_some());
    // The "+" does nothing without a nick.
    let (mut p, _) = mount(local(None, None));
    p.open_new_dm();
    assert!(dms(&p).new_dm.is_none());
}

#[test]
fn the_conversation_list_and_its_refresh() {
    let (mut p, out) = mount(local(Some("linus"), None));
    let t = list_ticket(&out).unwrap();
    let rows = vec![summary("hi", None)];
    assert!(
        p.reply(Reply::DmConversations(t + 100, Some(rows.clone())))
            .is_empty()
    );
    assert!(
        dms(&p).conversations.is_empty(),
        "a stale answer is dropped"
    );
    p.reply(Reply::DmConversations(t, Some(rows.clone())));
    assert_eq!(dms(&p).conversations, rows);
    // A failed refetch keeps the list.
    let s = dm_stream(&out).unwrap();
    let out = p.reply(Reply::DmStream(
        s,
        frame(json!({"type": "dm", "message": dm("n1", "ada", "linus", 9.).to_json()})),
    ));
    let t2 = list_ticket(&out).expect("a DM refreshes the list");
    assert!(t2 > t);
    p.reply(Reply::DmConversations(t2, None));
    assert_eq!(dms(&p).conversations, rows);
    // The nick cleared ("change"): the list goes, the stream closes and
    // `connected` drops with its key.
    p.reply(Reply::DmStream(s, StreamMsg::Open));
    assert!(dms(&p).connected);
    let out = p.set_nick("");
    assert!(dm_reqs(&out).contains(&Req::CloseDmStream));
    assert!(dms(&p).conversations.is_empty());
    assert!(!dms(&p).stream_open() && !dms(&p).connected);
}

#[test]
fn opening_closing_and_switching_threads() {
    let (mut p, out) = mount(local(Some("linus"), None));
    let s0 = dm_stream(&out).unwrap();
    p.reply(Reply::DmStream(s0, StreamMsg::Open));
    assert!(dms(&p).connected);
    // A peer: stored, its first page, and the stream reopened (the TS's
    // effect depends on the peer); `connected` stays (its key is the nick).
    let out = p.open_dm(Some("grace".into()));
    let d = dm_reqs(&out);
    assert_eq!(d[0], store_peer(Some("grace")));
    let (t, before) = older_ticket(&d).unwrap();
    assert_eq!(before, NOW);
    let s1 = dm_stream(&d).unwrap();
    assert!(s1 != s0 && dms(&p).connected);
    assert_eq!(p.local.current_peer.as_deref(), Some("grace"));
    // The old stream's events are dropped.
    p.reply(Reply::DmStream(s0, StreamMsg::Error));
    assert!(dms(&p).connected);
    // The page: 2 (< 50) is the start.
    p.reply(Reply::DmOlder(
        t,
        Ok(vec![
            dm("a", "grace", "linus", 1.),
            dm("b", "linus", "grace", 2.),
        ]),
    ));
    let d = dms(&p);
    assert_eq!(d.messages.len(), 2);
    assert!(!d.has_more && !d.loading_older);
    // The thread's draft survives a switch to another peer.
    p.type_dm("half a thought");
    let out = p.open_dm(Some("ada".into()));
    let (t_ada, _) = older_ticket(&out).unwrap();
    let d = dms(&p);
    assert!(d.messages.is_empty() && d.has_more && d.loading_older);
    assert_eq!(d.thread.as_ref().unwrap().draft, "half a thought");
    // Back: the thread unmounts (its draft with it), the key is removed.
    let out = p.open_dm(None);
    assert_eq!(dm_reqs(&out)[0], store_peer(None));
    let d = dms(&p);
    assert!(d.thread.is_none() && d.current_peer.is_none() && !d.loading_older);
    // ada's page, late: dropped.
    p.reply(Reply::DmOlder(t_ada, Ok(vec![dm("x", "ada", "linus", 1.)])));
    assert!(dms(&p).messages.is_empty());
    // Opening ada again loads again (back reset autoLoadedFor).
    assert!(older_ticket(&p.open_dm(Some("ada".into()))).is_some());
}

#[test]
fn clicking_the_open_peer_again_empties_the_thread() {
    let (mut p, _) = mount(local(Some("linus"), None));
    let out = p.open_dm(Some("grace".into()));
    let (t, _) = older_ticket(&out).unwrap();
    p.reply(Reply::DmOlder(t, Ok(vec![dm("a", "grace", "linus", 1.)])));
    assert_eq!(dms(&p).messages.len(), 1);
    // The TS's setCurrentPeer resets the thread; the first-page effect
    // sees the same peer and doesn't run again.
    let out = p.open_dm(Some("grace".into()));
    assert!(older_ticket(&out).is_none() && dm_stream(&out).is_none());
    let d = dms(&p);
    assert!(d.messages.is_empty() && d.has_more);
    // A differently cased nick is another peer for the effect.
    assert!(older_ticket(&p.open_dm(Some("Grace".into()))).is_some());
}

#[test]
fn a_row_without_a_peer_opens_no_thread() {
    let (mut p, out) = mount(local(Some("linus"), Some("grace")));
    let s0 = dm_stream(&out).unwrap();
    // `setCurrentPeer("")`: falsy, so the key is removed, no DMThread, no
    // page; the stream still reopens (its effect depends on the peer).
    let out = p.open_dm(Some(String::new()));
    let d = dm_reqs(&out);
    assert_eq!(d[0], store_peer(None));
    assert!(older_ticket(&d).is_none());
    let s1 = dm_stream(&d).unwrap();
    assert!(s1 != s0);
    let dd = dms(&p);
    assert!(dd.thread.is_none() && dd.current_peer.as_deref() == Some(""));
    assert!(p.load_older_dms().is_empty());
    // A DM between empty nicks doesn't land in it (`currentPeer && …`).
    p.reply(Reply::DmStream(
        s1,
        frame(json!({"type": "dm", "message": dm("e", "", "linus", 3.).to_json()})),
    ));
    assert!(dms(&p).messages.is_empty());
    // grace again: her first page (back to falsy reset autoLoadedFor).
    assert!(older_ticket(&p.open_dm(Some("grace".into()))).is_some());
}

#[test]
fn load_older_pages_back_from_the_oldest() {
    let (mut p, _) = mount(local(Some("linus"), None));
    let out = p.open_dm(Some("grace".into()));
    let (t, _) = older_ticket(&out).unwrap();
    // Once at a time.
    assert!(p.load_older_dms().is_empty());
    let page: Vec<Dm> = (0..50)
        .map(|i| dm(&format!("m{i}"), "grace", "linus", 100. + i as f64))
        .collect();
    p.reply(Reply::DmOlder(t, Ok(page)));
    assert!(dms(&p).has_more, "a full page: maybe more");
    let out = p.load_older_dms();
    let (t2, before) = older_ticket(&out).unwrap();
    assert_eq!(before, 100.);
    // Overlap is dropped; the count before dedupe decides `hasMore`.
    let mut page2 = vec![dm("o1", "grace", "linus", 50.)];
    page2.push(dm("m0", "grace", "linus", 100.));
    p.reply(Reply::DmOlder(t2, Ok(page2)));
    let d = dms(&p);
    assert_eq!(d.messages.len(), 51);
    assert_eq!(d.messages[0].id, "o1");
    assert!(!d.has_more);
    // No more: nothing to load.
    assert!(p.load_older_dms().is_empty());
}

#[test]
fn a_failed_page_changes_nothing_but_the_spinner() {
    let (mut p, _) = mount(local(Some("linus"), None));
    let out = p.open_dm(Some("grace".into()));
    let (t, _) = older_ticket(&out).unwrap();
    p.reply(Reply::DmOlder(t, Err("HTTP 502".into())));
    let d = dms(&p);
    assert!(d.messages.is_empty() && d.has_more && !d.loading_older);
    // A shown DM without a time pages from now.
    let (t, _) = older_ticket(&p.load_older_dms()).unwrap();
    let mut m = dm("a", "grace", "linus", 0.);
    m.created_at = f64::NAN;
    p.reply(Reply::DmOlder(t, Ok(vec![m; 50])));
    assert_eq!(older_ticket(&p.load_older_dms()).unwrap().1, NOW);
}

#[test]
fn the_streams_dms_land_in_the_open_thread() {
    let (mut p, _) = mount(local(Some("linus"), None));
    let out = p.open_dm(Some("Grace".into()));
    let s = dm_stream(&out).unwrap();
    let (t, _) = older_ticket(&out).unwrap();
    p.reply(Reply::DmOlder(t, Ok(vec![])));
    let push = |p: &mut CommunityPage, m: Dm| {
        p.reply(Reply::DmStream(
            s,
            frame(json!({"type": "dm", "message": m.to_json()})),
        ))
    };
    // From the peer (any case): appended, and the list refreshes.
    let out = push(&mut p, dm("1", "grace", "LINUS", 10.));
    assert!(list_ticket(&out).is_some());
    // Our own echo to the peer: its peer is `toNick`.
    push(&mut p, dm("2", "Linus", "grace", 11.));
    // Another peer: not here, the list still refreshes.
    let out = push(&mut p, dm("3", "ada", "linus", 12.));
    assert!(list_ticket(&out).is_some());
    // The same id again: not doubled.
    push(&mut p, dm("1", "grace", "linus", 10.));
    let ids: Vec<String> = dms(&p).messages.iter().map(|m| m.id.clone()).collect();
    assert_eq!(ids, ["1", "2"]);
    // A deletion blanks the body and stamps the time once.
    p.reply(Reply::DmStream(
        s,
        frame(json!({"type": "dm_deleted", "id": "2"})),
    ));
    let m = &dms(&p).messages[1];
    assert_eq!((m.body.as_str(), m.deleted_at), ("", Some(NOW)));
    // One already deleted keeps its time (`x.deletedAt ?? Date.now()`).
    let mut gone = dm("4", "grace", "linus", 13.);
    gone.deleted_at = Some(5.);
    push(&mut p, gone);
    p.reply(Reply::DmStream(
        s,
        frame(json!({"type": "dm_deleted", "id": "4"})),
    ));
    assert_eq!(dms(&p).messages[2].deleted_at, Some(5.));
    // Garbage and other types: nothing.
    assert!(p.reply(Reply::DmStream(s, frame(json!(null)))).is_empty());
    assert!(
        p.reply(Reply::DmStream(s, StreamMsg::Message("{".into())))
            .is_empty()
    );
    p.reply(Reply::DmStream(s, StreamMsg::Error));
    assert!(!dms(&p).connected);
}

#[test]
fn unread_counts_are_read_by_lowercased_peer() {
    let (mut p, _) = mount(local(Some("linus"), None));
    p.chat
        .as_mut()
        .unwrap()
        .dms
        .unread_by_peer
        .insert("grace".into(), 3);
    assert_eq!(dms(&p).unread("Grace"), 3);
    assert_eq!(dms(&p).unread("ada"), 0);
    assert!(!dms(&p).is_current("grace"));
}

// ---- the thread's composer ---------------------------------------------------------------

fn thread(peer: &str) -> CommunityPage {
    let (mut p, _) = mount(local(Some("linus"), None));
    p.open_dm(Some(peer.into()));
    p
}

#[test]
fn the_thread_sends_the_trimmed_draft() {
    let mut p = thread("grace");
    assert_eq!(p.dm_placeholder(), "Message @grace\u{2026}");
    assert!(p.dm_send_disabled());
    assert!(p.send_dm().is_empty(), "nothing to send");
    p.type_dm("  hey you \n");
    assert!(!p.dm_send_disabled());
    let out = p.send_dm();
    let t = send_ticket(&out).unwrap();
    assert_eq!(
        out,
        [Req::DmSend {
            ticket: t,
            from: "linus".into(),
            to: "grace".into(),
            body: "hey you".into()
        }]
    );
    let th = dms(&p).thread.clone().unwrap();
    assert!(th.sending && th.send_err.is_none());
    assert!(p.dm_send_disabled());
    // Not twice at once.
    assert!(p.send_dm().is_empty());
    // Typing meanwhile is cleared too (`setDraft("")`).
    p.type_dm("more");
    p.reply(Reply::DmSent(t, DmSent::Ok));
    let th = dms(&p).thread.clone().unwrap();
    assert!(!th.sending && th.draft.is_empty());
}

#[test]
fn a_failed_send_keeps_the_draft_and_a_rejected_one_stays_sending() {
    let mut p = thread("grace");
    p.type_dm("hi");
    let t = send_ticket(&p.send_dm()).unwrap();
    p.reply(Reply::DmSent(t, DmSent::Failed("slow down".into())));
    let th = dms(&p).thread.clone().unwrap();
    assert_eq!(th.send_err.as_deref(), Some("slow down"));
    assert!(!th.sending);
    assert_eq!(th.draft, "hi");
    // Typing keeps the error; the next send clears it.
    p.type_dm("hi again");
    assert!(dms(&p).thread.as_ref().unwrap().send_err.is_some());
    let t = send_ticket(&p.send_dm()).unwrap();
    assert!(dms(&p).thread.as_ref().unwrap().send_err.is_none());
    // The fetch rejects: `setSending(false)` never runs.
    p.reply(Reply::DmSent(t, DmSent::Rejected));
    assert!(dms(&p).thread.as_ref().unwrap().sending);
    assert!(p.send_dm().is_empty() && p.dm_send_disabled());
    // A remounted thread starts over.
    p.open_dm(None);
    p.open_dm(Some("grace".into()));
    assert_eq!(dms(&p).thread, Some(Default::default()));
}

#[test]
fn a_send_settling_after_the_thread_closed_is_dropped() {
    let mut p = thread("grace");
    p.type_dm("hi");
    let t = send_ticket(&p.send_dm()).unwrap();
    p.open_dm(None);
    p.open_dm(Some("grace".into()));
    p.type_dm("new draft");
    p.reply(Reply::DmSent(t, DmSent::Ok));
    assert_eq!(dms(&p).thread.as_ref().unwrap().draft, "new draft");
}

// ---- the New DM modal ----------------------------------------------------------------------

fn modal(p: &CommunityPage) -> NewDm {
    dms(p).new_dm.clone().expect("the modal is open")
}

#[test]
fn the_modal_checks_in_the_tss_order() {
    let (mut p, _) = mount(local(Some("Linus"), None));
    p.open_new_dm();
    assert_eq!(
        modal(&p),
        NewDm {
            instance: 1,
            ..NewDm::default()
        }
    );
    assert!(modal(&p).send_disabled());
    let mut check = |peer: &str, body: &str| {
        p.type_new_dm_peer(peer);
        p.type_new_dm_body(body);
        assert!(p.submit_new_dm().is_empty());
        modal(&p).err
    };
    assert_eq!(check("", "hi").as_deref(), Some(INVALID_PEER));
    assert_eq!(check("Admin", "hi").as_deref(), Some(INVALID_PEER));
    assert_eq!(
        check("way-too-long-a-nickname", "hi").as_deref(),
        Some(INVALID_PEER)
    );
    assert_eq!(check("bad nick", "").as_deref(), Some(INVALID_PEER));
    assert_eq!(check(" grace ", "  ").as_deref(), Some(EMPTY_BODY));
    assert_eq!(check("linus", "hi").as_deref(), Some(SELF_DM));
    // Typing doesn't clear the error.
    p.type_new_dm_peer("grace");
    assert_eq!(modal(&p).err.as_deref(), Some(SELF_DM));
    assert!(!modal(&p).send_disabled());
}

#[test]
fn a_sent_new_dm_closes_the_modal_and_opens_its_thread() {
    let (mut p, _) = mount(local(Some("linus"), None));
    p.open_new_dm();
    p.type_new_dm_peer("  grace ");
    p.type_new_dm_body(" first! ");
    let out = p.submit_new_dm();
    let t = send_ticket(&out).unwrap();
    assert_eq!(
        out,
        [Req::DmSend {
            ticket: t,
            from: "linus".into(),
            to: "grace".into(),
            body: "first!".into()
        }]
    );
    assert!(modal(&p).busy && modal(&p).send_disabled());
    assert!(p.submit_new_dm().is_empty(), "busy");
    let out = p.reply(Reply::DmSent(t, DmSent::Ok));
    assert!(dms(&p).new_dm.is_none());
    assert_eq!(dms(&p).current_peer.as_deref(), Some("grace"));
    assert!(dm_reqs(&out).contains(&store_peer(Some("grace"))));
    assert!(older_ticket(&out).is_some());
}

#[test]
fn a_failed_new_dm_shows_its_error_and_a_rejected_one_stays_busy() {
    let (mut p, _) = mount(local(Some("linus"), None));
    p.open_new_dm();
    p.type_new_dm_peer("grace");
    p.type_new_dm_body("hi");
    let t = send_ticket(&p.submit_new_dm()).unwrap();
    p.reply(Reply::DmSent(t, DmSent::Failed("nick banned".into())));
    let m = modal(&p);
    assert_eq!((m.busy, m.err.as_deref()), (false, Some("nick banned")));
    let t = send_ticket(&p.submit_new_dm()).unwrap();
    assert!(modal(&p).err.is_none());
    p.reply(Reply::DmSent(t, DmSent::Rejected));
    assert!(modal(&p).busy);
    assert!(dms(&p).current_peer.is_none());
}

#[test]
fn a_new_dm_settling_after_a_close() {
    let (mut p, _) = mount(local(Some("linus"), None));
    // Failed after a close and a reopen: the new modal isn't touched.
    p.open_new_dm();
    p.type_new_dm_peer("grace");
    p.type_new_dm_body("hi");
    let t = send_ticket(&p.submit_new_dm()).unwrap();
    p.close_new_dm();
    assert!(dms(&p).new_dm.is_none());
    p.open_new_dm();
    assert_eq!(modal(&p).instance, 2);
    p.reply(Reply::DmSent(t, DmSent::Failed("nope".into())));
    assert_eq!(modal(&p).err, None);
    // Sent after a close and a reopen: `onSent` closes the open one and
    // opens the thread.
    p.type_new_dm_peer("ada");
    p.type_new_dm_body("yo");
    let t = send_ticket(&p.submit_new_dm()).unwrap();
    p.close_new_dm();
    p.open_new_dm();
    p.reply(Reply::DmSent(t, DmSent::Ok));
    assert!(dms(&p).new_dm.is_none());
    assert_eq!(dms(&p).current_peer.as_deref(), Some("ada"));
}

// ---- the room view ------------------------------------------------------------------------

#[test]
fn a_clicked_nickname_opens_its_thread() {
    let (mut p, _) = mount(local(Some("linus"), None));
    assert_eq!(p.select_nick("  grace "), Some("grace".into()));
    assert_eq!(p.select_nick("LINUS"), None);
    assert_eq!(p.select_nick("  "), None);
    let t = p.select_nick("grace").unwrap();
    p.open_dm(Some(t));
    assert_eq!(dms(&p).current_peer.as_deref(), Some("grace"));
}

#[test]
fn a_room_click_closes_the_thread() {
    let (mut p, _) = mount(local(Some("linus"), Some("grace")));
    // The current room too (the TS closes the DM, then the room no-ops).
    let out = p.select_room("general");
    assert!(dm_reqs(&out).contains(&store_peer(None)));
    assert!(dms(&p).current_peer.is_none());
    // Another room.
    p.open_dm(Some("grace".into()));
    p.select_room("help");
    assert!(dms(&p).current_peer.is_none());
    assert_eq!(p.chat.as_ref().unwrap().current_room, "help");
    assert_eq!(p.local.current_room.as_deref(), Some("help"));
}

#[test]
fn unmounting_closes_the_dm_stream() {
    let (mut p, _) = mount(local(Some("linus"), None));
    assert!(p.unmount().contains(&Req::CloseDmStream));
    // Opting out unmounts too.
    let (mut p, _) = mount(local(Some("linus"), None));
    assert!(p.decline().contains(&Req::CloseDmStream));
    assert!(p.dms().is_none());
}

#[test]
fn not_configured_sends_are_refused_at_once() {
    // An empty server URL: the chat shows "not configured", but the
    // model's sendDm still answers its refusal.
    let (mut p, _) = CommunityPage::mount("", local(Some("linus"), Some("grace")));
    p.type_dm("hi");
    assert!(p.send_dm().is_empty());
    let th = dms(&p).thread.clone().unwrap();
    assert_eq!(th.send_err.as_deref(), Some(dms::NOT_CONFIGURED));
    assert!(!th.sending);
}
