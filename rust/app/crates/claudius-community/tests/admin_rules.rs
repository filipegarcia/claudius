//! The AdminPanel's rules (U16d) against `AdminPanel.tsx` and the hook's
//! admin calls (`use-community.ts:667-850`): when it mounts and what it
//! fetches, the refresh (the triggers, the room select, the hook's value),
//! every action's request (method, path, JSON body and key order), the
//! answers (busy, errors, cleared fields), the three confirms, the field
//! rules (the slug, the keep clamp, the caps) and the formatting helpers.

use bytes::Bytes;
use chrono::FixedOffset;
use claudius_community::admin::{
    self, AdminAnswer, BanKind, ChannelMember, Field, RoomOp, SLUG_ERROR, bans_of, disabled_note,
    format_relative, keep_input, locale_string, members_of, purged_note, room_name, slug_input,
    slug_valid, stats_label, stats_title, words_of,
};
use claudius_community::data;
use claudius_community::page::{CommunityPage, Dialog, Local, Reply, Req, StreamMsg};
use claudius_community::types::{CommunityState, Consent, Room};
use claudius_transport::Response;
use http::HeaderMap;
use serde_json::{Value, json};

const SERVER: &str = "https://chat.example.test";
const NOW: f64 = 1_796_572_800_000.;

fn now() -> f64 {
    NOW
}

fn room(slug: &str, name: &str) -> Room {
    Room {
        slug: slug.into(),
        name: Some(name.into()),
        description: None,
    }
}

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: HeaderMap::new(),
        body: Bytes::from(body.to_owned()),
    }
}

