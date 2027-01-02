//! The page's rules without GPUI: the JSON reads (usePermissions'
//! normalization, `autoMode ?? {}`, the denials, the session pick), the
//! requests' exact bodies, and `PermissionsPage`'s state machine (mount,
//! a new root's session lookup, the scope toggle and tabs, add / remove
//! with `ruleDelta` and the merged list, the flags, `settle`'s banner and
//! rollback read, the Auto mode tab's drafts, commits and reset).

use bytes::Bytes;
use claudius_permissions::data::{
    self, Delta, Reply, Save, SaveReply, read_denials, read_reply, read_rules, read_save,
    read_session_id, request,
};
use claudius_permissions::page::{Out, PermissionsPage, RuleRefusal, merged_list};
use claudius_permissions::types::{self, *};
use claudius_transport::Response;
use serde_json::{Map, Value, json};

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: Bytes::from(body.to_owned()),
    }
}

fn body_of(req: &claudius_transport::Request) -> String {
    String::from_utf8(req.body.clone().unwrap().to_vec()).unwrap()
}

fn rules_json() -> Value {
    json!({
        "user": {"allow": ["Read"], "denyInsteadOfPrompting": true},
        "project": {"allow": ["Bash(npm run *)"], "ask": ["WebFetch"], "deny": ["Read(./.env)"], "blockReadsOutsideWorkingDirectories": true},
        "local": {}
    })
}

fn mounted() -> PermissionsPage {
    let (mut p, _) = PermissionsPage::mount("/w");
    p.rules_settled(1, Ok(types::scoped_rules_from_json(&rules_json()).unwrap()));
    p
}

// ---- reads ---------------------------------------------------------------------

#[test]
fn rules_are_normalized_as_use_permissions_does() {
    let r = types::scoped_rules_from_json(&json!({
        "user": {"allow": ["Read", 7, null], "blockReadsOutsideWorkingDirectories": "yes", "denyInsteadOfPrompting": "true"},
        "project": {"ask": "Bash", "deny": null, "blockReadsOutsideWorkingDirectories": "", "blockWritesOutsideWorkingDirectories": 0, "denyInsteadOfPrompting": true},
        "local": "nope"
    }))
    .unwrap();
    assert_eq!(r.user.allow, ["Read", "7", "null"]);
    // `?? false` then a truthy `checked`; `=== true` for the deny flag.
    assert!(r.user.block_reads_outside_working_directories);
    assert!(!r.user.deny_instead_of_prompting);
    assert!(r.project.ask.is_empty());
    assert!(r.project.deny.is_empty());
    assert!(!r.project.block_reads_outside_working_directories);
    assert!(!r.project.block_writes_outside_working_directories);
    assert!(r.project.deny_instead_of_prompting);
    assert_eq!(r.local, ScopeRules::default());
    // A missing scope and a non-object body read as empty.
    assert_eq!(
        types::scoped_rules_from_json(&json!([])).unwrap(),
        ScopedRules::default()
    );
    assert_eq!(
        types::scoped_rules_from_json(&Value::Null).unwrap_err(),
        "Cannot read properties of null (reading 'user')"
    );
}

#[test]
fn the_rules_read_answers_like_the_hook() {
    assert_eq!(read_rules(&res(500, "")).unwrap_err(), "HTTP 500");
    assert_eq!(
        read_rules(&res(400, "{\"error\":\"unknown cwd\"}")).unwrap_err(),
        "HTTP 400"
    );
    let e = read_rules(&res(200, "{oops")).unwrap_err();
    assert!(e.contains("JSON"), "{e}");
    let ok = read_rules(&res(200, &format!("\u{feff}{}", rules_json()))).unwrap();
    assert_eq!(ok.project.ask, ["WebFetch"]);
}

#[test]
fn saves_read_ok_and_failures_with_their_json_or_null() {
    assert_eq!(
        read_save(&res(200, "{\"ok\":true}")),
        SaveReply::Ok(Some(json!({"ok": true})))
    );
    assert_eq!(read_save(&res(200, "")), SaveReply::Ok(None));
    assert_eq!(
        read_save(&res(500, "{\"error\":\"x\"}")),
        SaveReply::Failed {
            status: 500,
            body: Some(json!({"error": "x"}))
        }
    );
    assert_eq!(
        read_save(&res(500, "")),
        SaveReply::Failed {
            status: 500,
            body: None
        }
    );
    assert_eq!(read_reply(&res(204, "")), Reply::Ok);
    assert_eq!(
        read_reply(&res(503, "{}")),
        Reply::Failed {
            status: 503,
            body: Some(json!({}))
        }
    );
    assert_eq!(
        read_reply(&res(
            500,
            "{\"error\":\"Not saved: ~/.claude/settings.json\"}"
        )),
        Reply::Failed {
            status: 500,
            body: Some(json!({"error": "Not saved: ~/.claude/settings.json"}))
        }
    );
    assert_eq!(
        read_reply(&res(502, "bad gateway")),
        Reply::Failed {
            status: 502,
            body: None
        }
    );
    assert_eq!(data::read_auto_mode(&res(404, "")).unwrap_err(), "HTTP 404");
    assert_eq!(
        data::read_auto_mode(&res(200, "{\"autoMode\":{\"allow\":[\"x\"]}}")).unwrap(),
        json!({"allow": ["x"]}).as_object().unwrap().clone()
    );
    assert_eq!(
        data::read_auto_mode(&res(200, "{\"autoMode\":[1]}")).unwrap(),
        Map::new()
    );
    assert_eq!(
        data::rejection_message("TypeError: Failed to fetch"),
        "Failed to fetch"
    );
    assert_eq!(data::rejection_message("network error"), "network error");
}

#[test]
fn the_session_is_the_workspace_s_or_the_first() {
    let arr = json!([{"id": "a", "cwd": "/x"}, {"id": "b", "cwd": "/w"}, {"id": "c", "cwd": "/w"}]);
    assert_eq!(types::pick_session(&arr, "/w").as_deref(), Some("b"));
    assert_eq!(types::pick_session(&arr, "/none"), None);
    assert_eq!(types::pick_session(&arr, "").as_deref(), Some("a"));
    assert_eq!(types::pick_session(&json!({"id": "a"}), ""), None);
    assert_eq!(types::pick_session(&json!([]), ""), None);
    assert_eq!(types::pick_session(&json!([{"cwd": "/w"}]), "/w"), None);
    // `match?.id ?? null`.
    assert_eq!(
        types::pick_session(&json!([{"id": null, "cwd": "/w"}]), "/w"),
        None
    );
    assert_eq!(
        types::pick_session(&json!([{"id": 4, "cwd": "/w"}]), "/w").as_deref(),
        Some("4")
    );
    // `r.json()` whatever the status; a body that doesn't parse is none.
    assert_eq!(
        read_session_id(&res(500, "[{\"id\":\"z\",\"cwd\":\"/w\"}]"), "/w").as_deref(),
        Some("z")
    );
    assert_eq!(read_session_id(&res(200, "<html>"), "/w"), None);
}

#[test]
fn denials_read_with_a_404_as_none() {
    assert_eq!(
        read_denials(&res(404, "{\"error\":\"session not found\"}")).unwrap(),
        []
    );
    assert_eq!(read_denials(&res(500, "")).unwrap_err(), "HTTP 500");
    let d = read_denials(&res(
        200,
        "{\"denials\":[{\"toolName\":\"Bash\",\"reasonType\":\"auto_deny\",\"at\":1700000000000},{\"toolName\":3,\"reasonType\":null,\"at\":\"soon\"},{\"at\":null}]}",
    ))
    .unwrap();
    assert_eq!(
        d[0],
        RecentDenial {
            tool_name: "Bash".into(),
            reason_type: "auto_deny".into(),
            at: Some(1.7e12),
        }
    );
    assert_eq!(d[1].tool_name, "3");
    assert_eq!(d[1].reason_type, "");
    assert_eq!(d[1].at, None);
    assert_eq!(d[2].at, Some(0.0));
    assert_eq!(read_denials(&res(200, "{\"denials\":{}}")).unwrap(), []);
}

