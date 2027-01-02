//! The Skills page's rules without GPUI: the name helpers (the TS unit
//! tests of `skillMdName` / `ignoredSkillMdName` /
//! `visualizeHiddenNameUnicode`, tests/unit/skill-names.test.ts and
//! cc-parity-2.1.299-skill-not-offered.test.ts), the row helpers, the
//! requests and how their answers are read, and the page model's flows,
//! each named after the TS rule it pins.

use claudius_skills::data::{self, Reply, request};
use claudius_skills::page::{Active, After, Dialog, Out, Put, SkillsPage};
use claudius_skills::types::{
    self, IaScope, ScopeFiles, SkillFile, SkillScope, ignored_name_shown, ignored_skill_md_name,
    is_creatable_name, scopes_from_json, skill_md_name, template_for,
};
use claudius_transport::Response;
use serde_json::{Value, json};

const CWD: &str = "/w/proj";

fn file(scope: SkillScope, name: &str, fm: Value) -> SkillFile {
    SkillFile {
        scope,
        name: name.into(),
        path: format!("/x/{name}/SKILL.md"),
        frontmatter: fm,
        body: String::new(),
        raw: format!("raw of {name}"),
        not_offered: !claudius_core::skill_names::is_engine_offerable_name(name),
    }
}

fn scopes(user: &[&str], project: &[&str]) -> Vec<ScopeFiles> {
    vec![
        ScopeFiles {
            scope: SkillScope::User,
            files: user
                .iter()
                .map(|n| file(SkillScope::User, n, json!({})))
                .collect(),
        },
        ScopeFiles {
            scope: SkillScope::Project,
            files: project
                .iter()
                .map(|n| file(SkillScope::Project, n, json!({})))
                .collect(),
        },
    ]
}

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: bytes::Bytes::from(body.to_owned()),
    }
}

/// A page mounted over `CWD` whose first read answered `s`.
fn loaded(s: Vec<ScopeFiles>) -> SkillsPage {
    let (mut p, _) = SkillsPage::mount(CWD);
    p.list_settled(CWD, IaScope::Workspace, Ok(s), After::Nothing);
    p
}

// ---- skill-names.test.ts / cc-parity-2.1.299 ----------------------------------

#[test]
fn skill_md_name_returns_the_skill_md_name_only_when_it_differs_from_the_folder() {
    assert_eq!(
        skill_md_name(
            &json!({"name": "code-review"}),
            "\u{30EC}\u{30D3}\u{30E5}\u{30FC}"
        ),
        Some("code-review".into())
    );
    assert_eq!(skill_md_name(&json!({"name": "same"}), "same"), None);
    assert_eq!(
        skill_md_name(&json!({"name": "  padded  "}), "folder"),
        None
    );
}

#[test]
fn skill_md_name_treats_composed_and_decomposed_spellings_as_the_same_name() {
    assert_eq!(
        skill_md_name(&json!({"name": "caf\u{e9}"}), "cafe\u{301}"),
        None
    );
    assert_eq!(
        skill_md_name(&json!({"name": "cafe\u{301}"}), "caf\u{e9}"),
        None
    );
}

#[test]
fn skill_md_name_ignores_a_missing_empty_or_non_string_name() {
    assert_eq!(skill_md_name(&json!({}), "x"), None);
    assert_eq!(skill_md_name(&json!({"name": ""}), "x"), None);
    assert_eq!(skill_md_name(&json!({"name": 42}), "x"), None);
    assert_eq!(skill_md_name(&json!({"name": ["a"]}), "x"), None);
    assert_eq!(skill_md_name(&Value::Null, "x"), None);
    // Whitespace only: `name.trim()` is empty.
    assert_eq!(skill_md_name(&json!({"name": " \u{feff} "}), "x"), None);
}

#[test]
fn skill_md_name_refuses_edge_whitespace_and_keeps_inner_spaces() {
    // JS `trim` only strips characters the engine refuses anyway, so an
    // edge tab or space hides the name.
    assert_eq!(skill_md_name(&json!({"name": "review\t"}), "x"), None);
    assert_eq!(skill_md_name(&json!({"name": " review"}), "x"), None);
    assert_eq!(
        skill_md_name(&json!({"name": "code review"}), "x"),
        Some("code review".into())
    );
}

#[test]
fn a_refused_md_name_is_not_shown_as_a_second_name_but_reported_as_ignored() {
    let bad = "review\u{FE0F}";
    assert_eq!(skill_md_name(&json!({"name": bad}), "folder"), None);
    assert_eq!(
        ignored_skill_md_name(&json!({"name": bad})),
        Some(bad.into())
    );
    assert_eq!(
        ignored_skill_md_name(&json!({"name": "a<b"})),
        Some("a<b".into())
    );
    // The engine folds &lt; / &gt; back to < before checking.
    assert_eq!(
        ignored_skill_md_name(&json!({"name": "a&lt;b"})),
        Some("a&lt;b".into())
    );
    assert_eq!(
        ignored_skill_md_name(&json!({"name": "a&gt;b"})),
        Some("a&gt;b".into())
    );
    assert_eq!(skill_md_name(&json!({"name": "a&gt;b"}), "folder"), None);
}

