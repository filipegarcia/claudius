//! The Account page's rules against the TS: SpendOverview's formats and
//! recharts' value ticks (`tests/fixtures/spend_overview.json`, recorded
//! from recharts' own `getNiceTickValues` and SpendOverview.tsx's own
//! formats by `rust/scripts/spend-overview-golden.mjs`), the
//! groups, the series and the tables (`buildGroups`, `Overview`'s memo,
//! `rangeTotalsFor`, `BreakdownTable`), the segments' shape, the profile
//! merge, and the page's effects and forms (page.tsx).

use chrono::{FixedOffset, TimeZone};
use claudius_usage::format::{
    fmt_axis_usd, fmt_day, fmt_usd, nice_ticks, trailing_days, usd_currency,
};
use claudius_usage::overview::{
    self, Entity, Hue, Mode, SeriesRow, breakdown_max, breakdown_order, build_groups, group_of,
    segments, show_all_label, tooltip_rows, total_of, x_interval, x_labelled, x_tick,
};
use claudius_usage::page::{
    AddForm, Field, FormBody, LABEL_FIRST, Mutation, Reply, Req, UsagePage,
};
use claudius_usage::sign_in::{OAuthError, SignInErrorParts};
use claudius_usage::types::{
    AccountInfo, AccountKind, AccountsState, BedrockAuth, CostOverview, OAuthFlow, OverviewDay,
    ProfileInfo, PublicProfile, UNPINNED_ACCOUNT_KEY, account_kind_label,
};
use serde_json::{Value, json};

// ---- formats --------------------------------------------------------------------

fn golden() -> Value {
    serde_json::from_str(include_str!("fixtures/spend_overview.json")).expect("the golden")
}

#[test]
fn fmt_usd_is_intls() {
    let g = golden();
    let cases = g["usd"].as_array().unwrap();
    assert!(cases.len() > 10);
    for case in cases {
        let n = case["n"].as_f64().unwrap();
        assert_eq!(fmt_usd(n), case["s"].as_str().unwrap(), "fmtUsd({n})");
    }
    // ICU rounds the shortest decimal, not the binary value.
    assert_eq!(fmt_usd(1.005), "$1.01");
    assert_eq!(fmt_usd(9.995), "$10.00");
    assert_eq!(fmt_usd(-3.0), "<$0.01");
    assert_eq!(usd_currency(-1234.5), "-$1,234.50");
}

#[test]
fn fmt_axis_usd_is_spend_overviews() {
    assert_eq!(fmt_axis_usd(0.0), "$0");
    assert_eq!(fmt_axis_usd(0.25), "$0.25");
    assert_eq!(fmt_axis_usd(1.0), "$1.0");
    assert_eq!(fmt_axis_usd(1.65), "$1.6");
    assert_eq!(fmt_axis_usd(9.99), "$10.0");
    assert_eq!(fmt_axis_usd(10.0), "$10");
    assert_eq!(fmt_axis_usd(12.5), "$13");
    assert_eq!(fmt_axis_usd(999.4), "$999");
    assert_eq!(fmt_axis_usd(1000.0), "$1.0K");
    assert_eq!(fmt_axis_usd(9999.0), "$10.0K");
    assert_eq!(fmt_axis_usd(10_000.0), "$10K");
    assert_eq!(fmt_axis_usd(12_500.0), "$13K");
}