/// A panel request: `(ticket, method, path, body)`.
type Call = (u64, &'static str, String, Option<Value>);

fn calls(out: &[Req]) -> Vec<Call> {
    out.iter()
        .filter_map(|r| match r {
            Req::Panel {
                ticket,
                method,
                path,
                body,
            } => Some((*ticket, *method, path.clone(), body.clone())),
            _ => None,
        })
        .collect()
}

fn one(out: &[Req]) -> Call {
    let c = calls(out);
    assert_eq!(c.len(), 1, "{out:?}");
    c.into_iter().next().unwrap()
}

/// The page opted in as `ada`, an admin, the rooms in (the panel closed).
fn admin_page() -> CommunityPage {
    let (mut p, out) = CommunityPage::mount_with_clock(
        SERVER,
        Local {
            consent: Some(Consent::Yes),
            nick: Some("ada".into()),
            ..Local::default()
        },
        now,
    );
    let rooms = out
        .iter()
        .find_map(|r| match r {
            Req::Rooms { ticket } => Some(*ticket),
            _ => None,
        })
        .unwrap();
    p.reply(Reply::AdminCheck(true));
    p.reply(Reply::Rooms(
        rooms,
        Ok(vec![room("general", "#general"), room("help me", "#help")]),
    ));
    p
}

/// [`admin_page`] with the panel open: its three fetches' tickets.
fn open_panel() -> (CommunityPage, [u64; 3]) {
    let mut p = admin_page();
    assert!(p.panel_effects().is_empty(), "closed: nothing");
    p.toggle_admin();
    let out = p.panel_effects();
    let c = calls(&out);
    assert_eq!(
        c.iter()
            .map(|(_, m, path, b)| (*m, path.as_str(), b.clone()))
            .collect::<Vec<_>>(),
        [
            ("GET", "/bans", None),
            ("GET", "/banned-words", None),
            ("GET", "/rooms/general/members", None),
        ]
    );
    (p, [c[0].0, c[1].0, c[2].0])
}

fn panel(p: &CommunityPage) -> &admin::AdminPanel {
    p.chat.as_ref().unwrap().panel.as_ref().unwrap()
}

fn ok(v: Value) -> AdminAnswer {
    AdminAnswer::Ok(v)
}

// ---- mount, lists, refresh ------------------------------------------------------

#[test]
fn the_panel_mounts_for_an_admin_with_the_shield_on() {
    let (mut p, [bans, words, members]) = open_panel();
    // Mounted: the defaults (AdminPanel.tsx:57-110), members loading.
    let a = panel(&p);
    assert_eq!(a.announce_room, "general");
    assert!(a.ban_purge);
    assert_eq!(a.ban_kind, BanKind::Nick);
    assert_eq!(a.compact_keep, 100.);
    assert_eq!(a.value(Field::Keep), "100");
    assert!(a.members_busy);
    assert_eq!(
        (a.bans.as_ref(), a.words.as_ref(), a.members.as_ref()),
        (None, None, None)
    );
    // Nothing changed: no new fetch.
    assert!(p.panel_effects().is_empty());
    p.reply(Reply::Panel(
        bans,
        ok(json!({"bans": [
            {"id": 3, "kind": "nick", "value": "troll", "reason": "spam", "createdAt": 1},
            {"id": 4, "kind": "ip", "value": "1.2.3.4", "reason": "", "createdAt": 2},
        ]})),
    ));
    p.reply(Reply::Panel(
        words,
        ok(json!({"words": [{"word": "crypto", "addedAt": 1}]})),
    ));
    p.reply(Reply::Panel(
        members,
        ok(json!({"members": [
            {"nick": "bob", "online": true, "messageCount": 0, "firstSeen": null, "lastSeen": null},
        ]})),
    ));
    let a = panel(&p);
    assert_eq!(a.bans.as_ref().unwrap().len(), 2);
    assert_eq!(a.bans.as_ref().unwrap()[0].id, "3");
    assert_eq!(a.bans.as_ref().unwrap()[0].reason.as_deref(), Some("spam"));
    // `{b.reason && ...}`: an empty reason isn't shown.
    assert_eq!(a.bans.as_ref().unwrap()[1].reason, None);
    assert_eq!(a.words.as_ref().unwrap()[0].word, "crypto");
    assert!(a.members.as_ref().unwrap()[0].is_lurker());
    assert!(!a.members_busy);
    // The X closes it: unmounted, answers in flight dropped.
    let out = p.panel_close();
    assert!(out.is_empty());
    assert!(p.chat.as_ref().unwrap().panel.is_none());
    assert!(!p.chat.as_ref().unwrap().admin_open);
    assert!(p.reply(Reply::Panel(bans, ok(json!({})))).is_empty());
    // Opened again: a fresh panel, fetching again.
    p.toggle_admin();
    let again = calls(&p.panel_effects());
    assert_eq!(again.len(), 3);
    assert!(again[0].0 > members);
    assert_eq!(panel(&p).bans, None);
}

#[test]
fn not_an_admin_mounts_no_panel() {
    let (mut p, _) = CommunityPage::mount_with_clock(
        SERVER,
        Local {
            consent: Some(Consent::Yes),
            nick: Some("ada".into()),
            ..Local::default()
        },
        now,
    );
    p.toggle_admin();
    assert!(p.panel_effects().is_empty());
    assert!(p.chat.as_ref().unwrap().panel.is_none());
    // The panel's actions do nothing without it.
    assert!(p.panel_announce().is_empty());
    assert!(p.panel_enable().is_empty());
    p.panel_ask_disable();
    assert_eq!(p.chat.as_ref().unwrap().dialog, None);
}

#[test]
fn the_lists_read_like_list_bans() {
    let (mut p, [bans, words, members]) = open_panel();
    // Not ok: `[]`.
    p.reply(Reply::Panel(bans, AdminAnswer::Failed("HTTP 500".into())));
    // Ok without the array: `data?.words ?? []`.
    p.reply(Reply::Panel(words, ok(json!({"words": "nope"}))));
    // Rejected: the list stays unset, the members stay loading.
    p.reply(Reply::Panel(members, AdminAnswer::Rejected));
    let a = panel(&p);
    assert_eq!(a.bans, Some(vec![]));
    assert_eq!(a.words, Some(vec![]));
    assert_eq!(a.members, None);
    assert!(a.members_busy);
    // A refresh while loading: disabled.
    assert!(p.panel_refresh_members().is_empty());
}

#[test]
fn a_change_of_the_hooks_value_fetches_all_three_again() {
    let (mut p, [bans, _, members]) = open_panel();
    let out = p.reply(Reply::Stream(9999, StreamMsg::Open));
    assert!(out.is_empty(), "another stream's event: no change");
    assert!(p.panel_effects().is_empty());
    // The kill switch flips through the stream: the hook's value changed.
    p.chat.as_mut().unwrap().community_state = CommunityState {
        enabled: false,
        reason: Some("maintenance".into()),
    };
    let again = calls(&p.panel_effects());
    assert_eq!(
        again.iter().map(|c| c.2.as_str()).collect::<Vec<_>>(),
        ["/bans", "/banned-words", "/rooms/general/members"]
    );
    // The first fetches' answers are stale now (their effect was cleaned
    // up): ignored, the members still loading.
    p.reply(Reply::Panel(bans, ok(json!({"bans": [{"id": 1}]}))));
    p.reply(Reply::Panel(members, ok(json!({"members": []}))));
    assert_eq!(panel(&p).bans, None);
    assert!(panel(&p).members_busy);
    p.reply(Reply::Panel(again[2].0, ok(json!({"members": []}))));
    assert_eq!(panel(&p).members, Some(vec![]));
    assert!(!panel(&p).members_busy);
}

#[test]
fn each_presence_answer_counts_as_a_change() {
    let (mut p, _) = open_panel();
    let out = p.select_room("help me");
    let poll = out
        .iter()
        .find_map(|r| match r {
            Req::StartPresence { poll, .. } => Some(*poll),
            _ => None,
        })
        .unwrap();
    // (the room switch itself changed the value)
    assert_eq!(calls(&p.panel_effects()).len(), 3);
    p.reply(Reply::Presence(poll, Some(vec!["bob".into()])));
    assert_eq!(calls(&p.panel_effects()).len(), 3);
    // The same nicks again: a new array, a new value.
    p.reply(Reply::Presence(poll, Some(vec!["bob".into()])));
    assert_eq!(calls(&p.panel_effects()).len(), 3);
    // A failed poll sets nothing.
    p.reply(Reply::Presence(poll, None));
    assert!(p.panel_effects().is_empty());
}

#[test]
fn the_room_select_refetches_the_members() {
    let (mut p, _) = open_panel();
    assert!(p.panel_pick_room("general").is_empty(), "same room");
    let (_, m, path, body) = one(&p.panel_pick_room("help me"));
    assert_eq!(
        (m, path.as_str(), body),
        ("GET", "/rooms/help%20me/members", None)
    );
    assert_eq!(panel(&p).announce_room, "help me");
    assert!(panel(&p).members_busy);
    // The refresh button: the same fetch, not while loading.
    assert!(p.panel_refresh_members().is_empty());
}

// ---- actions ---------------------------------------------------------------------

#[test]
fn announce_posts_as_admin_to_the_selected_room() {
    let (mut p, _) = open_panel();
    p.panel_type(Field::AnnounceBody, "   ");
    assert!(panel(&p).announce_disabled());
    assert!(p.panel_announce().is_empty());
    p.panel_pick_room("help me");
    p.panel_type(Field::AnnounceBody, "  Maintenance at 5  ");
    assert!(!panel(&p).announce_disabled());
    let (t, m, path, body) = one(&p.panel_announce());
    assert_eq!((m, path.as_str()), ("POST", "/messages"));
    assert_eq!(
        claudius_agent::js::stringify(&body.unwrap()),
        r#"{"roomSlug":"help me","body":"Maintenance at 5"}"#
    );
    assert!(panel(&p).announce_busy);
    assert!(panel(&p).announce_disabled());
    p.reply(Reply::Panel(t, ok(json!({}))));
    assert!(!panel(&p).announce_busy);
    assert_eq!(panel(&p).announce_body, "");
    // A failure keeps the text and shows the error.
    p.panel_type(Field::AnnounceBody, "again");
    let (t, ..) = one(&p.panel_announce());
    p.reply(Reply::Panel(
        t,
        AdminAnswer::Failed("room not found".into()),
    ));
    assert_eq!(panel(&p).announce_err.as_deref(), Some("room not found"));
    assert_eq!(panel(&p).announce_body, "again");
    // The next try clears the error; a rejected fetch leaves it busy.
    let (t, ..) = one(&p.panel_announce());
    assert_eq!(panel(&p).announce_err, None);
    p.reply(Reply::Panel(t, AdminAnswer::Rejected));
    assert!(panel(&p).announce_busy);
}

#[test]
fn a_ban_sends_the_kind_value_reason_and_purge() {
    let (mut p, _) = open_panel();
    assert!(panel(&p).ban_disabled());
    assert!(p.panel_add_ban().is_empty());
    p.panel_type(Field::BanValue, "  Troll  ");
    p.panel_type(Field::BanReason, "   ");
    let (t, m, path, body) = one(&p.panel_add_ban());
    assert_eq!((m, path.as_str()), ("POST", "/bans"));
    // `reason: undefined` drops out.
    assert_eq!(
        claudius_agent::js::stringify(&body.unwrap()),
        r#"{"kind":"nick","value":"Troll","purgeMessages":true}"#
    );
    assert!(panel(&p).ban_busy);
    let out = p.reply(Reply::Panel(t, ok(json!({"ok": true, "purgedCount": 3}))));
    // Then the bans again (`refreshBans`).
    let (_, m, path, _) = one(&out);
    assert_eq!((m, path.as_str()), ("GET", "/bans"));
    let a = panel(&p);
    assert!(!a.ban_busy);
    assert_eq!((a.ban_value.as_str(), a.ban_reason.as_str()), ("", ""));
    assert_eq!(
        a.purged_note().as_deref(),
        Some("Ban added; purged 3 previous messages.")
    );
    // An IP ban with a reason, no purge; no count answered: `?? 0`.
    p.panel_ban_kind(BanKind::Ip);
    p.panel_toggle_purge();
    p.panel_type(Field::BanValue, "1.2.3.4");
    p.panel_type(Field::BanReason, " abuse ");
    let (t, _, _, body) = one(&p.panel_add_ban());
    assert_eq!(panel(&p).purged_note(), None, "cleared while banning");
    assert_eq!(
        claudius_agent::js::stringify(&body.unwrap()),
        r#"{"kind":"ip","value":"1.2.3.4","reason":"abuse","purgeMessages":false}"#
    );
    p.reply(Reply::Panel(t, ok(json!({"ok": true}))));
    assert_eq!(
        panel(&p).purged_note().as_deref(),
        Some("Ban added. No prior messages to purge.")
    );
    // A failure: the error, no note, the fields kept.
    p.panel_type(Field::BanValue, "eve");
    let (t, ..) = one(&p.panel_add_ban());
    let out = p.reply(Reply::Panel(
        t,
        AdminAnswer::Failed("already banned".into()),
    ));
    assert!(out.is_empty());
    let a = panel(&p);
    assert_eq!(a.ban_err.as_deref(), Some("already banned"));
    assert_eq!(a.purged_note(), None);
    assert_eq!(a.ban_value, "eve");
}

#[test]
fn lifting_a_ban_refetches_on_success_only() {
    let (mut p, _) = open_panel();
    let (t, m, path, body) = one(&p.panel_lift_ban("7"));
    assert_eq!((m, path.as_str(), body), ("DELETE", "/bans/7", None));
    let (_, _, path, _) = one(&p.reply(Reply::Panel(t, ok(json!({})))));
    assert_eq!(path, "/bans");
    let (t, ..) = one(&p.panel_lift_ban("8"));
    assert!(
        p.reply(Reply::Panel(t, AdminAnswer::Failed("x".into())))
            .is_empty()
    );
    assert_eq!(panel(&p).ban_err, None, "no error shown");
}

#[test]
fn the_kill_switch_confirms_before_disabling() {
    let (mut p, _) = open_panel();
    p.panel_type(Field::KillReason, "  upgrading  ");
    p.panel_ask_disable();
    let d = p.chat.as_ref().unwrap().dialog.clone().unwrap();
    assert_eq!(d, Dialog::Disable);
    assert_eq!(
        d.message(),
        "Disable the community for ALL connected users? They'll see an offline overlay until you re-enable."
    );
    // Cancel: nothing.
    assert!(p.answer_dialog(false).is_empty());
    assert!(!panel(&p).kill_busy);
    p.panel_ask_disable();
    let (t, m, path, body) = one(&p.answer_dialog(true));
    assert_eq!((m, path.as_str()), ("POST", "/community/disable"));
    assert_eq!(body, Some(json!({"reason": "upgrading"})));
    assert!(panel(&p).kill_busy);
    p.reply(Reply::Panel(t, ok(json!({}))));
    assert!(!panel(&p).kill_busy);
    assert_eq!(panel(&p).kill_reason, "");
    // No reason: no body.
    p.panel_ask_disable();
    let (t, _, _, body) = one(&p.answer_dialog(true));
    assert_eq!(body, None);
    p.reply(Reply::Panel(t, AdminAnswer::Failed("HTTP 502".into())));
    assert_eq!(panel(&p).kill_err.as_deref(), Some("HTTP 502"));
    // Enable: no confirm, clears the error first.
    let (t, m, path, body) = one(&p.panel_enable());
    assert_eq!(
        (m, path.as_str(), body),
        ("POST", "/community/enable", None)
    );
    assert_eq!(panel(&p).kill_err, None);
    assert!(panel(&p).kill_busy);
    p.reply(Reply::Panel(t, AdminAnswer::Failed("nope".into())));
    assert!(!panel(&p).kill_busy);
    assert_eq!(panel(&p).kill_err.as_deref(), Some("nope"));
    // The reason's `maxLength={200}` (UTF-16 units).
    p.panel_type(Field::KillReason, &"é".repeat(250));
    assert_eq!(panel(&p).kill_reason.chars().count(), 200);
}

#[test]
fn banned_words_add_on_the_button_or_enter_and_remove() {
    let (mut p, _) = open_panel();
    assert!(panel(&p).word_disabled());
    assert!(p.panel_word_enter().is_empty());
    p.panel_type(Field::Word, "  free crypto ");
    let (t, m, path, body) = one(&p.panel_word_enter());
    assert_eq!((m, path.as_str()), ("POST", "/banned-words"));
    assert_eq!(body, Some(json!({"word": "free crypto"})));
    // Busy: Enter does nothing.
    assert!(p.panel_word_enter().is_empty());
    let (_, _, path, _) = one(&p.reply(Reply::Panel(t, ok(json!({})))));
    assert_eq!(path, "/banned-words");
    assert_eq!(panel(&p).word_input, "");
    // A failure shows the server's words.
    p.panel_type(Field::Word, "x");
    let (t, ..) = one(&p.panel_add_word());
    p.reply(Reply::Panel(
        t,
        AdminAnswer::Failed("word already listed".into()),
    ));
    assert_eq!(panel(&p).word_err.as_deref(), Some("word already listed"));
    assert_eq!(panel(&p).word_input, "x");
    // Remove: the word encoded, then the list on success.
    let (t, m, path, _) = one(&p.panel_remove_word("free crypto/2"));
    assert_eq!(
        (m, path.as_str()),
        ("DELETE", "/banned-words/free%20crypto%2F2")
    );
    assert_eq!(
        one(&p.reply(Reply::Panel(t, ok(json!({}))))).2,
        "/banned-words"
    );
    // `maxLength={100}`.
    p.panel_type(Field::Word, &"w".repeat(140));
    assert_eq!(panel(&p).word_input.len(), 100);
}

#[test]
fn opening_a_channel_validates_the_slug_and_refreshes_the_rooms() {
    let (mut p, _) = open_panel();
    p.panel_type(Field::Slug, "My  New\tRoom");
    assert_eq!(panel(&p).channel_slug, "my-new-room");
    assert_eq!(panel(&p).slug_error(), None);
    assert!(panel(&p).channel_disabled(), "no name yet");
    assert!(p.panel_create_channel().is_empty());
    p.panel_type(Field::Name, " #new ");
    assert!(!panel(&p).channel_disabled());
    let (t, m, path, body) = one(&p.panel_create_channel());
    assert_eq!((m, path.as_str()), ("POST", "/rooms"));
    // `description: description ?? null`.
    assert_eq!(
        claudius_agent::js::stringify(&body.unwrap()),
        r##"{"slug":"my-new-room","name":"#new","description":null}"##
    );
    assert!(panel(&p).channel_busy);
    let out = p.reply(Reply::Panel(t, ok(json!({"ok": true}))));
    // `refreshRooms()`: the rooms again; the fields cleared.
    let rooms = out
        .iter()
        .find_map(|r| match r {
            Req::Rooms { ticket } => Some(*ticket),
            _ => None,
        })
        .expect("the rooms refetched");
    let a = panel(&p);
    assert!(!a.channel_busy);
    assert_eq!(
        (
            a.channel_slug.as_str(),
            a.channel_name.as_str(),
            a.channel_desc.as_str()
        ),
        ("", "", "")
    );
    // That fetch's answer is the one the page takes now.
    p.reply(Reply::Rooms(
        rooms,
        Ok(vec![
            room("general", "#general"),
            room("my-new-room", "#new"),
        ]),
    ));
    assert_eq!(p.chat.as_ref().unwrap().rooms[1].slug, "my-new-room");
    // With a description; a failure shows the error, keeps the fields.
    p.panel_type(Field::Slug, "x");
    p.panel_type(Field::Name, "X");
    p.panel_type(Field::Desc, "  about x ");
    let (t, _, _, body) = one(&p.panel_create_channel());
    assert_eq!(body.unwrap()["description"], "about x");
    let out = p.reply(Reply::Panel(t, AdminAnswer::Failed("slug taken".into())));
    assert!(out.is_empty());
    assert_eq!(panel(&p).channel_err.as_deref(), Some("slug taken"));
    assert_eq!(panel(&p).channel_slug, "x");
    // A bad slug: the error and a disabled button.
    p.panel_type(Field::Slug, "-bad");
    assert_eq!(panel(&p).slug_error(), Some(SLUG_ERROR));
    assert!(panel(&p).channel_disabled());
    p.panel_type(Field::Slug, "");
    assert_eq!(panel(&p).slug_error(), None, "empty: no error");
}

#[test]
fn clear_and_compact_confirm_with_the_room_and_count() {
    let (mut p, _) = open_panel();
    p.panel_pick_room("help me");
    p.panel_ask_clear();
    let d = p.chat.as_ref().unwrap().dialog.clone().unwrap();
    assert_eq!(
        d.message(),
        "Hard-delete EVERY message in #help me? This is irreversible."
    );
    assert!(p.answer_dialog(false).is_empty());
    p.panel_ask_clear();
    let (t, m, path, body) = one(&p.answer_dialog(true));
    assert_eq!(
        (m, path.as_str(), body),
        ("POST", "/rooms/help%20me/clear", None)
    );
    assert_eq!(panel(&p).room_op_busy, Some(RoomOp::Clear));
    p.reply(Reply::Panel(t, AdminAnswer::Failed("HTTP 404".into())));
    assert_eq!(panel(&p).room_op_busy, None);
    assert_eq!(panel(&p).room_op_err.as_deref(), Some("HTTP 404"));
    // Compact: the clamp, then the confirm with the count.
    p.panel_type(Field::Keep, "25");
    p.panel_ask_compact();
    assert_eq!(
        p.chat.as_ref().unwrap().dialog.as_ref().unwrap().message(),
        "Trim #help me to the most recent 25 messages? Older history will be permanently deleted."
    );
    let (t, m, path, _) = one(&p.answer_dialog(true));
    assert_eq!(
        (m, path.as_str()),
        ("POST", "/rooms/help%20me/compact?keep=25")
    );
    assert_eq!(panel(&p).room_op_busy, Some(RoomOp::Compact));
    assert_eq!(panel(&p).room_op_err, None);
    p.reply(Reply::Panel(t, ok(json!({}))));
    assert_eq!(panel(&p).room_op_busy, None);
    assert_eq!(panel(&p).room_op_err, None);
}

// ---- field rules and formatting ---------------------------------------------------

#[test]
fn the_slug_rules() {
    for ok in ["a", "0", "general", "a-b_c", &"a".repeat(31)] {
        assert!(slug_valid(ok), "{ok}");
    }
    for bad in ["", "-a", "_a", "A", "a b", "a.b", &"a".repeat(32), "é"] {
        assert!(!slug_valid(bad), "{bad}");
    }
    assert_eq!(slug_input("Hello World"), "hello-world");
    assert_eq!(slug_input("  a \u{a0}\u{3000} b  "), "-a-b-");
    assert_eq!(
        slug_input("A\u{85}B"),
        "a\u{85}b",
        "NEL isn't JS whitespace"
    );
}

#[test]
fn the_keep_clamp() {
    for (input, want) in [
        ("50", 50.),
        ("", 0.),
        ("abc", 0.),
        ("-5", 0.),
        ("-0", 0.),
        ("20000", 10_000.),
        ("1.5", 1.5),
        ("1e3", 1000.),
        (" 7 ", 7.),
        ("0x10", 16.),
    ] {
        assert_eq!(keep_input(input), want, "{input}");
    }
}

#[test]
fn the_relative_time_and_stats() {
    assert_eq!(format_relative(NOW, NOW - 59_999.), "now");
    assert_eq!(format_relative(NOW, NOW + 5_000.), "now");
    assert_eq!(format_relative(NOW, NOW - 60_000.), "1m");
    assert_eq!(format_relative(NOW, NOW - 3_599_999.), "59m");
    assert_eq!(format_relative(NOW, NOW - 3_600_000.), "1h");
    assert_eq!(format_relative(NOW, NOW - 86_399_999.), "23h");
    assert_eq!(format_relative(NOW, NOW - 86_400_000.), "1d");
    assert_eq!(format_relative(NOW, NOW - 40. * 86_400_000.), "40d");
    let utc = FixedOffset::east_opt(0).unwrap();
    // 2026-12-06 16:00:00 UTC.
    assert_eq!(locale_string(NOW, &utc), "12/6/2026, 4:00:00 PM");
    assert_eq!(
        locale_string(NOW + 8. * 3_600_000. + 5_000., &utc),
        "12/7/2026, 12:00:05 AM"
    );
    assert_eq!(
        locale_string(NOW - 4. * 3_600_000., &utc),
        "12/6/2026, 12:00:00 PM"
    );
    assert_eq!(locale_string(f64::NAN, &utc), "Invalid Date");
    let m = |count: Value, first: Option<f64>, last: Option<f64>| ChannelMember {
        nick: "bob".into(),
        online: true,
        message_count: count,
        first_seen: first,
        last_seen: last,
    };
    let lurker = m(json!(0), None, None);
    assert_eq!(stats_label(&lurker, NOW), "connected · no posts");
    assert_eq!(
        stats_title(&lurker, "general", &utc),
        "Connected to #general \u{2014} has not posted yet"
    );
    let one = m(json!(1), None, Some(NOW - 120_000.));
    assert_eq!(stats_label(&one, NOW), "1·2m");
    assert_eq!(
        stats_title(&one, "general", &utc),
        "1 message · last seen 12/6/2026, 3:58:00 PM"
    );
    let many = m(json!(14), Some(NOW - 86_400_000.), None);
    assert_eq!(stats_label(&many, NOW), "14·\u{2014}");
    assert_eq!(
        stats_title(&many, "general", &utc),
        "14 messages · last seen 1/1/1970, 12:00:00 AM · first seen 12/5/2026, 4:00:00 PM"
    );
}

#[test]
fn the_notes() {
    assert_eq!(
        purged_note(&json!(0)),
        "Ban added. No prior messages to purge."
    );
    assert_eq!(
        purged_note(&json!(1)),
        "Ban added; purged 1 previous message."
    );
    assert_eq!(
        purged_note(&json!(12)),
        "Ban added; purged 12 previous messages."
    );
    // Strict equality: the string "0" isn't the number.
    assert_eq!(
        purged_note(&json!("0")),
        "Ban added; purged 0 previous messages."
    );
    assert_eq!(
        disabled_note(&CommunityState {
            enabled: false,
            reason: Some("upgrade".into())
        }),
        "Disabled. Reason: \"upgrade\". Users are blocked from posting and see an offline overlay."
    );
    assert_eq!(
        disabled_note(&CommunityState {
            enabled: false,
            reason: None
        }),
        "Disabled. No reason set. Users are blocked from posting and see an offline overlay."
    );
    let rooms = [room("general", "#general")];
    assert_eq!(room_name(&rooms, "general"), "#general");
    assert_eq!(room_name(&rooms, "gone"), "#gone");
}

#[test]
fn the_wire_readers() {
    assert_eq!(
        bans_of(&json!({"bans": [{"id": 2.5, "kind": "ip", "value": 7, "reason": null}]}))[0],
        admin::Ban {
            id: "2.5".into(),
            kind: "ip".into(),
            value: "7".into(),
            reason: None,
        }
    );
    assert_eq!(bans_of(&json!({}))[..], []);
    assert_eq!(words_of(&json!({"words": [{"word": "x"}, {}]})).len(), 2);
    let m = &members_of(&json!({"members": [
        {"nick": "a", "online": 1, "messageCount": 3, "firstSeen": 1, "lastSeen": 2}
    ]}))[0];
    assert!(m.online);
    assert!(!m.is_lurker());
    assert_eq!((m.first_seen, m.last_seen), (Some(1.), Some(2.)));
    // `adminCall`'s read: ok with the JSON (`{}` when it isn't), else
    // `j.error ?? HTTP <status>`.
    assert_eq!(
        data::read_admin_data(&res(200, r#"{"a":1}"#)),
        ok(json!({"a": 1}))
    );
    assert_eq!(data::read_admin_data(&res(200, "not json")), ok(json!({})));
    assert_eq!(
        data::read_admin_data(&res(
            403,
            r#"{"error":"CLAUDIUS_CHAT_ADMIN_TOKEN is not set on this install"}"#
        )),
        AdminAnswer::Failed("CLAUDIUS_CHAT_ADMIN_TOKEN is not set on this install".into())
    );
    assert_eq!(
        data::read_admin_data(&res(500, "")),
        AdminAnswer::Failed("HTTP 500".into())
    );
    // The request: the JSON header only with a body.
    let r = data::request::admin("DELETE", "/bans/3", None);
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("DELETE", "/api/community/admin/bans/3")
    );
    assert!(r.headers.is_empty());
}
