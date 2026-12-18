//! The Assets page's rules against the TS: the formats (`fmtSize`,
//! `fmtTime`, the Dimensions row, the uses heading and links), the request
//! URLs (`URLSearchParams`, `encodeURIComponent`), the answer readers
//! (useAssets.ts), and the page model (page.tsx, useAssets, FileDetail).

use chrono::{FixedOffset, Utc};
use claudius_assets::data::{self, request};
use claudius_assets::page::{AssetsPage, DELETE_CONFIRM, ListQuery, Out};
use claudius_assets::types::{
    AssetRow, Dimensions, IaScope, Scope, TypeFilter, UseRow, appears_in, encode_uri_component,
    fmt_size, form_encode, locale_string, slice_units, to_fixed,
};
use claudius_transport::Response;
use serde_json::json;

const CWD: &str = "/Users/demo/src/claudius";

fn row(hash: &str, last: f64) -> AssetRow {
    AssetRow {
        hash: hash.into(),
        media_type: "image/png".into(),
        size_bytes: 2048.0,
        width: Some(10.0),
        height: Some(20.0),
        first_seen_ms: last - 1.0,
        last_seen_ms: last,
        uses: 1.0,
        cwd: Some(CWD.into()),
    }
}

fn use_row(sid: &str, uuid: &str) -> UseRow {
    UseRow {
        session_id: sid.into(),
        message_uuid: uuid.into(),
        ordinal: 2.0,
        occurred_ms: 0.0,
    }
}

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: bytes::Bytes::from(body.to_owned()),
    }
}

fn reads(outs: &[Out]) -> Vec<u64> {
    outs.iter()
        .filter_map(|o| match o {
            Out::List { read, .. } => Some(*read),
            _ => None,
        })
        .collect()
}

fn query(outs: &[Out]) -> ListQuery {
    match outs {
        [Out::List { query, .. }] | [Out::More { query }] => query.clone(),
        other => panic!("one read: {other:?}"),
    }
}

// ---- formats ------------------------------------------------------------------

#[test]
fn fmt_size_as_the_grid_and_the_detail() {
    assert_eq!(fmt_size(0.0), "0 B");
    assert_eq!(fmt_size(1023.0), "1023 B");
    assert_eq!(fmt_size(1024.0), "1.0 KB");
    // `(1280 / 1024).toFixed(1)`: 1.25 is a tie, JS rounds it up.
    assert_eq!(fmt_size(1280.0), "1.3 KB");
    assert_eq!(fmt_size(1_048_575.0), "1024.0 KB");
    assert_eq!(fmt_size(1_048_576.0), "1.0 MB");
    assert_eq!(fmt_size(2_411_725.0), "2.3 MB");
    // `(1.75).toFixed(1)` = "1.8"; `(0.35).toFixed(1)` = "0.3" (not a tie).
    assert_eq!(to_fixed(1.75, 1), "1.8");
    assert_eq!(to_fixed(0.35, 1), "0.3");
    assert_eq!(to_fixed(0.05, 1), "0.1");
}

#[test]
fn fmt_time_is_en_us_local() {
    let utc = Utc;
    assert_eq!(locale_string(&utc, 0.0), "1/1/1970, 12:00:00 AM");
    assert_eq!(
        locale_string(&utc, 1_764_187_200_000.0),
        "11/26/2025, 8:00:00 PM"
    );
    let east = FixedOffset::east_opt(3600).unwrap();
    assert_eq!(locale_string(&east, 43_200_000.0), "1/1/1970, 1:00:00 PM");
    assert_eq!(locale_string(&utc, f64::NAN), "Invalid Date");
    assert_eq!(locale_string(&utc, 8.64e15 + 1.0), "Invalid Date");
}

#[test]
fn the_dimensions_row_follows_react() {
    let mut r = row("a", 1.0);
    assert_eq!(r.dimensions(), Dimensions::Row("10 \u{d7} 20".into()));
    r.width = None;
    assert_eq!(r.dimensions(), Dimensions::Row("? \u{d7} 20".into()));
    r.height = None;
    assert_eq!(r.dimensions(), Dimensions::None);
    r.width = Some(0.0);
    assert_eq!(r.dimensions(), Dimensions::None);
    // `(0 || 0) && …` is 0, which React prints.
    r.height = Some(0.0);
    assert_eq!(r.dimensions(), Dimensions::Zero);
    r.width = None;
    assert_eq!(r.dimensions(), Dimensions::Zero);
    r.width = Some(5.0);
    assert_eq!(r.dimensions(), Dimensions::Row("5 \u{d7} 0".into()));
}

