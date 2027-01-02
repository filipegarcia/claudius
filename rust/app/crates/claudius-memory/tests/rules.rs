//! The Memory page's rules without GPUI: the page-local helpers
//! (`slugFromName`, `parseFrontmatter`, `fmtModified`, the size label, the
//! Resolved count), the requests the hooks send and how their answers are
//! read, and the page model (the re-seeded CLAUDE.md draft, the save, the
//! scope toggle's remounts, the file sections' open / create / edit /
//! delete flows and their stale-reply guards).

use chrono::{TimeZone as _, Utc};
use claudius_memory::data::{
    FileRead, Kind, NewFile, Patch, Reply, read_claude_md, read_content, read_created, read_file,
    read_list, read_reply, rejection_message, request, search_params,
};
use claudius_memory::page::{Field, MemoryPage, Out, Section};
use claudius_memory::types::{
    self, ClaudeMdRead, IaScope, Listing, MdFile, MemoryType, Resolved, RuleScope, Scope,
    ScopeFile, Stamp, derived_filename, fmt_modified, is_valid_filename, locale_int,
    parse_frontmatter, resolved_label, size_label, slug_from_name,
};
use claudius_transport::Response;
use serde_json::json;

const CWD: &str = "/w/proj";

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: bytes::Bytes::from(body.to_owned()),
    }
}

fn file(scope: Scope, exists: bool, content: &str) -> ScopeFile {
    ScopeFile {
        scope,
        path: Some(format!("/p/{}", scope.as_str())),
        exists,
        content: content.into(),
        read_only: false,
        using_agents_fallback: false,
        display_path: None,
        stranded_defaults: Vec::new(),
        config_dir_display: None,
        config_dir_tilde: None,
        editable: None,
        read_only_reason: None,
        encoding_label: None,
    }
}

fn md(name: &str, size: f64, modified_ms: f64) -> MdFile {
    MdFile {
        name: name.into(),
        path: format!("/d/{name}"),
        size,
        modified_ms,
        not_loaded: false,
    }
}

/// The CLAUDE.md read every test starts from.
fn scopes() -> Vec<ScopeFile> {
    vec![
        file(Scope::User, true, "user text"),
        file(Scope::Project, true, "project text"),
        file(Scope::ProjectClaude, false, ""),
        file(Scope::Local, true, "local text"),
    ]
}

/// A page whose first reads all landed.
fn loaded() -> MemoryPage {
    let (mut p, outs) = MemoryPage::mount(CWD);
    for o in outs {
        match o {
            Out::ReadClaudeMd { mount, read, .. } => {
                p.claude_md_settled(
                    mount,
                    read,
                    Ok(ClaudeMdRead {
                        scopes: scopes(),
                        resolved: Some(Resolved {
                            scopes: Vec::new(),
                            total_chars: 1234.0,
                        }),
                    }),
                );
            }
            Out::List {
                section,
                mount,
                read,
                ..
            } => {
                let files = match section {
                    Section::Auto => vec![
                        md("MEMORY.md", 120.0, 3.0),
                        md("user_role.md", 1250.0, 2.0),
                        md("feedback_x.md", 50.0, 1.0),
                    ],
                    Section::Rules => vec![md("style.md", 10.0, 1.0)],
                };
                p.list_settled(
                    section,
                    mount,
                    read,
                    Ok(Listing {
                        dir: Some("/d".into()),
                        files,
                    }),
                );
            }
            o => panic!("unexpected {o:?}"),
        }
    }
    p
}

/// The one `Read` in `outs`, answered with `content`.
fn answer_read(p: &mut MemoryPage, outs: Vec<Out>, content: Option<&str>) {
    answer_read_ms(p, outs, content, None);
}

fn answer_read_ms(
    p: &mut MemoryPage,
    outs: Vec<Out>,
    content: Option<&str>,
    modified_ms: Option<f64>,
) {
    let mut n = 0;
    for o in outs {
        if let Out::Read {
            section,
            mount,
            reload_key,
            cwd,
            name,
            ..
        } = o
        {
            n += 1;
            p.read_settled(
                section,
                mount,
                &cwd,
                &name,
                reload_key,
                content.map(|c| FileRead {
                    content: c.to_owned(),
                    modified_ms,
                }),
            );
        }
    }
    assert_eq!(n, 1, "one read");
}

const MEMORY: &str = "---\nname: role\ndescription: senior\ntype: feedback\nmodified: 2026-12-01T10:00:00.000Z\n---\n\nbody text\n";

// ---- the helpers ------------------------------------------------------------------

#[test]
fn the_read_only_notices_are_the_shared_copy() {
    // cc-parity-2.1.326-memory-readonly.test.ts "notice copy".
    assert_eq!(
        types::MEMORY_READONLY_NOTICE,
        "This file is read-only \u{2014} changes may not save."
    );
    assert_eq!(
        types::MEMORY_READONLY_FOLDER_NOTICE,
        "This folder is read-only \u{2014} the file may not be created."
    );
}

#[test]
fn slug_from_name_folds_runs_and_trims_the_edges() {
    assert_eq!(slug_from_name("User Role"), "user_role");
    assert_eq!(slug_from_name("  --Code   review!!  "), "code_review");
    assert_eq!(slug_from_name("a__b"), "a_b");
    assert_eq!(slug_from_name("v2.4 release"), "v2_4_release");
    assert_eq!(slug_from_name("Caf\u{e9} au lait"), "caf_au_lait");
    assert_eq!(slug_from_name(""), "memory");
    assert_eq!(slug_from_name("!!!"), "memory");
    assert_eq!(slug_from_name("ABC"), "abc");
    assert_eq!(slug_from_name("_x_"), "x");
    assert_eq!(
        derived_filename(MemoryType::Feedback, "Code style"),
        "feedback_code_style.md"
    );
    assert_eq!(derived_filename(MemoryType::User, ""), "user_memory.md");
}

#[test]
fn the_filename_rule_is_a_bare_md_name() {
    for ok in ["a.md", "user_role.md", "x-y.z.md", "..md", "A1.md"] {
        assert!(is_valid_filename(ok), "{ok}");
    }
    for bad in [
        "",
        ".md",
        "a.MD",
        "a b.md",
        "a/b.md",
        "a.md\n",
        "\u{e9}.md",
        "a.mdx",
        "md",
    ] {
        assert!(!is_valid_filename(bad), "{bad:?}");
    }
}

#[test]
fn parse_frontmatter_reads_the_block_as_the_page_does() {
    let p = parse_frontmatter(MEMORY).unwrap();
    assert_eq!(p.name, "role");
    assert_eq!(p.description, "senior");
    assert_eq!(p.type_, MemoryType::Feedback);
    assert_eq!(p.body, "body text\n");
    assert_eq!(p.modified, "2026-12-01T10:00:00.000Z");
    // No block, no name, an empty name: none.
    // As Claude Code writes it (GF364).
    let nested = "---\nname: a\nmetadata:\n  type: project\n---\nb";
    assert_eq!(
        parse_frontmatter(nested).unwrap().type_,
        MemoryType::Project
    );
    assert_eq!(parse_frontmatter("just text"), None);
    assert_eq!(parse_frontmatter("---\ndescription: x\n---\nbody"), None);
    assert_eq!(parse_frontmatter("---\nname:   \n---\nbody"), None);
    assert_eq!(parse_frontmatter("---\nname: x\n"), None);
    // An unknown or missing type reads as user; values are trimmed and
    // stay quoted; the body loses at most two leading newlines.
    let p = parse_frontmatter("---\nname: \"q\"  \ntype: other\n---\n\n\nb").unwrap();
    assert_eq!(p.name, "\"q\"");
    assert_eq!(p.type_, MemoryType::User);
    assert_eq!(p.description, "");
    assert_eq!(p.modified, "");
    assert_eq!(p.body, "\nb");
    let p = parse_frontmatter("---\nname: x\n---body").unwrap();
    assert_eq!(p.body, "body");
    // `\s*` runs over a line end: an empty `description:` takes the next
    // line.
    let p = parse_frontmatter("---\nname: n\ndescription:\nsecond\n---\n").unwrap();
    assert_eq!(p.description, "second");
    // The key must open a line; the first match wins.
    let p = parse_frontmatter("---\nxname: no\nname: yes\nname: later\n---\n").unwrap();
    assert_eq!(p.name, "yes");
    // The block closes at the first `\n---`.
    let p = parse_frontmatter("---\nname: a\n---\nmid\n---\nend").unwrap();
    assert_eq!(p.body, "mid\n---\nend");
    // An empty block is still a block (without a name: none).
    assert_eq!(parse_frontmatter("---\n\n---\nx"), None);
    // Each of the four types.
    for t in MemoryType::ALL {
        let raw = format!("---\nname: n\ntype: {}\n---\n", t.as_str());
        assert_eq!(parse_frontmatter(&raw).unwrap().type_, t);
    }
    // `\r` ends a line too.
    let p = parse_frontmatter("---\nname: a\rtype: project\n---\n").unwrap();
    assert_eq!((p.name.as_str(), p.type_), ("a", MemoryType::Project));
}

#[test]
fn the_size_label_rounds_to_a_tenth_of_a_k() {
    assert_eq!(size_label(0.0), "0K");
    assert_eq!(size_label(49.0), "0K");
    assert_eq!(size_label(50.0), "0.1K");
    assert_eq!(size_label(149.0), "0.1K");
    assert_eq!(size_label(150.0), "0.2K");
    assert_eq!(size_label(1234.0), "1.2K");
    assert_eq!(size_label(10_000.0), "10K");
    assert_eq!(size_label(123_456.0), "123.5K");
    assert_eq!(md("a", 300.0, 0.0).size_label(), "0.3K");
}

#[test]
fn locale_int_groups_thousands() {
    assert_eq!(locale_int(0.0), "0");
    assert_eq!(locale_int(999.0), "999");
    assert_eq!(locale_int(1000.0), "1,000");
    assert_eq!(locale_int(1_234_567.0), "1,234,567");
    assert_eq!(locale_int(-12_345.0), "-12,345");
    assert_eq!(locale_int(1.5), "1.5");
    assert_eq!(resolved_label(false, 12_345.0), "Resolved (12,345 chars)");
    assert_eq!(resolved_label(true, 12_345.0), "Editor");
}