#[test]
fn a_valid_missing_or_non_string_md_name_is_not_reported_as_ignored() {
    assert_eq!(ignored_skill_md_name(&json!({"name": "code-review"})), None);
    assert_eq!(
        skill_md_name(&json!({"name": "code-review"}), "folder"),
        Some("code-review".into())
    );
    assert_eq!(ignored_skill_md_name(&json!({})), None);
    assert_eq!(ignored_skill_md_name(&json!({"name": ""})), None);
    assert_eq!(ignored_skill_md_name(&json!({"name": "   "})), None);
    assert_eq!(ignored_skill_md_name(&json!({"name": 42})), None);
    assert_eq!(ignored_skill_md_name(&Value::Null), None);
}

#[test]
fn visualize_hidden_name_unicode_renders_every_refused_hidden_character_as_a_token() {
    assert_eq!(
        claudius_core::skill_names::visualize_hidden_name_unicode("deploy\u{3164}"),
        ("deploy\u{2039}U+3164\u{203A}".into(), 1)
    );
    assert_eq!(
        types::visualized("a\u{FE0F}\u{A0}b"),
        "a\u{2039}U+FE0F\u{203A}\u{2039}U+00A0\u{203A}b"
    );
    assert_eq!(types::visualized("plain name"), "plain name");
}

// ---- page.tsx's own helpers ----------------------------------------------------

#[test]
fn ignored_md_name_shows_edge_and_doubled_spaces_as_tokens() {
    let sp = "\u{2039}U+0020\u{203A}";
    assert_eq!(ignored_name_shown(" triage "), format!("{sp}triage{sp}"));
    assert_eq!(ignored_name_shown("a  b"), format!("a{sp}{sp}b"));
    assert_eq!(ignored_name_shown("a b"), "a b");
    assert_eq!(ignored_name_shown("a b  c "), format!("a b{sp}{sp}c{sp}"));
    assert_eq!(ignored_name_shown("  "), format!("{sp}{sp}"));
    assert_eq!(ignored_name_shown(" "), sp);
    assert_eq!(
        ignored_name_shown("x\u{FE0F} y"),
        "x\u{2039}U+FE0F\u{203A} y"
    );
    assert_eq!(ignored_name_shown(""), "");
}

#[test]
fn the_create_rule_is_ascii_word_characters_dots_and_dashes() {
    for ok in ["my-skill", "v1.2_beta", "A", ".", "..", "x-"] {
        assert!(is_creatable_name(ok), "{ok}");
    }
    for bad in [
        "",
        "my skill",
        "a/b",
        "caf\u{e9}",
        "\u{30EC}\u{30D3}",
        "a$b",
        "a\nb",
        "a+b",
    ] {
        assert!(!is_creatable_name(bad), "{bad:?}");
    }
}

#[test]
fn the_template_gets_the_new_name_in_its_first_name_line() {
    let t = template_for("deploy");
    assert!(t.starts_with("---\nname: deploy\ndescription: One-line description"));
    assert_eq!(t.matches("name: deploy").count(), 1);
    assert_eq!(
        t.len(),
        types::TEMPLATE.len() + "deploy".len() - "my-skill".len()
    );
    assert!(t.ends_with("long skill docs get skipped.\n"));
    assert!(
        t.contains("allowed-tools:\n  - Read\n  - Grep\n  - Glob\n  - Bash\n---\n\n# My skill\n")
    );
}

#[test]
fn the_delete_confirm_names_the_skill_with_its_hidden_characters_and_the_scope() {
    assert_eq!(
        types::delete_message(SkillScope::Project, "deploy\u{3164}"),
        "Delete skill \"deploy\u{2039}U+3164\u{203A}\" and its directory from Project (.claude/skills)?"
    );
    assert_eq!(
        types::delete_message(SkillScope::User, "pdf"),
        "Delete skill \"pdf\" and its directory from User (~/.claude/skills)?"
    );
}

#[test]
fn the_labels_and_titles_are_the_tsx_ones() {
    assert_eq!(SkillScope::User.label(), "User (~/.claude/skills)");
    assert_eq!(SkillScope::Project.label(), "Project (.claude/skills)");
    assert_eq!(IaScope::Workspace.skill_scope(), SkillScope::Project);
    assert_eq!(IaScope::Account.skill_scope(), SkillScope::User);
    assert_eq!(IaScope::default(), IaScope::Workspace);
    assert_eq!(
        types::not_offered_title(),
        "Claude Code won't offer this skill until its folder is renamed: a name may not hold hidden, direction-changing or blank-like characters, < or >, or be over 256 characters."
    );
    assert_eq!(
        types::ignored_name_title(),
        "Claude Code ignores this SKILL.md name and uses the folder name: a name may not hold hidden, direction-changing or blank-like characters, < or >, or be over 256 characters"
    );
}