#[test]
fn the_row_texts() {
    let r = row("0123456789abcdef0123", 1.0);
    assert_eq!(r.title(), "0123456789abcdef\u{2026}");
    assert_eq!(r.subtitle(), "image/png \u{b7} 2.0 KB");
    assert_eq!(r.short_hash(8), "01234567");
    assert_eq!(r.key(), format!("0123456789abcdef0123{CWD}"));
    let mut bare = r.clone();
    bare.cwd = None;
    assert_eq!(bare.key(), "0123456789abcdef0123");
    assert_eq!(bare.effective_cwd("/w"), "/w");
    assert_eq!(r.effective_cwd("/w"), CWD);
    assert!(r.is_image());
    let mut pdf = r.clone();
    pdf.media_type = "application/pdf".into();
    assert!(pdf.is_pdf() && !pdf.is_image());
    // `slice` counts UTF-16 units.
    assert_eq!(slice_units("a\u{1f600}b", 2), "a");
    assert_eq!(slice_units("a\u{1f600}b", 3), "a\u{1f600}");
}

#[test]
fn rows_read_from_the_json() {
    let r = AssetRow::from_json(&json!({
        "hash": "h", "mediaType": "image/webp", "sizeBytes": 5, "width": 3,
        "firstSeenMs": 1, "lastSeenMs": 2, "uses": 4, "cwd": "/x"
    }));
    assert_eq!(r.media_type, "image/webp");
    assert_eq!((r.width, r.height), (Some(3.0), None));
    assert_eq!((r.first_seen_ms, r.last_seen_ms, r.uses), (1.0, 2.0, 4.0));
    assert_eq!(r.cwd.as_deref(), Some("/x"));
    let u = UseRow::from_json(&json!({
        "sessionId": "s", "messageUuid": "m", "ordinal": 1, "occurredMs": 9
    }));
    assert_eq!(
        u,
        UseRow {
            session_id: "s".into(),
            message_uuid: "m".into(),
            ordinal: 1.0,
            occurred_ms: 9.0
        }
    );
}

#[test]
fn the_uses_texts() {
    assert_eq!(appears_in(None), "Appears in 0 messages");
    assert_eq!(appears_in(Some(&[])), "Appears in 0 messages");
    let one = [use_row("3fa85f64-4e1c", "m1")];
    assert_eq!(appears_in(Some(&one)), "Appears in 1 message");
    let two = [use_row("a", "b"), use_row("c", "d")];
    assert_eq!(appears_in(Some(&two)), "Appears in 2 messages");
    assert_eq!(one[0].short_session(), "3fa85f64\u{2026}");
    assert_eq!(one[0].detail(&Utc), "#2 \u{b7} 1/1/1970, 12:00:00 AM");
    // The link is written as is (not encoded).
    assert_eq!(use_row("s 1", "u&2").href(), "/?session=s 1&at=u&2");
}

#[test]
fn the_toggle_maps_the_scope() {
    assert_eq!(IaScope::of(Scope::Project), IaScope::Workspace);
    assert_eq!(IaScope::of(Scope::Account), IaScope::Account);
    assert_eq!(IaScope::Workspace.scope(), Scope::Project);
    assert_eq!(IaScope::Account.scope(), Scope::Account);
    assert_eq!(IaScope::Workspace.label(), "Workspace");
    assert_eq!(
        TypeFilter::ORDER.map(TypeFilter::as_str),
        ["all", "image", "file"]
    );
}

// ---- requests -----------------------------------------------------------------

#[test]
fn url_encodings_as_the_browser() {
    assert_eq!(form_encode("a b+c/~*-._!"), "a+b%2Bc%2F%7E*-._%21");
    assert_eq!(
        encode_uri_component("a b+c/~*-._!'()"),
        "a%20b%2Bc%2F~*-._!'()"
    );
    assert_eq!(form_encode("\u{e9}"), "%C3%A9");
}