#[test]
fn the_value_ticks_are_recharts() {
    let g = golden();
    let cases = g["ticks"].as_array().unwrap();
    assert!(cases.len() > 50);
    for case in cases {
        let max = case["max"].as_f64().unwrap();
        let want: Vec<f64> = case["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        assert_eq!(nice_ticks(max, 5), want, "ticks of [0, {max}]");
        let labels: Vec<String> = want.iter().map(|v| fmt_axis_usd(*v)).collect();
        let want_labels: Vec<String> = case["labels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(labels, want_labels, "labels of [0, {max}]");
    }
}

fn utc() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

/// 2026-12-06T11:30:00Z.
const NOW: f64 = 1_796_556_600_000.0;

#[test]
fn trailing_days_step_calendar_days() {
    assert_eq!(
        trailing_days(&utc(), NOW, 3),
        ["2026-12-04", "2026-12-05", "2026-12-06"]
    );
    assert_eq!(trailing_days(&utc(), NOW, 30).len(), 30);
    assert_eq!(trailing_days(&utc(), NOW, 30)[0], "2026-11-07");
    // A zone east of UTC is already on the next day.
    let tokyo = FixedOffset::east_opt(9 * 3600).unwrap();
    let late = NOW + 14.0 * 3_600_000.0; // 01:30 on the 7th in Tokyo
    assert_eq!(trailing_days(&tokyo, late, 1), ["2026-12-07"]);
    // Across a month and a year.
    let jan2 = utc().with_ymd_and_hms(2027, 1, 2, 0, 0, 0).unwrap();
    assert_eq!(
        trailing_days(&utc(), jan2.timestamp_millis() as f64, 3),
        ["2026-12-31", "2027-01-01", "2027-01-02"]
    );
}

#[test]
fn fmt_day_is_the_tooltips() {
    let g = golden();
    let cases = g["days"].as_array().unwrap();
    assert!(cases.len() > 5);
    for case in cases {
        let date = case["date"].as_str().unwrap();
        assert_eq!(fmt_day(date), case["s"].as_str().unwrap(), "fmtDay({date})");
    }
}

#[test]
fn the_kind_labels() {
    assert_eq!(account_kind_label("oauth-token"), "Subscription (OAuth)");
    assert_eq!(account_kind_label("api-key"), "API key");
    assert_eq!(account_kind_label("bedrock"), "Amazon Bedrock");
    assert_eq!(account_kind_label("vertex"), "");
}

// ---- the overview ---------------------------------------------------------------

fn ent(key: &str, usd: f64) -> Entity {
    Entity {
        key: key.into(),
        label: format!("L-{key}"),
        usd,
        sessions: 1.0,
    }
}

#[test]
fn build_groups_names_the_top_six() {
    let es: Vec<Entity> = (0..9)
        .map(|i| ent(&format!("p{i}"), 10.0 - f64::from(i)))
        .collect();
    let g = build_groups(&es, Mode::Project);
    assert_eq!(g.len(), 7);
    assert_eq!(g[0].id, "g0");
    assert_eq!(g[0].label, "L-p0");
    assert_eq!(g[0].hue, Hue::Series(0));
    assert_eq!(g[5].id, "g5");
    assert_eq!(g[5].hue, Hue::Series(5));
    assert_eq!(g[6].id, "rest");
    assert_eq!(g[6].label, "Other (3 projects)");
    assert_eq!(g[6].hue, Hue::Other);
    assert_eq!(g[6].members, ["p6", "p7", "p8"]);
    // One left over: singular.
    let g = build_groups(&es[..7], Mode::Project);
    assert_eq!(g[6].label, "Other (1 project)");
    // Six or fewer: no rest.
    assert_eq!(build_groups(&es[..6], Mode::Project).len(), 6);
    assert!(build_groups(&[], Mode::Project).is_empty());
}

#[test]
fn the_unpinned_bucket_is_never_a_named_series() {
    let es = vec![
        ent(UNPINNED_ACCOUNT_KEY, 50.0),
        ent("a1", 10.0),
        ent("a2", 5.0),
    ];
    let g = build_groups(&es, Mode::Account);
    assert_eq!(g.len(), 3);
    assert_eq!(g[0].members, ["a1"]);
    assert_eq!(g[1].members, ["a2"]);
    // Alone in the rest: its own label.
    assert_eq!(g[2].label, format!("L-{UNPINNED_ACCOUNT_KEY}"));
    assert_eq!(g[2].hue, Hue::Other);
    // With others: "Other (n accounts)".
    let mut many: Vec<Entity> = (0..7)
        .map(|i| ent(&format!("a{i}"), 9.0 - f64::from(i)))
        .collect();
    many.push(ent(UNPINNED_ACCOUNT_KEY, 1.0));
    let g = build_groups(&many, Mode::Account);
    assert_eq!(g[6].label, "Other (2 accounts)");
    assert_eq!(g[6].members, ["a6", UNPINNED_ACCOUNT_KEY]);
    // In project mode a key named like it is a plain project.
    let g = build_groups(&es, Mode::Project);
    assert_eq!(g[0].members, [UNPINNED_ACCOUNT_KEY]);
}

fn day(date: &str, projects: &[(&str, f64)], accounts: &[(&str, f64)]) -> OverviewDay {
    OverviewDay {
        date: date.into(),
        usd: projects.iter().map(|p| p.1).sum(),
        by_project: projects.iter().map(|(k, v)| ((*k).into(), *v)).collect(),
        by_account: accounts.iter().map(|(k, v)| ((*k).into(), *v)).collect(),
    }
}

fn data() -> CostOverview {
    let mut d: CostOverview = serde_json::from_value(json!({
        "totalUsd": 20.5, "todayUsd": 1.5, "weekUsd": 9, "monthUsd": 20,
        "projects": [
            {"key": "pa", "label": "A", "usd": 12, "sessions": 4},
            {"key": "pb", "label": "B", "usd": 6, "sessions": 2, "workspaceId": "wks_b"},
            {"key": "pc", "label": "C", "usd": 2.5, "sessions": 1}
        ],
        "accounts": [
            {"key": "acc1", "label": "One", "usd": 15, "sessions": 5},
            {"key": "_unpinned", "label": "No profile", "usd": 5.5, "sessions": 2}
        ]
    }))
    .unwrap();
    d.days = vec![
        // Out of the 3-day range.
        day("2026-12-01", &[("pa", 4.0)], &[("acc1", 4.0)]),
        day("2026-12-04", &[("pa", 1.0), ("pb", 2.0)], &[("acc1", 3.0)]),
        day(
            "2026-12-06",
            &[("pc", 0.5), ("pa", 1.0), ("zz", 0.25)],
            &[("_unpinned", 1.75)],
        ),
    ];
    d
}

#[test]
fn the_series_and_the_range_totals() {
    let d = data();
    let es = overview::entities(&d, Mode::Project);
    let groups = build_groups(&es, Mode::Project);
    let s = overview::series(&d, NOW, 3, Mode::Project, &groups, &utc());
    assert_eq!(s.rows.len(), 3);
    assert_eq!(s.rows[0].date, "2026-12-04");
    assert_eq!(s.rows[0].values, [1.0, 2.0, 0.0]);
    assert_eq!(s.rows[0].total, 3.0);
    // A day without spend: zero bars.
    assert_eq!(s.rows[1].values, [0.0, 0.0, 0.0]);
    assert_eq!(s.rows[1].total, 0.0);
    // A key in no group counts in the total and the range, not in a bar.
    assert_eq!(s.rows[2].values, [1.0, 0.0, 0.5]);
    assert_eq!(s.rows[2].total, 1.75);
    assert_eq!(
        s.range_totals,
        vec![
            ("pa".to_owned(), 2.0),
            ("pb".to_owned(), 2.0),
            ("pc".to_owned(), 0.5),
            ("zz".to_owned(), 0.25)
        ]
    );
    assert_eq!(s.range_usd, 4.75);
    // The other dimension over the same range.
    let acc = overview::range_totals_for(&d, NOW, 3, Mode::Account, &utc());
    assert_eq!(
        acc,
        vec![("acc1".to_owned(), 3.0), ("_unpinned".to_owned(), 1.75)]
    );
    // A wider range takes the older day in.
    let wide = overview::range_totals_for(&d, NOW, 30, Mode::Project, &utc());
    assert_eq!(total_of(&wide, "pa"), 6.0);
    assert_eq!(total_of(&wide, "missing"), 0.0);
    // The last entry for a date wins (`new Map(days…)`).
    let mut dup = d.clone();
    dup.days.push(day("2026-12-06", &[("pb", 9.0)], &[]));
    let s = overview::series(&dup, NOW, 3, Mode::Project, &groups, &utc());
    assert_eq!(s.rows[2].values, [0.0, 9.0, 0.0]);
}

#[test]
fn group_of_finds_the_member() {
    let es: Vec<Entity> = (0..8)
        .map(|i| ent(&format!("p{i}"), 10.0 - f64::from(i)))
        .collect();
    let g = build_groups(&es, Mode::Project);
    assert_eq!(group_of(&g, "p0"), Some(0));
    assert_eq!(group_of(&g, "p7"), Some(6));
    assert_eq!(group_of(&g, "nope"), None);
}

#[test]
fn the_tables_sort_by_range_then_all_time() {
    let rows = vec![ent("a", 1.0), ent("b", 9.0), ent("c", 5.0), ent("d", 7.0)];
    let totals = vec![("a".to_owned(), 3.0), ("c".to_owned(), 3.0)];
    // a and c tie on the range: all-time breaks it; b and d have none.
    assert_eq!(breakdown_order(&rows, &totals), [2, 0, 1, 3]);
    assert_eq!(breakdown_max(&rows, &totals), 3.0);
    assert_eq!(breakdown_max(&rows, &Vec::new()), 0.0);
    assert_eq!(overview::bar_fraction(1.5, 3.0), 0.5);
    assert_eq!(overview::bar_fraction(1.5, 0.0), 0.0);
    // Stable on full ties.
    let same = vec![ent("x", 1.0), ent("y", 1.0)];
    assert_eq!(breakdown_order(&same, &Vec::new()), [0, 1]);
    assert_eq!(show_all_label(8, false), None);
    assert_eq!(show_all_label(9, false).as_deref(), Some("Show all 9"));
    assert_eq!(show_all_label(9, true).as_deref(), Some("Show fewer"));
}

#[test]
fn the_segments_stack_with_a_gap_and_a_rounded_end() {
    // 0 | 2 | 0 | 1 over a $4 domain, 200 px tall.
    let s = segments(&[0.0, 2.0, 0.0, 1.0], 4.0, 200.0);
    assert_eq!(s.len(), 2);
    // The first non-empty segment keeps its bottom; it isn't the top.
    assert_eq!(
        (s[0].group, s[0].bottom, s[0].height, s[0].radius),
        (1, 0.0, 100.0, 0.0)
    );
    // The top one gives its bottom 2 px up and gets the 4 px end.
    assert_eq!(
        (s[1].group, s[1].bottom, s[1].height, s[1].radius),
        (3, 102.0, 48.0, 4.0)
    );
    // A lone segment: rounded, no gap.
    let s = segments(&[3.0], 4.0, 200.0);
    assert_eq!((s[0].bottom, s[0].height, s[0].radius), (0.0, 150.0, 4.0));
    // A sliver above another vanishes into the gap; the one below then
    // isn't the top either (the TS reads the values, not what's drawn).
    let s = segments(&[2.0, 0.01], 4.0, 200.0);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].radius, 0.0);
    // A short top keeps a radius no taller than itself.
    let s = segments(&[2.0, 0.1], 4.0, 200.0);
    assert_eq!(s[1].height, 3.0);
    assert_eq!(s[1].radius, 3.0);
    assert!(segments(&[0.0, 0.0], 4.0, 200.0).is_empty());
    assert!(segments(&[1.0], 0.0, 200.0).is_empty());
}

