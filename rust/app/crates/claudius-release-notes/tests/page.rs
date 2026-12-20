//! `ClaudiusReleases`' state (app/release-notes/page.tsx) and what
//! `ReleaseNoteSection` prints: the count, the maintenance filter, the
//! pages of 25, the labels' plurals, "this version", the hidden count and
//! the date (`toLocaleDateString` in en-US, checked against node 22 in
//! three zones).

use claudius_release_notes::fixture::{DEMO_CURRENT, demo_file, demo_notes};
use claudius_release_notes::notes::{ReleaseNote, parse_release_notes};
use claudius_release_notes::page::{
    self, Notes, PAGE_SIZE, ReleasesPage, format_release_date_at, hidden_label, is_current,
    maintenance_label, more_label, summary,
};
use serde_json::json;

/// `n` releases, newest first, every `maintenance_every`-th (from the
/// first) maintenance-only.
fn notes(n: usize, maintenance_every: usize) -> Vec<ReleaseNote> {
    let releases: Vec<_> = (0..n)
        .map(|i| {
            let subject = if maintenance_every > 0 && i % maintenance_every == 0 {
                "chore: bump"
            } else {
                "fix(chat): a fix"
            };
            json!({"tag": format!("v1.0.{}.0", n - i), "previous": format!("v1.0.{}.0", n - i - 1),
                   "date": "2026-01-02T00:00:00Z", "commits": [{"sha": format!("s{i}"), "subject": subject}]})
        })
        .collect();
    parse_release_notes(&json!({ "releases": releases }))
}

fn ready(n: Vec<ReleaseNote>) -> ReleasesPage {
    let mut p = ReleasesPage::new();
    p.loaded(Some(n));
    p
}

fn tags(v: Vec<&ReleaseNote>) -> Vec<String> {
    v.iter().map(|n| n.tag.clone()).collect()
}

#[test]
fn a_mount_starts_loading_on_the_first_page() {
    let p = ReleasesPage::new();
    assert_eq!(p.notes, Notes::Loading);
    assert_eq!((p.limit, p.show_maintenance), (25, false));
    assert_eq!(PAGE_SIZE, 25);
    assert!(p.all().is_empty() && p.visible().is_empty());
    assert_eq!((p.maintenance(), p.more()), (0, 0));
    let mut u = ReleasesPage::new();
    u.loaded(None);
    assert_eq!(u.notes, Notes::Unavailable);
    assert!(u.all().is_empty());
}

#[test]
fn maintenance_releases_are_hidden_until_asked_for() {
    // 10 releases, 4 maintenance (indexes 0, 3, 6, 9).
    let mut p = ready(notes(10, 3));
    assert_eq!(p.all().len(), 10);
    assert_eq!(p.maintenance(), 4);
    assert_eq!(p.listed().len(), 6);
    assert!(p.listed().iter().all(|n| n.shown > 0));
    assert_eq!(p.visible().len(), 6);
    assert_eq!(p.more(), 0);
    p.set_show_maintenance(true);
    assert_eq!(p.listed().len(), 10);
    // Newest first, as parsed.
    assert_eq!(tags(p.visible())[0], "v1.0.10.0");
    p.set_show_maintenance(false);
    assert_eq!(tags(p.visible())[0], "v1.0.9.0");
}

#[test]
fn older_releases_come_25_at_a_time() {
    let mut p = ready(notes(60, 0));
    assert_eq!(p.visible().len(), 25);
    assert_eq!(p.more(), 35);
    p.show_more();
    assert_eq!((p.limit, p.visible().len(), p.more()), (50, 50, 10));
    p.show_more();
    assert_eq!((p.visible().len(), p.more()), (60, 0));
    // The step stays when the filter changes (`limit` isn't reset).
    let mut q = ready(notes(60, 2));
    assert_eq!((q.listed().len(), q.more()), (30, 5));
    q.show_more();
    q.set_show_maintenance(true);
    assert_eq!((q.limit, q.visible().len(), q.more()), (50, 50, 10));
}

#[test]
fn an_empty_list_and_only_maintenance() {
    let p = ready(Vec::new());
    assert!(p.visible().is_empty());
    assert_eq!((p.maintenance(), p.more()), (0, 0));
    let mut q = ready(notes(3, 1));
    assert_eq!(q.maintenance(), 3);
    assert!(
        q.visible().is_empty(),
        "No user-facing changes recorded yet."
    );
    q.set_show_maintenance(true);
    assert_eq!(q.visible().len(), 3);
}

#[test]
fn the_labels() {
    assert_eq!(summary(0), "0 releases bundled with this build");
    assert_eq!(summary(1), "1 release bundled with this build");
    assert_eq!(summary(40), "40 releases bundled with this build");
    assert_eq!(maintenance_label(1), "Show 1 maintenance release");
    assert_eq!(maintenance_label(9), "Show 9 maintenance releases");
    assert_eq!(more_label(6), "Show older releases (6 more)");
    assert_eq!(more_label(1), "Show older releases (1 more)");
}