#[test]
fn the_list_urls() {
    let (_, outs) = AssetsPage::mount("/a b");
    assert_eq!(
        query(&outs).url(),
        "/api/assets?scope=project&type=all&q=&limit=60&cwd=%2Fa+b"
    );
    let q = ListQuery {
        cwd: String::new(),
        scope: Scope::Account,
        type_filter: TypeFilter::Image,
        q: "ab c".into(),
        backfill: true,
        cursor: None,
    };
    assert_eq!(
        q.url(),
        "/api/assets?scope=account&type=image&q=ab+c&limit=60&backfill=1"
    );
    let more = ListQuery {
        cursor: Some(1_764_187_200_000.5),
        backfill: false,
        cwd: "/w".into(),
        ..q
    };
    assert_eq!(
        more.url(),
        "/api/assets?scope=account&type=image&q=ab+c&limit=60&cursor=1764187200000.5&cwd=%2Fw"
    );
    assert_eq!(request::list(&more).method, "GET");
}

#[test]
fn the_other_requests() {
    let u = request::uses("/a b", "h/1");
    assert_eq!(
        (u.method.as_str(), u.url.as_str()),
        ("GET", "/api/assets/h%2F1/uses?cwd=%2Fa%20b")
    );
    let d = request::delete("/a", "h");
    assert_eq!(
        (d.method.as_str(), d.url.as_str()),
        ("DELETE", "/api/assets/h?cwd=%2Fa")
    );
    let i = request::image("/a", "h");
    assert_eq!(
        (i.method.as_str(), i.url.as_str()),
        ("GET", "/api/assets/h?cwd=%2Fa")
    );
}