#[test]
fn the_value_axis_reaches_the_tallest_stack() {
    let rows = vec![
        SeriesRow {
            date: "d1".into(),
            total: 3.0,
            values: vec![1.0, 2.0],
        },
        SeriesRow {
            date: "d2".into(),
            total: 12.34,
            values: vec![12.34, 0.0],
        },
    ];
    assert_eq!(overview::stack_height(&[1.0, -2.0, 2.0]), 3.0);
    // recharts' ticks over [0, 12.34] (the golden's).
    assert_eq!(overview::value_ticks(&rows), [0.0, 4.0, 8.0, 12.0, 16.0]);
    assert_eq!(overview::value_ticks(&[]), [0.0, 1.0, 2.0, 3.0, 4.0]);
}

#[test]
fn the_tooltip_rows_and_the_ticks() {
    let row = SeriesRow {
        date: "2026-12-05".into(),
        total: 9.0,
        values: vec![1.0, 0.0, 3.0, 0.5],
    };
    let (total, rows) = tooltip_rows(&row);
    assert_eq!(total, 4.5);
    assert_eq!(rows, [(2, 3.0), (0, 1.0), (3, 0.5)]);
    let (t, r) = tooltip_rows(&SeriesRow {
        date: "x".into(),
        total: 0.0,
        values: vec![0.0],
    });
    assert_eq!((t, r.len()), (0.0, 0));
    assert_eq!(x_interval(30), 3);
    assert_eq!(x_interval(60), 7);
    assert_eq!(x_interval(90), 11);
    assert_eq!(x_interval(8), 0);
    assert_eq!(x_interval(0), 0);
    assert!(x_labelled(0, 3) && x_labelled(4, 3) && !x_labelled(3, 3));
    assert_eq!(x_tick("2026-12-05"), "12-05");
}

// ---- the profile merge ----------------------------------------------------------