#[test]
fn the_search_matches_name_md_name_description_and_tools_case_insensitively() {
    let f = file(
        SkillScope::Project,
        "release-notes",
        json!({"name": "Changelog", "description": "Draft NOTES", "allowed-tools": ["WebFetch", null, 3]}),
    );
    for q in [
        "release",
        "changelog",
        "draft notes",
        "webfetch",
        "notes changelog",
    ] {
        assert!(f.matches(q), "{q}");
    }
    assert!(
        f.matches("webfetch  3"),
        "the null tool joins as an empty item"
    );
    assert!(!f.matches("webfetch 3"));
    assert!(!f.matches("changelog notes"));
    assert!(!f.matches("bash"));
    // A non-string description joins as `String(d)`; a missing one as "".
    let n = file(SkillScope::Project, "n", json!({"description": 42}));
    assert!(n.matches("n  42"));
    // Lower-cased as JS does (no upper-case round trip: `ß` stays `ß`).
    let s = file(
        SkillScope::Project,
        "s",
        json!({"description": "Stra\u{df}e"}),
    );
    assert!(s.matches("stra\u{df}e"));
    let m = file(SkillScope::Project, "m", json!({}));
    assert!(m.matches("m   "));
    // A not-offered folder's SKILL.md name still matches (the search's
    // `skillMdName` doesn't check `notOffered`).
    let hidden = file(
        SkillScope::Project,
        "deploy\u{3164}",
        json!({"name": "ship"}),
    );
    assert!(hidden.not_offered);
    assert!(hidden.matches("ship"));
    assert_eq!(hidden.shown_md_name(), None);
}

#[test]
fn a_row_shows_a_truthy_description_and_at_most_its_array_tools() {
    let f = |fm: Value| file(SkillScope::User, "x", fm);
    assert_eq!(
        f(json!({"description": "d"})).description(),
        Some("d".into())
    );
    assert_eq!(f(json!({"description": ""})).description(), None);
    assert_eq!(f(json!({"description": 0})).description(), None);
    assert_eq!(f(json!({"description": 7})).description(), Some("7".into()));
    assert_eq!(f(json!({"description": true})).description(), None);
    assert_eq!(f(json!({})).description(), None);
    assert_eq!(
        f(json!({"allowed-tools": ["Read", 1, null, true]})).tools(),
        vec!["Read", "1", "", ""]
    );
    assert!(f(json!({"allowed-tools": "Read, Grep"})).tools().is_empty());
    assert!(f(json!({})).tools().is_empty());
}

#[test]
fn the_reply_is_read_as_its_scopes() {
    let d = json!({"cwd": CWD, "scopes": [
        {"scope": "user", "files": [{"scope": "user", "name": "a", "path": "/h/.claude/skills/a/SKILL.md",
          "frontmatter": {"name": "a"}, "body": "b", "raw": "r", "notOffered": false}]},
        {"scope": "project", "files": []}
    ]});
    let s = scopes_from_json(&d).unwrap();
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].scope, SkillScope::User);
    assert_eq!(s[0].files[0].name, "a");
    assert_eq!(s[0].files[0].raw, "r");
    assert_eq!(s[0].files[0].path, "/h/.claude/skills/a/SKILL.md");
    assert_eq!(s[0].files[0].frontmatter, json!({"name": "a"}));
    assert!(!s[0].files[0].not_offered);
    assert_eq!(s[1].scope, SkillScope::Project);
    assert!(s[1].files.is_empty());
    assert_eq!(
        scopes_from_json(&Value::Null),
        Err("Cannot read properties of null (reading 'scopes')".into())
    );
    assert_eq!(
        scopes_from_json(&json!({})),
        Err("d.scopes is not iterable".into())
    );
}

// ---- the requests -------------------------------------------------------------

#[test]
fn the_list_request_sends_the_cwd_only_when_there_is_one() {
    let r = request::list("/Users/me/my proj");
    assert_eq!(r.method, "GET");
    assert_eq!(r.url, "/api/skills?cwd=%2FUsers%2Fme%2Fmy%20proj");
    assert_eq!(request::list("").url, "/api/skills");
}

