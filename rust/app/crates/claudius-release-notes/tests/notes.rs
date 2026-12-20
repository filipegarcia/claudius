//! `lib/shared/release-notes.ts`, ported: tests/unit/release-notes.test.ts's
//! "release notes model" and "decideWhatsNew" blocks, and the edge inputs a
//! node 22 run of the real module answered (scratch `versions.mjs`, U14e):
//! `parseInt`'s whitespace, signs and overflow, `|| 0`, the `v` prefix, the
//! regexes' anchors, the file's malformed shapes and the stable sort.

use claudius_release_notes::notes::{
    WhatsNewDecision, compare_versions, decide_whats_new, is_version, later_version,
    parse_release_notes, releases_in_range,
};
use serde_json::{Value, json};

/// The TS test's file.
fn file() -> Value {
    json!({
        "version": 1,
        "head": "v0.3.12.1",
        "releases": [
            {"tag": "v0.3.12.0", "previous": "v0.3.11.3", "date": "2026-01-02T00:00:00Z",
             "commits": [{"sha": "c1", "subject": "chore: bump"}]},
            {"tag": "v0.3.12.1", "previous": "v0.3.12.0", "date": "2026-01-03T00:00:00Z",
             "commits": [{"sha": "b2", "subject": "fix(chat): newer fix"},
                         {"sha": "b1", "subject": "feat(chat): a feature"}]},
            {"tag": "v0.3.11.3", "previous": "v0.3.11.2", "date": "2026-01-01T00:00:00Z",
             "commits": [{"sha": "a1", "subject": "fix(files): old fix"}]},
            {"tag": "nope", "previous": "v0.3.11.2", "date": "", "commits": []}
        ]
    })
}

#[test]
fn parse_release_notes_validates_classifies_and_sorts_newest_first() {
    let notes = parse_release_notes(&file());
    let tags: Vec<&str> = notes.iter().map(|n| n.tag.as_str()).collect();
    assert_eq!(tags, ["v0.3.12.1", "v0.3.12.0", "v0.3.11.3"]);
    let keys: Vec<&str> = notes[0].groups.iter().map(|g| g.key.as_str()).collect();
    assert_eq!(keys, ["feat", "fix"]);
    assert_eq!(
        notes[0].compare_url,
        "https://github.com/filipegarcia/claudius/compare/v0.3.12.0...v0.3.12.1"
    );
    // Maintenance-only.
    assert_eq!((notes[1].shown, notes[1].total), (0, 1));
    assert!(parse_release_notes(&Value::Null).is_empty());
    assert!(parse_release_notes(&json!({"releases": "x"})).is_empty());
}

#[test]
fn releases_in_range_is_after_exclusive_up_to_inclusive_newest_first() {
    let notes = parse_release_notes(&file());
    let tags = |v: Vec<&claudius_release_notes::notes::ReleaseNote>| {
        v.iter().map(|n| n.tag.clone()).collect::<Vec<_>>()
    };
    assert_eq!(
        tags(releases_in_range(&notes, Some("0.3.11.3"), "0.3.12.1")),
        ["v0.3.12.1", "v0.3.12.0"]
    );
    assert_eq!(
        tags(releases_in_range(&notes, None, "0.3.12.0")),
        ["v0.3.12.0", "v0.3.11.3"]
    );
}

#[test]
fn compare_versions_is_numeric_and_ignores_the_v_prefix() {
    assert_eq!(compare_versions("0.3.9.10", "v0.3.9.9"), 1);
    assert_eq!(compare_versions("v0.3.322", "0.3.322.0"), 0);
    assert_eq!(compare_versions("0.3.100.0", "0.3.99.5"), 1);
}