#[test]
fn the_profile_merges_over_the_sessions_info() {
    let prev = AccountInfo {
        email: Some("s@x".into()),
        organization: Some("Org".into()),
        subscription_type: Some("pro".into()),
        token_source: Some("claude.ai".into()),
        api_key_source: Some("env".into()),
        api_provider: Some("firstParty".into()),
        from_active_profile: None,
    };
    let info = ProfileInfo {
        provider: Some("firstParty".into()),
        profile_label: "Work".into(),
        profile_kind: "api-key".into(),
        email: None,
        subscription_type: Some("max".into()),
        errored: true,
        error: Some("boom".into()),
        ..ProfileInfo::default()
    };
    let m = AccountInfo::merged(Some(&prev), &info);
    assert_eq!(m.email.as_deref(), Some("s@x"));
    assert_eq!(m.organization.as_deref(), Some("Org"));
    assert_eq!(m.subscription_type.as_deref(), Some("max"));
    assert_eq!(m.token_source.as_deref(), Some("claude.ai"));
    assert_eq!(m.api_key_source.as_deref(), Some("account-switcher"));
    let fp = m.from_active_profile.unwrap();
    assert_eq!((fp.label.as_str(), fp.kind.as_str()), ("Work", "api-key"));
    assert!(fp.errored);
    assert_eq!(fp.error.as_deref(), Some("boom"));
    // oauth-token: the token source; bedrock: the AWS summary.
    let oauth = ProfileInfo {
        profile_kind: "oauth-token".into(),
        organization_uuid: Some("uuid".into()),
        ..ProfileInfo::default()
    };
    let m = AccountInfo::merged(Some(&prev), &oauth);
    assert_eq!(m.token_source.as_deref(), Some("account-switcher"));
    assert_eq!(m.api_key_source.as_deref(), Some("env"));
    assert_eq!(m.organization.as_deref(), Some("uuid"));
    let bedrock = ProfileInfo {
        provider: Some("bedrock".into()),
        profile_kind: "bedrock".into(),
        bedrock_summary: Some("us-east-1 \u{b7} profile x".into()),
        ..ProfileInfo::default()
    };
    let m = AccountInfo::merged(None, &bedrock);
    assert_eq!(
        m.api_key_source.as_deref(),
        Some("AWS credentials (us-east-1 \u{b7} profile x)")
    );
    assert_eq!(m.api_provider.as_deref(), Some("bedrock"));
    assert_eq!(m.token_source, None);
    let bare = ProfileInfo {
        profile_kind: "bedrock".into(),
        ..ProfileInfo::default()
    };
    assert_eq!(
        AccountInfo::merged(None, &bare).api_key_source.as_deref(),
        Some("AWS credentials (account-switcher)")
    );
}

// ---- the page -------------------------------------------------------------------

fn prof(id: &str, kind: &str) -> PublicProfile {
    PublicProfile {
        id: id.into(),
        label: format!("Label {id}"),
        kind: kind.into(),
        secret_preview: "\u{2026}abcd".into(),
        ..PublicProfile::default()
    }
}

fn state(ids: &[&str], active: Option<&str>) -> AccountsState {
    AccountsState {
        profiles: ids.iter().map(|i| prof(i, "api-key")).collect(),
        active_profile_id: active.map(str::to_owned),
        auto_rotate_on_rate_limit: false,
    }
}

fn session() -> Value {
    json!({"id": "s 1", "cwd": "/w"})
}

#[test]
fn the_mount_asks_for_everything_once() {
    let (p, out) = UsagePage::new();
    assert_eq!(
        out,
        [
            Req::Overview { ticket: 1 },
            Req::Accounts,
            Req::Sessions { ticket: 1 }
        ]
    );
    assert!(p.loading);
    assert!(p.overview.loading);
    assert_eq!(p.api_provider(), "firstParty");
    assert_eq!(p.provider_meta().label, "Anthropic API (default)");
    assert!(!p.shows_account_rows());
}

#[test]
fn the_session_effect() {
    let (mut p, _) = UsagePage::new();
    // The first session: its account next, loading until it answers.
    let out = p.reply(Reply::Sessions(1, Ok(Some(session()))));
    assert_eq!(
        out,
        [Req::Account {
            ticket: 1,
            session_id: "s 1".into()
        }]
    );
    assert!(p.loading);
    assert!(p.shows_account_rows());
    let info = AccountInfo {
        api_provider: Some("vertex".into()),
        ..AccountInfo::default()
    };
    p.reply(Reply::Account(1, Ok(info)));
    assert!(!p.loading);
    assert_eq!(p.api_provider(), "vertex");
    assert_eq!(p.provider_meta().label, "Google Vertex AI");
    // An unknown provider: the default label (and no card is active).
    let odd = AccountInfo {
        api_provider: Some("moon".into()),
        ..AccountInfo::default()
    };
    p.reply(Reply::Account(1, Ok(odd)));
    assert_eq!(p.provider_meta().id, "firstParty");
    assert_eq!(p.api_provider(), "moon");
    // An error keeps the info.
    p.reply(Reply::Account(1, Err("session not found".into())));
    assert_eq!(p.account_error.as_deref(), Some("session not found"));
    assert_eq!(p.api_provider(), "moon");
    // No session: loading ends, the rows go.
    let (mut p, _) = UsagePage::new();
    p.reply(Reply::Sessions(1, Ok(None)));
    assert!(!p.loading);
    assert!(p.session.is_none());
    // A session that ended: the next list's empty answer drops it.
    let (mut p, _) = UsagePage::new();
    p.reply(Reply::Sessions(1, Ok(Some(session()))));
    assert!(p.shows_account_rows());
    p.refresh();
    p.reply(Reply::Sessions(2, Ok(None)));
    assert!(p.session.is_none());
    assert!(!p.shows_account_rows());
    // A failed list: loading ends, the session stays as it was.
    let (mut p, _) = UsagePage::new();
    p.reply(Reply::Sessions(1, Ok(Some(session()))));
    p.refresh();
    p.reply(Reply::Sessions(2, Err("boom".into())));
    assert!(!p.loading);
    assert!(p.session.is_some());
}

#[test]
fn refresh_drops_the_answers_in_flight() {
    let (mut p, _) = UsagePage::new();
    let out = p.refresh();
    assert_eq!(
        out,
        [Req::Overview { ticket: 2 }, Req::Sessions { ticket: 2 }]
    );
    assert_eq!(p.refetch, 1);
    // The first mount's answers land late: dropped.
    assert!(p.reply(Reply::Sessions(1, Ok(Some(session())))).is_empty());
    assert!(p.session.is_none());
    p.reply(Reply::Account(1, Ok(AccountInfo::default())));
    assert!(p.account.is_none());
    p.reply(Reply::Overview(1, Ok(CostOverview::default())));
    assert!(p.overview.data.is_none());
    assert!(p.overview.loading);
    p.reply(Reply::Overview(2, Err("HTTP 500".into())));
    assert_eq!(p.overview.error.as_deref(), Some("HTTP 500"));
    assert!(!p.overview.loading);
    p.refresh();
    p.reply(Reply::Overview(3, Ok(CostOverview::default())));
    assert!(p.overview.data.is_some());
    assert_eq!(p.overview.error, None);
}