#[test]
fn the_put_request_is_scope_cwd_name_raw_in_that_order() {
    let r = request::put(SkillScope::Project, CWD, "x", "---\nname: x\n---\n");
    assert_eq!(r.method, "PUT");
    assert_eq!(r.url, "/api/skills");
    assert_eq!(
        r.headers,
        vec![("Content-Type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(
        std::str::from_utf8(r.body.as_deref().unwrap()).unwrap(),
        r#"{"scope":"project","cwd":"/w/proj","name":"x","raw":"---\nname: x\n---\n"}"#
    );
}

#[test]
fn the_delete_request_encodes_the_name_and_the_scope_and_cwd_params() {
    let r = request::delete(SkillScope::User, "/a b/c&d", "deploy\u{3164}");
    assert_eq!(r.method, "DELETE");
    assert_eq!(
        r.url,
        "/api/skills/deploy%E3%85%A4?scope=user&cwd=%2Fa+b%2Fc%26d"
    );
}

#[test]
fn a_list_answer_is_http_status_when_not_ok_else_its_json() {
    assert_eq!(
        data::read_list(&res(400, r#"{"error":"unknown cwd"}"#)),
        Err("HTTP 400".into())
    );
    assert_eq!(
        data::read_list(&res(200, r#"{"scopes":[]}"#)),
        Ok(Vec::new())
    );
    assert_eq!(
        data::read_list(&res(200, "\u{feff}{\"scopes\":[]}")),
        Ok(Vec::new())
    );
    let e = data::read_list(&res(200, "nope")).unwrap_err();
    assert!(e.starts_with("Unexpected token"), "{e}");
}

#[test]
fn a_write_answer_is_its_error_field_or_else_its_status() {
    assert_eq!(data::read_reply(&res(200, "{}")), Reply::Ok);
    assert_eq!(data::read_reply(&res(204, "")), Reply::Ok);
    assert_eq!(
        data::read_reply(&res(400, r#"{"error":"invalid skill name"}"#)),
        Reply::Failed("invalid skill name".into())
    );
    assert_eq!(data::read_reply(&res(500, "")), Reply::Failed("500".into()));
    assert_eq!(
        data::read_reply(&res(404, r#"{"error":null}"#)),
        Reply::Failed("404".into())
    );
    assert_eq!(
        data::read_reply(&res(400, r#""text""#)),
        Reply::Failed("400".into())
    );
    assert_eq!(
        data::read_reply(&res(400, r#"{"error":5}"#)),
        Reply::Failed("5".into())
    );
    assert_eq!(
        data::rejection_message("TypeError: fetch failed"),
        "fetch failed"
    );
    assert_eq!(data::rejection_message("boom"), "boom");
}

// ---- the page model -----------------------------------------------------------

#[test]
fn mounting_reads_the_list_showing_loading() {
    let (p, outs) = SkillsPage::mount(CWD);
    assert!(p.loading);
    assert_eq!(p.error, None);
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            ia_scope: IaScope::Workspace,
            after: After::Nothing
        }]
    );
}

#[test]
fn a_read_selects_the_first_skill_of_the_shown_scope_when_none_is() {
    let p = loaded(scopes(&["u1"], &["p1", "p2"]));
    assert!(!p.loading);
    assert_eq!(
        p.active,
        Some(Active {
            scope: SkillScope::Project,
            name: "p1".into()
        })
    );
    let e = p.editor.as_ref().unwrap();
    assert_eq!(
        (e.name.as_str(), e.draft.as_str(), e.dirty),
        ("p1", "raw of p1", false)
    );
    // The Account side picks the user scope's first.
    let (mut p, _) = SkillsPage::mount(CWD);
    p.list_settled(
        CWD,
        IaScope::Account,
        Ok(scopes(&["u1"], &["p1"])),
        After::Nothing,
    );
    assert_eq!(p.active.unwrap().name, "u1");
    // An empty shown scope selects nothing, even with skills on the other.
    let p = loaded(scopes(&["u1"], &[]));
    assert_eq!(p.active, None);
    assert_eq!(p.editor, None);
}

#[test]
fn a_read_keeps_the_selection_there_is() {
    let mut p = loaded(scopes(&[], &["p1", "p2"]));
    p.select(SkillScope::Project, "p2");
    p.refresh();
    p.list_settled(
        CWD,
        IaScope::Workspace,
        Ok(scopes(&[], &["p1", "p2"])),
        After::Nothing,
    );
    assert_eq!(p.active.as_ref().unwrap().name, "p2");
}

#[test]
fn a_failed_read_shows_its_error_and_keeps_the_last_list() {
    let mut p = loaded(scopes(&[], &["p1"]));
    let outs = p.refresh();
    assert_eq!(outs.len(), 1);
    assert!(p.loading);
    p.list_settled(
        CWD,
        IaScope::Workspace,
        Err("HTTP 500".into()),
        After::Nothing,
    );
    assert!(!p.loading);
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    assert_eq!(p.total_files(), 1);
    // The next read clears it.
    p.refresh();
    assert_eq!(p.error, None);
}

#[test]
fn the_scope_toggle_shows_one_scope_and_re_reads() {
    let mut p = loaded(scopes(&["u1", "u2", "u3"], &["p1"]));
    assert_eq!(p.total_files(), 1);
    assert_eq!(p.visible_scopes().len(), 1);
    assert_eq!(p.visible_scopes()[0].scope, SkillScope::Project);
    let outs = p.set_ia_scope(IaScope::Account);
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            ia_scope: IaScope::Account,
            after: After::Nothing
        }]
    );
    assert!(p.loading);
    assert_eq!(p.total_files(), 3);
    assert_eq!(p.visible_scopes()[0].scope, SkillScope::User);
    // The same side again: no re-read.
    assert!(p.set_ia_scope(IaScope::Account).is_empty());
    // The opened project skill stays open (the TS keeps `active`).
    assert_eq!(p.active.as_ref().unwrap().name, "p1");
    assert!(p.editor.is_some());
}

#[test]
fn the_search_filters_the_rows_but_not_the_count() {
    let mut p = loaded(scopes(&[], &["alpha", "beta", "alphabet"]));
    p.set_query("  ALPHA ");
    assert_eq!(p.q(), "alpha");
    let shown: Vec<_> = p
        .shown(p.visible_scopes()[0])
        .iter()
        .map(|f| f.name.clone())
        .collect();
    assert_eq!(shown, ["alpha", "alphabet"]);
    assert_eq!(p.total_files(), 3);
    assert_eq!(p.empty_line(), "No skills match.");
    p.set_query("zzz");
    assert!(p.shown(p.visible_scopes()[0]).is_empty());
    p.set_query("   ");
    assert_eq!(p.shown(p.visible_scopes()[0]).len(), 3);
    assert_eq!(p.empty_line(), "No skills here.");
}

#[test]
fn the_editor_remounts_from_raw_when_another_skill_opens() {
    let mut p = loaded(scopes(&["u1"], &["p1", "p2"]));
    p.edit("changed");
    assert!(p.editor.as_ref().unwrap().dirty);
    let g1 = p.editor.as_ref().unwrap().generation;
    // The same skill again keeps the draft.
    p.select(SkillScope::Project, "p1");
    assert_eq!(p.editor.as_ref().unwrap().draft, "changed");
    p.select(SkillScope::Project, "p2");
    assert_eq!(p.editor.as_ref().unwrap().draft, "changed", "asks first");
    p.answer_confirm(true);
    let e = p.editor.as_ref().unwrap();
    assert_eq!(
        (e.draft.as_str(), e.dirty, e.saving),
        ("raw of p2", false, false)
    );
    assert!(e.generation > g1);
    // Back to p1: a fresh draft.
    p.select(SkillScope::Project, "p1");
    assert_eq!(p.editor.as_ref().unwrap().draft, "raw of p1");
    // A skill in the hidden scope still opens (activeFile looks in both).
    p.select(SkillScope::User, "u1");
    assert_eq!(p.active_file().unwrap().scope, SkillScope::User);
    // A missing one shows no editor.
    p.select(SkillScope::User, "gone");
    assert_eq!(p.editor, None);
}

#[test]
fn save_is_enabled_only_when_dirty_and_not_saving() {
    let mut p = loaded(scopes(&[], &["p1"]));
    assert!(!p.can_save());
    assert!(p.save().is_empty());
    p.edit("new raw");
    assert!(p.can_save());
    p.error = Some("old".into());
    let outs = p.save();
    let g = p.editor.as_ref().unwrap().generation;
    assert_eq!(
        outs,
        vec![Out::Put {
            put: Put::Save { editor: g },
            scope: SkillScope::Project,
            cwd: CWD.into(),
            name: "p1".into(),
            raw: "new raw".into()
        }]
    );
    assert_eq!(p.error, None, "onSave clears the error first");
    assert!(p.editor.as_ref().unwrap().saving);
    assert!(!p.can_save());
    assert!(p.save().is_empty());
}

#[test]
fn a_saved_skill_re_reads_then_is_clean() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.edit("new raw");
    let outs = p.save();
    let Out::Put { put, .. } = outs[0].clone() else {
        panic!()
    };
    let outs = p.put_settled(put, Reply::Ok);
    let g = p.editor.as_ref().unwrap().generation;
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            ia_scope: IaScope::Workspace,
            after: After::Saved { editor: g }
        }]
    );
    // Still saving until the read lands.
    assert!(p.editor.as_ref().unwrap().saving);
    p.list_settled(
        CWD,
        IaScope::Workspace,
        Ok(scopes(&[], &["p1"])),
        After::Saved { editor: g },
    );
    let e = p.editor.as_ref().unwrap();
    assert!(!e.saving && !e.dirty);
    // The draft stays as typed (no remount).
    assert_eq!(e.draft, "new raw");
    // A failed re-read still ends the save.
    p.edit("again");
    let Out::Put { put, .. } = p.save()[0].clone() else {
        panic!()
    };
    p.put_settled(put, Reply::Ok);
    p.list_settled(
        CWD,
        IaScope::Workspace,
        Err("HTTP 500".into()),
        After::Saved { editor: g },
    );
    let e = p.editor.as_ref().unwrap();
    assert!(!e.saving && !e.dirty);
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
}

#[test]
fn a_refused_save_shows_save_failed_and_stays_dirty() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.edit("x");
    let Out::Put { put, .. } = p.save()[0].clone() else {
        panic!()
    };
    assert!(
        p.put_settled(put, Reply::Failed("raw content required".into()))
            .is_empty()
    );
    assert_eq!(
        p.error.as_deref(),
        Some("save failed: raw content required")
    );
    let e = p.editor.as_ref().unwrap();
    assert!(e.dirty && !e.saving);
    assert!(p.can_save());
}

#[test]
fn a_rejected_save_shows_its_error_and_frees_the_button() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.edit("x");
    let Out::Put { put, .. } = p.save()[0].clone() else {
        panic!()
    };
    assert!(
        p.put_settled(put, Reply::Rejected("fetch failed".into()))
            .is_empty()
    );
    let e = p.editor.as_ref().unwrap();
    assert!(e.dirty && !e.saving && e.draft == "x");
    assert_eq!(p.error.as_deref(), Some("save failed: fetch failed"));
}

/// GF373: the list read after a save ends it; the text typed in between
/// isn't saved.
#[test]
fn text_typed_while_a_skill_is_saved_stays_unsaved() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.edit("sent");
    let Out::Put { put, .. } = p.save()[0].clone() else {
        panic!()
    };
    p.edit("typed on");
    let Out::List { after, .. } = p.put_settled(put, Reply::Ok)[0].clone() else {
        panic!()
    };
    p.list_settled(CWD, IaScope::Workspace, Ok(scopes(&[], &["p1"])), after);
    let e = p.editor.as_ref().unwrap();
    assert!(e.dirty && !e.saving && e.draft == "typed on");
}

/// GF375: another skill, and one just created, don't replace unsaved text.
#[test]
fn another_skill_asks_before_it_replaces_unsaved_text() {
    let mut p = loaded(scopes(&[], &["p1", "p2"]));
    p.edit("mine");
    assert_eq!(p.unsaved(), Some("p1"));
    p.select(SkillScope::Project, "p2");
    let Some(Dialog::Discard { message, .. }) = &p.dialog else {
        panic!("{:?}", p.dialog)
    };
    assert_eq!(message, "Discard unsaved changes to p1?");
    p.answer_confirm(false);
    assert_eq!(p.editor.as_ref().unwrap().draft, "mine");
    let after = After::Created {
        scope: SkillScope::Project,
        name: "p2".into(),
    };
    p.list_settled(
        CWD,
        IaScope::Workspace,
        Ok(scopes(&[], &["p1", "p2"])),
        after,
    );
    assert_eq!(p.editor.as_ref().unwrap().draft, "mine");
    p.select(SkillScope::Project, "p2");
    p.answer_confirm(true);
    assert_eq!(p.editor.as_ref().unwrap().name, "p2");
    assert_eq!(p.unsaved(), None);
}

#[test]
fn a_late_save_answer_leaves_a_remounted_editor_alone() {
    let mut p = loaded(scopes(&[], &["p1", "p2"]));
    p.edit("x");
    let Out::Put { put, .. } = p.save()[0].clone() else {
        panic!()
    };
    p.select(SkillScope::Project, "p2");
    p.answer_confirm(true);
    p.edit("y");
    p.put_settled(put.clone(), Reply::Failed("e".into()));
    let e = p.editor.as_ref().unwrap();
    assert!(e.dirty, "the new editor keeps its state");
    let Put::Save { editor } = put else { panic!() };
    p.list_settled(
        CWD,
        IaScope::Workspace,
        Ok(scopes(&[], &["p1", "p2"])),
        After::Saved { editor },
    );
    assert!(p.editor.as_ref().unwrap().dirty);
}

#[test]
fn without_a_workspace_save_delete_and_create_do_nothing() {
    let (mut p, outs) = SkillsPage::mount("");
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: String::new(),
            ia_scope: IaScope::Workspace,
            after: After::Nothing
        }]
    );
    p.list_settled(
        "",
        IaScope::Workspace,
        Ok(scopes(&[], &["p1"])),
        After::Nothing,
    );
    p.edit("x");
    assert!(p.save().is_empty());
    assert!(!p.editor.as_ref().unwrap().saving);
    p.ask_delete();
    assert_eq!(p.dialog, None);
    p.start_create(SkillScope::Project);
    assert!(p.answer_create(Some("ok-name")).is_empty());
    assert_eq!(p.dialog, None);
}