#[test]
fn fmt_modified_steps_from_just_now_to_the_date() {
    let now = Utc
        .with_ymd_and_hms(2026, 12, 6, 12, 0, 0)
        .unwrap()
        .timestamp_millis() as f64;
    let f = |ms: f64| fmt_modified(&Utc, Stamp::Ms(ms), now);
    assert_eq!(f(0.0), "\u{2014}");
    assert_eq!(f(f64::NAN), "\u{2014}");
    assert_eq!(f(f64::INFINITY), "\u{2014}");
    assert_eq!(f(now), "just now");
    // In the future: clamped to now.
    assert_eq!(f(now + 5e6), "just now");
    assert_eq!(f(now - 59_999.0), "just now");
    assert_eq!(f(now - 60_000.0), "1m ago");
    assert_eq!(f(now - 3_599_999.0), "59m ago");
    assert_eq!(f(now - 3_600_000.0), "1h ago");
    assert_eq!(f(now - 86_399_999.0), "23h ago");
    assert_eq!(f(now - 86_400_000.0), "1d ago");
    assert_eq!(f(now - 30.0 * 86_400_000.0 + 1.0), "29d ago");
    assert_eq!(f(now - 30.0 * 86_400_000.0), "11/6/2026");
    assert_eq!(f(now - 400.0 * 86_400_000.0), "11/1/2025");
    // The frontmatter's text: ISO, unreadable, empty.
    let t = |s: &str| fmt_modified(&Utc, Stamp::Text(s), now);
    assert_eq!(t("2026-12-06T09:00:00.000Z"), "3h ago");
    assert_eq!(t("2026-01-02T00:00:00.000Z"), "1/2/2026");
    assert_eq!(t("not a date"), "\u{2014}");
    assert_eq!(t(""), "\u{2014}");
}

#[test]
fn the_scope_toggle_maps_to_the_sections_scopes() {
    assert_eq!(IaScope::Account.claude_md_scopes(), [Scope::User]);
    assert_eq!(
        IaScope::Workspace.claude_md_scopes(),
        [Scope::Project, Scope::ProjectClaude, Scope::Local]
    );
    assert_eq!(IaScope::Account.first_claude_md_scope(), Scope::User);
    assert_eq!(IaScope::Workspace.first_claude_md_scope(), Scope::Project);
    assert_eq!(IaScope::Account.rule_scope(), RuleScope::User);
    assert_eq!(IaScope::Workspace.rule_scope(), RuleScope::Project);
    assert_eq!(RuleScope::User.title(), "User rules");
    assert_eq!(RuleScope::Project.title(), "Project rules");
    assert_eq!(
        types::scope_label(Scope::ProjectClaude),
        "Project (.claude)"
    );
    assert_eq!(
        types::scope_hint(Scope::Local),
        "<cwd>/CLAUDE.local.md (gitignored)"
    );
    assert_eq!(
        MemoryType::Project.hint(),
        "Project-specific facts, in-flight work, deadlines. Use **Why:** + **How to apply:** lines."
    );
    assert_eq!(
        types::delete_message("a.md"),
        "Delete a.md? This cannot be undone."
    );
}

// ---- the JSON ------------------------------------------------------------------

#[test]
fn scope_files_read_writable_only_when_false() {
    let f = |v| ScopeFile::from_json(&v).unwrap();
    let base = json!({"scope": "project", "path": "/p/CLAUDE.md", "exists": true, "content": "x", "writable": false});
    let s = f(base.clone());
    assert!(s.read_only);
    assert!(s.exists);
    assert!(!s.using_agents_fallback);
    assert_eq!(s.content, "x");
    assert!(!f(json!({"scope": "local", "writable": true})).read_only);
    assert!(!f(json!({"scope": "local", "writable": 0})).read_only);
    assert!(!f(json!({"scope": "local"})).read_only);
    let s = f(json!({"scope": "project", "usingAgentsFallback": true, "exists": 1}));
    assert!(s.using_agents_fallback);
    assert!(s.exists);
    assert_eq!(s.path, None);
    assert_eq!(s.content, "");
    assert_eq!(ScopeFile::from_json(&json!({"scope": "other"})), None);
}

#[test]
fn listings_and_the_hierarchy_read_their_fields() {
    let l = Listing::from_json(&json!({"dir": "/d", "files": [
        {"name": "a.md", "path": "/d/a.md", "size": 10, "modifiedMs": 5.5}
    ]}));
    assert_eq!(l.dir.as_deref(), Some("/d"));
    assert_eq!(l.files, vec![md("a.md", 10.0, 5.5)]);
    assert_eq!(l.files[0].path, "/d/a.md");
    let l = Listing::from_json(&json!({}));
    assert_eq!((l.dir, l.files.len()), (None, 0));
    let r = Resolved::from_json(&json!({"cwd": "/w", "totalChars": 42, "scopes": [
        {"scope": "user", "path": "/u", "exists": true, "segments": [
            {"scope": "import", "source": "(inline)", "content": "c", "depth": 0},
            {"scope": "import", "source": "@a.md", "content": "d", "depth": 2}
        ]},
        {"scope": "nope", "path": "/x", "exists": false, "segments": []}
    ]}));
    assert_eq!(r.total_chars, 42.0);
    assert_eq!(r.scopes.len(), 1);
    assert_eq!(r.scopes[0].path, "/u");
    assert!(r.scopes[0].exists);
    assert_eq!(r.scopes[0].segments[1].source, "@a.md");
    assert_eq!(r.scopes[0].segments[1].content, "d");
    assert_eq!(r.scopes[0].segments[1].depth, 2.0);
}

// ---- the requests ----------------------------------------------------------------

#[test]
fn the_claude_md_requests() {
    let r = request::claude_md("/a b/\u{e9}");
    assert_eq!(r.method, "GET");
    assert_eq!(r.url, "/api/claudemd?cwd=%2Fa%20b%2F%C3%A9");
    assert_eq!(
        request::claude_md_resolved("/w").url,
        "/api/claudemd?cwd=%2Fw&resolved=1"
    );
    let r = request::save_claude_md(Scope::ProjectClaude, "/w", "x\n");
    assert_eq!(r.method, "PUT");
    assert_eq!(r.url, "/api/claudemd");
    assert_eq!(
        String::from_utf8(r.body.unwrap().to_vec()).unwrap(),
        r#"{"scope":"project-claude","cwd":"/w","content":"x\n"}"#
    );
}

#[test]
fn the_auto_memory_requests_encode_every_param() {
    let k = Kind::Auto;
    assert_eq!(
        request::list(k, "/w x").url,
        "/api/memory/auto?cwd=%2Fw%20x"
    );
    assert_eq!(
        request::read(k, "/w", "a b.md").url,
        "/api/memory/auto?cwd=%2Fw&file=a%20b.md"
    );
    let r = request::create(
        k,
        "/w",
        &NewFile::Memory {
            filename: "f.md".into(),
            type_: MemoryType::Reference,
            name: "n".into(),
            description: "d".into(),
            body: "b".into(),
        },
    );
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("POST", "/api/memory/auto?cwd=%2Fw")
    );
    assert_eq!(
        String::from_utf8(r.body.unwrap().to_vec()).unwrap(),
        r#"{"filename":"f.md","type":"reference","name":"n","description":"d","body":"b"}"#
    );
    let r = request::update(
        k,
        "/w",
        "f.md",
        &Patch::Memory {
            type_: Some(MemoryType::Project),
            description: None,
            body: Some("b".into()),
            expected_modified_ms: None,
        },
    );
    assert_eq!(r.method, "PATCH");
    assert_eq!(r.url, "/api/memory/auto?cwd=%2Fw&filename=f.md");
    assert_eq!(
        String::from_utf8(r.body.unwrap().to_vec()).unwrap(),
        r#"{"type":"project","body":"b"}"#
    );
    let r = request::update(
        k,
        "/w",
        "f.md",
        &Patch::Memory {
            type_: None,
            description: Some("d".into()),
            body: None,
            expected_modified_ms: None,
        },
    );
    assert_eq!(
        String::from_utf8(r.body.unwrap().to_vec()).unwrap(),
        r#"{"description":"d"}"#
    );
    let r = request::delete(k, "/w", "f.md");
    assert_eq!(r.method, "DELETE");
    assert_eq!(r.url, "/api/memory/auto?cwd=%2Fw&filename=f.md");
    assert!(r.body.is_none());
}

#[test]
fn the_rules_requests_send_scope_first_and_cwd_only_for_the_project() {
    let p = Kind::Rules(RuleScope::Project);
    let u = Kind::Rules(RuleScope::User);
    assert_eq!(
        request::list(p, "/w x").url,
        "/api/memory/rules?scope=project&cwd=%2Fw+x"
    );
    assert_eq!(request::list(u, "/w").url, "/api/memory/rules?scope=user");
    assert_eq!(request::list(p, "").url, "/api/memory/rules?scope=project");
    assert_eq!(
        request::read(p, "/w", "a.md").url,
        "/api/memory/rules?scope=project&file=a.md&cwd=%2Fw"
    );
    assert_eq!(
        request::read(u, "/w", "a.md").url,
        "/api/memory/rules?scope=user&file=a.md"
    );
    let r = request::create(
        p,
        "/w",
        &NewFile::Rule {
            filename: "s.md".into(),
            body: "x".into(),
        },
    );
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("POST", "/api/memory/rules?scope=project&cwd=%2Fw")
    );
    assert_eq!(
        String::from_utf8(r.body.unwrap().to_vec()).unwrap(),
        r#"{"filename":"s.md","body":"x"}"#
    );
    let r = request::update(u, "/w", "s.md", &Patch::Rule { body: "y".into() });
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("PATCH", "/api/memory/rules?scope=user&filename=s.md")
    );
    assert_eq!(
        String::from_utf8(r.body.unwrap().to_vec()).unwrap(),
        r#"{"body":"y"}"#
    );
    let r = request::delete(p, "/w", "s.md");
    assert_eq!(
        r.url,
        "/api/memory/rules?scope=project&filename=s.md&cwd=%2Fw"
    );
    assert_eq!(search_params(&[("a", "x y&z~*")]), "a=x+y%26z%7E*");
}