#[test]
fn compare_versions_matches_node_22_on_edge_inputs() {
    let nines = "9".repeat(400);
    let long = format!("1.{nines}");
    let cases: Vec<(&str, &str, i32)> = vec![
        ("", "", 0),
        ("", "0", 0),
        ("v", "", 0),
        // One `v` only; a capital one is no prefix.
        ("vv1", "1", -1),
        ("V1", "1", -1),
        ("1", "v1", 0),
        ("v1", "1", 0),
        ("v2", "1", 1),
        // Missing parts are 0, however many.
        ("1.2", "1.2.0.0.0", 0),
        ("1.2", "1.2.0.0.1", -1),
        // `parseInt`: a sign, leading JS whitespace, trailing junk.
        ("-1", "0", -1),
        ("-0", "0", 0),
        ("+3", "3", 0),
        (" 7", "7", 0),
        ("\u{a0}7", "7", 0),
        ("\u{feff}7", "7", 0),
        ("\u{2028}7", "7", 0),
        ("\u{3000}7", "7", 0),
        // NEL isn't JS whitespace: NaN, so 0.
        ("\u{85}7", "7", -1),
        ("7x", "7", 0),
        ("1e3", "1", 0),
        ("0x10", "0", 0),
        ("1.x", "1.0", 0),
        ("1..2", "1.0.2", 0),
        ("abc", "0", 0),
        ("abc", "1", -1),
        // Non-ASCII digits aren't digits.
        ("\u{661}", "1", -1),
        ("1\u{661}", "1", 0),
        ("12\u{a0}", "12", 0),
        // Doubles: past 2^53 neighbours are equal.
        ("9007199254740993", "9007199254740992", 0),
        ("99999999999999999999", "99999999999999999998", 0),
        ("99999999999999999999", "100000000000000000000", 0),
        // Infinity, and Infinity - Infinity = NaN, which counts as greater.
        (&nines, "1", 1),
        (&nines, &nines, 1),
        ("1", &nines, -1),
        (&long, &long, 1),
        ("0.3.1.0", "0.3.1", 0),
    ];
    for (a, b, want) in cases {
        assert_eq!(compare_versions(a, b), want, "{a:?} vs {b:?}");
    }
}

#[test]
fn is_version_matches_node_22() {
    for (v, want) in [
        ("0.3.322.2", true),
        ("v0.3.322.2", true),
        ("0.3.322", true),
        ("0.3", false),
        ("0.3.322.2.1", false),
        ("vv0.3.322.2", false),
        ("0.3.322.1234567", false),
        ("123456.1.1", true),
        ("1234567.1.1", false),
        (" 0.3.1", false),
        ("0.3.1\n", false),
        ("0.3.1 ", false),
        ("\u{660}.1.1", false),
        ("", false),
        ("V0.3.1", false),
        ("0..3.1", false),
        ("0.3.1.", false),
    ] {
        assert_eq!(is_version(Some(v)), want, "{v:?}");
    }
    assert!(!is_version(None));
}

#[test]
fn decide_whats_new_as_the_ts() {
    use WhatsNewDecision::*;
    // First run is quiet.
    assert_eq!(decide_whats_new(None, "0.3.322.2"), FirstRun);
    assert_eq!(decide_whats_new(Some("garbage"), "0.3.322.2"), FirstRun);
    // An upgrade shows everything since the last seen version.
    assert_eq!(
        decide_whats_new(Some("0.3.318.0"), "0.3.322.2"),
        Show {
            since: "0.3.318.0".into()
        }
    );
    // Same version or a downgrade shows nothing.
    assert_eq!(decide_whats_new(Some("0.3.322.2"), "0.3.322.2"), Nothing);
    assert_eq!(decide_whats_new(Some("0.3.322.2"), "0.3.320.0"), Nothing);
    // node 22: a current that isn't a version shows nothing, first run or not.
    assert_eq!(decide_whats_new(Some("0.3.1"), "nope"), Nothing);
    assert_eq!(decide_whats_new(None, "nope"), Nothing);
    assert_eq!(
        decide_whats_new(Some("v0.3.1.0"), "0.3.1.1"),
        Show {
            since: "v0.3.1.0".into()
        }
    );
    assert_eq!(decide_whats_new(Some("0.3.1"), "0.3.1.0"), Nothing);
}

#[test]
fn later_version_never_moves_backwards() {
    assert_eq!(later_version(Some("0.3.322.2"), "0.3.320.0"), "0.3.322.2");
    assert_eq!(later_version(Some("0.3.320.0"), "0.3.322.2"), "0.3.322.2");
    assert_eq!(later_version(None, "0.3.322.2"), "0.3.322.2");
    // node 22.
    assert_eq!(later_version(Some("garbage"), "0.3.1.0"), "0.3.1.0");
    // Greater, but not a version.
    assert_eq!(later_version(Some("9"), "0.3.1.0"), "0.3.1.0");
    assert_eq!(later_version(Some("v0.3.3"), "0.3.2.9"), "v0.3.3");
    assert_eq!(later_version(Some("0.3.2"), "x"), "0.3.2");
    assert_eq!(later_version(Some("v0.3.2.0"), "0.3.2"), "0.3.2");
    assert_eq!(later_version(Some("0.3.2"), "v0.3.2.0"), "v0.3.2.0");
}