#[test]
fn the_answers_as_use_assets_reads_them() {
    let ok = r#"{"items":[{"hash":"a","mediaType":"image/png","sizeBytes":1,"firstSeenMs":1,"lastSeenMs":2,"uses":0}],"nextCursor":2}"#;
    let (items, cursor) = data::read_list(&res(200, ok)).unwrap();
    assert_eq!((items.len(), cursor), (1, Some(2.0)));
    let (_, none) = data::read_list(&res(200, r#"{"items":[]}"#)).unwrap();
    assert_eq!(none, None);
    assert_eq!(data::read_list(&res(400, "{}")), Err("HTTP 400".into()));
    let bad = data::read_list(&res(200, "<html>")).unwrap_err();
    assert!(bad.contains("is not valid JSON"), "{bad}");
    // Load more: nothing unless ok and JSON.
    assert!(data::read_more(&res(500, ok)).is_none());
    assert!(data::read_more(&res(200, "nope")).is_none());
    assert_eq!(data::read_more(&res(200, ok)).unwrap().0.len(), 1);
    // Uses: `[]` when not ok; `d.uses`; "Loading…" when it isn't an array.
    assert_eq!(data::read_uses(&res(404, "{}")), Some(vec![]));
    assert_eq!(data::read_uses(&res(200, "{}")), None);
    assert_eq!(data::read_uses(&res(200, "x")), None);
    let uses = data::read_uses(&res(
        200,
        r#"{"uses":[{"sessionId":"s","messageUuid":"m","ordinal":1,"occurredMs":3}]}"#,
    ))
    .unwrap();
    assert_eq!(uses[0].session_id, "s");
    // The image: its bytes and type when ok.
    let mut img = res(200, "PNG");
    img.headers
        .insert("content-type", http::HeaderValue::from_static("image/png"));
    assert_eq!(
        data::read_image(&img),
        Some((b"PNG".to_vec(), "image/png".into()))
    );
    assert_eq!(data::read_image(&res(404, "{}")), None);
    assert_eq!(
        data::rejection_message("TypeError: Failed to fetch"),
        "Failed to fetch"
    );
}

// ---- the page -------------------------------------------------------------------

#[test]
fn mounting_reads_the_first_page() {
    let (p, outs) = AssetsPage::mount(CWD);
    assert!(p.loading);
    assert_eq!(p.cwd(), CWD);
    assert_eq!(p.scope, Scope::Project);
    assert_eq!(p.type_filter, TypeFilter::All);
    assert_eq!(p.ia_scope(), IaScope::Workspace);
    let q = query(&outs);
    assert_eq!((q.cwd.as_str(), q.backfill, q.cursor), (CWD, false, None));
    assert!(!p.has_more());
}

#[test]
fn a_filter_change_reads_again_without_loading() {
    let (mut p, outs) = AssetsPage::mount(CWD);
    p.list_settled(reads(&outs)[0], Ok((vec![row("a", 1.0)], None)));
    assert!(!p.loading);
    let o = p.set_type(TypeFilter::Image);
    assert_eq!(query(&o).type_filter, TypeFilter::Image);
    assert!(!p.loading, "only refresh shows loading");
    assert!(p.set_type(TypeFilter::Image).is_empty(), "the same value");
    let o = p.set_ia_scope(IaScope::Account);
    assert_eq!(query(&o).scope, Scope::Account);
    assert_eq!(p.ia_scope(), IaScope::Account);
    assert!(p.set_scope(Scope::Account).is_empty());
    let o = p.set_query("ab");
    assert_eq!(query(&o).q, "ab");
    assert!(p.set_query("ab").is_empty());
    // The items stay until the new read lands.
    assert_eq!(p.items.len(), 1);
}

#[test]
fn only_the_latest_read_counts() {
    let (mut p, first) = AssetsPage::mount(CWD);
    let second = p.set_query("x");
    p.list_settled(reads(&first)[0], Ok((vec![row("old", 1.0)], Some(1.0))));
    assert!(
        p.items.is_empty() && p.loading,
        "the aborted reply is dropped"
    );
    p.list_settled(reads(&second)[0], Ok((vec![row("new", 2.0)], None)));
    assert_eq!(p.items[0].hash, "new");
    assert!(!p.loading);
}

#[test]
fn a_failed_read_keeps_the_items_and_shows_its_message() {
    let (mut p, outs) = AssetsPage::mount(CWD);
    p.list_settled(reads(&outs)[0], Ok((vec![row("a", 1.0)], Some(1.0))));
    let o = p.refresh(false);
    assert!(p.loading);
    p.list_settled(reads(&o)[0], Err("HTTP 400".into()));
    assert_eq!(p.error.as_deref(), Some("HTTP 400"));
    assert_eq!(p.items.len(), 1);
    assert_eq!(p.next_cursor, Some(1.0));
    assert!(!p.loading);
    // A read that lands clears it.
    let o = p.set_type(TypeFilter::File);
    p.list_settled(reads(&o)[0], Ok((vec![], None)));
    assert_eq!(p.error, None);
    assert!(p.items.is_empty());
    assert!(!p.has_more());
}

#[test]
fn reindex_backfills_and_the_flag_sticks_until_a_plain_refresh() {
    let (mut p, _) = AssetsPage::mount(CWD);
    let o = p.reindex();
    assert!(p.loading && p.backfills());
    assert!(query(&o).backfill);
    // The trigger keeps `backfill`: the effect's next read sends it too.
    let o = p.set_type(TypeFilter::Image);
    assert!(query(&o).backfill);
    let o = p.refresh(false);
    assert!(!query(&o).backfill && !p.backfills());
    let o = p.set_type(TypeFilter::All);
    assert!(!query(&o).backfill);
}

#[test]
fn load_more_appends_the_next_page() {
    let (mut p, outs) = AssetsPage::mount(CWD);
    assert!(p.load_more().is_empty(), "no cursor yet");
    p.list_settled(reads(&outs)[0], Ok((vec![row("a", 5.0)], Some(5.0))));
    assert!(p.has_more());
    p.reindex();
    let o = p.load_more();
    let q = query(&o);
    assert_eq!(q.cursor, Some(5.0));
    assert!(!q.backfill, "Load more never backfills");
    p.more_settled(CWD, None);
    assert_eq!(p.items.len(), 1);
    assert_eq!(p.next_cursor, Some(5.0));
    p.more_settled(CWD, Some((vec![row("b", 4.0)], None)));
    assert_eq!(
        p.items.iter().map(|r| r.hash.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert!(!p.has_more());
}

// U21p6i4: the workspace's root moves under the mounted page.

#[test]
fn a_new_root_closes_the_detail_and_reads_again() {
    let moved = "/Users/demo/projects/claudius";
    let (mut p, outs) = AssetsPage::mount(CWD);
    p.list_settled(reads(&outs)[0], Ok((vec![row("a", 5.0)], Some(5.0))));
    assert!(p.set_cwd(CWD).is_empty(), "the same root reads nothing");
    p.set_type(TypeFilter::Image);
    let o = p.reindex();
    p.list_settled(reads(&o)[0], Err("HTTP 500".into()));
    let more = query(&p.load_more());
    let uses = p.select(0);
    assert!(matches!(uses[..], [Out::Uses { .. }]));
    let in_flight = reads(&p.set_query("ab"));

    // The effect's read over the new root: the filters, the trigger's
    // backfill (page.tsx:52), no "loading…" (no setLoading in the effect).
    let o = p.set_cwd(moved);
    assert_eq!(p.cwd(), moved);
    assert_eq!(reads(&o), [5]);
    let q = query(&o);
    assert_eq!(q.cwd, moved);
    assert_eq!(q.type_filter, TypeFilter::Image);
    assert_eq!(q.q, "ab");
    assert!(q.backfill);
    assert!(!p.loading);
    assert!(p.detail.is_none(), "page.tsx:27-30");
    // The items, the cursor and the error stay until the read answers; the
    // read in flight was aborted.
    p.list_settled(in_flight[0], Ok((vec![row("old", 9.0)], None)));
    assert_eq!(p.items.len(), 1);
    assert_eq!(p.next_cursor, Some(5.0));
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    // The old root's Load more is dropped; the new root's appends.
    p.more_settled(&more.cwd, Some((vec![row("old", 4.0)], None)));
    assert_eq!(p.items.len(), 1);
    assert_eq!(p.next_cursor, Some(5.0));
    let again = query(&p.load_more());
    assert_eq!((again.cwd.as_str(), again.cursor), (moved, Some(5.0)));
    p.more_settled(moved, Some((vec![row("b", 4.0)], None)));
    assert_eq!(p.items.len(), 2);
    p.list_settled(5, Ok((vec![row("c", 3.0)], None)));
    assert_eq!(p.items.len(), 1);
    assert!(p.error.is_none());
}

#[test]
fn a_new_root_waits_for_the_delete_confirm() {
    let moved = "/Users/demo/projects/claudius";
    let (mut p, outs) = AssetsPage::mount(CWD);
    p.list_settled(
        reads(&outs)[0],
        Ok((vec![row("a", 5.0), row("b", 4.0)], None)),
    );

    // The confirm is up: the TS's blocks the page, so the move lands once
    // it is answered; the delete goes to the detail's own cwd.
    p.select(0);
    p.ask_delete();
    p.set_cwd(moved);
    assert!(p.detail.as_ref().is_some_and(|d| d.confirm));
    let o = p.answer_delete(true);
    assert_eq!(
        o,
        [Out::Delete {
            detail: 1,
            cwd: CWD.into(),
            hash: "a".into()
        }]
    );
    assert!(p.detail.is_none());
    // Its answer refreshes over the new root.
    let o = p.delete_settled(1, true);
    assert_eq!(query(&o).cwd, moved);

    // Cancelled, it closes too; a detail opened later stays open.
    p.select(1);
    p.ask_delete();
    p.set_cwd(CWD);
    assert!(p.answer_delete(false).is_empty());
    assert!(p.detail.is_none());
    p.select(0);
    p.ask_delete();
    assert!(p.answer_delete(false).is_empty());
    assert!(p.detail.is_some(), "no move pending");
}

#[test]
fn a_tile_opens_the_detail_and_reads_its_uses() {
    let (mut p, outs) = AssetsPage::mount("/page");
    let mut other = row("b", 1.0);
    other.cwd = Some("-Users-x".into());
    let mut bare = row("c", 0.5);
    bare.cwd = None;
    p.list_settled(
        reads(&outs)[0],
        Ok((vec![row("a", 2.0), other, bare], None)),
    );
    assert!(p.select(9).is_empty());
    let o = p.select(1);
    let d = p.detail.clone().unwrap();
    assert_eq!(
        o,
        [Out::Uses {
            detail: d.id,
            cwd: "-Users-x".into(),
            hash: "b".into()
        }]
    );
    assert_eq!(d.uses, None);
    assert!(!d.deleting && !d.confirm);
    // A rejected read leaves "Loading…"; a stale reply is dropped.
    p.uses_settled(d.id, None);
    assert_eq!(p.detail.as_ref().unwrap().uses, None);
    p.uses_settled(d.id + 1, Some(vec![use_row("s", "m")]));
    assert_eq!(p.detail.as_ref().unwrap().uses, None);
    p.uses_settled(d.id, Some(vec![use_row("s", "m")]));
    assert_eq!(p.detail.as_ref().unwrap().uses.as_ref().unwrap().len(), 1);
    p.close();
    assert!(p.detail.is_none());
    // A row without a cwd uses the page's.
    let o = p.select(2);
    assert!(matches!(&o[..], [Out::Uses { cwd, .. }] if cwd == "/page"));
    assert_eq!(p.detail.as_ref().unwrap().cwd, "/page");
}

#[test]
fn delete_asks_first_then_refreshes_and_closes() {
    let (mut p, outs) = AssetsPage::mount(CWD);
    p.list_settled(reads(&outs)[0], Ok((vec![row("a", 2.0)], None)));
    assert!(p.ask_delete().is_empty(), "no detail");
    assert!(p.answer_delete(true).is_empty(), "no confirm");
    p.select(0);
    p.ask_delete();
    assert!(p.detail.as_ref().unwrap().confirm);
    assert!(p.answer_delete(false).is_empty());
    let d = p.detail.clone().unwrap();
    assert!(!d.confirm && !d.deleting);
    p.ask_delete();
    let o = p.answer_delete(true);
    assert_eq!(
        o,
        [Out::Delete {
            detail: d.id,
            cwd: CWD.into(),
            hash: "a".into()
        }]
    );
    assert!(p.detail.as_ref().unwrap().deleting);
    // The button is disabled while it deletes.
    p.ask_delete();
    assert!(!p.detail.as_ref().unwrap().confirm);
    // Not ok: enabled again, nothing else.
    assert!(p.delete_settled(d.id, false).is_empty());
    let after = p.detail.clone().unwrap();
    assert!(!after.deleting);
    assert!(!p.loading);
    // Ok: a plain refresh and the detail closes.
    p.reindex();
    p.list_settled(2, Ok((vec![row("a", 2.0)], None)));
    p.ask_delete();
    p.answer_delete(true);
    let o = p.delete_settled(d.id, true);
    let q = query(&o);
    assert!(!q.backfill && p.loading);
    assert!(p.detail.is_none());
    assert_eq!(
        DELETE_CONFIRM,
        "Removes from your file gallery. Conversations that included this file are unaffected."
    );
}

#[test]
fn a_late_delete_closes_whatever_detail_is_open() {
    let (mut p, outs) = AssetsPage::mount(CWD);
    p.list_settled(
        reads(&outs)[0],
        Ok((vec![row("a", 2.0), row("b", 1.0)], None)),
    );
    p.select(0);
    p.ask_delete();
    let first = match &p.answer_delete(true)[..] {
        [Out::Delete { detail, .. }] => *detail,
        o => panic!("{o:?}"),
    };
    p.close();
    p.select(1);
    p.delete_settled(first, true);
    assert!(p.detail.is_none(), "onClose closes the open one");
}

#[test]
fn links_navigate() {
    let (mut p, outs) = AssetsPage::mount(CWD);
    assert_eq!(p.chat_link(), [Out::Navigate("/".into())]);
    p.list_settled(reads(&outs)[0], Ok((vec![row("a", 2.0)], None)));
    p.select(0);
    assert!(p.open_use(0).is_empty(), "no uses yet");
    let id = p.detail.as_ref().unwrap().id;
    p.uses_settled(id, Some(vec![use_row("s1", "m1"), use_row("s2", "m2")]));
    assert_eq!(p.open_use(1), [Out::Navigate("/?session=s2&at=m2".into())]);
    assert!(p.detail.is_none());
}