#[test]
fn a_release_section() {
    let n = parse_release_notes(&json!({"releases": [
        {"tag": "v0.3.12.1", "previous": "v0.3.12.0", "date": "d", "commits": [
            {"sha": "a", "subject": "feat: one"}, {"sha": "b", "subject": "chore: x"}]},
        {"tag": "v0.3.12.0", "previous": "v0.3.11.0", "date": "d", "commits": [
            {"sha": "c", "subject": "feat: two"}, {"sha": "d", "subject": "chore: x"},
            {"sha": "e", "subject": "test: y"}]},
        {"tag": "v0.3.11.0", "previous": "v0.3.10.0", "date": "d", "commits": [
            {"sha": "f", "subject": "chore: x"}]},
        {"tag": "v0.3.10.0", "previous": "v0.3.9.0", "date": "d", "commits": [
            {"sha": "g", "subject": "feat: three"}]}
    ]}));
    assert_eq!(hidden_label(&n[0]).as_deref(), Some("+1 internal change"));
    assert_eq!(hidden_label(&n[1]).as_deref(), Some("+2 internal changes"));
    // A maintenance release says so instead; none hidden: nothing.
    assert_eq!(hidden_label(&n[2]), None);
    assert_eq!(hidden_label(&n[3]), None);
    assert_eq!(
        page::diff_title(&n[0]),
        "Every commit in v0.3.12.1 on GitHub"
    );
    // "this version": `compareVersions(note.tag, currentTag) === 0`.
    assert!(is_current(&n[0], "v0.3.12.1"));
    assert!(is_current(&n[0], "0.3.12.1"));
    assert!(!is_current(&n[1], "v0.3.12.1"));
    let three = parse_release_notes(&json!({"releases": [
        {"tag": "v0.3.12", "previous": "v0.3.11", "date": "d", "commits": []}]}));
    assert!(is_current(&three[0], "v0.3.12.0"));
}

#[test]
fn release_dates_print_as_en_us_does_in_node_22() {
    const TOKYO: i32 = 9 * 3600;
    const LA: i32 = -8 * 3600;
    for (iso, utc, tokyo, la) in [
        (
            "2026-11-18T20:56:25Z",
            "Nov 18, 2026",
            "Nov 19, 2026",
            "Nov 18, 2026",
        ),
        (
            "2026-11-18T23:56:25Z",
            "Nov 18, 2026",
            "Nov 19, 2026",
            "Nov 18, 2026",
        ),
        (
            "2026-11-18T00:30:00Z",
            "Nov 18, 2026",
            "Nov 18, 2026",
            "Nov 17, 2026",
        ),
        (
            "2026-01-03T00:00:00Z",
            "Jan 3, 2026",
            "Jan 3, 2026",
            "Jan 2, 2026",
        ),
        (
            "2026-11-18T20:56:25+05:00",
            "Nov 18, 2026",
            "Nov 19, 2026",
            "Nov 18, 2026",
        ),
        // A date-only form is UTC.
        ("2026-11-18", "Nov 18, 2026", "Nov 18, 2026", "Nov 17, 2026"),
        // Unpadded years; before year 1 the era's year, with no era.
        ("0005-01-01T12:00:00Z", "Jan 1, 5", "Jan 1, 5", "Jan 1, 5"),
        ("0000-06-01T12:00:00Z", "Jun 1, 1", "Jun 1, 1", "Jun 1, 1"),
        (
            "-000001-06-01T12:00:00Z",
            "Jun 1, 2",
            "Jun 1, 2",
            "Jun 1, 2",
        ),
        (
            "+010000-06-01T12:00:00Z",
            "Jun 1, 10000",
            "Jun 1, 10000",
            "Jun 1, 10000",
        ),
        // Invalid: "".
        ("", "", "", ""),
        ("x", "", "", ""),
    ] {
        assert_eq!(format_release_date_at(iso, 0), utc, "{iso} UTC");
        assert_eq!(format_release_date_at(iso, TOKYO), tokyo, "{iso} Tokyo");
        assert_eq!(format_release_date_at(iso, LA), la, "{iso} LA");
    }
    // An offset chrono can't hold is no date rather than a panic.
    assert_eq!(format_release_date_at("2026-01-03T00:00:00Z", 86_400), "");
}

#[test]
fn the_demo() {
    let notes = demo_notes();
    assert_eq!(notes.len(), 40);
    assert_eq!(notes[0].tag, DEMO_CURRENT);
    assert!(is_current(&notes[0], DEMO_CURRENT));
    let p = ready(notes.clone());
    assert_eq!(p.maintenance(), 11);
    assert_eq!(p.listed().len(), 29);
    assert_eq!(p.more(), 4);
    // The newest has several groups and hidden commits.
    assert!(notes[0].groups.len() >= 2);
    assert!(hidden_label(&notes[0]).is_some());
    assert_eq!(demo_file()["head"], DEMO_CURRENT);
}

#[test]
fn search_filters_resets_limit_and_formats_changelog_labels() {
    use claudius_release_notes::page::{new_since_summary, no_matches_label, search_summary};

    let mut p = ready(demo_notes());
    p.show_more();
    assert_eq!(p.limit, 50);
    // Searching resets limit to PAGE_SIZE and matches across all releases.
    p.set_query(DEMO_CURRENT);
    assert!(p.searching());
    assert_eq!(p.limit, 25);
    assert_eq!(p.listed().len(), 1);
    assert_eq!(p.listed()[0].tag, DEMO_CURRENT);
    assert_eq!(search_summary(1, 40), "1 of 40 releases match");
    assert_eq!(search_summary(1, 1), "1 of 1 release match");
    assert_eq!(
        new_since_summary(3, "0.3.320.0"),
        "3 new since your last update (v0.3.320.0)"
    );
    assert_eq!(
        new_since_summary(1, "v0.3.320.0"),
        "1 new since your last update (v0.3.320.0)"
    );
    assert_eq!(
        no_matches_label("  zzz  "),
        "No releases match \u{201c}zzz\u{201d}."
    );
}