#[test]
fn the_profile_effect_follows_the_active_id() {
    let (mut p, _) = UsagePage::new();
    // No active profile: nothing.
    assert!(
        p.reply(Reply::Accounts(Ok(Some(state(&["a"], None)))))
            .is_empty()
    );
    // An active one: its info (no `refresh=1` before a Refresh).
    let out = p.reply(Reply::Accounts(Ok(Some(state(&["a", "b"], Some("a"))))));
    assert_eq!(
        out,
        [Req::Profile {
            ticket: 1,
            id: "a".into(),
            refresh: false
        }]
    );
    // The same id again: no new request.
    assert!(
        p.reply(Reply::AutoRotate(Mutation::State(Some(state(
            &["a", "b"],
            Some("a")
        )))))
        .is_empty()
    );
    // A Refresh forces it.
    let out = p.refresh();
    assert!(out.contains(&Req::Profile {
        ticket: 2,
        id: "a".into(),
        refresh: true
    }));
    // A switch: the new id, forced (refetchTrigger > 0); the old answer drops.
    p.pending_id = Some("b".into());
    let out = p.reply(Reply::Switch(Mutation::State(Some(state(
        &["a", "b"],
        Some("b"),
    )))));
    assert_eq!(
        out,
        [Req::Profile {
            ticket: 3,
            id: "b".into(),
            refresh: true
        }]
    );
    assert_eq!(p.pending_id, None);
    let info = ProfileInfo {
        profile_label: "Label a".into(),
        profile_kind: "api-key".into(),
        ..ProfileInfo::default()
    };
    p.reply(Reply::Profile(2, Ok(Some(info.clone()))));
    assert!(p.account.is_none());
    // The current one merges, clears the error and the loading.
    p.account_error = Some("old".into());
    p.reply(Reply::Profile(3, Ok(Some(info))));
    assert_eq!(p.from_profile().unwrap().label, "Label a");
    assert!(p.shows_account_rows());
    assert_eq!(p.account_error, None);
    assert!(!p.loading);
    // No info / a non-ok answer: nothing; a failure: the account error.
    p.reply(Reply::Profile(3, Ok(None)));
    assert!(p.from_profile().is_some());
    p.reply(Reply::Profile(3, Err("Failed to fetch".into())));
    assert_eq!(p.account_error.as_deref(), Some("Failed to fetch"));
    // The active profile deleted to none: the request in flight drops.
    let out = p.reply(Reply::Delete(Mutation::State(Some(state(&[], None)))));
    assert!(out.is_empty());
    p.reply(Reply::Profile(3, Err("late".into())));
    assert_eq!(p.account_error.as_deref(), Some("Failed to fetch"));
}

#[test]
fn the_list_actions() {
    let (mut p, _) = UsagePage::new();
    p.reply(Reply::Accounts(Ok(Some(state(&["a", "b"], Some("a"))))));
    // Switch: pending, then the state.
    assert_eq!(p.switch("b"), [Req::Switch { id: "b".into() }]);
    assert_eq!(p.pending_id.as_deref(), Some("b"));
    assert!(p.switch("b").is_empty(), "disabled while pending");
    p.reply(Reply::Switch(Mutation::Refused("profile not found".into())));
    assert_eq!(p.accounts_error.as_deref(), Some("profile not found"));
    assert_eq!(p.pending_id, None);
    assert_eq!(p.active_id(), Some("a"));
    // A rejection changes nothing but the pending id.
    p.switch("b");
    p.reply(Reply::Switch(Mutation::Rejected));
    assert_eq!(p.accounts_error.as_deref(), Some("profile not found"));
    assert_eq!(p.pending_id, None);
    // A state clears the error.
    p.switch("b");
    p.reply(Reply::Switch(Mutation::State(Some(state(
        &["a", "b"],
        Some("b"),
    )))));
    assert_eq!(p.accounts_error, None);
    assert_eq!(p.active_id(), Some("b"));
    // Delete: the confirm first; Cancel sends nothing.
    assert!(p.ask_delete("a").is_empty());
    let q = p.confirm.clone().unwrap();
    assert_eq!(
        UsagePage::confirm_text(&q),
        "Remove \"Label a\"? The credential will be deleted from disk."
    );
    assert!(p.confirm_delete(false).is_empty());
    assert!(p.confirm.is_none());
    assert!(p.ask_delete("nope").is_empty());
    assert!(p.confirm.is_none());
    p.ask_delete("a");
    assert_eq!(p.confirm_delete(true), [Req::Delete { id: "a".into() }]);
    assert_eq!(p.pending_id.as_deref(), Some("a"));
    assert!(p.confirm_delete(true).is_empty());
    p.reply(Reply::Delete(Mutation::State(Some(state(
        &["b"],
        Some("b"),
    )))));
    assert_eq!(p.profiles().len(), 1);
    assert_eq!(p.pending_id, None);
    // Auto-rotate: disabled under two profiles.
    assert!(p.auto_rotate_disabled());
    assert!(p.toggle_auto_rotate().is_empty());
    p.reply(Reply::Accounts(Ok(Some(state(&["a", "b"], Some("b"))))));
    assert_eq!(p.toggle_auto_rotate(), [Req::AutoRotate { on: true }]);
    let mut on = state(&["a", "b"], Some("b"));
    on.auto_rotate_on_rate_limit = true;
    p.reply(Reply::AutoRotate(Mutation::State(Some(on))));
    assert_eq!(p.toggle_auto_rotate(), [Req::AutoRotate { on: false }]);
    p.reply(Reply::AutoRotate(Mutation::Refused("HTTP 400".into())));
    assert_eq!(p.accounts_error.as_deref(), Some("HTTP 400"));
    // The mount's error.
    p.reply(Reply::Accounts(Err("HTTP 500".into())));
    assert_eq!(p.accounts_error.as_deref(), Some("HTTP 500"));
    assert_eq!(p.profiles().len(), 2);
}