#[test]
fn denial_times_are_en_us_two_digit_clock_times() {
    let utc = chrono::Utc;
    // 2023-11-14T22:13:20Z
    assert_eq!(types::denial_time(Some(1.7e12), &utc), "10:13 PM");
    assert_eq!(types::denial_time(Some(0.0), &utc), "12:00 AM");
    assert_eq!(
        types::denial_time(Some(3_600_000.0 * 9.0 + 60_000.0 * 5.0), &utc),
        "09:05 AM"
    );
    assert_eq!(
        types::denial_time(Some(3_600_000.0 * 12.0), &utc),
        "12:00 PM"
    );
    assert_eq!(types::denial_time(None, &utc), "Invalid Date");
    assert_eq!(types::denial_time(Some(f64::NAN), &utc), "Invalid Date");
    assert_eq!(types::denial_time(Some(9e15), &utc), "Invalid Date");
    let plus_one = chrono::FixedOffset::east_opt(3600).unwrap();
    assert_eq!(types::denial_time(Some(0.0), &plus_one), "01:00 AM");
}

#[test]
fn requests_match_the_ts_bodies() {
    let add = request::save(&Save::Rule {
        scope: Scope::Project,
        cwd: "/Users/me/my app".into(),
        kind: RuleKind::Allow,
        delta: Delta::Add("Bash(ls)".into()),
    });
    assert_eq!(add.method, "POST");
    assert_eq!(add.url, "/api/settings/permissions");
    assert_eq!(
        add.headers,
        [("Content-Type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(
        body_of(&add),
        r#"{"scope":"project","cwd":"/Users/me/my app","ruleDelta":{"kind":"allow","add":["Bash(ls)"]}}"#
    );
    let remove = request::save(&Save::Rule {
        scope: Scope::Local,
        cwd: "/w".into(),
        kind: RuleKind::Deny,
        delta: Delta::Remove("Read".into()),
    });
    assert_eq!(
        body_of(&remove),
        r#"{"scope":"local","cwd":"/w","ruleDelta":{"kind":"deny","remove":["Read"]}}"#
    );
    let flag = request::save(&Save::Flag {
        scope: Scope::User,
        cwd: "/w".into(),
        flag: Flag::DenyInsteadOfPrompting,
        on: true,
    });
    // CC 2.1.354 (`permissionsBody`): the user file is the same whatever the
    // workspace, so a user-scope save sends no `cwd`.
    assert_eq!(
        body_of(&flag),
        r#"{"scope":"user","patch":{"denyInsteadOfPrompting":true}}"#
    );
    let user_rule = request::save(&Save::Rule {
        scope: Scope::User,
        cwd: "/w".into(),
        kind: RuleKind::Ask,
        delta: Delta::Add("Bash(git push *)".into()),
    });
    assert_eq!(
        body_of(&user_rule),
        r#"{"scope":"user","ruleDelta":{"kind":"ask","add":["Bash(git push *)"]}}"#
    );
    let flag = request::save(&Save::Flag {
        scope: Scope::Project,
        cwd: "/w".into(),
        flag: Flag::BlockWrites,
        on: false,
    });
    assert_eq!(
        body_of(&flag),
        r#"{"scope":"project","cwd":"/w","patch":{"blockWritesOutsideWorkingDirectories":false}}"#
    );
    // No workspace: no `cwd` either, so the route keeps its own fallback
    // (`permissionsBody`'s `!cwd`, CC 2.1.354).
    let r = request::save(&Save::Flag {
        scope: Scope::Local,
        cwd: String::new(),
        flag: Flag::BlockReads,
        on: true,
    });
    assert_eq!(
        body_of(&r),
        r#"{"scope":"local","patch":{"blockReadsOutsideWorkingDirectories":true}}"#
    );
    // `permissionsUrl(cwd)`: `?cwd=` only for a root (U13g2).
    assert_eq!(request::rules("").url, "/api/settings/permissions");
    assert_eq!(request::rules("").method, "GET");
    assert_eq!(
        request::rules("/Users/me/my app?x").url,
        "/api/settings/permissions?cwd=%2FUsers%2Fme%2Fmy%20app%3Fx"
    );
    let auto = request::update_auto_mode("soft_deny", &json!(["$defaults", "x"]), None);
    assert_eq!(auto.method, "POST");
    assert_eq!(auto.url, "/api/settings/auto-mode");
    assert_eq!(
        body_of(&auto),
        r#"{"patch":{"soft_deny":["$defaults","x"]}}"#
    );
    assert_eq!(request::auto_mode().url, "/api/settings/auto-mode");
    assert_eq!(request::reset_auto_mode().method, "DELETE");
    assert_eq!(request::reset_auto_mode().url, "/api/settings/auto-mode");
    assert_eq!(request::sessions().url, "/api/sessions");
    assert_eq!(
        request::denials("a b/c").url,
        "/api/sessions/a%20b%2Fc/denials"
    );
}

#[test]
fn merged_lists_are_string_arrays_only() {
    let body = |v: Value| json!({"ok": true, "settings": {"permissions": {"allow": v}}});
    assert_eq!(
        merged_list(Some(&body(json!(["a", "b"]))), RuleKind::Allow),
        Some(vec!["a".into(), "b".into()])
    );
    assert_eq!(
        merged_list(Some(&body(json!([]))), RuleKind::Allow),
        Some(vec![])
    );
    assert_eq!(
        merged_list(Some(&body(json!(["a", 1]))), RuleKind::Allow),
        None
    );
    assert_eq!(merged_list(Some(&body(json!("a"))), RuleKind::Allow), None);
    assert_eq!(merged_list(Some(&body(json!(["a"]))), RuleKind::Deny), None);
    assert_eq!(merged_list(None, RuleKind::Allow), None);
    assert_eq!(
        merged_list(Some(&json!({"settings": []})), RuleKind::Allow),
        None
    );
}

// ---- the page --------------------------------------------------------------------

#[test]
fn mounting_reads_the_rules_and_the_sessions() {
    let (p, outs) = PermissionsPage::mount("/w");
    assert_eq!(
        outs,
        [
            Out::Rules {
                cwd: "/w".into(),
                ticket: 1
            },
            Out::Sessions {
                cwd: "/w".into(),
                ticket: 1
            }
        ]
    );
    assert!(p.loading);
    assert_eq!(p.scope, Scope::Project);
    assert_eq!(p.ia_scope, IaScope::Workspace);
    assert_eq!(p.tab, Tab::Rules);
    assert_eq!(p.visible_scopes(), [Scope::Project, Scope::Local]);
    assert!(!p.shows_tabs());
    assert_eq!(p.flags(), [Flag::BlockReads, Flag::BlockWrites]);
}

#[test]
fn reads_land_in_order_and_errors_keep_the_rules() {
    let (mut p, _) = PermissionsPage::mount("/w");
    let outs = p.refresh();
    assert_eq!(
        outs,
        [Out::Rules {
            cwd: "/w".into(),
            ticket: 2
        }]
    );
    // The first read was aborted: it changes nothing.
    p.rules_settled(1, Ok(types::scoped_rules_from_json(&rules_json()).unwrap()));
    assert!(p.loading);
    assert!(p.list(RuleKind::Allow).is_empty());
    p.rules_settled(2, Ok(types::scoped_rules_from_json(&rules_json()).unwrap()));
    assert!(!p.loading);
    assert_eq!(p.list(RuleKind::Allow), &["Bash(npm run *)"]);
    p.refresh();
    p.rules_settled(3, Err("HTTP 500".into()));
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    assert_eq!(p.list(RuleKind::Allow), &["Bash(npm run *)"]);
    assert!(!p.loading);
    p.refresh();
    p.rules_settled(4, Ok(ScopedRules::default()));
    assert_eq!(p.error, None);
}

#[test]
fn the_session_s_denials_are_read_and_shown_newest_first() {
    let (mut p, _) = PermissionsPage::mount("/w");
    assert_eq!(p.session_settled(1, None), []);
    assert_eq!(p.session_settled(1, Some(String::new())), []);
    assert_eq!(
        p.session_settled(1, Some("s1".into())),
        [Out::Denials {
            session_id: "s1".into(),
            ticket: 2
        }]
    );
    let d = |t: &str| RecentDenial {
        tool_name: t.into(),
        reason_type: "auto_deny".into(),
        at: Some(0.0),
    };
    p.denials_settled(1, Ok(vec![d("X")]));
    assert!(p.denials.is_empty());
    p.denials_settled(2, Ok(vec![d("A"), d("B")]));
    let order: Vec<_> = p
        .denials_newest_first()
        .iter()
        .map(|d| d.tool_name.clone())
        .collect();
    assert_eq!(order, ["B", "A"]);
    // An error isn't shown and leaves the list.
    p.denials_settled(2, Err("HTTP 500".into()));
    assert_eq!(p.denials.len(), 2);
}

/// A new root under the page (U21p6i2) re-runs the TS's `[cwd]` effects:
/// the rules read for it (`usePermissions(cwd)`, usePermissions.ts:66-125,
/// U13g2: `loading` as it was, the rules shown until it lands, the earlier
/// read aborted) and the session lookup (page.tsx:78-91). The Auto mode
/// read (useAutoMode.ts:23-44) takes no cwd. A lookup for a root the page
/// left is dropped (`cancelled`); the same session again reads no denials
/// (`setSessionId` keeps the state); a root with no session keeps the last
/// session's denials (`useRecentDenials`' effect returns early).
#[test]
fn a_new_root_reads_the_rules_and_looks_the_session_up_again() {
    let mut p = mounted();
    assert_eq!(
        p.session_settled(1, Some("s1".into())),
        [Out::Denials {
            session_id: "s1".into(),
            ticket: 1
        }]
    );
    let d = |t: &str| RecentDenial {
        tool_name: t.into(),
        reason_type: "auto_deny".into(),
        at: Some(0.0),
    };
    p.denials_settled(1, Ok(vec![d("A")]));
    p.set_ia_scope(IaScope::Account);
    p.set_tab(Tab::AutoMode);
    p.set_tab(Tab::Rules);
    p.set_draft(RuleKind::Deny, "Bash(rm *)");
    let kept = |p: &PermissionsPage| {
        (
            p.scope,
            p.ia_scope,
            p.tab,
            p.draft(RuleKind::Deny).to_owned(),
            p.list(RuleKind::Allow).clone(),
            p.loading,
        )
    };
    let before = kept(&p);

    // The same root: nothing.
    assert_eq!(p.set_cwd("/w"), []);
    // A new one: its rules and its lookup.
    assert_eq!(
        p.set_cwd("/v"),
        [
            Out::Rules {
                cwd: "/v".into(),
                ticket: 2
            },
            Out::Sessions {
                cwd: "/v".into(),
                ticket: 2
            }
        ]
    );
    assert_eq!(p.cwd(), "/v");
    assert_eq!(kept(&p), before);
    // A save from now on names the new root.
    assert!(matches!(
        &p.remove(RuleKind::Deny, "nothing")[..],
        [Out::Save(Save::Rule { cwd, .. })] if cwd == "/v"
    ));
    // The old root's rules, landing late, are dropped; the new root's land.
    // (The page shows the user scope: the Account side.)
    let v_rules = json!({"user": {"allow": ["Read(./v/**)"]}, "project": {}, "local": {}});
    p.rules_settled(1, Ok(types::scoped_rules_from_json(&json!({})).unwrap()));
    assert_eq!(kept(&p), before);
    p.rules_settled(2, Ok(types::scoped_rules_from_json(&v_rules).unwrap()));
    assert_eq!(p.list(RuleKind::Allow), &["Read(./v/**)"]);
    assert!(!p.loading);
    // Put the first root's rules back for the checks below.
    p.refresh();
    p.rules_settled(3, Ok(types::scoped_rules_from_json(&rules_json()).unwrap()));
    assert_eq!(kept(&p), before);
    // The last session and its denials stay until the lookup lands.
    assert_eq!(p.session_id.as_deref(), Some("s1"));
    assert_eq!(p.denials.len(), 1);
    // The old root's lookup, landing late, is dropped.
    assert_eq!(p.session_settled(1, Some("s9".into())), []);
    assert_eq!(p.session_id.as_deref(), Some("s1"));
    // The session moved with the root: the same id, no denials read.
    assert_eq!(p.session_settled(2, Some("s1".into())), []);
    assert_eq!(p.denials.len(), 1);

    // A root with no live session: none, and the denials stay.
    assert_eq!(
        p.set_cwd("/u"),
        [
            Out::Rules {
                cwd: "/u".into(),
                ticket: 4
            },
            Out::Sessions {
                cwd: "/u".into(),
                ticket: 3
            }
        ]
    );
    assert_eq!(p.session_settled(3, None), []);
    assert_eq!(p.session_id, None);
    assert_eq!(p.denials.len(), 1);

    // A root with another session: its denials, once read.
    p.set_cwd("/t");
    assert_eq!(
        p.session_settled(4, Some("s2".into())),
        [Out::Denials {
            session_id: "s2".into(),
            ticket: 3
        }]
    );
    p.denials_settled(1, Ok(vec![d("X"), d("Y")]));
    assert_eq!(p.denials.len(), 1);
    p.denials_settled(3, Ok(vec![d("B"), d("C")]));
    assert_eq!(p.denials_newest_first()[0].tool_name, "C");
    assert_eq!(kept(&p), before);
}

/// U21p6i5: each change of the session drops the denials read in flight,
/// as `useRecentDenials`' `[sessionId]` effect aborts it on cleanup
/// (useRecentDenials.ts:34-66). The root moves away from the session's
/// folder and back: the session goes to none and returns, and the first
/// read, landing after the second, is dropped though it's for the same
/// session. A session that goes to none leaves the denials (the effect
/// returns early).
#[test]
fn a_denials_read_from_before_the_session_changed_is_dropped() {
    let d = |t: &str| RecentDenial {
        tool_name: t.into(),
        reason_type: "auto_deny".into(),
        at: Some(0.0),
    };
    let mut p = mounted();
    let first = p.session_settled(1, Some("s1".into()));
    assert_eq!(
        first,
        [Out::Denials {
            session_id: "s1".into(),
            ticket: 1
        }]
    );
    p.set_cwd("/v");
    assert_eq!(p.session_settled(2, None), []);
    p.set_cwd("/w");
    let second = p.session_settled(3, Some("s1".into()));
    assert_eq!(
        second,
        [Out::Denials {
            session_id: "s1".into(),
            ticket: 3
        }]
    );
    // The second read lands first, then the first, late.
    p.denials_settled(3, Ok(vec![d("B"), d("C")]));
    p.denials_settled(1, Ok(vec![d("A")]));
    assert_eq!(p.denials.len(), 2);
    assert_eq!(p.denials_newest_first()[0].tool_name, "C");
    // A session that goes to none keeps the denials, and drops its read.
    p.set_cwd("/u");
    let third = p.session_settled(4, Some("s2".into()));
    assert_eq!(
        third,
        [Out::Denials {
            session_id: "s2".into(),
            ticket: 4
        }]
    );
    p.set_cwd("/v");
    assert_eq!(p.session_settled(5, None), []);
    p.denials_settled(4, Ok(vec![d("X")]));
    assert_eq!(p.denials_newest_first()[0].tool_name, "C");
}

#[test]
fn the_toggle_snaps_the_scope_and_the_tab() {
    let mut p = mounted();
    p.set_scope(Scope::Local);
    p.set_ia_scope(IaScope::Account);
    assert_eq!(p.scope, Scope::User);
    assert_eq!(p.visible_scopes(), [Scope::User]);
    assert!(p.shows_tabs());
    assert_eq!(
        p.flags(),
        [
            Flag::BlockReads,
            Flag::BlockWrites,
            Flag::DenyInsteadOfPrompting
        ]
    );
    assert_eq!(p.list(RuleKind::Allow), &["Read"]);
    let outs = p.set_tab(Tab::AutoMode);
    assert_eq!(
        outs,
        [Out::AutoMode {
            generation: 1,
            ticket: 1
        }]
    );
    assert!(p.shows_auto_mode());
    // The same tab again: nothing.
    assert_eq!(p.set_tab(Tab::AutoMode), []);
    p.set_ia_scope(IaScope::Workspace);
    assert_eq!(p.scope, Scope::Project);
    assert_eq!(p.tab, Tab::Rules);
    assert!(p.auto.is_none());
    // A non-user scope stays when flipping back to the workspace side.
    p.set_scope(Scope::Local);
    p.set_ia_scope(IaScope::Workspace);
    assert_eq!(p.scope, Scope::Local);
    p.set_ia_scope(IaScope::Account);
    let outs = p.set_tab(Tab::AutoMode);
    assert_eq!(
        outs,
        [Out::AutoMode {
            generation: 2,
            ticket: 1
        }]
    );
    p.set_tab(Tab::Rules);
    assert!(p.auto.is_none());
    assert!(!p.shows_auto_mode());
}

#[test]
fn auto_mode_shows_on_the_account_side_only() {
    // `iaScope === "account" && tab === "auto-mode"` (page.tsx:193).
    let mut p = mounted();
    p.set_tab(Tab::AutoMode);
    assert!(!p.shows_auto_mode());
    p.set_ia_scope(IaScope::Account);
    p.set_tab(Tab::AutoMode);
    assert!(p.shows_auto_mode());
}

#[test]
fn add_trims_skips_empty_and_duplicate_rules_and_sends_a_delta() {
    let mut p = mounted();
    assert_eq!(p.add(RuleKind::Allow, "   "), []);
    assert_eq!(p.add(RuleKind::Allow, " Bash(npm run *) "), []);
    let outs = p.add(RuleKind::Allow, "  Bash(ls)\u{a0}");
    assert_eq!(
        outs,
        [Out::Save(Save::Rule {
            scope: Scope::Project,
            cwd: "/w".into(),
            kind: RuleKind::Allow,
            delta: Delta::Add("Bash(ls)".into()),
        })]
    );
    assert_eq!(p.list(RuleKind::Allow), &["Bash(npm run *)", "Bash(ls)"]);
    // The other files' lists are untouched.
    assert_eq!(p.rules.user.allow, ["Read"]);
}

#[test]
fn submit_clears_the_draft_unless_the_button_is_disabled() {
    let mut p = mounted();
    p.set_draft(RuleKind::Ask, "  ");
    assert!(!p.can_submit(RuleKind::Ask));
    assert_eq!(p.submit(RuleKind::Ask), []);
    assert_eq!(p.draft(RuleKind::Ask), "  ");
    // A duplicate: nothing sent, but the draft clears.
    p.set_draft(RuleKind::Ask, "WebFetch");
    assert_eq!(p.submit(RuleKind::Ask), []);
    assert_eq!(p.draft(RuleKind::Ask), "");
    p.set_draft(RuleKind::Ask, "Bash(git push *)");
    assert!(p.can_submit(RuleKind::Ask));
    assert_eq!(p.submit(RuleKind::Ask).len(), 1);
    assert_eq!(p.draft(RuleKind::Ask), "");
    assert_eq!(p.list(RuleKind::Ask), &["WebFetch", "Bash(git push *)"]);
    // Each column keeps its own draft.
    p.set_draft(RuleKind::Deny, "x");
    assert_eq!(p.draft(RuleKind::Allow), "");
    assert_eq!(p.draft(RuleKind::Deny), "x");
}

#[test]
fn submit_refuses_rules_the_engine_skips_and_keeps_the_draft() {
    let mut p = mounted();
    p.set_draft(RuleKind::Deny, "  rm -rf  ");
    assert_eq!(p.submit(RuleKind::Deny), []);
    // Draft stays so the user can fix it; nothing is added or saved.
    assert_eq!(p.draft(RuleKind::Deny), "  rm -rf  ");
    assert_eq!(p.list(RuleKind::Deny), &["Read(./.env)"]);
    assert_eq!(
        p.refusal(RuleKind::Deny),
        Some(&RuleRefusal {
            error: "Tool names must start with uppercase".into(),
            suggestion: Some("Use \"Rm -rf\"".into()),
        })
    );
    // Other columns have no refusal.
    assert_eq!(p.refusal(RuleKind::Allow), None);
    // Typing clears the refusal.
    p.set_draft(RuleKind::Deny, "Bash(rm -rf *)");
    assert_eq!(p.refusal(RuleKind::Deny), None);
    // Direct `add` also refuses invalid rules.
    assert_eq!(p.add(RuleKind::Allow, "Bash*"), []);
    assert_eq!(p.add(RuleKind::Deny, "Bash()"), []);
    // Wildcard tool name is allowed in deny/ask.
    assert_eq!(p.add(RuleKind::Deny, "Bash*").len(), 1);
    // Switching to Auto mode clears both drafts and refusals.
    p.set_draft(RuleKind::Ask, "Bash()");
    p.submit(RuleKind::Ask);
    assert!(p.refusal(RuleKind::Ask).is_some());
    p.set_ia_scope(IaScope::Account);
    p.set_tab(Tab::AutoMode);
    assert_eq!(p.draft(RuleKind::Ask), "");
    assert_eq!(p.refusal(RuleKind::Ask), None);
}

#[test]
fn remove_drops_every_copy_and_sends_a_delta() {
    let mut p = mounted();
    p.rules.project.deny = vec!["a".into(), "b".into(), "a".into()];
    let outs = p.remove(RuleKind::Deny, "a");
    assert_eq!(
        outs,
        [Out::Save(Save::Rule {
            scope: Scope::Project,
            cwd: "/w".into(),
            kind: RuleKind::Deny,
            delta: Delta::Remove("a".into()),
        })]
    );
    assert_eq!(p.list(RuleKind::Deny), &["b"]);
}

#[test]
fn a_landed_rule_save_shows_the_merged_list_and_clears_the_banner() {
    let mut p = mounted();
    p.save_error = Some("old".into());
    let outs = p.add(RuleKind::Allow, "Bash(ls)");
    let Out::Save(save) = &outs[0] else { panic!() };
    let merged = json!({"ok": true, "settings": {"permissions": {"allow": ["Bash(npm run *)", "Hand(added)", "Bash(ls)"]}}});
    assert_eq!(p.save_settled(save, SaveReply::Ok(Some(merged))), []);
    assert_eq!(p.save_error, None);
    assert_eq!(
        p.list(RuleKind::Allow),
        &["Bash(npm run *)", "Hand(added)", "Bash(ls)"]
    );
    // A body without the list keeps the optimistic one.
    p.add(RuleKind::Allow, "Bash(pwd)");
    p.save_settled(save, SaveReply::Ok(None));
    assert_eq!(p.list(RuleKind::Allow).len(), 4);
    // The merged list goes to the save's own file, whatever is shown now.
    p.set_scope(Scope::Local);
    p.save_settled(
        save,
        SaveReply::Ok(Some(json!({"settings": {"permissions": {"allow": ["Z"]}}}))),
    );
    assert_eq!(p.rules.project.allow, ["Z"]);
    assert!(p.rules.local.allow.is_empty());
    // A flag save ignores any list in its answer.
    let flag = Save::Flag {
        scope: Scope::Local,
        cwd: "/w".into(),
        flag: Flag::BlockReads,
        on: true,
    };
    p.save_settled(
        &flag,
        SaveReply::Ok(Some(json!({"settings": {"permissions": {"allow": ["Y"]}}}))),
    );
    assert_eq!(p.rules.project.allow, ["Z"]);
}

/// CC 2.1.354 (3869cfde, `settle`'s `forCwd`): a save's answer that lands
/// after the workspace's root moved belongs to the old root. A Project or
/// Local one shows nothing (no banner, no rollback read, the banner left as
/// it was, no merged list); a user-scope one settles as before, but its
/// merged list isn't shown. A save made under the new root settles.
#[test]
fn a_save_answered_after_the_root_moved_is_the_old_root_s() {
    let mut p = mounted();
    let outs = p.add(RuleKind::Allow, "Bash(ls)");
    let Out::Save(project) = outs[0].clone() else {
        panic!()
    };
    assert_eq!(project.cwd(), "/w");
    p.set_scope(Scope::Local);
    let outs = p.add(RuleKind::Deny, "Read(./secret)");
    let Out::Save(local) = outs[0].clone() else {
        panic!()
    };
    p.set_ia_scope(IaScope::Account);
    let outs = p.add(RuleKind::Allow, "Read(~/x)");
    let Out::Save(user) = outs[0].clone() else {
        panic!()
    };
    assert_eq!(user.scope(), Scope::User);
    p.set_ia_scope(IaScope::Workspace);
    p.set_cwd("/v");
    p.rules_settled(2, Ok(types::scoped_rules_from_json(&json!({})).unwrap()));
    p.save_error = Some("earlier".into());
    let before = p.clone();
    // The old root's project save: a refusal shows nothing, reads nothing.
    let failed = SaveReply::Failed {
        status: 500,
        body: Some(json!({"error": "Couldn't save /w/.claude/settings.json: EACCES"})),
    };
    assert_eq!(p.save_settled(&project, failed.clone()), []);
    assert_eq!(p, before);
    // So does the old root's local save.
    assert_eq!(p.save_settled(&local, failed.clone()), []);
    assert_eq!(p, before);
    // A landed one neither clears the banner nor shows its merged list.
    let merged = |r: &str| json!({"settings": {"permissions": {"allow": [r]}}});
    assert_eq!(
        p.save_settled(&project, SaveReply::Ok(Some(merged("W")))),
        []
    );
    assert_eq!(p, before);
    // The user save still settles: a refusal shows and reads again ...
    assert_eq!(
        p.save_settled(&user, failed),
        [Out::Rules {
            cwd: "/v".into(),
            ticket: 3
        }]
    );
    assert_eq!(
        p.save_error.as_deref(),
        Some("Couldn't save /w/.claude/settings.json: EACCES")
    );
    p.rules_settled(3, Ok(types::scoped_rules_from_json(&json!({})).unwrap()));
    // ... a landed one clears the banner, but its list stays the old root's.
    assert_eq!(p.save_settled(&user, SaveReply::Ok(Some(merged("U")))), []);
    assert_eq!(p.save_error, None);
    assert!(p.rules.user.allow.is_empty());
    // A save under the page's root shows its merged list.
    let outs = p.add(RuleKind::Allow, "Bash(pwd)");
    let Out::Save(now) = outs[0].clone() else {
        panic!()
    };
    assert_eq!(now.cwd(), "/v");
    p.save_settled(&now, SaveReply::Ok(Some(merged("V"))));
    assert_eq!(p.rules.project.allow, ["V"]);
    // Back on the first root, its save's answer counts again.
    p.set_cwd("/w");
    p.save_settled(&project, SaveReply::Ok(Some(merged("W"))));
    assert_eq!(p.rules.project.allow, ["W"]);
}

#[test]
fn a_failed_save_keeps_its_message_through_the_rollback_read() {
    let mut p = mounted();
    let outs = p.add(RuleKind::Deny, "Bash(rm *)");
    let Out::Save(save) = &outs[0] else { panic!() };
    let outs = p.save_settled(
        save,
        SaveReply::Failed {
            status: 500,
            body: Some(json!({"error": "Couldn't save /w/.claude/settings.json: EACCES"})),
        },
    );
    assert_eq!(
        outs,
        [Out::Rules {
            cwd: "/w".into(),
            ticket: 2
        }]
    );
    assert!(p.loading);
    assert_eq!(
        p.save_error.as_deref(),
        Some("Couldn't save /w/.claude/settings.json: EACCES")
    );
    // The read rolls the rule back; the banner stays.
    p.rules_settled(2, Ok(types::scoped_rules_from_json(&rules_json()).unwrap()));
    assert_eq!(p.list(RuleKind::Deny), &["Read(./.env)"]);
    assert!(p.save_error.is_some());
    assert_eq!(p.error, None);
    // `save failed: <status>` without a usable `{error}`.
    for body in [
        None,
        Some(json!({"error": ""})),
        Some(json!({"error": 5})),
        Some(json!([])),
    ] {
        p.save_settled(save, SaveReply::Failed { status: 422, body });
        assert_eq!(p.save_error.as_deref(), Some("save failed: 422"));
    }
    // One that never arrived is taken back: a rule, with its text in the
    // box, a removal and a switch.
    let rejected = || SaveReply::Rejected("Failed to fetch".into());
    let before = p.list(RuleKind::Deny).clone();
    p.set_draft(RuleKind::Deny, "WebFetch");
    let [Out::Save(add)] = &p.submit(RuleKind::Deny)[..] else {
        panic!("a save")
    };
    assert!(p.list(RuleKind::Deny).contains(&"WebFetch".to_owned()));
    let outs = p.save_settled(add, rejected());
    let [Out::Rules { ticket, .. }] = outs[..] else {
        panic!("{outs:?}")
    };
    assert_eq!(p.list(RuleKind::Deny), &before);
    assert_eq!(p.draft(RuleKind::Deny), "WebFetch");
    assert!(p.save_error.as_deref().unwrap().starts_with("Not saved: "));
    p.rules_settled(ticket, Err("Failed to fetch".into()));
    assert_eq!(p.list(RuleKind::Deny), &before);
    let on = p.flag(Flag::BlockWrites);
    let [Out::Save(flip)] = &p.set_flag(Flag::BlockWrites, !on)[..] else {
        panic!("a save")
    };
    p.save_settled(flip, rejected());
    assert_eq!(p.flag(Flag::BlockWrites), on);
    // The next landed save clears it.
    p.save_settled(save, SaveReply::Ok(None));
    assert_eq!(p.save_error, None);
}

#[test]
fn flags_are_disabled_while_loading_and_patch_their_file() {
    let (mut p, _) = PermissionsPage::mount("/w");
    assert_eq!(p.set_flag(Flag::BlockReads, true), []);
    assert!(!p.flag(Flag::BlockReads));
    p.rules_settled(1, Ok(types::scoped_rules_from_json(&rules_json()).unwrap()));
    assert!(p.flag(Flag::BlockReads));
    assert_eq!(
        p.set_flag(Flag::BlockReads, false),
        [Out::Save(Save::Flag {
            scope: Scope::Project,
            cwd: "/w".into(),
            flag: Flag::BlockReads,
            on: false
        })]
    );
    assert!(!p.flag(Flag::BlockReads));
    p.set_scope(Scope::Local);
    assert_eq!(
        p.set_flag(Flag::BlockWrites, true),
        [Out::Save(Save::Flag {
            scope: Scope::Local,
            cwd: "/w".into(),
            flag: Flag::BlockWrites,
            on: true
        })]
    );
    assert!(p.rules.local.block_writes_outside_working_directories);
    // "Deny instead of prompting" is always the user file's.
    assert!(p.flag(Flag::DenyInsteadOfPrompting));
    assert_eq!(
        p.set_flag(Flag::DenyInsteadOfPrompting, false),
        [Out::Save(Save::Flag {
            scope: Scope::User,
            cwd: "/w".into(),
            flag: Flag::DenyInsteadOfPrompting,
            on: false
        })]
    );
    assert!(!p.rules.user.deny_instead_of_prompting);
    // A failed flag save rolls back through the read too.
    let save = Save::Flag {
        scope: Scope::User,
        cwd: "/w".into(),
        flag: Flag::DenyInsteadOfPrompting,
        on: false,
    };
    assert_eq!(
        p.save_settled(
            &save,
            SaveReply::Failed {
                status: 500,
                body: None
            }
        ),
        [Out::Rules {
            cwd: "/w".into(),
            ticket: 2
        }]
    );
    // While that read runs the toggles are disabled again.
    assert_eq!(p.set_flag(Flag::BlockReads, true), []);
}

// ---- the auto-mode tab ---------------------------------------------------------------

fn auto_page(config: Value) -> PermissionsPage {
    let mut p = mounted();
    p.set_ia_scope(IaScope::Account);
    p.set_tab(Tab::AutoMode);
    p.auto_settled(1, 1, Ok(config.as_object().unwrap().clone()));
    p
}

#[test]
fn auto_mode_helpers() {
    let cfg = |v: Value| v.as_object().unwrap().clone();
    assert!(!types::has_config(&cfg(json!({}))));
    assert!(!types::has_config(&cfg(
        json!({"allow": [], "soft_deny": null, "other": [1]})
    )));
    assert!(types::has_config(&cfg(json!({"hard_deny": ["x"]}))));
    assert!(types::has_config(&cfg(json!({"environment": "text"}))));
    assert!(types::has_config(&cfg(json!({"classifyAllShell": null}))));
    assert!(types::classify_all_shell(&cfg(
        json!({"classifyAllShell": true})
    )));
    assert!(!types::classify_all_shell(&cfg(
        json!({"classifyAllShell": "true"})
    )));
    assert!(types::keep_defaults(Some(&json!(["a", "$defaults"]))));
    assert!(!types::keep_defaults(Some(&json!("$defaults"))));
    assert!(types::keep_defaults(None));
    assert!(types::keep_defaults(Some(&json!([]))));
    assert!(!types::keep_defaults(Some(&json!(["a"]))));
    assert_eq!(
        types::custom_text(Some(&json!(["$defaults", "a", null, 2, true, "b"]))),
        "a\n\n2\ntrue\nb"
    );
    assert_eq!(types::custom_text(Some(&json!("x"))), "");
    assert_eq!(
        types::commit_lines("  a \n\n \u{a0}\n\u{feff}\nb\r\n"),
        ["a".to_owned(), "b".to_owned()]
    );
    assert_eq!(
        types::saved_list(&["a".into()], true),
        ["$defaults".to_owned(), "a".to_owned()]
    );
    assert_eq!(types::saved_list(&["a".into()], false), ["a".to_owned()]);
}

#[test]
fn the_tab_reads_and_shows_each_list_as_its_draft() {
    let mut p = mounted();
    p.set_ia_scope(IaScope::Account);
    p.set_draft(RuleKind::Allow, "half typed");
    p.set_tab(Tab::AutoMode);
    // The rule columns unmount: their drafts go.
    assert_eq!(p.draft(RuleKind::Allow), "");
    let a = p.auto.as_ref().unwrap();
    assert!(a.loading);
    assert_eq!(a.section(Section::Environment).draft, "");
    // An aborted or other mount's read changes nothing.
    p.auto_settled(9, 1, Ok(Map::new()));
    p.auto_settled(1, 7, Ok(Map::new()));
    assert!(p.auto.as_ref().unwrap().loading);
    p.auto_settled(
        1,
        1,
        Ok(
            json!({"environment": ["$defaults", "repo a", "bucket b"], "allow": ["x"]})
                .as_object()
                .unwrap()
                .clone(),
        ),
    );
    let a = p.auto.as_ref().unwrap();
    assert!(!a.loading);
    assert_eq!(a.section(Section::Environment).draft, "repo a\nbucket b");
    assert!(a.keep_defaults(Section::Environment));
    assert!(!a.keep_defaults(Section::Allow));
    assert_eq!(a.section(Section::Allow).draft, "x");
    assert_eq!(a.section(Section::HardDeny).draft, "");
    assert!(a.has_config());
    let mut q = mounted();
    q.set_ia_scope(IaScope::Account);
    q.set_tab(Tab::AutoMode);
    q.auto_settled(1, 1, Err("HTTP 500".into()));
    let a = q.auto.as_ref().unwrap();
    assert_eq!(a.error.as_deref(), Some("HTTP 500"));
    assert!(!a.loading);
}

#[test]
fn blur_commits_trimmed_lines_with_the_sentinel() {
    let mut p = auto_page(json!({"soft_deny": ["$defaults", "old"]}));
    p.edit_section(Section::SoftDeny, "  force push \n\n delete prod  ");
    let outs = p.blur_section(Section::SoftDeny);
    assert_eq!(
        outs,
        [Out::AutoSave {
            generation: 1,
            key: "soft_deny".into(),
            value: json!(["$defaults", "force push", "delete prod"]),
            base: Some(json!(["$defaults", "old"])),
        }]
    );
    let a = p.auto.as_ref().unwrap();
    // The draft stays as typed; the config shows the saved list.
    assert_eq!(
        a.section(Section::SoftDeny).draft,
        "  force push \n\n delete prod  "
    );
    assert_eq!(
        a.section(Section::SoftDeny).last_synced,
        "force push\ndelete prod"
    );
    assert_eq!(
        a.config["soft_deny"],
        json!(["$defaults", "force push", "delete prod"])
    );
    // A blur with nothing changed saves nothing.
    assert_eq!(p.blur_section(Section::SoftDeny), []);
    assert_eq!(p.blur_section(Section::Allow), []);
    assert_eq!(p.auto.as_ref().unwrap().config.get("allow"), None);
}

#[test]
fn a_typed_sentinel_line_leaves_the_draft_and_keeps_the_defaults() {
    // The `[value]` effect after the save: the list no longer joins to
    // what the draft was, so the draft shows the list without it.
    let mut p = auto_page(json!({"environment": ["a"]}));
    p.edit_section(Section::Environment, "a\n$defaults\nb");
    p.blur_section(Section::Environment);
    let a = p.auto.as_ref().unwrap();
    assert_eq!(a.config["environment"], json!(["a", "$defaults", "b"]));
    assert_eq!(a.section(Section::Environment).draft, "a\nb");
    assert!(a.keep_defaults(Section::Environment));
}

#[test]
fn a_first_rule_comes_with_the_built_in_ones() {
    let save = |value: serde_json::Value, base: serde_json::Value| {
        [Out::AutoSave {
            generation: 1,
            key: "soft_deny".into(),
            value,
            base: Some(base),
        }]
    };
    let mut p = auto_page(json!({}));
    let keeps = |p: &PermissionsPage| p.auto.as_ref().unwrap().keep_defaults(Section::SoftDeny);
    assert!(keeps(&p));
    // Left as it was.
    assert_eq!(p.blur_section(Section::SoftDeny), []);
    assert!(keeps(&p));
    p.edit_section(Section::SoftDeny, "my rule");
    let outs = p.blur_section(Section::SoftDeny);
    assert_eq!(outs, save(json!(["$defaults", "my rule"]), json!([])));
    // Unticked, with a rule in the list or with none yet.
    let outs = p.set_keep_defaults(Section::SoftDeny, false);
    let both = json!(["$defaults", "my rule"]);
    assert_eq!(outs, save(json!(["my rule"]), both));
    assert!(!keeps(&p));
    let mut p = auto_page(json!({}));
    p.set_keep_defaults(Section::SoftDeny, false);
    assert!(!keeps(&p));
    p.blur_section(Section::SoftDeny);
    assert!(!keeps(&p));
    p.edit_section(Section::SoftDeny, "my rule");
    let outs = p.blur_section(Section::SoftDeny);
    assert_eq!(outs, save(json!(["my rule"]), json!([])));
}

/// GF220: what couldn't be read isn't saved over, and the page says so.
#[test]
fn nothing_is_saved_before_the_rules_were_read() {
    let mut p = mounted();
    p.set_ia_scope(IaScope::Account);
    p.set_tab(Tab::AutoMode);
    let (ticket, generation) = (1, 1);
    p.auto_settled(generation, ticket, Err("HTTP 500".into()));
    p.edit_section(Section::HardDeny, "mine");
    for outs in [
        p.blur_section(Section::HardDeny),
        p.set_keep_defaults(Section::HardDeny, false),
        p.set_classify_all_shell(true),
    ] {
        assert_eq!(outs, []);
    }
    let said = p.auto.as_ref().unwrap().save_error.as_deref();
    assert!(
        said.is_some_and(|e| e.starts_with("Not saved: ")),
        "{said:?}"
    );
    // The read lands after all: the message goes, what was typed stays.
    p.auto_settled(generation, ticket, Ok(Default::default()));
    let a = p.auto.as_ref().unwrap();
    assert_eq!(a.save_error, None);
    assert_eq!(a.section(Section::HardDeny).draft, "mine");
    assert_eq!(p.blur_section(Section::HardDeny).len(), 1);
}

#[test]
fn keep_defaults_commits_the_current_draft() {
    let mut p = auto_page(json!({"hard_deny": ["rm -rf /"]}));
    p.edit_section(Section::HardDeny, "rm -rf /\nwipe db");
    let outs = p.set_keep_defaults(Section::HardDeny, true);
    assert_eq!(
        outs,
        [Out::AutoSave {
            generation: 1,
            key: "hard_deny".into(),
            value: json!(["$defaults", "rm -rf /", "wipe db"]),
            base: Some(json!(["rm -rf /"])),
        }]
    );
    assert!(p.auto.as_ref().unwrap().keep_defaults(Section::HardDeny));
    let outs = p.set_keep_defaults(Section::HardDeny, false);
    assert_eq!(
        outs,
        [Out::AutoSave {
            generation: 1,
            key: "hard_deny".into(),
            value: json!(["rm -rf /", "wipe db"]),
            base: Some(json!(["$defaults", "rm -rf /", "wipe db"])),
        }]
    );
}

#[test]
fn an_uncommitted_draft_survives_other_changes_but_a_reread_resyncs() {
    let mut p = auto_page(json!({"allow": ["a"]}));
    p.edit_section(Section::Allow, "a\nb (typing)");
    p.set_classify_all_shell(true);
    let a = p.auto.as_ref().unwrap();
    assert_eq!(a.section(Section::Allow).draft, "a\nb (typing)");
    assert_eq!(a.config["classifyAllShell"], json!(true));
    // A failed save: `save_error` (and page's `auto_mode_save_error`) is set,
    // and survives the rollback re-read (CC 2.1.327).
    p.blur_section(Section::Allow);
    let outs = p.auto_save_settled(
        1,
        Reply::Failed {
            status: 500,
            body: Some(json!({"error": "Not saved: couldn't write ~/.claude/settings.json — permission denied (EACCES)."})),
        },
    );
    assert_eq!(
        outs,
        [Out::AutoMode {
            generation: 1,
            ticket: 2
        }]
    );
    let a = p.auto.as_ref().unwrap();
    assert_eq!(a.error, None);
    assert_eq!(
        a.save_error.as_deref(),
        Some("Not saved: couldn't write ~/.claude/settings.json — permission denied (EACCES).")
    );
    assert_eq!(p.auto_mode_save_error, a.save_error);
    assert!(a.loading);
    p.auto_settled(
        1,
        2,
        Ok(json!({"allow": ["a"]}).as_object().unwrap().clone()),
    );
    let a = p.auto.as_ref().unwrap();
    assert_eq!(a.section(Section::Allow).draft, "a");
    // The rollback re-read's success does NOT wipe `save_error`.
    assert_eq!(a.error, None);
    assert_eq!(
        a.save_error.as_deref(),
        Some("Not saved: couldn't write ~/.claude/settings.json — permission denied (EACCES).")
    );
    assert_eq!(p.auto_mode_save_error, a.save_error);
    // Fallback without `{error}` names the file and HTTP status.
    let outs = p.auto_save_settled(
        1,
        Reply::Failed {
            status: 503,
            body: Some(json!({"error": ""})),
        },
    );
    assert_eq!(
        outs,
        [Out::AutoMode {
            generation: 1,
            ticket: 3
        }]
    );
    assert_eq!(
        p.auto.as_ref().unwrap().save_error.as_deref(),
        Some("Not saved: couldn't update ~/.claude/settings.json (HTTP 503).")
    );
    // Network rejection names Claudius and the file, and rolls back too.
    let outs = p.auto_save_settled(1, Reply::Rejected("Failed to fetch".into()));
    assert_eq!(
        outs,
        [Out::AutoMode {
            generation: 1,
            ticket: 4
        }]
    );
    assert_eq!(
        p.auto.as_ref().unwrap().save_error.as_deref(),
        Some(
            "Not saved: couldn't reach Claudius to update ~/.claude/settings.json (Failed to fetch)."
        )
    );
    assert_eq!(p.auto_mode_save_error, p.auto.as_ref().unwrap().save_error);
    // The next landed save clears it; another mount's reply is dropped.
    assert_eq!(p.auto_save_settled(1, Reply::Ok), []);
    assert_eq!(p.auto.as_ref().unwrap().save_error, None);
    assert_eq!(p.auto_mode_save_error, None);
    assert_eq!(
        p.auto_save_settled(
            5,
            Reply::Failed {
                status: 500,
                body: None
            }
        ),
        []
    );
    assert_eq!(p.auto_mode_save_error, None);
}

#[test]
fn classify_all_shell_patches_its_key_in_place() {
    let mut p = auto_page(json!({"classifyAllShell": false, "allow": ["x"]}));
    let outs = p.set_classify_all_shell(true);
    assert_eq!(
        outs,
        [Out::AutoSave {
            generation: 1,
            key: "classifyAllShell".into(),
            value: json!(true),
            base: None,
        }]
    );
    let keys: Vec<_> = p.auto.as_ref().unwrap().config.keys().cloned().collect();
    assert_eq!(keys, ["classifyAllShell", "allow"]);
}

#[test]
fn reset_asks_first_and_rereads_after() {
    let mut empty = auto_page(json!({}));
    empty.ask_reset();
    assert!(!empty.auto.as_ref().unwrap().confirm_reset);
    let mut p = auto_page(json!({"environment": ["x"], "classifyAllShell": true}));
    p.ask_reset();
    assert!(p.auto.as_ref().unwrap().confirm_reset);
    assert_eq!(p.answer_reset(false), []);
    assert!(!p.auto.as_ref().unwrap().confirm_reset);
    assert_eq!(p.answer_reset(true), [], "no confirm open");
    p.ask_reset();
    assert_eq!(p.answer_reset(true), [Out::AutoReset { generation: 1 }]);
    let a = p.auto.as_ref().unwrap();
    assert!(a.config.is_empty());
    assert_eq!(a.section(Section::Environment).draft, "");
    assert_eq!(
        p.auto_reset_settled(1, Reply::Ok),
        [Out::AutoMode {
            generation: 1,
            ticket: 2
        }]
    );
    assert_eq!(p.auto.as_ref().unwrap().error, None);
    assert_eq!(
        p.auto_reset_settled(
            1,
            Reply::Failed {
                status: 500,
                body: None
            }
        ),
        [Out::AutoMode {
            generation: 1,
            ticket: 3
        }]
    );
    assert_eq!(p.auto.as_ref().unwrap().error, None);
    assert_eq!(
        p.auto.as_ref().unwrap().save_error.as_deref(),
        Some("Not saved: couldn't update ~/.claude/settings.json (HTTP 500).")
    );
    assert_eq!(
        p.auto_mode_save_error.as_deref(),
        Some("Not saved: couldn't update ~/.claude/settings.json (HTTP 500).")
    );
    assert_eq!(
        p.auto_reset_settled(1, Reply::Rejected("offline".into())),
        [Out::AutoMode {
            generation: 1,
            ticket: 4
        }]
    );
    assert_eq!(
        p.auto_mode_save_error.as_deref(),
        Some("Not saved: couldn't reach Claudius to update ~/.claude/settings.json (offline).")
    );
    assert_eq!(
        p.auto_reset_settled(1, Reply::Ok),
        [Out::AutoMode {
            generation: 1,
            ticket: 5
        }]
    );
    assert_eq!(p.auto.as_ref().unwrap().save_error, None);
    assert_eq!(p.auto_mode_save_error, None);
    assert_eq!(p.auto_reset_settled(2, Reply::Ok), []);
}

#[test]
fn chat_navigates_home() {
    let mut p = mounted();
    assert_eq!(p.chat_link(), [Out::Navigate("/".into())]);
}

#[test]
fn labels() {
    let paths: Vec<_> = Scope::ALL.iter().map(|s| (s.label(), s.path())).collect();
    assert_eq!(
        paths,
        [
            ("User", "~/.claude/settings.json"),
            ("Project", ".claude/settings.json"),
            ("Local", ".claude/settings.local.json")
        ]
    );
    let kinds: Vec<_> = RuleKind::ALL
        .iter()
        .map(|k| (k.label(), k.palette()))
        .collect();
    assert_eq!(
        kinds,
        [("Allow", "emerald"), ("Ask", "amber"), ("Deny", "red")]
    );
    let ids: Vec<_> = Section::ALL
        .iter()
        .map(|s| (s.key(), s.id(), s.title()))
        .collect();
    assert_eq!(
        ids,
        [
            ("environment", "environment", "Environment"),
            ("allow", "allow", "Allow"),
            ("soft_deny", "soft-deny", "Soft deny"),
            ("hard_deny", "hard-deny", "Hard deny")
        ]
    );
    assert_eq!(Tab::AutoMode.label(), "Auto mode");
    assert_eq!(SYNTAX_HINTS.len(), 8);
    assert_eq!(
        SYNTAX_HINTS[7],
        (
            "mcp__server__tool(param:value)",
            "deny/ask on one MCP parameter"
        )
    );
}

#[test]
fn submit_accepts_mcp_parameter_rules_in_deny_and_ask_and_refuses_in_allow() {
    const RULE: &str = "mcp__github__create_pull_request(repo:acme*)";
    const MCP_PARAM_ERR: &str = "Parentheses in an MCP rule work only in deny and ask rules on one tool, as in mcp__server__tool(param:value)";
    let mut p = mounted();

    // Allow refuses parenthesised MCP rules with the CC 2.1.352 single reason.
    p.set_draft(RuleKind::Allow, RULE);
    assert_eq!(p.submit(RuleKind::Allow), []);
    assert_eq!(p.draft(RuleKind::Allow), RULE);
    let refusal = p.refusal(RuleKind::Allow).expect("allow refusal");
    assert_eq!(refusal.error, MCP_PARAM_ERR);
    assert!(
        refusal
            .suggestion
            .as_deref()
            .is_some_and(|s| s.contains("without parentheses"))
    );

    // Server-level and wildcard-tool parenthesised MCP rules are refused in deny/ask too.
    p.set_draft(RuleKind::Deny, "mcp__github(repo:acme*)");
    assert_eq!(p.submit(RuleKind::Deny), []);
    assert_eq!(
        p.refusal(RuleKind::Deny).map(|r| r.error.as_str()),
        Some(MCP_PARAM_ERR)
    );
    p.set_draft(RuleKind::Ask, "mcp__github__*(repo:acme*)");
    assert_eq!(p.submit(RuleKind::Ask), []);
    assert_eq!(
        p.refusal(RuleKind::Ask).map(|r| r.error.as_str()),
        Some(MCP_PARAM_ERR)
    );

    // Deny and ask accept one named MCP tool's parameter rule.
    for kind in [RuleKind::Deny, RuleKind::Ask] {
        p.set_draft(kind, RULE);
        assert_eq!(p.refusal(kind), None);
        assert_eq!(
            p.submit(kind),
            [Out::Save(Save::Rule {
                scope: Scope::Project,
                cwd: "/w".into(),
                kind,
                delta: Delta::Add(RULE.into()),
            })]
        );
        assert_eq!(p.draft(kind), "");
        assert_eq!(p.refusal(kind), None);
        assert!(p.list(kind).iter().any(|r| r == RULE));
    }
}

/// GF682.
#[test]
fn the_chat_last_in_front_is_the_session() {
    let body = "[{\"id\":\"old\",\"cwd\":\"/gf682\"},{\"id\":\"front\",\"cwd\":\"/gf682\"}]";
    let pick = || read_session_id(&res(200, body), "/gf682");
    assert_eq!(pick().as_deref(), Some("old"));
    claudius_core::last_chat::used("front");
    assert_eq!(pick().as_deref(), Some("front"));
}

/// GF774: half an emoji in a rule is saved and removed as it was read.
#[test]
fn half_an_emoji_in_a_rule_is_written_back_whole() {
    let read = res(200, r#"{"user":{"allow":["Bash(echo \ud83d)"]}}"#);
    let rule = read_rules(&read).unwrap().user.allow[0].clone();
    let remove = Save::Rule {
        scope: Scope::User,
        cwd: String::new(),
        kind: RuleKind::Allow,
        delta: Delta::Remove(rule),
    };
    assert_eq!(
        body_of(&request::save(&remove)),
        r#"{"scope":"user","ruleDelta":{"kind":"allow","remove":["Bash(echo \ud83d)"]}}"#
    );
    // Auto mode: another line edited.
    let auto = res(200, r#"{"autoMode":{"allow":["a \ud83d"]}}"#);
    let auto = data::read_auto_mode(&auto).unwrap();
    let text = format!("{}\nb", types::custom_text(auto.get("allow")));
    let lines = types::commit_lines(&text);
    assert_eq!(
        body_of(&request::update_auto_mode("allow", &json!(lines), None)),
        r#"{"patch":{"allow":["a \ud83d","b"]}}"#
    );
}