// ---- the answers ------------------------------------------------------------------

#[test]
fn the_claude_md_answers() {
    let a = res(
        200,
        r#"{"cwd":"/w","scopes":[{"scope":"user","path":"/u","exists":true,"content":"x","writable":true}]}"#,
    );
    let r = res(200, r#"{"cwd":"/w","scopes":[],"totalChars":3}"#);
    let got = read_claude_md(&a, &r).unwrap();
    assert_eq!(got.scopes.len(), 1);
    assert_eq!(got.resolved.unwrap().total_chars, 3.0);
    // A failed hierarchy keeps the previous (None here).
    assert_eq!(read_claude_md(&a, &res(400, "{}")).unwrap().resolved, None);
    assert_eq!(read_claude_md(&res(400, "{}"), &r), Err("HTTP 400".into()));
    assert!(
        read_claude_md(&res(200, "nope"), &r)
            .unwrap_err()
            .contains("JSON")
    );
    assert!(read_claude_md(&a, &res(200, "nope")).is_err());
}

#[test]
fn the_list_and_read_answers() {
    assert_eq!(read_list(&res(500, "")), Err("HTTP 500".into()));
    assert_eq!(
        read_list(&res(200, r#"{"dir":"/d","files":[]}"#))
            .unwrap()
            .dir
            .as_deref(),
        Some("/d")
    );
    assert!(read_list(&res(200, "<html>")).is_err());
    assert_eq!(
        read_content(&res(200, r#"{"name":"a","content":"hi"}"#)).as_deref(),
        Some("hi")
    );
    assert_eq!(read_content(&res(404, r#"{"error":"not found"}"#)), None);
    assert_eq!(read_content(&res(404, r#"{"content":"x"}"#)), None);
    assert_eq!(read_content(&res(200, "nope")), None);
    assert_eq!(read_content(&res(200, r#"{"content":5}"#)), None);
}

#[test]
fn write_answers_read_the_error_as_the_hooks_do() {
    assert_eq!(read_reply(&res(200, "{}")), Reply::Ok(()));
    assert_eq!(read_reply(&res(204, "")), Reply::Ok(()));
    let failed = |status, e: &str| Reply::<()>::Failed {
        status,
        error: e.into(),
    };
    assert_eq!(
        read_reply(&res(409, r#"{"error":"file already exists"}"#)),
        failed(409, "file already exists")
    );
    // No JSON, no `error`, a null `error`: the status.
    assert_eq!(
        read_reply(&res(502, "Bad gateway")),
        failed(502, "HTTP 502")
    );
    assert_eq!(read_reply(&res(400, "{}")), failed(400, "HTTP 400"));
    assert_eq!(
        read_reply(&res(400, r#"{"error":null}"#)),
        failed(400, "HTTP 400")
    );
    assert_eq!(read_reply(&res(400, "[1]")), failed(400, "HTTP 400"));
    // A non-string error is printed.
    assert_eq!(read_reply(&res(400, r#"{"error":7}"#)), failed(400, "7"));
    // A `null` body throws reading `.error`.
    assert!(matches!(read_reply(&res(400, "null")), Reply::Rejected(_)));
    assert_eq!(
        read_created(&res(201, r#"{"name":"a.md","path":"/d/a.md"}"#)),
        Reply::Ok(Some("a.md".into()))
    );
    assert_eq!(read_created(&res(201, r#"{"path":"/d"}"#)), Reply::Ok(None));
    assert!(matches!(read_created(&res(201, "x")), Reply::Rejected(_)));
    assert_eq!(
        read_created(&res(400, r#"{"error":"invalid filename"}"#)),
        Reply::Failed {
            status: 400,
            error: "invalid filename".into()
        }
    );
    assert_eq!(
        rejection_message("TypeError: Failed to fetch"),
        "Failed to fetch"
    );
    assert_eq!(rejection_message("boom"), "boom");
}

// ---- the page: CLAUDE.md -------------------------------------------------------

#[test]
fn mounting_reads_claude_md_and_both_lists() {
    let (p, outs) = MemoryPage::mount(CWD);
    assert!(p.claude_md.loading && p.auto.loading && p.rules.loading);
    assert_eq!(outs.len(), 3);
    assert!(matches!(&outs[0], Out::ReadClaudeMd { cwd, .. } if cwd == CWD));
    assert!(matches!(
        &outs[1],
        Out::List {
            section: Section::Auto,
            kind: Kind::Auto,
            ..
        }
    ));
    assert!(matches!(
        &outs[2],
        Out::List {
            section: Section::Rules,
            kind: Kind::Rules(RuleScope::Project),
            ..
        }
    ));
    assert_eq!(p.claude_md.active, Scope::Project);
    assert_eq!(p.ia_scope, IaScope::Workspace);
}

#[test]
fn without_a_workspace_nothing_is_read_and_a_save_answers_no_cwd() {
    let (mut p, outs) = MemoryPage::mount("");
    assert!(outs.is_empty());
    assert!(p.claude_md.loading && p.auto.loading && p.rules.loading);
    p.edit_draft("x");
    assert!(p.save_claude_md().is_empty());
    assert_eq!(p.claude_md.save_error.as_deref(), Some("no cwd"));
    assert!(!p.claude_md.saving);
    assert!(p.claude_md.dirty);
    // The user rules need no cwd. Unsaved text goes only after a yes.
    assert!(p.set_ia_scope(IaScope::Account).is_empty());
    let outs = p.answer_confirm(true);
    assert_eq!(outs.len(), 1);
    assert!(
        matches!(&outs[0], Out::List { kind: Kind::Rules(RuleScope::User), cwd, .. } if cwd.is_empty())
    );
}

#[test]
fn the_draft_is_seeded_from_the_tab_and_switching_tabs_asks_over_an_edit() {
    let mut p = loaded();
    let cm = &p.claude_md;
    assert!(!cm.loading);
    assert_eq!(cm.draft, "project text");
    assert!(!cm.dirty);
    assert_eq!(cm.total_chars(), 1234.0);
    p.edit_draft("changed");
    assert!(p.claude_md.dirty && p.claude_md.can_save());
    p.select_scope(Scope::Local);
    let asked = p.confirm.clone().unwrap().message;
    assert!(asked.starts_with("Discard unsaved changes to "), "{asked}");
    p.answer_confirm(false);
    assert_eq!(p.claude_md.draft, "changed");
    p.select_scope(Scope::Local);
    p.answer_confirm(true);
    assert_eq!(p.claude_md.draft, "local text");
    assert!(!p.claude_md.dirty);
    // A missing file's tab: an empty draft.
    p.select_scope(Scope::ProjectClaude);
    assert_eq!(p.claude_md.draft, "");
    // Re-selecting the same tab keeps an edit.
    p.edit_draft("typed");
    p.select_scope(Scope::ProjectClaude);
    assert_eq!(p.claude_md.draft, "typed");
    assert!(p.claude_md.dirty);
}

#[test]
fn a_save_puts_the_draft_then_rereads_and_reseeds() {
    let mut p = loaded();
    assert!(p.save_claude_md().is_empty(), "not dirty");
    p.edit_draft("new text");
    let outs = p.save_claude_md();
    let Out::SaveClaudeMd {
        mount,
        scope,
        cwd,
        content,
    } = outs[0].clone()
    else {
        panic!("{outs:?}")
    };
    assert_eq!(
        (scope, cwd.as_str(), content.as_str()),
        (Scope::Project, CWD, "new text")
    );
    assert!(p.claude_md.saving && !p.claude_md.can_save());
    assert!(p.save_claude_md().is_empty(), "already saving");
    let outs = p.claude_md_saved(mount, Reply::Ok(()));
    assert!(!p.claude_md.saving && !p.claude_md.dirty);
    assert!(p.claude_md.loading);
    let Out::ReadClaudeMd { read, .. } = outs[0] else {
        panic!("{outs:?}")
    };
    let mut s = scopes();
    s[1].content = "new text".into();
    p.claude_md_settled(
        mount,
        read,
        Ok(ClaudeMdRead {
            scopes: s,
            resolved: None,
        }),
    );
    assert_eq!(p.claude_md.draft, "new text");
    assert!(!p.claude_md.loading);
    // A failed hierarchy kept the previous one.
    assert_eq!(p.claude_md.total_chars(), 1234.0);
}

#[test]
fn a_refused_save_keeps_the_draft_and_says_why() {
    let mut p = loaded();
    p.edit_draft("x");
    let Out::SaveClaudeMd { mount, .. } = p.save_claude_md()[0].clone() else {
        panic!()
    };
    let outs = p.claude_md_saved(
        mount,
        Reply::Failed {
            status: 500,
            error: "Couldn't save /p: EACCES (permission denied)".into(),
        },
    );
    assert!(outs.is_empty());
    assert_eq!(
        p.claude_md.save_error.as_deref(),
        Some("Couldn't save /p: EACCES (permission denied)")
    );
    assert!(p.claude_md.dirty && !p.claude_md.saving);
    assert_eq!(p.claude_md.draft, "x");
    // The next save clears it first.
    p.save_claude_md();
    assert_eq!(p.claude_md.save_error, None);
    // A thrown save: its error, and Save is on again (GF764).
    let outs = p.claude_md_saved(mount, Reply::Rejected("x".into()));
    assert!(outs.is_empty());
    assert!(!p.claude_md.saving && p.claude_md.dirty);
    assert_eq!(p.claude_md.save_error.as_deref(), Some("x"));
    // Switching tabs clears the save error.
    p.claude_md.save_error = Some("e".into());
    p.select_scope(Scope::Local);
    p.answer_confirm(true);
    assert_eq!(p.claude_md.save_error, None);
}

#[test]
fn read_errors_and_stale_reads() {
    let (mut p, outs) = MemoryPage::mount(CWD);
    let Out::ReadClaudeMd { mount, read, .. } = outs[0].clone() else {
        panic!()
    };
    p.claude_md_settled(mount, read, Err("HTTP 400".into()));
    assert_eq!(p.claude_md.error.as_deref(), Some("HTTP 400"));
    assert!(!p.claude_md.loading);
    // An older read's answer is dropped.
    p.claude_md.loading = true;
    p.claude_md_settled(
        mount,
        read - 1,
        Ok(ClaudeMdRead {
            scopes: scopes(),
            resolved: None,
        }),
    );
    assert!(p.claude_md.loading && p.claude_md.scopes.is_empty());
    // As is an earlier mount's.
    p.claude_md_settled(
        mount + 100,
        read,
        Ok(ClaudeMdRead {
            scopes: scopes(),
            resolved: None,
        }),
    );
    assert!(p.claude_md.scopes.is_empty());
    p.claude_md_settled(
        mount,
        read,
        Ok(ClaudeMdRead {
            scopes: scopes(),
            resolved: None,
        }),
    );
    assert_eq!(p.claude_md.error, None);
    assert_eq!(p.claude_md.scopes.len(), 4);
}

#[test]
fn the_read_only_notice_names_the_file_or_its_folder() {
    let mut p = loaded();
    assert_eq!(p.claude_md.read_only_notice(), None);
    p.claude_md.scopes[1].read_only = true;
    assert_eq!(
        p.claude_md.read_only_notice(),
        Some(types::MEMORY_READONLY_NOTICE)
    );
    p.toggle_resolved();
    assert_eq!(p.claude_md.read_only_notice(), None);
    p.toggle_resolved();
    p.claude_md.scopes[2].read_only = true;
    p.select_scope(Scope::ProjectClaude);
    assert_eq!(
        p.claude_md.read_only_notice(),
        Some(types::MEMORY_READONLY_FOLDER_NOTICE)
    );
}

#[test]
fn the_toggle_remounts_claude_md_and_rules_but_not_auto_memory() {
    let mut p = loaded();
    let outs = p.select_file(Section::Auto, "user_role.md");
    answer_read(&mut p, outs, Some(MEMORY));
    let outs = p.select_file(Section::Auto, "user_role.md");
    assert!(outs.is_empty(), "the same file again");
    let outs = p.select_file(Section::Rules, "style.md");
    answer_read(&mut p, outs, Some("rule"));
    p.edit_draft("draft");
    p.toggle_resolved();
    let (cm, rm) = (p.claude_md.mount, p.rules.mount);
    assert!(p.set_ia_scope(IaScope::Account).is_empty(), "asks first");
    assert_eq!((p.claude_md.mount, p.ia_scope), (cm, IaScope::Workspace));
    let outs = p.answer_confirm(true);
    assert_eq!(outs.len(), 2);
    assert!(matches!(&outs[0], Out::ReadClaudeMd { .. }));
    assert!(matches!(
        &outs[1],
        Out::List {
            kind: Kind::Rules(RuleScope::User),
            ..
        }
    ));
    assert_ne!(p.claude_md.mount, cm);
    assert_ne!(p.rules.mount, rm);
    assert_eq!(p.claude_md.active, Scope::User);
    assert!(p.claude_md.loading && !p.claude_md.dirty && !p.claude_md.show_resolved);
    assert!(p.rules.loading && p.rules.active.is_none() && p.rules.files.is_empty());
    // Auto-memory keeps its open file.
    assert_eq!(p.auto.active.as_deref(), Some("user_role.md"));
    assert!(p.auto.edit.is_some());
    assert!(p.set_ia_scope(IaScope::Account).is_empty());
}

// ---- the page: the file sections -------------------------------------------------

#[test]
fn the_search_filters_both_lists_by_name() {
    let mut p = loaded();
    assert_eq!(p.shown(Section::Auto).len(), 3);
    p.set_query("  ROLE ");
    assert_eq!(p.q(), "role");
    let names: Vec<_> = p
        .shown(Section::Auto)
        .iter()
        .map(|f| f.name.clone())
        .collect();
    assert_eq!(names, ["user_role.md"]);
    assert!(p.shown(Section::Rules).is_empty());
    assert_eq!(p.empty_line(Section::Rules), "No matches.");
    p.set_query("");
    assert_eq!(p.empty_line(Section::Rules), "No rule files.");
    assert_eq!(p.empty_line(Section::Auto), "No memory files.");
}

#[test]
fn lists_land_or_fail_and_stale_lists_are_dropped() {
    let (mut p, outs) = MemoryPage::mount(CWD);
    let Out::List { mount, read, .. } = outs[1].clone() else {
        panic!()
    };
    p.list_settled(Section::Auto, mount, read, Err("HTTP 400".into()));
    assert_eq!(p.auto.error.as_deref(), Some("HTTP 400"));
    assert!(!p.auto.loading);
    p.list_settled(
        Section::Auto,
        mount,
        read + 1,
        Ok(Listing {
            dir: Some("/x".into()),
            files: vec![],
        }),
    );
    assert_eq!(p.auto.dir, None);
    p.list_settled(
        Section::Auto,
        mount + 1,
        read,
        Ok(Listing {
            dir: Some("/x".into()),
            files: vec![],
        }),
    );
    assert_eq!(p.auto.dir, None);
    p.list_settled(
        Section::Auto,
        mount,
        read,
        Ok(Listing {
            dir: Some("/x".into()),
            files: vec![md("a.md", 1.0, 1.0)],
        }),
    );
    assert_eq!(p.auto.dir.as_deref(), Some("/x"));
    assert_eq!(p.auto.error, None);
    assert_eq!(p.auto.files.len(), 1);
}

#[test]
fn opening_a_file_reads_it_and_seeds_the_form() {
    let mut p = loaded();
    let outs = p.select_file(Section::Auto, "user_role.md");
    assert!(matches!(
        &outs[0],
        Out::Read { section: Section::Auto, name, kind: Kind::Auto, cwd, reload_key: 0, .. }
            if name == "user_role.md" && cwd == CWD
    ));
    assert_eq!(p.auto.content, None);
    // A read for another file is dropped.
    let Out::Read { mount, .. } = outs[0].clone() else {
        panic!()
    };
    p.read_settled(
        Section::Auto,
        mount,
        CWD,
        "other.md",
        0,
        Some(FileRead {
            content: "x".into(),
            modified_ms: None,
        }),
    );
    assert_eq!(p.auto.content, None);
    // A failed read stays on Loading….
    p.read_settled(Section::Auto, mount, CWD, "user_role.md", 0, None);
    assert_eq!(p.auto.content, None);
    p.read_settled(
        Section::Auto,
        mount,
        CWD,
        "user_role.md",
        0,
        Some(FileRead {
            content: MEMORY.into(),
            modified_ms: None,
        }),
    );
    let e = p.auto.edit.clone().unwrap();
    assert_eq!(e.filename, "user_role.md");
    assert_eq!(e.type_, MemoryType::Feedback);
    assert_eq!(e.description, "senior");
    assert_eq!(e.body, "body text\n");
    assert!(!e.dirty(Section::Auto) && !e.can_save(Section::Auto));
    // Another file: the old one clears first.
    let outs = p.select_file(Section::Auto, "MEMORY.md");
    assert_eq!(p.auto.content, None);
    assert!(p.auto.edit.is_none());
    answer_read(&mut p, outs, Some("- index"));
    // MEMORY.md is plain text: no form.
    assert_eq!(p.auto.content.as_deref(), Some("- index"));
    assert!(p.auto.edit.is_none());
    // A file without frontmatter: the form, unparsed.
    let outs = p.select_file(Section::Auto, "feedback_x.md");
    answer_read(&mut p, outs, Some("no block"));
    let e = p.auto.edit.clone().unwrap();
    assert_eq!(e.parsed, None);
    assert!(!e.dirty(Section::Auto));
    // A rule: its raw body.
    let outs = p.select_file(Section::Rules, "style.md");
    answer_read(&mut p, outs, Some("---\nname: x\n---\nrule"));
    let e = p.rules.edit.clone().unwrap();
    assert_eq!(e.parsed, None);
    assert_eq!(e.body, "---\nname: x\n---\nrule");
}

#[test]
fn the_memory_edit_form_sends_only_the_changed_fields() {
    let mut p = loaded();
    let outs = p.select_file(Section::Auto, "user_role.md");
    answer_read(&mut p, outs, Some(MEMORY));
    assert!(p.submit_edit(Section::Auto).is_empty(), "nothing changed");
    p.set_edit_type(MemoryType::Project);
    assert!(p.auto.edit.as_ref().unwrap().dirty(Section::Auto));
    p.set_edit_type(MemoryType::Feedback);
    assert!(!p.auto.edit.as_ref().unwrap().dirty(Section::Auto));
    p.set_edit_field(Section::Auto, Field::Description, "new desc");
    p.set_edit_field(Section::Auto, Field::Body, "new body");
    // The name and filename can't be edited.
    p.set_edit_field(Section::Auto, Field::Name, "zzz");
    p.set_edit_field(Section::Auto, Field::Filename, "zzz");
    assert_eq!(p.auto.edit.as_ref().unwrap().filename, "user_role.md");
    let outs = p.submit_edit(Section::Auto);
    let Out::Update {
        section,
        mount,
        form,
        kind,
        cwd,
        filename,
        patch,
    } = outs[0].clone()
    else {
        panic!("{outs:?}")
    };
    assert_eq!(
        (section, kind, cwd.as_str(), filename.as_str()),
        (Section::Auto, Kind::Auto, CWD, "user_role.md")
    );
    assert_eq!(
        patch,
        Patch::Memory {
            type_: None,
            description: Some("new desc".into()),
            body: Some("new body".into()),
            expected_modified_ms: None,
        }
    );
    assert!(p.auto.edit.as_ref().unwrap().submitting);
    assert!(p.submit_edit(Section::Auto).is_empty(), "already saving");
    assert!(!p.auto.edit.as_ref().unwrap().can_delete());
    // Refused: the error in the form.
    let outs = p.update_settled(
        section,
        mount,
        form,
        Reply::Failed {
            status: 400,
            error: "invalid type".into(),
        },
    );
    assert!(outs.is_empty());
    let e = p.auto.edit.clone().unwrap();
    assert_eq!(e.error.as_deref(), Some("400: invalid type"));
    assert!(!e.submitting);
    // Again; ok re-reads the file (a new reload key) and the list.
    let outs = p.submit_edit(Section::Auto);
    assert_eq!(p.auto.edit.as_ref().unwrap().error, None);
    let Out::Update { form, .. } = outs[0].clone() else {
        panic!()
    };
    let outs = p.update_settled(section, mount, form, Reply::Ok(()));
    assert_eq!(p.auto.content, None);
    assert!(p.auto.edit.is_none());
    assert_eq!(p.auto.reload_key, 1);
    assert!(p.auto.loading);
    assert_eq!(outs.len(), 2);
    assert!(matches!(
        &outs[0],
        Out::List {
            section: Section::Auto,
            ..
        }
    ));
    assert!(matches!(&outs[1], Out::Read { reload_key: 1, name, .. } if name == "user_role.md"));
    // The pre-save read can't land now.
    p.read_settled(
        Section::Auto,
        mount,
        CWD,
        "user_role.md",
        0,
        Some(FileRead {
            content: MEMORY.into(),
            modified_ms: None,
        }),
    );
    assert_eq!(p.auto.content, None);
    answer_read(
        &mut p,
        outs,
        Some("---\nname: role\ndescription: new desc\n---\n\nnew body"),
    );
    let e = p.auto.edit.clone().unwrap();
    assert_eq!(
        (e.description.as_str(), e.body.as_str()),
        ("new desc", "new body")
    );
    assert_eq!(e.type_, MemoryType::User);
    // A thrown update: its error, and the text stays (GF764).
    p.set_edit_field(Section::Auto, Field::Body, "x");
    let Out::Update { form, .. } = p.submit_edit(Section::Auto)[0].clone() else {
        panic!()
    };
    assert!(
        p.update_settled(section, mount, form, Reply::Rejected("x".into()))
            .is_empty()
    );
    let e = p.auto.edit.clone().unwrap();
    assert!(!e.submitting && e.body == "x");
    assert_eq!(e.error.as_deref(), Some("x"));
}

#[test]
fn a_type_change_alone_is_patched() {
    let mut p = loaded();
    let outs = p.select_file(Section::Auto, "user_role.md");
    answer_read(&mut p, outs, Some(MEMORY));
    p.set_edit_type(MemoryType::Reference);
    let Out::Update { patch, .. } = p.submit_edit(Section::Auto)[0].clone() else {
        panic!()
    };
    assert_eq!(
        patch,
        Patch::Memory {
            type_: Some(MemoryType::Reference),
            description: None,
            body: None,
            expected_modified_ms: None,
        }
    );
}

#[test]
fn the_rule_edit_form_saves_its_body() {
    let mut p = loaded();
    let outs = p.select_file(Section::Rules, "style.md");
    answer_read(&mut p, outs, Some("old"));
    assert!(p.submit_edit(Section::Rules).is_empty());
    p.set_edit_field(Section::Rules, Field::Body, "new");
    assert!(p.rules.edit.as_ref().unwrap().can_save(Section::Rules));
    let Out::Update {
        kind,
        patch,
        filename,
        ..
    } = p.submit_edit(Section::Rules)[0].clone()
    else {
        panic!()
    };
    assert_eq!(kind, Kind::Rules(RuleScope::Project));
    assert_eq!(filename, "style.md");
    assert_eq!(patch, Patch::Rule { body: "new".into() });
    // Typing it back to the file's text: not dirty.
    let mut q = loaded();
    let outs = q.select_file(Section::Rules, "style.md");
    answer_read(&mut q, outs, Some("old"));
    q.set_edit_field(Section::Rules, Field::Body, "new");
    q.set_edit_field(Section::Rules, Field::Body, "old");
    assert!(!q.rules.edit.as_ref().unwrap().dirty(Section::Rules));
}

#[test]
fn the_memory_create_form_derives_the_filename_until_typed() {
    let mut p = loaded();
    assert!(p.can_toggle_create(Section::Auto));
    p.toggle_create(Section::Auto);
    let c = p.auto.create.clone().unwrap();
    // Starts empty (derived only once type or name change) and invalid.
    assert_eq!(c.filename, "");
    assert!(c.filename_flagged(Section::Auto));
    assert!(!c.can_submit(Section::Auto));
    p.set_create_field(Section::Auto, Field::Name, "Code Review");
    assert_eq!(
        p.auto.create.as_ref().unwrap().filename,
        "user_code_review.md"
    );
    p.set_create_type(MemoryType::Feedback);
    assert_eq!(
        p.auto.create.as_ref().unwrap().filename,
        "feedback_code_review.md"
    );
    // Description too, then it can be sent.
    assert!(!p.auto.create.as_ref().unwrap().can_submit(Section::Auto));
    p.set_create_field(Section::Auto, Field::Description, "   ");
    assert!(!p.auto.create.as_ref().unwrap().can_submit(Section::Auto));
    p.set_create_field(Section::Auto, Field::Description, " reviews ");
    assert!(p.auto.create.as_ref().unwrap().can_submit(Section::Auto));
    // Typing the filename stops the derivation.
    p.set_create_field(Section::Auto, Field::Filename, "mine.md");
    p.set_create_field(Section::Auto, Field::Name, "Other");
    p.set_create_type(MemoryType::Project);
    let c = p.auto.create.clone().unwrap();
    assert_eq!(c.filename, "mine.md");
    assert!(c.filename_dirty);
    p.set_create_field(Section::Auto, Field::Filename, "bad name");
    assert!(!p.auto.create.as_ref().unwrap().can_submit(Section::Auto));
    assert!(p.submit_create(Section::Auto).is_empty());
    p.set_create_field(Section::Auto, Field::Filename, "mine.md");
    p.set_create_field(Section::Auto, Field::Body, "b");
    // A blank name blocks it too.
    p.set_create_field(Section::Auto, Field::Name, " ");
    assert!(!p.auto.create.as_ref().unwrap().can_submit(Section::Auto));
    p.set_create_field(Section::Auto, Field::Name, "  Other  ");
    let outs = p.submit_create(Section::Auto);
    let Out::Create {
        file, kind, cwd, ..
    } = outs[0].clone()
    else {
        panic!("{outs:?}")
    };
    assert_eq!((kind, cwd.as_str()), (Kind::Auto, CWD));
    assert_eq!(
        file,
        NewFile::Memory {
            filename: "mine.md".into(),
            type_: MemoryType::Project,
            name: "Other".into(),
            description: "reviews".into(),
            body: "b".into(),
        }
    );
    assert!(p.auto.create.as_ref().unwrap().submitting);
    assert!(!p.auto.create.as_ref().unwrap().can_submit(Section::Auto));
    // Closing and opening again starts over.
    p.toggle_create(Section::Auto);
    assert!(p.auto.create.is_none());
    p.toggle_create(Section::Auto);
    assert_eq!(p.auto.create.as_ref().unwrap().name, "");
    p.cancel_create(Section::Auto);
    assert!(p.auto.create.is_none());
}

#[test]
fn a_typed_filename_is_only_dirty_in_the_memory_form() {
    let mut p = loaded();
    p.toggle_create(Section::Rules);
    p.set_create_field(Section::Rules, Field::Filename, "x");
    let c = p.rules.create.clone().unwrap();
    assert!(!c.filename_dirty);
    // The rule form's hint shows for a non-empty bad name only.
    assert!(c.filename_flagged(Section::Rules));
    p.set_create_field(Section::Rules, Field::Filename, "");
    assert!(
        !p.rules
            .create
            .as_ref()
            .unwrap()
            .filename_flagged(Section::Rules)
    );
    assert!(!p.rules.create.as_ref().unwrap().can_submit(Section::Rules));
    // No name or type in a rule form: no derivation.
    p.set_create_field(Section::Rules, Field::Name, "Name");
    assert_eq!(p.rules.create.as_ref().unwrap().filename, "");
    p.set_create_type(MemoryType::Feedback);
    assert_eq!(p.rules.create.as_ref().unwrap().type_, MemoryType::User);
}

#[test]
fn the_add_button_waits_for_the_auto_memory_list() {
    let (mut p, _) = MemoryPage::mount(CWD);
    assert!(!p.can_toggle_create(Section::Auto));
    p.toggle_create(Section::Auto);
    assert!(p.auto.create.is_none());
    // Rules' doesn't.
    assert!(p.can_toggle_create(Section::Rules));
    p.toggle_create(Section::Rules);
    assert!(p.rules.create.is_some());
    // An open form can always be closed.
    let mut p = loaded();
    p.toggle_create(Section::Auto);
    p.auto.loading = true;
    assert!(p.can_toggle_create(Section::Auto));
    p.toggle_create(Section::Auto);
    assert!(p.auto.create.is_none());
}

#[test]
fn a_created_rule_opens_and_the_list_rereads() {
    let mut p = loaded();
    p.toggle_create(Section::Rules);
    p.set_create_field(Section::Rules, Field::Filename, "new.md");
    p.set_create_field(Section::Rules, Field::Body, "text");
    let outs = p.submit_create(Section::Rules);
    let Out::Create {
        section,
        mount,
        form,
        file,
        kind,
        ..
    } = outs[0].clone()
    else {
        panic!()
    };
    assert_eq!(kind, Kind::Rules(RuleScope::Project));
    assert_eq!(
        file,
        NewFile::Rule {
            filename: "new.md".into(),
            body: "text".into()
        }
    );
    // Refused first.
    assert!(
        p.create_settled(
            section,
            mount,
            form,
            Reply::Failed {
                status: 409,
                error: "file already exists".into()
            }
        )
        .is_empty()
    );
    let c = p.rules.create.clone().unwrap();
    assert_eq!(c.error.as_deref(), Some("409: file already exists"));
    assert!(!c.submitting);
    let Out::Create { form, .. } = p.submit_create(Section::Rules)[0].clone() else {
        panic!()
    };
    assert_eq!(p.rules.create.as_ref().unwrap().error, None);
    let outs = p.create_settled(section, mount, form, Reply::Ok(Some("new.md".into())));
    assert!(p.rules.create.is_none());
    assert_eq!(p.rules.active.as_deref(), Some("new.md"));
    assert!(p.rules.loading);
    assert_eq!(outs.len(), 2);
    assert!(matches!(
        &outs[0],
        Out::List {
            section: Section::Rules,
            ..
        }
    ));
    answer_read(&mut p, outs, Some("text"));
    assert_eq!(p.rules.edit.as_ref().unwrap().body, "text");
    // A thrown create: the form stays, with its error (GF764).
    p.toggle_create(Section::Rules);
    p.set_create_field(Section::Rules, Field::Filename, "b.md");
    let Out::Create { form, .. } = p.submit_create(Section::Rules)[0].clone() else {
        panic!()
    };
    assert!(
        p.create_settled(section, mount, form, Reply::Rejected("x".into()))
            .is_empty()
    );
    let c = p.rules.create.clone().unwrap();
    assert!(!c.submitting);
    assert_eq!(c.error.as_deref(), Some("x"));
}

#[test]
fn creating_the_open_file_keeps_its_text() {
    let mut p = loaded();
    let outs = p.select_file(Section::Rules, "style.md");
    answer_read(&mut p, outs, Some("x"));
    p.toggle_create(Section::Rules);
    p.set_create_field(Section::Rules, Field::Filename, "style.md");
    let Out::Create {
        section,
        mount,
        form,
        ..
    } = p.submit_create(Section::Rules)[0].clone()
    else {
        panic!()
    };
    let outs = p.create_settled(section, mount, form, Reply::Ok(Some("style.md".into())));
    // Only the list: the open file didn't change.
    assert_eq!(outs.len(), 1);
    assert_eq!(p.rules.content.as_deref(), Some("x"));
    // A reply without a name closes the file.
    p.toggle_create(Section::Rules);
    p.set_create_field(Section::Rules, Field::Filename, "z.md");
    let Out::Create { form, .. } = p.submit_create(Section::Rules)[0].clone() else {
        panic!()
    };
    let outs = p.create_settled(section, mount, form, Reply::Ok(None));
    assert_eq!(outs.len(), 1);
    assert_eq!(p.rules.active, None);
    assert_eq!(p.rules.content, None);
}

#[test]
fn delete_asks_first_and_closes_the_file() {
    let mut p = loaded();
    p.ask_delete(Section::Auto);
    assert!(p.confirm.is_none(), "no file open");
    let outs = p.select_file(Section::Auto, "user_role.md");
    answer_read(&mut p, outs, Some(MEMORY));
    p.ask_delete(Section::Auto);
    let c = p.confirm.clone().unwrap();
    assert_eq!(c.message, "Delete user_role.md? This cannot be undone.");
    // Cancel: nothing.
    assert!(p.answer_delete(false).is_empty());
    assert!(p.confirm.is_none());
    assert!(p.answer_delete(true).is_empty(), "no confirm open");
    p.ask_delete(Section::Auto);
    let outs = p.answer_delete(true);
    let Out::Delete {
        section,
        mount,
        form,
        kind,
        cwd,
        filename,
    } = outs[0].clone()
    else {
        panic!()
    };
    assert_eq!(
        (section, kind, cwd.as_str(), filename.as_str()),
        (Section::Auto, Kind::Auto, CWD, "user_role.md")
    );
    let e = p.auto.edit.clone().unwrap();
    assert!(e.deleting && !e.can_delete() && !e.can_save(Section::Auto));
    p.ask_delete(Section::Auto);
    assert!(p.confirm.is_none(), "already deleting");
    // Refused: the form says why, the file stays (GF101).
    assert!(
        p.delete_settled(
            section,
            mount,
            form,
            Reply::Failed {
                status: 409,
                error: "MEMORY.md isn't UTF-8".into()
            }
        )
        .is_empty()
    );
    let e = p.auto.edit.clone().unwrap();
    assert!(!e.deleting);
    assert_eq!(e.error.as_deref(), Some("409: MEMORY.md isn't UTF-8"));
    assert_eq!(p.auto.active.as_deref(), Some("user_role.md"));
    p.ask_delete(Section::Auto);
    let Out::Delete { form, .. } = p.answer_delete(true)[0].clone() else {
        panic!()
    };
    let outs = p.delete_settled(section, mount, form, Reply::Ok(()));
    assert_eq!(p.auto.active, None);
    assert_eq!(p.auto.content, None);
    assert!(p.auto.edit.is_none());
    assert!(p.auto.loading);
    assert!(matches!(
        &outs[..],
        [Out::List {
            section: Section::Auto,
            ..
        }]
    ));
}

/// A rule's refused delete stays silent, as in the TS.
#[test]
fn a_refused_rule_delete_shows_nothing() {
    let mut p = loaded();
    let outs = p.select_file(Section::Rules, "style.md");
    answer_read(&mut p, outs, Some("x"));
    p.ask_delete(Section::Rules);
    let Out::Delete { mount, form, .. } = p.answer_delete(true)[0].clone() else {
        panic!()
    };
    let refused = Reply::Failed {
        status: 409,
        error: "no".into(),
    };
    assert!(
        p.delete_settled(Section::Rules, mount, form, refused)
            .is_empty()
    );
    let e = p.rules.edit.clone().unwrap();
    assert!(!e.deleting && e.error.is_none());
    assert_eq!(p.rules.active.as_deref(), Some("style.md"));
}

#[test]
fn replies_of_a_remounted_rules_section_are_dropped() {
    let mut p = loaded();
    let outs = p.select_file(Section::Rules, "style.md");
    answer_read(&mut p, outs, Some("x"));
    p.set_edit_field(Section::Rules, Field::Body, "y");
    let Out::Update {
        section,
        mount,
        form,
        ..
    } = p.submit_edit(Section::Rules)[0].clone()
    else {
        panic!()
    };
    p.ask_delete(Section::Rules);
    p.answer_delete(false);
    p.set_ia_scope(IaScope::Account);
    p.answer_confirm(true);
    assert!(
        p.update_settled(section, mount, form, Reply::Ok(()))
            .is_empty()
    );
    assert!(
        p.delete_settled(section, mount, form, Reply::Ok(()))
            .is_empty()
    );
    assert!(
        p.create_settled(section, mount, form, Reply::Ok(Some("a.md".into())))
            .is_empty()
    );
    assert!(
        p.list_settled(
            section,
            mount,
            1,
            Ok(Listing {
                dir: Some("/old".into()),
                files: vec![]
            })
        )
        .is_empty()
    );
    assert_eq!(p.rules.dir, None);
    assert_eq!(p.rules.reload_key, 0);
    assert!(p.rules.active.is_none());
    // And a confirm asked before the remount does nothing after it.
    let mut p = loaded();
    let outs = p.select_file(Section::Rules, "style.md");
    answer_read(&mut p, outs, Some("x"));
    p.ask_delete(Section::Rules);
    p.rules.mount += 50;
    assert!(p.answer_delete(true).is_empty());
    // A CLAUDE.md save of the old mount too.
    let mut p = loaded();
    p.edit_draft("z");
    let Out::SaveClaudeMd { mount, .. } = p.save_claude_md()[0].clone() else {
        panic!()
    };
    p.set_ia_scope(IaScope::Account);
    p.answer_confirm(true);
    assert!(p.claude_md_saved(mount, Reply::Ok(())).is_empty());
    assert!(
        p.claude_md_saved(
            mount,
            Reply::Failed {
                status: 1,
                error: "e".into()
            }
        )
        .is_empty()
    );
    assert_eq!(p.claude_md.save_error, None);
}

#[test]
fn without_a_cwd_the_forms_answer_like_the_hooks() {
    let (mut p, _) = MemoryPage::mount("");
    p.auto.loading = false;
    p.toggle_create(Section::Auto);
    p.set_create_field(Section::Auto, Field::Name, "n");
    p.set_create_field(Section::Auto, Field::Description, "d");
    assert!(p.submit_create(Section::Auto).is_empty());
    assert_eq!(
        p.auto.create.as_ref().unwrap().error.as_deref(),
        Some("0: no cwd")
    );
    assert!(!p.auto.create.as_ref().unwrap().submitting);
    p.toggle_create(Section::Rules);
    p.set_create_field(Section::Rules, Field::Filename, "a.md");
    assert!(p.submit_create(Section::Rules).is_empty());
    assert_eq!(
        p.rules.create.as_ref().unwrap().error.as_deref(),
        Some("0: not ready")
    );
    // A file open without a cwd never loads.
    assert!(p.select_file(Section::Auto, "a.md").is_empty());
    assert_eq!(p.auto.active.as_deref(), Some("a.md"));
}

#[test]
fn the_chat_link_navigates_home() {
    let mut p = loaded();
    assert_eq!(p.chat_link(), vec![Out::Navigate("/".into())]);
}

/// A new root under the page (U21p6i4) keeps every section's state and
/// runs the `[cwd]` reads again, with no "loading…": both CLAUDE.md reads
/// (useClaudeMd.ts:41-70), each list (useAutoMemory.ts:17-39; useRules'
/// `queryString` is memoized on `[scope, cwd]`, :30-56) and each open file
/// (`readFile` is memoized on the cwd, so the `[active, readFile,
/// reloadKey]` effect re-runs, page.tsx:277, :769). The open file's form
/// keeps what was typed and follows the new `raw`; a file the new root
/// lacks reads `null`, "Loading…". Replies for the old root are dropped,
/// and its `confirm()` deletes there.
#[test]
fn a_new_root_reads_every_section_again_and_keeps_its_state() {
    let mut p = loaded();
    let auto_mount = p.auto.mount;
    let rules_mount = p.rules.mount;
    let cm_mount = p.claude_md.mount;
    let outs = p.select_file(Section::Auto, "user_role.md");
    answer_read(&mut p, outs, Some(MEMORY));
    let outs = p.select_file(Section::Rules, "style.md");
    answer_read(&mut p, outs, Some("rule body"));
    p.set_edit_field(Section::Auto, Field::Body, "typed");
    p.edit_draft("draft");
    p.toggle_create(Section::Rules);
    p.set_query("ro");
    p.ask_delete(Section::Auto);
    let form = p.auto.edit.as_ref().unwrap().id;
    let before = p.clone();

    // The same root: nothing.
    assert_eq!(p.set_cwd(CWD), []);
    assert_eq!(p, before);
    // A new one: every `[cwd]` read, in the sections' order.
    let outs = p.set_cwd("/v");
    let cm_read = match &outs[0] {
        Out::ReadClaudeMd { mount, read, cwd } if *mount == cm_mount && cwd == "/v" => *read,
        o => panic!("{o:?}"),
    };
    let reads: Vec<(Section, String)> = outs[1..]
        .iter()
        .map(|o| match o {
            Out::List {
                section,
                mount,
                cwd,
                ..
            } => {
                assert_eq!(cwd, "/v");
                assert_eq!(*mount, p.files(*section).mount);
                (*section, "list".to_owned())
            }
            Out::Read {
                section, cwd, name, ..
            } => {
                assert_eq!(cwd, "/v");
                (*section, name.clone())
            }
            o => panic!("{o:?}"),
        })
        .collect();
    assert_eq!(
        reads,
        [
            (Section::Auto, "list".to_owned()),
            (Section::Auto, "user_role.md".to_owned()),
            (Section::Rules, "list".to_owned()),
            (Section::Rules, "style.md".to_owned()),
        ]
    );
    assert_eq!(p.cwd(), "/v");
    // Everything else stays, with no "loading…".
    let mut kept = before.clone();
    kept.set_cwd("/v");
    assert_eq!(p, kept);
    assert!(!p.claude_md.loading && !p.auto.loading && !p.rules.loading);
    assert_eq!(p.claude_md.draft, "draft");
    assert_eq!(p.query, "ro");
    assert!(p.rules.create.is_some() && p.confirm.is_some());

    // The old root's replies, landing late, are dropped.
    let other = vec![file(Scope::Project, true, "old root")];
    p.claude_md_settled(
        cm_mount,
        cm_read - 1,
        Ok(ClaudeMdRead {
            scopes: other,
            resolved: None,
        }),
    );
    assert_eq!(p.claude_md.draft, "draft");
    let read = p.auto.clone();
    p.read_settled(
        Section::Auto,
        auto_mount,
        CWD,
        "user_role.md",
        0,
        Some(FileRead {
            content: "stale".into(),
            modified_ms: None,
        }),
    );
    assert_eq!(p.auto, read);

    // The new root's land: the CLAUDE.md draft re-seeds from its file, the
    // open form keeps its fields and follows the new text, a file the new
    // root lacks shows "Loading…".
    p.claude_md_settled(
        cm_mount,
        cm_read,
        Ok(ClaudeMdRead {
            scopes: vec![file(Scope::Project, true, "new root")],
            resolved: None,
        }),
    );
    assert_eq!(
        (p.claude_md.draft.as_str(), p.claude_md.dirty),
        ("new root", false)
    );
    let moved = "---\nname: role\ndescription: moved\ntype: user\n---\n\nmoved body\n";
    p.read_settled(
        Section::Auto,
        auto_mount,
        "/v",
        "user_role.md",
        0,
        Some(FileRead {
            content: moved.into(),
            modified_ms: None,
        }),
    );
    let e = p.auto.edit.as_ref().unwrap();
    assert_eq!(
        (e.id, e.body.as_str(), e.raw.as_str()),
        (form, "typed", moved)
    );
    assert_eq!(e.parsed.as_ref().unwrap().description, "moved");
    assert_eq!(p.auto.content.as_deref(), Some(moved));
    p.read_settled(Section::Rules, rules_mount, "/v", "style.md", 0, None);
    assert_eq!(
        (p.rules.content.clone(), p.rules.edit.clone()),
        (None, None)
    );
    assert_eq!(p.rules.active.as_deref(), Some("style.md"));

    // The `confirm()` asked over the old root deletes there.
    let outs = p.answer_delete(true);
    assert!(
        matches!(&outs[..], [Out::Delete { section: Section::Auto, cwd, filename, .. }]
            if cwd == CWD && filename == "user_role.md"),
        "{outs:?}"
    );
}

// ---- U50a: stale save, CLAUDE_CONFIG_DIR naming, stranded & tilde notices ---

#[test]
fn auto_memory_read_and_patch_carry_mtime_and_parse_stale_409() {
    let r = read_file(&res(
        200,
        r#"{"name":"a.md","content":"hi","modifiedMs":1734212345678.5}"#,
    ))
    .unwrap();
    assert_eq!(r.content, "hi");
    assert_eq!(r.modified_ms, Some(1734212345678.5));

    // Backwards-compatible when server omits modifiedMs.
    let r = read_file(&res(200, r#"{"name":"a.md","content":"hi"}"#)).unwrap();
    assert_eq!(r.content, "hi");
    assert_eq!(r.modified_ms, None);

    // PATCH includes expectedModifiedMs when present.
    let req = request::update(
        Kind::Auto,
        "/w",
        "f.md",
        &Patch::Memory {
            type_: None,
            description: None,
            body: Some("b".into()),
            expected_modified_ms: Some(12345.0),
        },
    );
    assert_eq!(
        String::from_utf8(req.body.unwrap().to_vec()).unwrap(),
        r#"{"body":"b","expectedModifiedMs":12345}"#
    );

    // 409 with code "stale" maps to Reply::Stale; other 409s stay Reply::Failed.
    assert_eq!(
        read_reply(&res(409, r#"{"error":"changed on disk","code":"stale"}"#)),
        Reply::Stale("changed on disk".into())
    );
    assert_eq!(
        read_reply(&res(409, r#"{"error":"file already exists"}"#)),
        Reply::Failed {
            status: 409,
            error: "file already exists".into(),
        }
    );
}

#[test]
fn stale_save_shows_conflict_and_confirms_before_reload_when_dirty() {
    let mut p = loaded();
    let outs = p.select_file(Section::Auto, "user_role.md");
    answer_read_ms(&mut p, outs, Some(MEMORY), Some(1000.0));
    assert_eq!(p.auto.modified_ms, Some(1000.0));

    p.set_edit_field(Section::Auto, Field::Body, "draft edit\n");
    let outs = p.submit_edit(Section::Auto);
    let Out::Update {
        section,
        mount,
        form,
        patch,
        ..
    } = outs[0].clone()
    else {
        panic!("expected Update");
    };
    assert_eq!(
        patch,
        Patch::Memory {
            type_: None,
            description: None,
            body: Some("draft edit\n".into()),
            expected_modified_ms: Some(1000.0),
        }
    );

    // 409 stale sets conflict (not error) and preserves the dirty draft.
    let outs = p.update_settled(
        section,
        mount,
        form,
        Reply::Stale(types::STALE_MEMORY_ERROR.into()),
    );
    assert!(outs.is_empty());
    let e = p.auto.edit.as_ref().unwrap();
    assert_eq!(e.conflict.as_deref(), Some(types::STALE_MEMORY_ERROR));
    assert_eq!(e.error, None);
    assert!(e.dirty(Section::Auto));

    // Reload while dirty opens a confirm dialog instead of reloading immediately.
    let outs = p.ask_reload_conflict();
    assert!(outs.is_empty());
    let c = p.confirm.clone().unwrap();
    assert_eq!(c.kind, claudius_memory::page::ConfirmKind::Reload);
    assert_eq!(c.message, types::RELOAD_CONFIRM_MESSAGE);

    // Cancelling keeps draft and conflict.
    assert!(p.answer_confirm(false).is_empty());
    assert!(p.confirm.is_none());
    assert_eq!(
        p.auto.edit.as_ref().unwrap().conflict.as_deref(),
        Some(types::STALE_MEMORY_ERROR)
    );

    // Confirming clears content/edit/modified_ms, bumps reload_key, re-reads file & list.
    assert!(p.ask_reload_conflict().is_empty());
    let outs = p.answer_confirm(true);
    assert_eq!(p.auto.content, None);
    assert_eq!(p.auto.modified_ms, None);
    assert!(p.auto.edit.is_none());
    assert_eq!(p.auto.reload_key, 1);
    assert!(outs.iter().any(|o| matches!(
        o,
        Out::Read {
            section: Section::Auto,
            reload_key: 1,
            name,
            ..
        } if name == "user_role.md"
    )));
    assert!(outs.iter().any(|o| matches!(
        o,
        Out::List {
            section: Section::Auto,
            ..
        }
    )));

    // A late read from reload_key 0 is dropped and does not clobber modified_ms.
    p.read_settled(
        Section::Auto,
        mount,
        CWD,
        "user_role.md",
        0,
        Some(FileRead {
            content: MEMORY.into(),
            modified_ms: Some(1000.0),
        }),
    );
    assert_eq!(p.auto.content, None);
    assert_eq!(p.auto.modified_ms, None);

    // Fresh read lands.
    let fresh = "---\nname: role\ndescription: senior\ntype: feedback\n---\n\nfrom disk\n";
    answer_read_ms(&mut p, outs, Some(fresh), Some(2000.0));
    assert_eq!(p.auto.modified_ms, Some(2000.0));
    assert_eq!(p.auto.edit.as_ref().unwrap().body, "from disk\n");

    // Reload when NOT dirty reloads immediately without a confirm dialog.
    p.auto.edit.as_mut().unwrap().conflict = Some("stale".into());
    let outs = p.ask_reload_conflict();
    assert!(p.confirm.is_none());
    assert_eq!(p.auto.reload_key, 2);
    assert!(!outs.is_empty());
    answer_read_ms(&mut p, outs, Some(fresh), Some(3000.0));

    // Delete clears conflict.
    p.auto.edit.as_mut().unwrap().conflict = Some("stale".into());
    p.ask_delete(Section::Auto);
    assert_eq!(p.auto.edit.as_ref().unwrap().conflict, None);
    assert!(p.confirm.is_some());
}

#[test]
fn scope_file_json_parses_config_dir_fields_and_defaults_cleanly() {
    let f = ScopeFile::from_json(&json!({
        "scope": "user",
        "path": "/Users/demo/.claude-work/CLAUDE.md",
        "displayPath": "~/.claude-work/CLAUDE.md",
        "exists": true,
        "content": "hi",
        "writable": true,
        "strandedDefaults": ["~/.claude/CLAUDE.md", "~/.claude/rules"],
        "configDirDisplay": "~/.claude-work",
        "configDirTilde": {
            "value": "~/claude-work",
            "suggested": "/Users/demo/claude-work"
        },
        "editable": false,
        "readOnlyReason": "Read-only: tilde"
    }))
    .unwrap();
    assert_eq!(f.display_path.as_deref(), Some("~/.claude-work/CLAUDE.md"));
    assert_eq!(f.shown_path(), Some("~/.claude-work/CLAUDE.md"));
    assert_eq!(
        f.stranded_defaults,
        vec!["~/.claude/CLAUDE.md", "~/.claude/rules"]
    );
    assert_eq!(f.config_dir_display.as_deref(), Some("~/.claude-work"));
    assert_eq!(
        f.config_dir_tilde,
        Some(types::ConfigDirTilde {
            value: "~/claude-work".into(),
            suggested: Some("/Users/demo/claude-work".into()),
        })
    );
    assert_eq!(f.editable, Some(false));
    assert_eq!(f.read_only_reason.as_deref(), Some("Read-only: tilde"));
    assert!(f.is_locked());

    // Minimal payload without optional fields still parses cleanly.
    let minimal = ScopeFile::from_json(&json!({
        "scope": "user",
        "path": "/Users/demo/.claude/CLAUDE.md",
        "exists": false,
        "content": ""
    }))
    .unwrap();
    assert_eq!(minimal.display_path, None);
    assert_eq!(minimal.shown_path(), Some("/Users/demo/.claude/CLAUDE.md"));
    assert!(minimal.stranded_defaults.is_empty());
    assert_eq!(minimal.config_dir_tilde, None);
    assert!(!minimal.is_locked());
}

#[test]
fn user_tab_names_claude_config_dir_and_handles_stranded_notice_dismissal() {
    let mut p = loaded();
    let outs = p.set_ia_scope(IaScope::Account);
    let Out::ReadClaudeMd { mount, read, .. } = outs[0] else {
        panic!()
    };
    let mut user = file(Scope::User, true, "work notes");
    user.path = Some("/Users/demo/.claude-work/CLAUDE.md".into());
    user.display_path = Some("~/.claude-work/CLAUDE.md".into());
    user.config_dir_display = Some("~/.claude-work".into());
    user.stranded_defaults = vec!["~/.claude/CLAUDE.md".into(), "~/.claude/rules".into()];
    p.claude_md_settled(
        mount,
        read,
        Ok(ClaudeMdRead {
            scopes: vec![user],
            resolved: None,
        }),
    );

    assert_eq!(
        p.claude_md.scope_hint(Scope::User),
        "~/.claude-work/CLAUDE.md"
    );
    assert_eq!(
        p.claude_md.active_path_display(),
        "~/.claude-work/CLAUDE.md"
    );

    let notice = p.stranded_config_dir_notice().unwrap();
    assert!(notice.contains("~/.claude/CLAUDE.md and ~/.claude/rules aren't loaded any more"));
    assert!(notice.contains("~/.claude-work"));
    assert!(notice.contains("Move or link them"));

    // Hidden in Resolved view.
    p.toggle_resolved();
    assert_eq!(p.stranded_config_dir_notice(), None);
    p.toggle_resolved();
    assert!(p.stranded_config_dir_notice().is_some());

    // Dismiss emits Out::DismissConfigDirNotice and hides for this folder.
    let outs = p.dismiss_config_dir_notice();
    assert_eq!(
        outs,
        vec![Out::DismissConfigDirNotice("~/.claude-work".into())]
    );
    assert_eq!(p.stranded_config_dir_notice(), None);

    // Pointing CLAUDE_CONFIG_DIR to a different folder brings the notice back.
    let mut other_user = file(Scope::User, true, "other notes");
    other_user.display_path = Some("~/.claude-other/CLAUDE.md".into());
    other_user.config_dir_display = Some("~/.claude-other".into());
    other_user.stranded_defaults = vec!["~/.claude/CLAUDE.md".into()];
    p.claude_md.scopes = vec![other_user];
    let notice = p.stranded_config_dir_notice().unwrap();
    assert!(notice.contains("~/.claude/CLAUDE.md isn't loaded any more"));
    assert!(notice.contains("~/.claude-other"));
    assert!(notice.contains("Move or link it"));
}

#[test]
fn config_dir_tilde_warns_and_locks_user_editor() {
    let mut p = loaded();
    let outs = p.set_ia_scope(IaScope::Account);
    let Out::ReadClaudeMd { mount, read, .. } = outs[0] else {
        panic!()
    };
    let mut user = file(Scope::User, true, "original");
    user.config_dir_tilde = Some(types::ConfigDirTilde {
        value: "~/claude-work".into(),
        suggested: Some("/Users/demo/claude-work".into()),
    });
    user.editable = Some(false);
    user.read_only_reason = Some(types::TILDE_READ_ONLY_REASON.into());
    user.stranded_defaults = vec!["~/.claude/CLAUDE.md".into()];
    p.claude_md_settled(
        mount,
        read,
        Ok(ClaudeMdRead {
            scopes: vec![user],
            resolved: None,
        }),
    );

    let tilde = p.claude_md.config_dir_tilde_notice().unwrap();
    assert!(tilde.contains("CLAUDE_CONFIG_DIR is ~/claude-work"));
    assert!(tilde.contains("isn't expanded"));
    assert!(tilde.contains("/Users/demo/claude-work"));
    // Stranded notice stays off when tilde warning is active.
    assert_eq!(p.stranded_config_dir_notice(), None);
    // Editor is read-only locked.
    assert!(p.claude_md.encoding_locked());
    assert_eq!(
        p.claude_md.encoding_notice().as_deref(),
        Some(types::TILDE_READ_ONLY_REASON)
    );
    p.edit_draft("changed");
    assert_eq!(p.claude_md.draft, "original");
    assert!(!p.claude_md.dirty);
    assert!(!p.claude_md.can_save());
    assert!(p.save_claude_md().is_empty());

    // Hidden in Resolved view.
    p.toggle_resolved();
    assert_eq!(p.claude_md.config_dir_tilde_notice(), None);
    assert_eq!(p.claude_md.encoding_notice(), None);
}

/// GF1086.
#[test]
fn a_linked_rule_that_is_not_loaded_says_so() {
    let row = |v| claudius_memory::types::MdFile::from_json(&v).size_label();
    let plain = row(json!({"name": "a.md", "size": 1200}));
    assert!(!plain.contains("not loaded"));
    let marked = row(json!({"name": "a.md", "size": 1200, "notLoaded": true}));
    assert!(marked.starts_with(&plain) && marked.contains("not loaded"));
}

/// GF373: what is typed while CLAUDE.md is saved stays, unsaved, through the
/// read that follows.
#[test]
fn text_typed_while_claude_md_is_saved_stays_unsaved() {
    let mut p = loaded();
    p.edit_draft("sent");
    let Out::SaveClaudeMd { mount, .. } = p.save_claude_md()[0].clone() else {
        panic!()
    };
    p.edit_draft("sent, and more");
    let outs = p.claude_md_saved(mount, Reply::Ok(()));
    let Out::ReadClaudeMd { read, .. } = outs[0] else {
        panic!("{outs:?}")
    };
    assert!(!p.claude_md.loading, "the editor stays on screen");
    let mut s = scopes();
    s[1].content = "sent".into();
    let d = ClaudeMdRead {
        scopes: s,
        resolved: None,
    };
    p.claude_md_settled(mount, read, Ok(d));
    assert_eq!(p.claude_md.draft, "sent, and more");
    assert!(p.claude_md.dirty && p.claude_md.can_save());
}

fn update_out(outs: &[Out]) -> (u64, u64) {
    let Out::Update { mount, form, .. } = &outs[0] else {
        panic!("{outs:?}")
    };
    (*mount, *form)
}

/// GF187, GF373: a memory edited while it is saved keeps the text over the
/// file just written, and Save waits for that file's new time; the save of
/// one file leaves the next one alone.
#[test]
fn a_late_memory_save_keeps_the_text_typed_since() {
    let mut p = loaded();
    let outs = p.select_file(Section::Auto, "user_role.md");
    answer_read(&mut p, outs, Some(MEMORY));
    p.set_edit_field(Section::Auto, Field::Body, "one");
    let (mount, form) = update_out(&p.submit_edit(Section::Auto));
    p.set_edit_field(Section::Auto, Field::Body, "one, and more");
    let outs = p.update_settled(Section::Auto, mount, form, Reply::Ok(()));
    assert!(p.submit_edit(Section::Auto).is_empty(), "the old time");
    answer_read(&mut p, outs, Some("---\nname: role\n---\n\none"));
    assert_eq!(p.auto.edit.as_ref().unwrap().body, "one, and more");
    let (mount, form) = update_out(&p.submit_edit(Section::Auto));

    let outs = p.select_file(Section::Auto, "feedback_x.md");
    assert!(outs.is_empty(), "it asks first (GF375)");
    let outs = p.answer_confirm(true);
    answer_read(&mut p, outs, Some(MEMORY));
    p.set_edit_field(Section::Auto, Field::Body, "two");
    p.update_settled(Section::Auto, mount, form, Reply::Ok(()));
    assert_eq!(p.auto.active.as_deref(), Some("feedback_x.md"));
    assert_eq!(p.auto.edit.as_ref().unwrap().body, "two");
    assert_eq!(p.unsaved(), ["feedback_x.md"]);
}

/// GF375: CLAUDE.md changed under unsaved text, which stays: the page says so.
#[test]
fn claude_md_changed_under_unsaved_text_is_told() {
    let mut p = loaded();
    p.edit_draft("mine");
    let outs = p.resume(CWD);
    let Out::ReadClaudeMd { mount, read, .. } = outs[0] else {
        panic!("{outs:?}")
    };
    let mut s = scopes();
    s[1].content = "theirs".into();
    let d = ClaudeMdRead {
        scopes: s,
        resolved: None,
    };
    p.claude_md_settled(mount, read, Ok(d));
    assert_eq!(p.claude_md.draft, "mine");
    let said = p.claude_md.save_error.clone().unwrap();
    assert!(said.contains("has changed since"), "{said}");
}