fn typed(p: &mut UsagePage, f: Field, s: &str) {
    p.set_text(f, s);
}

#[test]
fn the_form_bodies_and_their_buttons() {
    let mut f = AddForm::default();
    assert_eq!(f.body(), FormBody::BrowserStart);
    assert!(!f.can_submit());
    f.show_paste_fallback = true;
    assert_eq!(f.body(), FormBody::Paste);
    f.flow = Some(OAuthFlow::default());
    assert_eq!(f.body(), FormBody::BrowserCode);
    f.kind = AccountKind::ApiKey;
    assert_eq!(f.body(), FormBody::Paste);
    f.kind = AccountKind::Bedrock;
    assert_eq!(f.body(), FormBody::Bedrock);
    // bedrockReady per auth method.
    let mut b = AddForm {
        kind: AccountKind::Bedrock,
        label: " L ".into(),
        ..AddForm::default()
    };
    assert!(!b.bedrock_ready());
    b.aws_profile = "  ".into();
    assert!(!b.bedrock_ready());
    b.aws_profile = "sso".into();
    assert!(b.bedrock_ready() && b.can_submit());
    b.bedrock_auth = BedrockAuth::AccessKeys;
    assert!(!b.bedrock_ready());
    b.access_key_id = "AKIA".into();
    assert!(!b.bedrock_ready());
    b.secret = "s".into();
    assert!(b.bedrock_ready());
    b.access_key_id = String::new();
    assert!(!b.bedrock_ready());
    b.bedrock_auth = BedrockAuth::BearerToken;
    assert!(b.bedrock_ready());
    b.secret = " ".into();
    assert!(!b.bedrock_ready());
    b.bedrock_auth = BedrockAuth::Ambient;
    assert!(b.bedrock_ready());
    b.label = "  ".into();
    assert!(!b.can_submit());
    b.label = "x".into();
    b.busy = true;
    assert!(!b.can_submit());
    // The paste form needs a secret; the code box a code.
    let mut k = AddForm {
        kind: AccountKind::ApiKey,
        label: "x".into(),
        ..AddForm::default()
    };
    assert!(!k.can_submit());
    k.secret = "s".into();
    assert!(k.can_submit());
    assert!(!k.can_complete());
    k.oauth_code = " c ".into();
    assert!(k.can_complete());
    k.busy = true;
    assert!(!k.can_complete());
}

#[test]
fn the_add_bodies_are_the_ts_json() {
    let mut f = AddForm {
        label: "Work".into(),
        kind: AccountKind::ApiKey,
        secret: "k".into(),
        ..AddForm::default()
    };
    assert_eq!(
        f.input().to_json(),
        r#"{"label":"Work","kind":"api-key","secret":"k"}"#
    );
    f.kind = AccountKind::OauthToken;
    assert_eq!(
        f.input().to_json(),
        r#"{"label":"Work","kind":"oauth-token","secret":"k"}"#
    );
    // Bedrock: only the auth method's fields, the secret only when it has one.
    f.kind = AccountKind::Bedrock;
    f.region = "us-east-1".into();
    f.aws_profile = "sso".into();
    f.access_key_id = "AKIA".into();
    f.session_token = "tok".into();
    f.model = "m".into();
    f.base_url = "https://x".into();
    assert_eq!(
        f.input().to_json(),
        r#"{"label":"Work","kind":"bedrock","bedrock":{"auth":"aws-profile","region":"us-east-1","awsProfile":"sso","model":"m","baseUrl":"https://x"}}"#
    );
    f.bedrock_auth = BedrockAuth::AccessKeys;
    f.prefix = Some("eu");
    assert_eq!(
        f.input().to_json(),
        r#"{"label":"Work","kind":"bedrock","secret":"k","bedrock":{"auth":"access-keys","region":"us-east-1","accessKeyId":"AKIA","sessionToken":"tok","model":"m","regionPrefix":"eu","baseUrl":"https://x"}}"#
    );
    f.bedrock_auth = BedrockAuth::BearerToken;
    f.prefix = None;
    assert_eq!(
        f.input().to_json(),
        r#"{"label":"Work","kind":"bedrock","secret":"k","bedrock":{"auth":"bearer-token","region":"us-east-1","model":"m","baseUrl":"https://x"}}"#
    );
    f.bedrock_auth = BedrockAuth::Ambient;
    assert_eq!(
        f.input().to_json(),
        r#"{"label":"Work","kind":"bedrock","bedrock":{"auth":"ambient","region":"us-east-1","model":"m","baseUrl":"https://x"}}"#
    );
}