#[test]
fn create_asks_for_a_name_and_writes_the_template() {
    let mut p = loaded(scopes(&[], &[]));
    p.start_create(SkillScope::User);
    assert_eq!(
        p.dialog,
        Some(Dialog::Create {
            scope: SkillScope::User,
            cwd: CWD.into(),
        })
    );
    let outs = p.answer_create(Some("deploy"));
    assert_eq!(p.dialog, None);
    assert_eq!(
        outs,
        vec![Out::Put {
            put: Put::Create {
                scope: SkillScope::User,
                name: "deploy".into()
            },
            scope: SkillScope::User,
            cwd: CWD.into(),
            name: "deploy".into(),
            raw: template_for("deploy")
        }]
    );
    // Ok: re-read, then the new skill opens.
    let outs = p.put_settled(
        Put::Create {
            scope: SkillScope::User,
            name: "deploy".into(),
        },
        Reply::Ok,
    );
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            ia_scope: IaScope::Workspace,
            after: After::Created {
                scope: SkillScope::User,
                name: "deploy".into()
            }
        }]
    );
    p.list_settled(
        CWD,
        IaScope::Workspace,
        Ok(scopes(&["deploy"], &["other"])),
        After::Created {
            scope: SkillScope::User,
            name: "deploy".into(),
        },
    );
    assert_eq!(
        p.active,
        Some(Active {
            scope: SkillScope::User,
            name: "deploy".into()
        })
    );
    assert_eq!(p.editor.as_ref().unwrap().name, "deploy");
}