#[test]
fn parse_release_notes_drops_what_the_ts_drops() {
    for f in [
        json!(5),
        json!("x"),
        json!([]),
        json!({}),
        json!({"releases": null}),
        json!({"releases": {}}),
        json!({"releases": [null, 1, "x", [], {"tag": "v0.3.1.1"}]}),
        json!({"releases": [{"tag": "v0.3.1.1", "previous": "v0.3.1.0", "date": "", "commits": {}}]}),
        json!({"releases": [{"tag": "v0.3.1.1", "previous": "v0.3.1.0", "date": 5, "commits": []}]}),
        json!({"releases": [{"tag": "v0.3.1.1", "previous": "0.3.1.0", "date": "", "commits": []}]}),
        json!({"releases": [{"tag": "v0.3.1.1 ", "previous": "v0.3.1.0", "date": "", "commits": []}]}),
        json!({"releases": [{"tag": "v12345.1.1", "previous": "v0.3.0", "date": "d", "commits": []}]}),
        json!({"releases": [{"previous": "v0.3.1.0", "date": "", "commits": []}]}),
        json!({"releases": [{"tag": "v0.3.1.1", "date": "", "commits": []}]}),
        json!({"releases": [{"tag": "v0.3.1.1", "previous": "v0.3.1.0", "commits": []}]}),
        json!({"releases": [{"tag": "v0.3.1.1", "previous": "v0.3.1.0", "date": ""}]}),
    ] {
        assert!(parse_release_notes(&f).is_empty(), "{f}");
    }
    // A 3-part release tag is one.
    let three = parse_release_notes(
        &json!({"releases": [{"tag": "v0.3.1", "previous": "v0.3.0", "date": "d", "commits": []}]}),
    );
    assert_eq!(
        three[0].to_json(),
        json!({"from": "v0.3.0", "to": "v0.3.1", "total": 0, "groups": [],
               "compareUrl": "https://github.com/filipegarcia/claudius/compare/v0.3.0...v0.3.1",
               "tag": "v0.3.1", "date": "d", "shown": 0})
    );
}