#[test]
fn the_add_form_flows() {
    let (mut p, _) = UsagePage::new();
    p.reply(Reply::Accounts(Ok(Some(state(&["a"], Some("a"))))));
    p.open_add();
    assert!(p.adding);
    let rev = p.form.rev;
    // Switching kind: api-key shows the paste form, the flow resets.
    p.form.flow = Some(OAuthFlow::default());
    p.form.oauth_code = "c".into();
    p.set_kind(AccountKind::ApiKey);
    assert!(p.form.show_paste_fallback);
    assert!(p.form.flow.is_none() && p.form.oauth_code.is_empty());
    assert!(p.form.rev > rev);
    p.set_kind(AccountKind::OauthToken);
    assert!(!p.form.show_paste_fallback);
    // The secret survives a kind switch, not an auth switch.
    typed(&mut p, Field::Secret, "s3cret");
    p.set_kind(AccountKind::Bedrock);
    assert_eq!(p.form.secret, "s3cret");
    p.set_bedrock_auth(BedrockAuth::BearerToken);
    assert!(p.form.secret.is_empty());
    p.toggle_advanced();
    assert!(p.form.advanced);
    p.set_prefix(Some("jp"));
    assert_eq!(p.form.prefix, Some("jp"));
    // Submit is refused while its button is disabled.
    assert!(p.submit().is_empty());
    typed(&mut p, Field::Label, "AWS");
    typed(&mut p, Field::Secret, "tok");
    let out = p.submit();
    assert!(matches!(&out[..], [Req::Add { input }] if input.kind == AccountKind::Bedrock));
    assert!(p.form.busy);
    assert!(p.submit().is_empty(), "busy");
    // A refusal: the error, the form kept.
    p.reply(Reply::Add(Err("bedrock.auth must be one of".into())));
    assert_eq!(p.form.error.as_deref(), Some("bedrock.auth must be one of"));
    assert!(!p.form.busy);
    assert!(p.adding);
    // Success: the state, the form reset and closed.
    p.submit();
    assert_eq!(p.form.error, None);
    let rev = p.form.rev;
    let out = p.reply(Reply::Add(Ok(Some(state(&["a", "n"], Some("a"))))));
    assert!(out.is_empty());
    assert!(!p.adding);
    assert_eq!(
        p.form,
        AddForm {
            rev: p.form.rev,
            ..AddForm::default()
        }
    );
    assert!(p.form.rev > rev);
    assert_eq!(p.profiles().len(), 2);
    // `next.state` missing: the accounts go.
    p.open_add();
    p.set_kind(AccountKind::ApiKey);
    typed(&mut p, Field::Label, "K");
    typed(&mut p, Field::Secret, "k");
    p.submit();
    p.reply(Reply::Add(Ok(None)));
    assert!(p.accounts.is_none());
    // Cancel resets.
    p.open_add();
    typed(&mut p, Field::Label, "zz");
    p.reset_form();
    assert!(!p.adding);
    assert!(p.form.label.is_empty());
    // Submitting with the form closed does nothing.
    assert!(p.submit().is_empty());
    // The paste fallback and back.
    p.open_add();
    p.show_paste();
    assert_eq!(p.form.body(), FormBody::Paste);
    typed(&mut p, Field::Secret, "x");
    p.use_browser();
    assert_eq!(p.form.body(), FormBody::BrowserStart);
    assert!(p.form.secret.is_empty());
}

#[test]
fn the_browser_sign_in() {
    let (mut p, _) = UsagePage::new();
    p.open_add();
    // A label first.
    assert!(p.start_browser_login().is_empty());
    assert_eq!(p.form.error.as_deref(), Some(LABEL_FIRST));
    typed(&mut p, Field::Label, "  ");
    assert!(p.start_browser_login().is_empty());
    typed(&mut p, Field::Label, "Max 2");
    assert_eq!(p.start_browser_login(), [Req::OAuthStart]);
    assert!(p.form.busy);
    assert_eq!(p.form.error, None);
    assert!(p.start_browser_login().is_empty(), "busy");
    // A refused start: the error.
    p.reply(Reply::OAuthStart(Err("HTTP 500".into())));
    assert_eq!(p.form.error.as_deref(), Some("HTTP 500"));
    assert!(!p.form.busy);
    // The flow: the code box, and the page opens the URL.
    p.start_browser_login();
    let flow = OAuthFlow {
        flow_id: "f1".into(),
        auth_url: "https://claude.ai/oauth/authorize?x".into(),
    };
    let out = p.reply(Reply::OAuthStart(Ok(flow)));
    assert_eq!(
        out,
        [Req::Open("https://claude.ai/oauth/authorize?x".into())]
    );
    assert_eq!(p.form.body(), FormBody::BrowserCode);
    // No code: Complete is disabled.
    assert!(p.complete_browser_login().is_empty());
    typed(&mut p, Field::OauthCode, "abc#st");
    assert_eq!(
        p.complete_browser_login(),
        [Req::OAuthComplete {
            flow_id: "f1".into(),
            code: "abc#st".into(),
            label: "Max 2".into()
        }]
    );
    // A failed exchange spends the flow: back to the start button.
    p.reply(Reply::OAuthComplete(Err("invalid_grant".into())));
    assert_eq!(p.form.error.as_deref(), Some("invalid_grant"));
    assert!(p.form.flow.is_none());
    assert!(p.form.oauth_code.is_empty());
    assert_eq!(p.form.body(), FormBody::BrowserStart);
    assert!(!p.form.busy);
    // Without a flow, Complete does nothing.
    assert!(p.complete_browser_login().is_empty());
    // Restart drops the flow.
    p.form.flow = Some(OAuthFlow::default());
    p.form.oauth_code = "x".into();
    p.restart_flow();
    assert!(p.form.flow.is_none() && p.form.oauth_code.is_empty());
    // Success: the state; the new profile active asks for its info.
    p.form.flow = Some(OAuthFlow::default());
    typed(&mut p, Field::OauthCode, "ok#1");
    p.complete_browser_login();
    let out = p.reply(Reply::OAuthComplete(Ok(Some(state(&["n"], Some("n"))))));
    assert_eq!(
        out,
        [Req::Profile {
            ticket: 1,
            id: "n".into(),
            refresh: false
        }]
    );
    assert!(!p.adding);
    assert!(p.form.flow.is_none());
}

/// tests/e2e/cc-parity-2.1.330-account-on-hold.spec.ts's reference, link
/// and notice.
const ON_HOLD_REF: &str = "TS-0a1b2c3d-1111-2222-3333-444455556666";
const APPEAL: &str = "https://claude.ai/restricted?ref=TS-0a1b2c3d-1111-2222-3333-444455556666";
const NOTICE: &str = "Your account is on hold and can't sign in to Claude Code. View details or appeal: https://claude.ai/restricted?ref=TS-0a1b2c3d-1111-2222-3333-444455556666 (Reference: TS-0a1b2c3d-1111-2222-3333-444455556666)";