#[test]
fn create_with_a_name_off_the_rule_alerts_the_ts_message() {
    let mut p = loaded(scopes(&[], &[]));
    p.start_create(SkillScope::Project);
    assert!(p.answer_create(Some("my skill")).is_empty());
    assert_eq!(
        p.dialog,
        Some(Dialog::Alert {
            message: "Name must be alphanumeric, dots, dashes, underscores.".into()
        })
    );
    p.dismiss_alert();
    assert_eq!(p.dialog, None);
}

#[test]
fn create_cancelled_or_empty_does_nothing() {
    let mut p = loaded(scopes(&[], &[]));
    p.start_create(SkillScope::Project);
    assert!(p.answer_create(None).is_empty());
    assert_eq!(p.dialog, None);
    p.start_create(SkillScope::Project);
    assert!(p.answer_create(Some("")).is_empty());
    assert_eq!(p.dialog, None);
    // No prompt open: an answer does nothing.
    assert!(p.answer_create(Some("x")).is_empty());
}

#[test]
fn a_refused_create_shows_create_failed() {
    let mut p = loaded(scopes(&[], &[]));
    p.error = Some("earlier".into());
    let outs = p.put_settled(
        Put::Create {
            scope: SkillScope::Project,
            name: "..".into(),
        },
        Reply::Failed("invalid skill name".into()),
    );
    assert!(outs.is_empty());
    assert_eq!(
        p.error.as_deref(),
        Some("create failed: invalid skill name")
    );
    assert_eq!(p.active, None);
    // A rejected one too.
    p.error = None;
    p.put_settled(
        Put::Create {
            scope: SkillScope::Project,
            name: "x".into(),
        },
        Reply::Rejected("fetch failed".into()),
    );
    assert_eq!(p.error.as_deref(), Some("create failed: fetch failed"));
}