/// The mixed file node 22 parsed: odd commits dropped from `total`, the
/// parity suffix cut, a duplicate subject shown once (the newest), the
/// first line only, the sort stable for equal versions.
#[test]
fn parse_release_notes_matches_node_22_on_a_mixed_file() {
    let input = json!({"releases": [
        {"tag": "v0.3.1.1", "previous": "v0.3.1.0", "date": "2026-01-02T00:00:00Z", "commits": [
            null, 5, "fix: s", {"sha": 1, "subject": "fix: n"}, {"sha": "abc", "subject": 2},
            {"sha": "0123456789abcdef", "subject": "fix(chat): A fix (CC 2.1.300)"},
            {"sha": "b2", "subject": "fix(chat): a FIX"},
            {"sha": "b3", "subject": "feat: \u{e9}t\u{e9} mode"},
            {"sha": "b4", "subject": "perf(ci): internal"},
            {"sha": "b5", "subject": "refactor: tidy up\nbody"},
            {"sha": "b6", "subject": "Merge pull request #1"}
        ]},
        {"tag": "v0.3.1", "previous": "v0.3.0.9", "date": "x", "commits": []},
        {"tag": "v0.3.1.0", "previous": "v0.3.0.9", "date": "y", "commits": []},
        {"tag": "v0.3.10.0", "previous": "v0.3.9.0", "date": "z", "commits": [{"sha": "c", "subject": "chore: x"}]},
        {"tag": "v0.3.9.0", "previous": "v0.3.8.0", "date": "w", "commits": []}
    ]});
    // node 22's output, verbatim.
    let want: Value = serde_json::from_str(r#"[{"from":"v0.3.9.0","to":"v0.3.10.0","total":1,"groups":[],"compareUrl":"https://github.com/filipegarcia/claudius/compare/v0.3.9.0...v0.3.10.0","tag":"v0.3.10.0","date":"z","shown":0},{"from":"v0.3.8.0","to":"v0.3.9.0","total":0,"groups":[],"compareUrl":"https://github.com/filipegarcia/claudius/compare/v0.3.8.0...v0.3.9.0","tag":"v0.3.9.0","date":"w","shown":0},{"from":"v0.3.1.0","to":"v0.3.1.1","total":6,"groups":[{"key":"feat","title":"New","entries":[{"scope":null,"text":"Été mode","sha":"b3"}]},{"key":"fix","title":"Fixes","entries":[{"scope":"chat","text":"A fix","sha":"01234567"}]},{"key":"improve","title":"Improvements","entries":[{"scope":null,"text":"Tidy up","sha":"b5"}]}],"compareUrl":"https://github.com/filipegarcia/claudius/compare/v0.3.1.0...v0.3.1.1","tag":"v0.3.1.1","date":"2026-01-02T00:00:00Z","shown":3},{"from":"v0.3.0.9","to":"v0.3.1","total":0,"groups":[],"compareUrl":"https://github.com/filipegarcia/claudius/compare/v0.3.0.9...v0.3.1","tag":"v0.3.1","date":"x","shown":0},{"from":"v0.3.0.9","to":"v0.3.1.0","total":0,"groups":[],"compareUrl":"https://github.com/filipegarcia/claudius/compare/v0.3.0.9...v0.3.1.0","tag":"v0.3.1.0","date":"y","shown":0}]"#).unwrap();
    let got: Vec<Value> = parse_release_notes(&input)
        .iter()
        .map(|n| n.to_json())
        .collect();
    assert_eq!(Value::Array(got.clone()), want);
    // Key order too.
    assert_eq!(
        serde_json::to_string(&got).unwrap(),
        serde_json::to_string(&want).unwrap()
    );
    let notes = parse_release_notes(&input);
    let tags = |v: Vec<&claudius_release_notes::notes::ReleaseNote>| {
        v.iter().map(|n| n.tag.clone()).collect::<Vec<_>>()
    };
    // node 22's `releasesInRange` over it.
    assert_eq!(
        tags(releases_in_range(&notes, None, "0.3.10.0")),
        ["v0.3.10.0", "v0.3.9.0", "v0.3.1.1", "v0.3.1", "v0.3.1.0"]
    );
    assert_eq!(
        tags(releases_in_range(&notes, Some("0.3.1.0"), "0.3.10.0")),
        ["v0.3.10.0", "v0.3.9.0", "v0.3.1.1"]
    );
    assert_eq!(
        tags(releases_in_range(&notes, Some("0.3.1"), "0.3.9.0")),
        ["v0.3.9.0", "v0.3.1.1"]
    );
    assert!(releases_in_range(&notes, None, "0.3.0").is_empty());
    assert!(releases_in_range(&notes, Some("v0.3.9.0"), "v0.3.9.0").is_empty());
}

/// `shown` counts entries across the groups, not groups.
#[test]
fn shown_counts_every_entry() {
    let notes = parse_release_notes(&json!({"releases": [
        {"tag": "v0.3.2.0", "previous": "v0.3.1.0", "date": "d", "commits": [
            {"sha": "a", "subject": "feat: one"}, {"sha": "b", "subject": "feat: two"},
            {"sha": "c", "subject": "fix: three"}, {"sha": "d", "subject": "docs: four"}]}
    ]}));
    assert_eq!(notes[0].groups.len(), 2);
    assert_eq!(
        (notes[0].shown, notes[0].total, notes[0].hidden()),
        (3, 4, 1)
    );
}

/// tests/unit/release-notes.test.ts's end-to-end check through the parser
/// (the generator's file for a real repo: `docs: internal` is hidden).
#[test]
fn a_generated_file_end_to_end() {
    let file = json!({"version": 1, "head": "v1.2.3.2", "releases": [
        {"tag": "v1.2.3.2", "previous": "v1.2.3.1", "date": "2026-01-03T00:00:00Z",
         "commits": [{"sha": "cccccccc", "subject": "fix(files): a fix"}]},
        {"tag": "v1.2.3.1", "previous": "v1.2.3.0", "date": "2026-01-02T00:00:00Z",
         "commits": [{"sha": "bbbbbbbb", "subject": "docs: internal"},
                     {"sha": "aaaaaaaa", "subject": "feat(chat): first feature"}]}
    ]});
    let notes = parse_release_notes(&file);
    assert_eq!(
        (notes[0].tag.as_str(), notes[0].shown, notes[0].total),
        ("v1.2.3.2", 1, 1)
    );
    assert_eq!(
        (notes[1].tag.as_str(), notes[1].shown, notes[1].total),
        ("v1.2.3.1", 1, 2)
    );
    assert_eq!(notes[1].groups[0].entries[0].text, "First feature");
}

#[test]
fn seen_versions_advance_and_since_last_update_tracks_upgrades() {
    use claudius_release_notes::notes::{
        SeenVersions, advance_seen_versions, is_new_since, since_last_update,
    };

    // First run: sets last_seen, no previous_seen.
    let s1 = advance_seen_versions(&SeenVersions::default(), "0.3.340.0");
    assert_eq!(s1.last_seen, "0.3.340.0");
    assert_eq!(s1.previous_seen, None);

    // Real upgrade: previous_seen moves to old last_seen.
    let s2 = advance_seen_versions(
        &SeenVersions {
            last_seen: Some(s1.last_seen.clone()),
            previous_seen: s1.previous_seen.clone(),
        },
        "0.3.345.0",
    );
    assert_eq!(s2.last_seen, "0.3.345.0");
    assert_eq!(s2.previous_seen.as_deref(), Some("0.3.340.0"));

    // Re-recording the same or an older version keeps previous_seen intact.
    let s3 = advance_seen_versions(
        &SeenVersions {
            last_seen: Some(s2.last_seen.clone()),
            previous_seen: s2.previous_seen.clone(),
        },
        "0.3.345.0",
    );
    assert_eq!(s3.last_seen, "0.3.345.0");
    assert_eq!(s3.previous_seen.as_deref(), Some("0.3.340.0"));

    // since_last_update uses previous_seen once last_seen caught up to current.
    assert_eq!(
        since_last_update(
            &SeenVersions {
                last_seen: Some("0.3.345.0".into()),
                previous_seen: Some("0.3.340.0".into()),
            },
            "0.3.345.0"
        )
        .as_deref(),
        Some("0.3.340.0")
    );
    // If last_seen is still behind current (window hasn't advanced it yet), last_seen is the baseline.
    assert_eq!(
        since_last_update(
            &SeenVersions {
                last_seen: Some("0.3.342.0".into()),
                previous_seen: Some("0.3.340.0".into()),
            },
            "0.3.345.0"
        )
        .as_deref(),
        Some("0.3.342.0")
    );

    assert!(is_new_since("v0.3.345.0", Some("0.3.340.0"), "0.3.345.0"));
    assert!(is_new_since("v0.3.341.0", Some("0.3.340.0"), "0.3.345.0"));
    assert!(!is_new_since("v0.3.340.0", Some("0.3.340.0"), "0.3.345.0"));
    assert!(!is_new_since("v0.3.346.0", Some("0.3.340.0"), "0.3.345.0"));
    assert!(!is_new_since("v0.3.345.0", None, "0.3.345.0"));
}

#[test]
fn filter_release_notes_matches_tag_text_and_scope_literally() {
    use claudius_release_notes::notes::filter_release_notes;

    let notes = parse_release_notes(&json!({
        "releases": [
            {
                "tag": "v0.3.345.0",
                "previous": "v0.3.344.0",
                "date": "2026-12-12T00:00:00Z",
                "commits": [
                    {"sha": "a1", "subject": "feat(changelog): add search box"},
                ],
            },
            {
                "tag": "v0.3.344.0",
                "previous": "v0.3.343.0",
                "date": "2026-12-11T00:00:00Z",
                "commits": [
                    {"sha": "b1", "subject": "chore: internal maintenance only"},
                ],
            },
            {
                "tag": "v0.3.343.0",
                "previous": "v0.3.342.0",
                "date": "2026-12-10T00:00:00Z",
                "commits": [
                    {"sha": "c1", "subject": "fix(doctor): handle [regex] chars literally"},
                ],
            },
        ]
    }));

    // Blank query returns all notes unchanged.
    assert_eq!(filter_release_notes(&notes, "   ").len(), 3);
    // Finds hidden maintenance release by version tag.
    let by_tag = filter_release_notes(&notes, "344");
    assert_eq!(by_tag.len(), 1);
    assert_eq!(by_tag[0].tag, "v0.3.344.0");
    // Case-insensitive match on entry scope.
    let by_scope = filter_release_notes(&notes, "CHANGELOG");
    assert_eq!(by_scope.len(), 1);
    assert_eq!(by_scope[0].tag, "v0.3.345.0");
    // Literal substring (regex metacharacters don't act as regex).
    let literal = filter_release_notes(&notes, "[regex]");
    assert_eq!(literal.len(), 1);
    assert_eq!(literal[0].tag, "v0.3.343.0");
    // No matches.
    assert!(filter_release_notes(&notes, "nonexistent-needle").is_empty());
}