/// CC 2.1.330: a refused browser sign-in keeps the on-hold notice's
/// appeal link (page.tsx:775-777), and the error box links it where the
/// text holds it, as SignInErrorText does; only a vetted URL is linked.
#[test]
fn cc_2_1_330_an_on_hold_refusal_links_its_appeal_url() {
    // The engine's notice (the route's `error`) is the spec's text.
    assert_eq!(
        claudius_core::account_oauth::account_on_hold_sign_in_notice(APPEAL),
        NOTICE
    );
    assert!(APPEAL.ends_with(ON_HOLD_REF));
    let complete = |p: &mut UsagePage| {
        p.form.flow = Some(OAuthFlow {
            flow_id: "flow-330".into(),
            auth_url: "https://claude.ai/oauth/authorize?state=x".into(),
        });
        typed(p, Field::OauthCode, "code#x");
        assert_eq!(p.complete_browser_login().len(), 1);
    };
    let (mut p, _) = UsagePage::new();
    p.open_add();
    typed(&mut p, Field::Label, "Work");
    complete(&mut p);
    assert_eq!(p.form.error_parts(), None);
    p.reply(Reply::OAuthComplete(Err(OAuthError::with_appeal(
        NOTICE, APPEAL,
    ))));
    assert_eq!(p.form.error.as_deref(), Some(NOTICE));
    assert_eq!(p.form.appeal_url.as_deref(), Some(APPEAL));
    // The flow is spent all the same (CC 2.1.311).
    assert_eq!(p.form.body(), FormBody::BrowserStart);
    assert_eq!(
        p.form.error_parts(),
        Some(SignInErrorParts::WithAppeal {
            prefix: "Your account is on hold and can't sign in to Claude Code. View details or appeal: ",
            appeal_url: APPEAL,
            suffix: " (Reference: TS-0a1b2c3d-1111-2222-3333-444455556666)",
        })
    );
    // The link: `target="_blank"`, the browser.
    assert_eq!(p.open_appeal(), [Req::Open(APPEAL.into())]);

    // A refusal without one: plain text, nothing to open.
    complete(&mut p);
    p.reply(Reply::OAuthComplete(Err(OAuthError::new(
        "OAuth flow expired or unknown \u{2014} start sign-in again",
    ))));
    assert_eq!(p.form.appeal_url, None);
    assert!(matches!(
        p.form.error_parts(),
        Some(SignInErrorParts::Plain(_))
    ));
    assert!(p.open_appeal().is_empty());

    // A URL the engine's rule rejects is never linked.
    let evil = "http://evil.example/";
    complete(&mut p);
    p.reply(Reply::OAuthComplete(Err(OAuthError::with_appeal(
        format!("Your account is on hold \u{2026} appeal: {evil}"),
        evil,
    ))));
    assert!(matches!(
        p.form.error_parts(),
        Some(SignInErrorParts::Plain(_))
    ));
    assert!(p.open_appeal().is_empty());

    // Mirrored TS quirk: only a refused complete sets `addErrorAppealUrl`;
    // a later error keeps it but doesn't hold it, so nothing is linked, and
    // `reset()` leaves it.
    complete(&mut p);
    p.reply(Reply::OAuthComplete(Err(OAuthError::with_appeal(
        NOTICE, APPEAL,
    ))));
    typed(&mut p, Field::Label, " ");
    assert!(p.start_browser_login().is_empty());
    assert_eq!(p.form.error.as_deref(), Some(LABEL_FIRST));
    assert_eq!(p.form.appeal_url.as_deref(), Some(APPEAL));
    assert_eq!(
        p.form.error_parts(),
        Some(SignInErrorParts::Plain(LABEL_FIRST))
    );
    assert!(p.open_appeal().is_empty());
    p.reset_form();
    assert_eq!(
        (p.form.error.as_deref(), p.form.appeal_url.as_deref()),
        (None, Some(APPEAL))
    );
    assert_eq!(p.form.error_parts(), None);
}

#[test]
fn the_overview_controls() {
    let (mut p, _) = UsagePage::new();
    p.set_mode(Mode::Account);
    p.set_range(90);
    assert_eq!((p.overview.mode, p.overview.range), (Mode::Account, 90));
    p.toggle_show_all(1);
    assert_eq!(p.overview.show_all, [false, true]);
    p.toggle_show_all(1);
    p.toggle_show_all(7);
    assert_eq!(p.overview.show_all, [false, false]);
    // `today` pins once there's data.
    assert_eq!(p.pin_today(5.0), 5.0);
    assert_eq!(p.overview.today, None);
    p.reply(Reply::Overview(1, Ok(CostOverview::default())));
    assert_eq!(p.pin_today(6.0), 6.0);
    assert_eq!(p.pin_today(7.0), 6.0);
    p.refresh();
    p.reply(Reply::Overview(2, Ok(CostOverview::default())));
    assert_eq!(p.pin_today(8.0), 6.0);
}

#[test]
fn the_sessions_account_replaces_the_merged_profile() {
    // page.tsx:291 `setAccount(await r.json())` replaces the state whole:
    // a session answer landing after the profile's drops the banner, as in
    // the TS (whichever lands last wins).
    let (mut p, _) = UsagePage::new();
    p.reply(Reply::Accounts(Ok(Some(state(&["a"], Some("a"))))));
    p.reply(Reply::Sessions(1, Ok(Some(session()))));
    let info = ProfileInfo {
        profile_label: "Label a".into(),
        profile_kind: "api-key".into(),
        ..ProfileInfo::default()
    };
    p.reply(Reply::Profile(1, Ok(Some(info.clone()))));
    assert!(p.from_profile().is_some());
    p.reply(Reply::Account(1, Ok(AccountInfo::default())));
    assert!(p.from_profile().is_none());
    // The other way round, the profile merges over the session's.
    let session_info = AccountInfo {
        email: Some("s@x".into()),
        ..AccountInfo::default()
    };
    let (mut p, _) = UsagePage::new();
    p.reply(Reply::Accounts(Ok(Some(state(&["a"], Some("a"))))));
    p.reply(Reply::Sessions(1, Ok(Some(session()))));
    p.reply(Reply::Account(1, Ok(session_info)));
    p.reply(Reply::Profile(1, Ok(Some(info))));
    assert_eq!(p.from_profile().unwrap().label, "Label a");
    assert_eq!(p.account.as_ref().unwrap().email.as_deref(), Some("s@x"));
}