#[test]
fn delete_asks_first_and_sends_only_on_ok() {
    let mut p = loaded(scopes(&[], &["deploy\u{3164}"]));
    p.ask_delete();
    assert_eq!(
        p.dialog,
        Some(Dialog::Delete {
            message: "Delete skill \"deploy\u{2039}U+3164\u{203A}\" and its directory from Project (.claude/skills)?".into(),
            scope: SkillScope::Project,
            name: "deploy\u{3164}".into(),
            cwd: CWD.into(),
        })
    );
    assert!(p.answer_delete(false).is_empty());
    assert_eq!(p.dialog, None);
    p.ask_delete();
    assert_eq!(
        p.answer_delete(true),
        vec![Out::Delete {
            scope: SkillScope::Project,
            cwd: CWD.into(),
            name: "deploy\u{3164}".into()
        }]
    );
    assert!(p.answer_delete(true).is_empty(), "the dialog is gone");
}

#[test]
fn a_deleted_skill_closes_and_the_list_re_reads() {
    let mut p = loaded(scopes(&[], &["p1", "p2"]));
    p.error = Some("old".into());
    let outs = p.delete_settled(SkillScope::Project, "p1", Reply::Ok);
    assert_eq!(p.active, None);
    assert_eq!(p.editor, None);
    assert_eq!(
        outs,
        vec![Out::List {
            cwd: CWD.into(),
            ia_scope: IaScope::Workspace,
            after: After::Nothing
        }]
    );
    assert_eq!(p.error, None);
    // The re-read selects the first again.
    p.list_settled(
        CWD,
        IaScope::Workspace,
        Ok(scopes(&[], &["p2"])),
        After::Nothing,
    );
    assert_eq!(p.active.as_ref().unwrap().name, "p2");
    // Deleting another skill keeps the selection.
    p.delete_settled(SkillScope::User, "p2", Reply::Ok);
    assert_eq!(p.active.as_ref().unwrap().name, "p2");
}

#[test]
fn a_refused_delete_shows_delete_failed() {
    let mut p = loaded(scopes(&[], &["p1"]));
    assert!(
        p.delete_settled(SkillScope::Project, "p1", Reply::Failed("not found".into()))
            .is_empty()
    );
    assert_eq!(p.error.as_deref(), Some("delete failed: not found"));
    assert_eq!(p.active.as_ref().unwrap().name, "p1");
    p.error = None;
    assert!(
        p.delete_settled(SkillScope::Project, "p1", Reply::Rejected("x".into()))
            .is_empty()
    );
    assert_eq!(p.error.as_deref(), Some("delete failed: x"));
}

#[test]
fn the_chat_link_goes_home() {
    let mut p = loaded(scopes(&[], &[]));
    assert_eq!(p.chat_link(), vec![Out::Navigate("/".into())]);
}

/// A new root under the page (U21p6i4) runs the TS's `[cwd]` effects
/// again: the selection and the error cleared (page.tsx:91-99, so the
/// editor unmounts) and the read (`refresh` is memoized on `[cwd,
/// iaScope]`, page.tsx:101-137), whose answer selects the new root's first
/// skill. The scope toggle, the search and the listings stay until it
/// lands; a read sent over the old root is dropped. A dialog asked over
/// the old root writes there (the browser's `prompt()` / `confirm()` block
/// the page until answered).
#[test]
fn a_new_root_clears_the_selection_and_reads_again() {
    let mut p = loaded(scopes(&[], &["p1", "p2"]));
    p.select(SkillScope::Project, "p2");
    p.edit("mine");
    p.set_query("p");
    p.list_settled(
        CWD,
        IaScope::Workspace,
        Err("HTTP 500".into()),
        After::Nothing,
    );
    let listed = p.scopes.clone();

    // The same root: nothing.
    assert_eq!(p.set_cwd(CWD), []);
    assert!(p.editor.as_ref().unwrap().dirty);
    // A new one: the read, for it.
    assert_eq!(
        p.set_cwd("/v"),
        [Out::List {
            cwd: "/v".into(),
            ia_scope: IaScope::Workspace,
            after: After::Nothing,
        }]
    );
    assert_eq!(p.cwd(), "/v");
    assert_eq!(p.query, "p");
    assert_eq!(p.scopes, listed);
    assert_eq!((p.active.clone(), p.editor.clone()), (None, None));
    assert_eq!(p.error, None);
    assert!(p.loading);

    // The old root's read, landing late, is dropped.
    assert_eq!(
        p.list_settled(CWD, IaScope::Workspace, Err("old".into()), After::Nothing),
        []
    );
    assert_eq!(p.error, None);
    assert!(p.loading);
    assert_eq!(p.active, None);
    // The new root's selects its first skill.
    p.list_settled(
        "/v",
        IaScope::Workspace,
        Ok(scopes(&[], &["q1", "q2"])),
        After::Nothing,
    );
    assert!(!p.loading);
    assert_eq!(p.editor.as_ref().unwrap().name, "q1");

    // A confirm or a prompt open across a move writes to the root it was
    // asked over.
    p.ask_delete();
    p.set_cwd("/u");
    assert_eq!(
        p.answer_delete(true),
        [Out::Delete {
            scope: SkillScope::Project,
            cwd: "/v".into(),
            name: "q1".into(),
        }]
    );
    p.start_create(SkillScope::User);
    p.set_cwd("/t");
    assert_eq!(
        p.answer_create(Some("n")),
        [Out::Put {
            put: Put::Create {
                scope: SkillScope::User,
                name: "n".into()
            },
            scope: SkillScope::User,
            cwd: "/u".into(),
            name: "n".into(),
            raw: template_for("n"),
        }]
    );
}

/// `disable-model-invocation` in a header that can't be read.
#[test]
fn a_lost_user_only_mark_is_saved_on_the_second_press() {
    let mut p = loaded(scopes(&[], &["p1"]));
    p.edit("\n---\nname: p1\ndisable-model-invocation: true\n---\nGo.\n");
    assert!(p.save().is_empty());
    let said = p.error.clone().unwrap();
    assert!(said.contains("Claude can run this by itself"), "{said}");
    assert_eq!(p.save().len(), 1);
    assert_eq!(p.error, None);
}
