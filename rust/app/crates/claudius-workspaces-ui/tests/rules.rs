//! The models' rules against the TS (each test names its line): the form
//! (WorkspaceForm.tsx), the picker (DirectoryPicker.tsx), the context menu
//! (WorkspaceContextMenu.tsx with WorkspaceSwitcher's handlers), the
//! move-sessions prompt, the welcome steps and its sign-in
//! (WelcomeSplash.tsx), and the requests and their readers.

use claudius_transport::Response;
use claudius_workspaces_ui::data::{self, request};
use claudius_workspaces_ui::form::{
    Field, FormModel, IconKind, IconPicker, Out as FormOut, PendingImage, Reply, Toggle,
    agent_names_from_json, has_advanced_saved, trimmed_lines,
};
use claudius_workspaces_ui::menu::{self, Dialog, MenuModel, Out as MenuOut};
use claudius_workspaces_ui::move_sessions::{self, MoveSessionsPreview, PreviewCounts};
use claudius_workspaces_ui::picker::{Out as PickOut, PickerModel};
use claudius_workspaces_ui::types::{
    self, DirEntry, DirListing, DirsReply, Icon, NeedsAck, WorkspaceInfo,
};
use claudius_workspaces_ui::welcome::{
    self, OAuthFlow, Out as WelcomeOut, Panel, Phase, WelcomeModel,
};
use serde_json::{Value, json};

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: bytes::Bytes::from(body.to_owned()),
    }
}

fn ws(icon: Value, defaults: Option<Value>) -> WorkspaceInfo {
    let mut v = json!({"id": "wks_aaaaaaaaaaaa", "name": "Claudius", "rootPath": "/w/claudius", "icon": icon});
    if let Some(d) = defaults {
        v["defaults"] = d;
    }
    WorkspaceInfo::from_json(&v).unwrap()
}

fn letter_ws() -> WorkspaceInfo {
    ws(
        json!({"kind": "letter", "letter": "Q", "color": "#5588dd"}),
        None,
    )
}

fn body(r: &claudius_transport::Request) -> String {
    String::from_utf8(r.body.clone().unwrap_or_default().to_vec()).unwrap()
}

// ---- types ------------------------------------------------------------------

#[test]
fn letter_fallback_is_the_icons_letter_else_the_first_non_space_upper_cased() {
    // WorkspaceContextMenu.tsx:307.
    assert_eq!(types::letter_fallback(&letter_ws()), "Q");
    let mut w = ws(json!({"kind": "image", "ext": "png"}), None);
    w.name = "  \u{a0}zeta".into();
    assert_eq!(types::letter_fallback(&w), "Z");
    w.name = "   ".into();
    assert_eq!(types::letter_fallback(&w), "?");
    // `toUpperCase` can widen: ß is SS.
    w.name = "\u{df}x".into();
    assert_eq!(types::letter_fallback(&w), "SS");
}

#[test]
fn the_letter_field_keeps_two_utf16_units() {
    // WorkspaceForm.tsx:387, `slice(0, 2)`.
    assert_eq!(types::utf16_prefix("abc", 2), "ab");
    assert_eq!(types::utf16_prefix("a", 2), "a");
    assert_eq!(types::utf16_prefix("é漢x", 2), "é漢");
    // An astral character is two units: a third doesn't fit.
    assert_eq!(types::utf16_prefix("a\u{1F600}", 2), "a");
    assert_eq!(types::utf16_prefix("\u{1F600}b", 2), "\u{1F600}");
}

#[test]
fn categorize_from_home_matches_the_six_folders_below_home_only() {
    // DirectoryPicker.tsx:607.
    assert_eq!(
        types::categorize_from_home("/Users/a/Desktop", "/Users/a"),
        Some("Desktop")
    );
    assert_eq!(
        types::categorize_from_home("/Users/a/Documents/x/y", "/Users/a/"),
        Some("Documents")
    );
    assert_eq!(types::categorize_from_home("/Users/a", "/Users/a"), None);
    assert_eq!(types::categorize_from_home("/Users/a/", "/Users/a"), None);
    assert_eq!(
        types::categorize_from_home("/Users/a/desktop", "/Users/a"),
        None
    );
    assert_eq!(
        types::categorize_from_home("/Users/ab/Desktop", "/Users/a"),
        None
    );
    assert_eq!(types::categorize_from_home("", "/Users/a"), None);
    assert_eq!(types::categorize_from_home("/Users/a/Music", ""), None);
    for c in types::TCC_CATEGORIES {
        assert_eq!(
            types::categorize_from_home(&format!("/h/{c}"), "/h"),
            Some(c)
        );
    }
}

#[test]
fn the_heads_up_copy_is_tcc_heads_up_copy() {
    // tcc-protected.ts:143.
    let (t, b) = types::tcc_heads_up_copy("Desktop");
    assert_eq!(t, "Allow Claudius to access Desktop?");
    assert_eq!(
        b,
        "macOS will ask permission next so Claudius can read files in your Desktop folder. We need this only to let you pick a project from there."
    );
    assert_eq!(
        types::tcc_heads_up_copy("Nope").0,
        "Allow Claudius to access undefined?"
    );
}

#[test]
fn acked_categories_round_trip_through_local_storage() {
    // readAckedFromStorage / persistAcked.
    assert!(types::read_acked(None).is_empty());
    assert!(types::read_acked(Some("")).is_empty());
    assert!(types::read_acked(Some("not json")).is_empty());
    assert!(types::read_acked(Some("[\"Desktop\"]")).is_empty());
    assert!(types::read_acked(Some("null")).is_empty());
    assert_eq!(
        types::read_acked(Some(r#"{"Desktop":true,"Music":1,"Pictures":true}"#)),
        ["Desktop", "Pictures"]
    );
    assert_eq!(
        types::acked_json(&["Music".into(), "Desktop".into()]),
        r#"{"Music":true,"Desktop":true}"#
    );
}

#[test]
fn crumbs_split_the_path() {
    // DirectoryPicker.tsx:626.
    let c = types::split_crumbs("/");
    assert_eq!(c.len(), 1);
    assert_eq!((c[0].label.as_str(), c[0].path.as_str()), ("/", "/"));
    let c = types::split_crumbs("/Users/a//b/");
    let got: Vec<_> = c
        .iter()
        .map(|c| (c.label.as_str(), c.path.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("/", "/"),
            ("Users", "/Users"),
            ("a", "/Users/a"),
            ("b", "/Users/a/b")
        ]
    );
}

#[test]
fn a_listing_and_the_needs_ack_sentinel_parse() {
    let l = DirsReply::from_json(&json!({
        "path": "/h", "parent": null, "home": "/h",
        "entries": [{"name": "a", "path": "/h/a"}, {"name": "Desktop", "path": "/h/Desktop", "protected": true}]
    }));
    assert_eq!(
        l,
        DirsReply::Listing(DirListing {
            path: "/h".into(),
            parent: None,
            home: "/h".into(),
            entries: vec![
                DirEntry {
                    name: "a".into(),
                    path: "/h/a".into(),
                    protected: false
                },
                DirEntry {
                    name: "Desktop".into(),
                    path: "/h/Desktop".into(),
                    protected: true
                },
            ],
        })
    );
    // `isNeedsAck`: `needsAck === true` only.
    assert_eq!(
        DirsReply::from_json(&json!({"needsAck": true, "category": "Music", "path": "/h/Music"})),
        DirsReply::NeedsAck(NeedsAck {
            category: "Music".into(),
            path: "/h/Music".into()
        })
    );
    assert!(matches!(
        DirsReply::from_json(&json!({"needsAck": 1, "path": "/x", "home": "/x", "entries": []})),
        DirsReply::Listing(_)
    ));
}

// ---- the form ----------------------------------------------------------------

#[test]
fn a_new_form_starts_on_bypass_permissions_with_a_c_and_the_first_color() {
    // WorkspaceForm.tsx:62-78.
    let (f, outs) = FormModel::new(None);
    assert_eq!(f.title(), "New workspace");
    assert_eq!(f.default_mode, "bypassPermissions");
    assert_eq!(f.icon.kind, IconKind::Letter);
    assert_eq!(f.icon.letter, "C");
    assert_eq!(f.icon.color, "#d97757");
    assert!(!f.show_advanced);
    // An empty root reads no agents.
    assert!(outs.is_empty());
    assert!(f.save_disabled());
    assert_eq!(f.save_label(), "Save");
    assert_eq!(f.model_label(), "(inherit machine default)");
}

#[test]
fn an_edit_keeps_what_was_saved_and_opens_advanced_when_any_is_set() {
    let d = json!({"model": "opus", "maxBudgetUsd": 2.5, "maxTurns": 40, "additionalDirectories": ["/a", "/b"],
                   "sandboxNetworkAllowedDomains": ["x.io"], "sandboxEnabled": true, "persistSession": false});
    let (f, outs) = FormModel::new(Some(ws(
        json!({"kind": "letter", "letter": "Q", "color": "#5588dd"}),
        Some(d),
    )));
    assert_eq!(f.title(), "Edit Claudius");
    // An edit keeps "" for an unset mode (WorkspaceForm.tsx:77).
    assert_eq!(f.default_mode, "");
    assert_eq!(f.default_model, "opus");
    assert_eq!(f.default_budget, "2.5");
    assert_eq!(f.default_max_turns, "40");
    assert_eq!(f.addl_dirs, "/a\n/b");
    assert_eq!(f.sandbox_domains, "x.io");
    assert!(f.sandbox && f.ephemeral && f.show_advanced);
    assert_eq!(
        (f.icon.letter.as_str(), f.icon.color.as_str()),
        ("Q", "#5588dd")
    );
    assert_eq!(
        outs,
        [FormOut::LoadAgents {
            generation: 1,
            cwd: "/w/claudius".into()
        }]
    );
}

#[test]
fn has_advanced_saved_reads_each_key_truthily() {
    // WorkspaceForm.tsx:152-165.
    assert!(!has_advanced_saved(None));
    let t = |v: Value| has_advanced_saved(v.as_object());
    assert!(!t(json!({})));
    assert!(!t(
        json!({"model": "x", "permissionMode": "plan", "agent": "a"})
    ));
    assert!(!t(
        json!({"maxBudgetUsd": 0, "fallbackModel": "", "persistSession": true})
    ));
    assert!(!t(json!({"additionalDirectories": []})));
    // CC 2.1.341 (93cf4f1d) and SDK 0.3.346: only meaningful with sandboxEnabled.
    assert!(!t(json!({"sandboxAllowSavedLogins": true})));
    assert!(!t(json!({"sandboxAllowNewRepositories": true})));
    for k in [
        json!({"maxBudgetUsd": 1}),
        json!({"fallbackModel": "h"}),
        json!({"taskBudgetTokens": 5}),
        json!({"maxTurns": 2}),
        json!({"sandboxEnabled": true}),
        json!({"sandboxFilesystemDisabled": true}),
        json!({"enable1mContext": true}),
        json!({"persistSession": false}),
        json!({"restrictedMode": true}),
        json!({"systemPromptAppend": "s"}),
        json!({"planModeInstructions": "p"}),
        json!({"additionalDirectories": ["/x"]}),
    ] {
        assert!(t(k.clone()), "{k}");
    }
}

#[test]
fn an_image_icon_edit_starts_on_image_with_the_names_first_letter() {
    let (f, _) = FormModel::new(Some(ws(json!({"kind": "image", "ext": "png"}), None)));
    assert_eq!(f.icon.kind, IconKind::Image);
    assert_eq!(f.icon.letter, "C");
    assert_eq!(f.icon.color, "#d97757");
    assert!(f.icon.has_current_image);
}

#[test]
fn the_letter_follows_the_name_for_a_new_workspace_only() {
    // WorkspaceForm.tsx:181-185.
    let (mut f, _) = FormModel::new(None);
    f.set_field(Field::Name, "  rust port");
    assert_eq!(f.icon.letter, "R");
    f.set_field(Field::Letter, "XYZ");
    assert_eq!(f.icon.letter, "XY");
    // An unchanged name doesn't re-derive.
    f.set_field(Field::Name, "  rust port");
    assert_eq!(f.icon.letter, "XY");
    f.set_field(Field::Name, "   ");
    assert_eq!(f.icon.letter, "C");
    let (mut e, _) = FormModel::new(Some(letter_ws()));
    e.set_field(Field::Name, "zeta");
    assert_eq!(e.icon.letter, "Q");
}

#[test]
fn the_root_reloads_the_agents_and_drops_a_stale_answer() {
    // WorkspaceForm.tsx:197-217.
    let (mut f, _) = FormModel::new(None);
    let a = f.set_field(Field::RootPath, " /w/a ");
    assert_eq!(
        a,
        [FormOut::LoadAgents {
            generation: 2,
            cwd: "/w/a".into()
        }]
    );
    let b = f.set_field(Field::RootPath, "/w/b");
    assert_eq!(
        b,
        [FormOut::LoadAgents {
            generation: 3,
            cwd: "/w/b".into()
        }]
    );
    // The cancelled run's answer is dropped.
    f.agents_loaded(2, Some(vec!["old".into()]));
    assert!(f.agent_names.is_empty());
    f.agents_loaded(
        3,
        Some(vec![
            "zed".into(),
            "alpha".into(),
            "Beta".into(),
            "alpha".into(),
        ]),
    );
    assert_eq!(f.agent_names, ["alpha", "Beta", "zed"]);
    // A failed read keeps the list; an emptied root reads nothing.
    f.agents_loaded(3, None);
    assert_eq!(f.agent_names.len(), 3);
    assert!(f.set_field(Field::RootPath, "  ").is_empty());
    assert_eq!(f.agent_names.len(), 3);
    // The same root again doesn't re-run the effect.
    assert!(f.set_field(Field::RootPath, "  ").is_empty());
}

#[test]
fn a_saved_agent_off_the_list_stays_selectable() {
    // WorkspaceForm.tsx:541-548.
    let (mut f, _) = FormModel::new(None);
    f.agent_names = vec!["a".into(), "b".into()];
    assert_eq!(f.agent_options(), ["a", "b"]);
    f.default_agent = "gone".into();
    assert_eq!(f.agent_options(), ["gone", "a", "b"]);
    f.default_agent = "b".into();
    assert_eq!(f.agent_options(), ["a", "b"]);
}

#[test]
fn turning_the_sandbox_off_clears_its_nested_options() {
    // WorkspaceForm.tsx:642-647.
    let (mut f, _) = FormModel::new(None);
    f.set_toggle(Toggle::Sandbox, true);
    f.set_toggle(Toggle::SandboxLogins, true);
    f.set_toggle(Toggle::SandboxNewRepos, true);
    f.set_toggle(Toggle::SandboxNoFs, true);
    f.set_toggle(Toggle::SandboxStrict, true);
    assert!(
        f.toggle(Toggle::SandboxNoFs)
            && f.toggle(Toggle::SandboxNewRepos)
            && f.toggle(Toggle::SandboxStrict)
            && !f.toggle(Toggle::SandboxLogins)
    );
    f.set_toggle(Toggle::Sandbox, false);
    assert!(
        !f.toggle(Toggle::SandboxNoFs)
            && !f.toggle(Toggle::SandboxNewRepos)
            && !f.toggle(Toggle::SandboxStrict)
            && !f.sandbox_logins
    );
    for t in [Toggle::OneM, Toggle::Ephemeral, Toggle::Restricted] {
        f.set_toggle(t, true);
        assert!(f.toggle(t));
    }
}

#[test]
fn sandbox_saved_logins_hydrates_saves_and_is_moot_without_fs_isolation() {
    // CC 2.1.341 (5d32c47e, 93cf4f1d).
    let d = json!({"sandboxEnabled": true, "sandboxAllowSavedLogins": true});
    let (mut f, _) = FormModel::new(Some(ws(
        json!({"kind": "letter", "letter": "Q", "color": "#5588dd"}),
        Some(d),
    )));
    assert!(f.sandbox && f.sandbox_logins && f.toggle(Toggle::SandboxLogins));
    assert_eq!(f.build_defaults()["sandboxAllowSavedLogins"], json!(true));

    // Disabling filesystem isolation makes saved logins moot: unchecked, ignored, omitted on save.
    f.set_toggle(Toggle::SandboxNoFs, true);
    assert!(!f.toggle(Toggle::SandboxLogins));
    let built = f.build_defaults();
    assert_eq!(built["sandboxFilesystemDisabled"], json!(true));
    assert!(built.get("sandboxAllowSavedLogins").is_none());

    // Toggling SandboxLogins while SandboxNoFs is on is a no-op.
    f.set_toggle(Toggle::SandboxLogins, false);
    assert!(f.sandbox_logins);

    // Re-enabling filesystem isolation restores the preserved logins choice.
    f.set_toggle(Toggle::SandboxNoFs, false);
    assert!(f.toggle(Toggle::SandboxLogins));
    assert_eq!(f.build_defaults()["sandboxAllowSavedLogins"], json!(true));

    // Turning the sandbox off clears sandbox_logins and drops the key.
    f.set_toggle(Toggle::Sandbox, false);
    assert!(!f.sandbox_logins);
    assert!(f.build_defaults().get("sandboxAllowSavedLogins").is_none());
}

#[test]
fn sandbox_new_repositories_hydrates_saves_and_clears_with_sandbox() {
    // SDK 0.3.346 (25b263b0): Options.sandbox.allowNewRepositories.
    let d = json!({"sandboxEnabled": true, "sandboxAllowNewRepositories": true});
    let (mut f, _) = FormModel::new(Some(ws(
        json!({"kind": "letter", "letter": "Q", "color": "#5588dd"}),
        Some(d),
    )));
    assert!(f.sandbox && f.sandbox_new_repos && f.toggle(Toggle::SandboxNewRepos));
    assert_eq!(
        f.build_defaults()["sandboxAllowNewRepositories"],
        json!(true)
    );

    // Unlike saved logins, skipping filesystem isolation leaves allowNewRepositories intact.
    f.set_toggle(Toggle::SandboxNoFs, true);
    assert!(f.toggle(Toggle::SandboxNewRepos));
    assert_eq!(
        f.build_defaults()["sandboxAllowNewRepositories"],
        json!(true)
    );

    // Turning the sandbox off clears sandbox_new_repos and drops the key.
    f.set_toggle(Toggle::Sandbox, false);
    assert!(!f.sandbox_new_repos);
    assert!(
        f.build_defaults()
            .get("sandboxAllowNewRepositories")
            .is_none()
    );

    // A stale sandboxAllowNewRepositories without sandboxEnabled is dropped on save.
    let (stale, _) = FormModel::new(Some(ws(
        json!({"kind": "letter", "letter": "Q", "color": "#5588dd"}),
        Some(json!({"sandboxAllowNewRepositories": true})),
    )));
    assert!(!stale.sandbox && stale.sandbox_new_repos);
    assert!(
        stale
            .build_defaults()
            .get("sandboxAllowNewRepositories")
            .is_none()
    );
}

#[test]
fn submit_checks_the_name_then_the_root() {
    // WorkspaceForm.tsx:227-228.
    let (mut f, _) = FormModel::new(None);
    assert!(f.submit().is_empty());
    assert_eq!(f.error.as_deref(), Some("name required"));
    f.set_field(Field::Name, "x");
    assert!(f.submit().is_empty());
    assert_eq!(f.error.as_deref(), Some("rootPath required"));
    assert!(!f.submitting);
}

#[test]
fn a_new_workspace_sends_its_letter_icon_and_the_defaults() {
    let (mut f, _) = FormModel::new(None);
    f.set_field(Field::Name, "  Rust ");
    f.set_field(Field::RootPath, " /w/rust ");
    f.set_field(Field::Budget, " 2.50 ");
    f.set_field(Field::TaskBudget, "50000");
    f.set_field(Field::MaxTurns, "0");
    f.set_field(Field::Fallback, " haiku ");
    f.set_field(Field::AddlDirs, " /a \n\n /b");
    f.set_field(Field::SysAppend, "  be brief ");
    f.default_model = " opus ".into();
    f.default_agent = "reviewer".into();
    f.set_toggle(Toggle::Restricted, true);
    f.set_toggle(Toggle::Ephemeral, true);
    let outs = f.submit();
    assert!(f.submitting);
    assert_eq!(f.save_label(), "Saving\u{2026}");
    let [FormOut::Submit(input)] = outs.as_slice() else {
        panic!("{outs:?}")
    };
    assert_eq!(
        claudius_agent::js::stringify(&input.to_json()),
        r##"{"name":"Rust","rootPath":"/w/rust","icon":{"kind":"letter","letter":"R","color":"#d97757"},"defaults":{"model":"opus","permissionMode":"bypassPermissions","agent":"reviewer","maxBudgetUsd":2.5,"taskBudgetTokens":50000,"fallbackModel":"haiku","persistSession":false,"restrictedMode":true,"systemPromptAppend":"be brief","additionalDirectories":["/a","/b"]}}"##
    );
}

#[test]
fn the_number_fields_take_number_semantics() {
    // `Number(x)`, finite and > 0, floored for the integer ones.
    let (mut f, _) = FormModel::new(None);
    for (budget, want) in [
        ("1e1", Some(json!(10))),
        ("0x10", Some(json!(16))),
        ("Infinity", None),
        ("-3", None),
        ("abc", None),
        ("   ", None),
        ("0.25", Some(json!(0.25))),
    ] {
        f.set_field(Field::Budget, budget);
        assert_eq!(
            f.build_defaults().get("maxBudgetUsd").cloned(),
            want,
            "{budget}"
        );
    }
    f.set_field(Field::MaxTurns, "7");
    assert_eq!(f.build_defaults().get("maxTurns"), Some(&json!(7)));
}

#[test]
fn the_sandbox_lists_go_out_only_with_the_sandbox_on() {
    let (mut f, _) = FormModel::new(None);
    f.set_field(Field::SandboxDomains, " api.github.com \n\n x.io");
    f.sandbox_strict = true;
    f.sandbox_no_fs = true;
    let d = f.build_defaults();
    assert!(d.get("sandboxNetworkAllowedDomains").is_none());
    assert!(d.get("sandboxNetworkStrictAllowlist").is_none());
    assert!(d.get("sandboxFilesystemDisabled").is_none());
    f.sandbox = true;
    let d = f.build_defaults();
    assert_eq!(d["sandboxEnabled"], json!(true));
    assert_eq!(d["sandboxFilesystemDisabled"], json!(true));
    assert_eq!(
        d["sandboxNetworkAllowedDomains"],
        json!(["api.github.com", "x.io"])
    );
    assert_eq!(d["sandboxNetworkStrictAllowlist"], json!(true));
    f.set_toggle(Toggle::OneM, true);
    assert_eq!(f.build_defaults()["enable1mContext"], json!(true));
}

#[test]
fn an_edit_carries_unsurfaced_defaults_forward_in_their_place() {
    // `{...(initial?.defaults ?? {})}` then set / delete in place.
    let d =
        json!({"mcpServerIds": ["x"], "model": "opus", "autoMemoryEnabled": false, "maxTurns": 3});
    let (mut f, _) = FormModel::new(Some(ws(
        json!({"kind": "letter", "letter": "Q", "color": "#5588dd"}),
        Some(d),
    )));
    f.default_model = String::new();
    f.set_field(Field::MaxTurns, "9");
    f.default_mode = "plan".into();
    let got = claudius_agent::js::stringify(&Value::Object(f.build_defaults()));
    assert_eq!(
        got,
        r#"{"mcpServerIds":["x"],"autoMemoryEnabled":false,"maxTurns":9,"permissionMode":"plan"}"#
    );
}

#[test]
fn an_image_icon_saves_without_an_icon_then_uploads_then_hands_off() {
    // WorkspaceForm.tsx:231-309.
    let (mut f, _) = FormModel::new(None);
    f.set_field(Field::Name, "Img");
    f.set_field(Field::RootPath, "/w/img");
    f.icon.pick_image(PendingImage {
        bytes: vec![1, 2, 3],
        name: "a.png".into(),
    });
    assert_eq!(f.icon.kind, IconKind::Image);
    let outs = f.submit();
    let [FormOut::Submit(input)] = outs.as_slice() else {
        panic!()
    };
    assert_eq!(input.icon, None);
    assert!(input.to_json().get("icon").is_none());
    let ws = json!({"id": "wks_bbbbbbbbbbbb", "name": "Img"});
    let outs = f.submit_settled(Reply::Ok(ws.clone()));
    assert_eq!(
        outs,
        [FormOut::UploadIcon {
            id: "wks_bbbbbbbbbbbb".into(),
            bytes: vec![1, 2, 3]
        }]
    );
    assert!(f.submitting);
    assert_eq!(f.created.as_ref(), Some(&ws));
    // A failed upload keeps the form open with the error.
    assert!(f.upload_settled(false).is_empty());
    assert_eq!(
        f.error.as_deref(),
        Some("workspace saved, but icon upload failed")
    );
    assert!(!f.submitting);
    // Closing now still hands off: the workspace exists.
    assert_eq!(f.close(), FormOut::Created(ws.clone()));
    // A retry doesn't create it again: straight to the upload.
    let outs = f.submit();
    assert!(matches!(outs.as_slice(), [FormOut::UploadIcon { .. }]));
    assert_eq!(f.upload_settled(true), [FormOut::Created(ws)]);
    assert_eq!(f.error, None);
}

#[test]
fn a_failed_save_shows_its_error_and_a_rejected_one_shows_none() {
    let (mut f, _) = FormModel::new(None);
    f.set_field(Field::Name, "n");
    f.set_field(Field::RootPath, "/nope");
    f.submit();
    assert!(
        f.submit_settled(Reply::Failed("rootPath does not exist".into()))
            .is_empty()
    );
    assert_eq!(f.error.as_deref(), Some("rootPath does not exist"));
    assert!(!f.submitting);
    assert_eq!(f.close(), FormOut::Cancel);
    f.submit();
    assert_eq!(f.error, None);
    assert!(
        f.submit_settled(Reply::Rejected("Failed to fetch".into()))
            .is_empty()
    );
    assert_eq!(f.error, None);
    assert!(!f.submitting);
}

#[test]
fn a_letter_save_hands_off_at_once_and_an_edit_reports_saved() {
    let (mut f, _) = FormModel::new(None);
    f.set_field(Field::Name, "n");
    f.set_field(Field::RootPath, "/r");
    f.submit();
    let w = json!({"id": "wks_cccccccccccc"});
    assert_eq!(
        f.submit_settled(Reply::Ok(w.clone())),
        [FormOut::Created(w)]
    );
    assert!(!f.submitting);
    let (mut e, _) = FormModel::new(Some(letter_ws()));
    e.submit();
    let w = json!({"id": "wks_aaaaaaaaaaaa"});
    assert_eq!(e.submit_settled(Reply::Ok(w.clone())), [FormOut::Saved(w)]);
    // An edit never remembers a created workspace.
    assert_eq!(e.created, None);
    assert_eq!(
        e.delete_confirm_text().as_deref(),
        Some("Delete workspace \"Claudius\"? Sessions and files on disk are unaffected.")
    );
}

#[test]
fn the_icon_picker_swatch_and_removal() {
    let mut p = IconPicker::new(None);
    p.set_letter("");
    assert_eq!(p.swatch_text(), "?");
    p.set_letter("ab");
    assert_eq!(p.swatch_text(), "ab");
    p.pick_image(PendingImage {
        bytes: vec![0],
        name: "x".into(),
    });
    assert!(p.pending.is_some());
    assert_eq!(p.submitted_icon(), None);
    p.remove_pending();
    assert!(p.pending.is_none());
    assert_eq!(p.kind, IconKind::Image);
    p.kind = IconKind::Letter;
    assert_eq!(
        p.submitted_icon(),
        Some(Icon::Letter {
            letter: "ab".into(),
            color: "#d97757".into()
        })
    );
}

#[test]
fn the_model_pick_and_the_root_pick_close_their_pickers() {
    let (mut f, _) = FormModel::new(None);
    f.show_model_picker = true;
    f.pick_model("opus");
    assert!(!f.show_model_picker);
    assert_eq!(f.model_label(), "opus");
    f.pick_model("");
    assert_eq!(f.model_label(), "(inherit machine default)");
    f.show_picker = true;
    let outs = f.pick_root("/w/picked");
    assert!(!f.show_picker);
    assert_eq!(f.root_path, "/w/picked");
    assert!(matches!(outs.as_slice(), [FormOut::LoadAgents { .. }]));
}

#[test]
fn agent_names_read_every_scopes_string_names() {
    let v = json!({"scopes": [
        {"files": [{"name": "a"}, {"name": 3}, {}]},
        {"files": [{"name": "b"}]},
        {"nofiles": true}
    ]});
    assert_eq!(agent_names_from_json(&v), ["a", "b"]);
    assert!(agent_names_from_json(&json!({})).is_empty());
    assert_eq!(trimmed_lines(" a \n\n\tb\t\n"), ["a", "b"]);
}

// ---- the picker ----------------------------------------------------------------

fn listing(path: &str, entries: &[&str]) -> DirsReply {
    DirsReply::Listing(DirListing {
        path: path.into(),
        parent: (path != "/h").then(|| "/h".into()),
        entries: entries
            .iter()
            .map(|e| DirEntry {
                name: (*e).into(),
                path: format!("{path}/{e}"),
                protected: false,
            })
            .collect(),
        home: "/h".into(),
    })
}

fn fetch(outs: &[PickOut]) -> (u64, Option<String>, bool) {
    match outs {
        [
            PickOut::Fetch {
                generation,
                path,
                ack,
            },
        ] => (*generation, path.clone(), *ack),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_picker_lists_the_root_then_navigates() {
    let (mut p, outs) = PickerModel::new(None, Vec::new());
    assert!(p.loading);
    assert_eq!(p.subtitle(), "\u{2026}");
    assert!(p.new_folder_disabled());
    assert_eq!(fetch(&outs), (1, None, false));
    assert!(
        p.fetch_settled(1, Ok(listing("/h", &["a", "b"])))
            .is_empty()
    );
    assert!(!p.loading);
    assert_eq!(p.subtitle(), "/h");
    assert!(!p.can_go_up());
    assert_eq!(p.pick().as_deref(), Some("/h"));
    let outs = p.load(Some("/h/a".into()));
    assert!(p.loading);
    assert_eq!(fetch(&outs), (2, Some("/h/a".into()), false));
    // A superseded answer is dropped.
    assert!(p.fetch_settled(1, Ok(listing("/h/zzz", &[]))).is_empty());
    assert_eq!(p.subtitle(), "/h");
    p.fetch_settled(2, Ok(listing("/h/a", &[])));
    assert!(p.shows_empty());
    assert!(p.can_go_up());
    assert_eq!(fetch(&p.up()), (3, Some("/h".into()), false));
    p.fetch_settled(3, Ok(listing("/h", &["a"])));
    assert_eq!(
        fetch(&p.load(Some("/h/a".into()))),
        (4, Some("/h/a".into()), false)
    );
    p.fetch_settled(4, Ok(listing("/h/a", &[])));
    assert_eq!(fetch(&p.home()), (5, Some("/h".into()), false));
}

#[test]
fn the_same_target_again_doesnt_refetch_and_stays_loading() {
    // React skips a same-value `setTarget`: Refresh on the target sets
    // `loading` and nothing re-runs (mirrored TS quirk).
    let (mut p, _) = PickerModel::new(Some("/h".into()), Vec::new());
    p.fetch_settled(1, Ok(listing("/h", &["a"])));
    assert!(p.refresh().is_empty());
    assert!(p.loading);
    assert!(!p.shows_empty());
}

#[test]
fn an_error_keeps_the_last_listing() {
    let (mut p, _) = PickerModel::new(None, Vec::new());
    p.fetch_settled(1, Ok(listing("/h", &["a"])));
    p.load(Some("/h/gone".into()));
    p.fetch_settled(2, Err("path does not exist".into()));
    assert_eq!(p.error.as_deref(), Some("path does not exist"));
    assert_eq!(p.subtitle(), "/h");
    assert!(!p.loading);
    p.load(Some("/h/a".into()));
    p.fetch_settled(3, Ok(listing("/h/a", &[])));
    assert_eq!(p.error, None);
}

#[test]
fn a_protected_folder_asks_first_then_retries_with_ack() {
    // DirectoryPicker.tsx:240-258, :504-518.
    let (mut p, _) = PickerModel::new(None, Vec::new());
    p.fetch_settled(1, Ok(listing("/h", &["Desktop"])));
    assert!(p.load(Some("/h/Desktop/x".into())).is_empty());
    assert_eq!(
        p.pending_tcc,
        Some(NeedsAck {
            category: "Desktop".into(),
            path: "/h/Desktop/x".into()
        })
    );
    assert!(!p.loading);
    p.ack_cancel();
    assert_eq!(p.pending_tcc, None);
    p.load(Some("/h/Desktop".into()));
    let outs = p.ack_continue();
    assert_eq!(outs[0], PickOut::PersistAcked(vec!["Desktop".into()]));
    assert_eq!(fetch(&outs[1..]), (2, Some("/h/Desktop".into()), true));
    assert!(p.loading);
    assert_eq!(p.pending_tcc, None);
    p.fetch_settled(2, Ok(listing("/h/Desktop", &["proj"])));
    // Acknowledged: below it goes straight through, with `ack=1`.
    assert_eq!(
        fetch(&p.load(Some("/h/Desktop/proj".into()))),
        (3, Some("/h/Desktop/proj".into()), true)
    );
    assert_eq!(p.ack_continue(), []);
}

#[test]
fn a_needs_ack_answer_raises_the_heads_up_or_retries_when_acked() {
    // DirectoryPicker.tsx:202-214: the server's sentinel.
    let (mut p, outs) = PickerModel::new(Some("/h/Music".into()), Vec::new());
    assert_eq!(fetch(&outs), (1, Some("/h/Music".into()), false));
    let na = NeedsAck {
        category: "Music".into(),
        path: "/h/Music".into(),
    };
    assert!(
        p.fetch_settled(1, Ok(DirsReply::NeedsAck(na.clone())))
            .is_empty()
    );
    assert_eq!(p.pending_tcc, Some(na.clone()));
    assert!(!p.loading);
    let (mut q, _) = PickerModel::new(Some("/h/Music".into()), vec!["Music".into()]);
    let outs = q.fetch_settled(1, Ok(DirsReply::NeedsAck(na)));
    assert_eq!(fetch(&outs), (2, Some("/h/Music".into()), false));
    assert!(!q.loading);
}

#[test]
fn new_folder_checks_the_name_then_creates_and_enters_it() {
    // DirectoryPicker.tsx:297-334.
    let (mut p, _) = PickerModel::new(None, Vec::new());
    p.fetch_settled(1, Ok(listing("/h", &[])));
    assert!(p.shows_empty());
    p.open_create();
    assert!(p.creating && !p.shows_empty());
    assert!(p.new_folder_disabled());
    assert!(p.create_disabled());
    assert!(p.submit_create().is_empty());
    assert_eq!(p.create_error.as_deref(), Some("Name is required"));
    for bad in ["a/b", "a\\b", "a\0", ".", "..", " .. "] {
        p.set_new_name(bad);
        assert_eq!(p.create_error, None);
        assert!(p.submit_create().is_empty());
        assert_eq!(
            p.create_error.as_deref(),
            Some("Invalid folder name"),
            "{bad:?}"
        );
    }
    p.set_new_name("  new one ");
    assert_eq!(
        p.submit_create(),
        [PickOut::CreateDir {
            parent: "/h".into(),
            name: "new one".into()
        }]
    );
    assert!(p.create_busy);
    assert_eq!(p.create_label(), "Creating\u{2026}");
    assert!(p.submit_create().is_empty());
    p.cancel_create();
    assert!(p.creating, "no cancel while busy");
    assert!(
        p.create_settled(Err("folder already exists".into()))
            .is_empty()
    );
    assert_eq!(p.create_error.as_deref(), Some("folder already exists"));
    assert!(p.creating && !p.create_busy);
    p.submit_create();
    let outs = p.create_settled(Ok("/h/new one".into()));
    assert!(!p.creating);
    assert_eq!(fetch(&outs), (2, Some("/h/new one".into()), false));
    p.open_create();
    p.set_new_name("x");
    p.cancel_create();
    assert!(!p.creating && p.new_name.is_empty());
}

#[test]
fn new_folder_needs_a_listing() {
    let (mut p, _) = PickerModel::new(None, Vec::new());
    p.set_new_name("x");
    assert!(p.submit_create().is_empty());
    assert!(!p.create_busy);
    assert!(p.crumbs().is_empty());
}

// ---- the menu ------------------------------------------------------------------

#[test]
fn the_menu_clamps_into_the_viewport() {
    // WorkspaceContextMenu.tsx:296.
    assert_eq!(menu::clamp(100., 50., 240., 260., 1280., 800.), (100., 50.));
    assert_eq!(
        menu::clamp(1200., 700., 240., 260., 1280., 800.),
        (1032., 532.)
    );
    assert_eq!(menu::clamp(-5., 2., 240., 260., 1280., 800.), (8., 8.));
    assert_eq!(menu::clamp(10.5, 10.4, 240., 260., 1280., 800.), (11., 10.));
    // A viewport smaller than the menu pins it to the gutter.
    assert_eq!(menu::clamp(50., 50., 240., 260., 200., 200.), (8., 8.));
    // Exactly at the edge: `vw - width - 8` is the limit, kept.
    assert_eq!(
        menu::clamp(1032., 532., 240., 260., 1280., 800.),
        (1032., 532.)
    );
    assert_eq!(
        menu::clamp(1033., 533., 240., 260., 1280., 800.),
        (1032., 532.)
    );
}

#[test]
fn the_menu_places_by_the_estimate_then_by_the_measured_size() {
    // WorkspaceContextMenu.tsx:84-92: `useState(() => clamp(x, y, EST_*))`,
    // then the layout effect's `clamp(x, y, rect.width, rect.height)`.
    let mut m = MenuModel::new(letter_ws(), 1270., 790., false, 0);
    assert_eq!((m.pos, m.measured), (None, false));
    // 1280 - 240 - 8, 800 - 260 - 8.
    assert_eq!(m.place(1280., 800.), (1032., 532.));
    // The spot stays until measured (a resize doesn't move it).
    assert_eq!(m.place(640., 400.), (1032., 532.));
    assert!(m.measured(240., 206.5, 1280., 800.));
    // 800 - 206.5 - 8 = 585.5, rounded half up.
    assert_eq!(m.pos, Some((1032., 586.)));
    assert_eq!(m.place(1280., 800.), (1032., 586.));
    // Once: a later layout changes nothing.
    assert!(!m.measured(240., 300., 1280., 800.));
    assert_eq!(m.pos, Some((1032., 586.)));
    // A roomy spot keeps the click point either way.
    let mut m = MenuModel::new(letter_ws(), 60., 120., false, 0);
    assert_eq!(m.place(1280., 800.), (60., 120.));
    assert!(m.measured(240., 206., 1280., 800.));
    assert_eq!(m.pos, Some((60., 120.)));
    // Measured before any frame placed it: the measured clamp.
    let mut m = MenuModel::new(letter_ws(), 5000., 5000., false, 0);
    assert!(m.measured(200., 100., 1000., 500.));
    assert_eq!(m.place(1000., 500.), (792., 392.));
}

#[test]
fn the_menu_labels() {
    let mut m = MenuModel::new(letter_ws(), 0., 0., true, 0);
    assert_eq!(m.label(), "Claudius options");
    assert_eq!(m.current_color(), Some("#5588dd"));
    assert_eq!(m.settings_sublabel(), "Edit name, root, image icon\u{2026}");
    assert_eq!(
        m.delete_sublabel(),
        "Active \u{2014} Claudius will switch to another workspace"
    );
    assert_eq!(m.clear_label(), None);
    m.unread = 1;
    assert_eq!(m.clear_label().as_deref(), Some("Clear 1 notification"));
    m.unread = 99;
    assert_eq!(m.clear_label().as_deref(), Some("Clear 99 notifications"));
    m.unread = 100;
    assert_eq!(m.clear_label().as_deref(), Some("Clear 99+ notifications"));
    let i = MenuModel::new(
        ws(json!({"kind": "image", "ext": "png"}), None),
        0.,
        0.,
        false,
        0,
    );
    assert_eq!(i.current_color(), None);
    assert_eq!(i.settings_sublabel(), "Edit name, root, icon\u{2026}");
    assert_eq!(
        i.delete_sublabel(),
        "Sessions and files on disk are untouched"
    );
}

#[test]
fn rename_cancel_keeps_the_menu_open_and_a_no_op_closes_it() {
    // WorkspaceContextMenu.tsx:150-160.
    let mut m = MenuModel::new(letter_ws(), 0., 0., false, 0);
    m.rename();
    assert_eq!(m.dialog, Some(Dialog::Rename));
    assert!(m.rename_answered(None).is_empty());
    assert_eq!(m.dialog, None);
    m.rename();
    assert_eq!(m.rename_answered(Some("   ")), [MenuOut::Close]);
    assert_eq!(m.rename_answered(Some(" Claudius ")), [MenuOut::Close]);
    assert!(!m.busy);
    assert_eq!(
        m.rename_answered(Some("  New name ")),
        [MenuOut::Patch {
            id: "wks_aaaaaaaaaaaa".into(),
            body: json!({"name": "New name"})
        }]
    );
    assert!(m.busy);
    assert_eq!(m.settled(), [MenuOut::Close]);
    assert!(!m.busy);
}

#[test]
fn a_color_and_the_letter_switch_patch_a_full_letter_icon() {
    // WorkspaceSwitcher.tsx:656-672.
    let mut m = MenuModel::new(letter_ws(), 0., 0., false, 0);
    assert_eq!(
        m.change_color("#2e9d8f"),
        [MenuOut::Patch {
            id: "wks_aaaaaaaaaaaa".into(),
            body: json!({"icon": {"kind": "letter", "letter": "Q", "color": "#2e9d8f"}})
        }]
    );
    let mut w = ws(json!({"kind": "image", "ext": "webp"}), None);
    w.name = " omega".into();
    let mut i = MenuModel::new(w, 0., 0., false, 0);
    assert_eq!(
        i.switch_to_letter(),
        [MenuOut::Patch {
            id: "wks_aaaaaaaaaaaa".into(),
            body: json!({"icon": {"kind": "letter", "letter": "O", "color": "#d97757"}})
        }]
    );
    assert_eq!(
        claudius_agent::js::stringify(
            &json!({"icon": Icon::Letter { letter: "O".into(), color: "#d97757".into() }.to_json()})
        ),
        r##"{"icon":{"kind":"letter","letter":"O","color":"#d97757"}}"##
    );
}

#[test]
fn delete_asks_and_settings_navigate() {
    let mut m = MenuModel::new(letter_ws(), 0., 0., true, 3);
    assert_eq!(
        m.delete_confirm_text(),
        "Delete workspace \"Claudius\"? Sessions and files on disk are unaffected."
    );
    m.delete();
    assert_eq!(m.dialog, Some(Dialog::ConfirmDelete));
    assert_eq!(m.delete_answered(false), [MenuOut::Close]);
    m.delete();
    assert_eq!(
        m.delete_answered(true),
        [MenuOut::Delete {
            id: "wks_aaaaaaaaaaaa".into(),
            was_active: true
        }]
    );
    assert_eq!(
        m.open_settings(),
        [
            MenuOut::OpenSettings("wks_aaaaaaaaaaaa".into()),
            MenuOut::Close
        ]
    );
    assert_eq!(
        m.clear_notifications(),
        [MenuOut::ClearNotifications("wks_aaaaaaaaaaaa".into())]
    );
}

#[test]
fn the_rail_drop_reorders() {
    // WorkspaceSwitcher.tsx:292-310.
    let ids: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
    assert_eq!(menu::reorder(&ids, "a", "c").unwrap(), ["b", "c", "a", "d"]);
    assert_eq!(menu::reorder(&ids, "d", "a").unwrap(), ["d", "a", "b", "c"]);
    assert_eq!(menu::reorder(&ids, "b", "b"), None);
    assert_eq!(menu::reorder(&ids, "", "b"), None);
    assert_eq!(menu::reorder(&ids, "x", "b"), None);
    assert_eq!(menu::reorder(&ids, "a", "x"), None);
}

// ---- the move-sessions prompt ---------------------------------------------------

fn preview(count: Option<u64>, busy: u64, shared: &[&str]) -> MoveSessionsPreview {
    MoveSessionsPreview {
        count,
        busy,
        shared_with: shared.iter().map(|s| s.to_string()).collect(),
        from: "/old".into(),
        to: "/new".into(),
    }
}

#[test]
fn the_move_prompt_texts() {
    // MoveSessionsPrompt.tsx:31-104.
    let p = preview(Some(1), 0, &[]);
    assert_eq!(p.noun(), "session");
    assert_eq!(p.lead().1, "1 session");
    assert_eq!(p.move_label(), "Move 1 session");
    assert_eq!(p.busy_text(), None);
    assert_eq!(p.shared_text(), None);
    let p = preview(Some(4), 1, &["Docs"]);
    assert_eq!(p.move_label(), "Move 4 sessions");
    assert_eq!(
        p.busy_text().unwrap(),
        "1 chat is still working in this workspace. Sessions can only move once it finishes or is stopped."
    );
    assert_eq!(
        p.shared_text().unwrap(),
        "Docs uses the same root folder. Its sessions are stored there too and would move as well."
    );
    let p = preview(None, 2, &["A", "B"]);
    assert_eq!(p.move_label(), "Move sessions");
    assert_eq!(p.noun(), "sessions");
    assert_eq!(
        p.lead().0,
        "This workspace\u{2019}s sessions are stored under its current root."
    );
    assert_eq!(p.lead().1, "");
    assert_eq!(
        p.busy_text().unwrap(),
        "2 chats are still working in this workspace. Sessions can only move once they finish or are stopped."
    );
    assert_eq!(
        p.shared_text().unwrap(),
        "A, B use the same root folder. Their sessions are stored there too and would move as well."
    );
    assert_eq!(preview(Some(0), 0, &[]).noun(), "sessions");
}

#[test]
fn save_asks_unless_the_old_root_is_empty() {
    // workspace/page.tsx:189-201.
    assert_eq!(
        move_sessions::prompt_for(None, "/a", "/b").unwrap().count,
        None
    );
    let zero = PreviewCounts {
        count: Some(0),
        busy: 3,
        shared_with: vec![],
    };
    assert_eq!(move_sessions::prompt_for(Some(zero), "/a", "/b"), None);
    let unknown =
        PreviewCounts::from_json(&json!({"count": null, "busy": 1, "sharedWith": ["X", 3]}));
    let p = move_sessions::prompt_for(Some(unknown), "/a", "/b").unwrap();
    assert_eq!(
        (p.count, p.busy, p.shared_with.clone()),
        (None, 1, vec!["X".to_owned()])
    );
    assert_eq!((p.from.as_str(), p.to.as_str()), ("/a", "/b"));
    let some = PreviewCounts::from_json(&json!({"count": 5}));
    assert_eq!(
        move_sessions::prompt_for(Some(some), "/a", "/b")
            .unwrap()
            .count,
        Some(5)
    );
}

#[test]
fn the_move_answer_reads_errors_and_partial_moves() {
    // workspace/page.tsx:211-224.
    assert_eq!(
        move_sessions::move_result(false, 409, &json!({"error": "busy"})),
        Err("busy".into())
    );
    assert_eq!(
        move_sessions::move_result(false, 500, &json!({})),
        Err("Moving sessions failed (HTTP 500).".into())
    );
    assert_eq!(
        move_sessions::move_result(true, 200, &json!({"failed": []})),
        Ok(None)
    );
    assert_eq!(
        move_sessions::move_result(
            true,
            200,
            &json!({"failed": [{"sessionId": "s", "error": "EBUSY"}, {"error": "x"}], "dataError": "db locked"})
        ),
        Ok(Some(
            "Saved, but 2 sessions couldn't be moved (EBUSY); db locked.".into()
        ))
    );
    assert_eq!(
        move_sessions::move_result(true, 200, &json!({"failed": [{"error": "E"}]})),
        Ok(Some("Saved, but 1 session couldn't be moved (E).".into()))
    );
}

// ---- welcome ---------------------------------------------------------------------

#[test]
fn the_welcome_steps_number_after_the_sign_in() {
    // WelcomeSplash.tsx:120-135.
    let n = |h: Option<bool>| -> Vec<(u32, &str)> {
        welcome::steps(h).iter().map(|s| (s.n, s.title)).collect()
    };
    assert_eq!(
        n(None),
        [
            (1, "Open your workspace"),
            (2, "Say hello in the community")
        ]
    );
    assert_eq!(n(Some(true)), n(None));
    assert_eq!(
        n(Some(false)),
        [
            (1, "Sign in to Claude"),
            (2, "Open your workspace"),
            (3, "Say hello in the community")
        ]
    );
    assert!(!welcome::has_accounts(None));
    assert!(!welcome::has_accounts(Some(&json!({"error": "x"}))));
    assert!(!welcome::has_accounts(Some(&json!({"profiles": []}))));
    assert!(welcome::has_accounts(Some(&json!({"profiles": [{}]}))));
}

fn flow() -> OAuthFlow {
    OAuthFlow {
        flow_id: "oauth_0123".into(),
        auth_url: "https://claude.ai/oauth/authorize?state=s".into(),
    }
}

fn signed_out() -> WelcomeModel {
    let mut m = WelcomeModel::default();
    m.accounts_read(false);
    m
}

#[test]
fn the_sign_in_panels_follow_the_accounts_and_the_flow() {
    // WelcomeSplash.tsx:139 (`notLoggedIn && !oauthFlow`), :164.
    let mut m = WelcomeModel::default();
    assert_eq!((m.panel(), m.phase()), (Panel::None, Phase::Idle));
    assert!(!m.not_logged_in());
    m.accounts_read(true);
    assert_eq!(m.panel(), Panel::None);
    m.flow = Some(flow());
    assert_eq!(m.panel(), Panel::None);
    let mut m = signed_out();
    assert!(m.not_logged_in());
    assert_eq!(m.panel(), Panel::SignIn);
    assert_eq!(m.steps().len(), 3);
    m.flow = Some(flow());
    assert_eq!(m.panel(), Panel::Code);
}

#[test]
fn sign_in_starts_then_opens_the_page_and_waits_for_the_code() {
    // startLogin, WelcomeSplash.tsx:51-70.
    let mut m = signed_out();
    m.error = Some("old".into());
    assert!(m.can_start());
    assert_eq!(m.start(), [WelcomeOut::Start]);
    assert_eq!(m.phase(), Phase::Starting);
    assert!(m.busy);
    assert_eq!(m.error, None);
    assert!(!m.can_start());
    assert_eq!(m.panel(), Panel::SignIn);
    let f = flow();
    assert_eq!(
        m.started(Ok(f.clone())),
        [WelcomeOut::Open(f.auth_url.clone())]
    );
    assert_eq!(m.phase(), Phase::WaitingForCode);
    assert_eq!(m.panel(), Panel::Code);
    assert!(!m.busy);
    assert_eq!(m.flow, Some(f.clone()));
    // "Re-open sign-in page".
    assert_eq!(m.reopen(), [WelcomeOut::Open(f.auth_url)]);
}

#[test]
fn a_failed_start_shows_its_message_under_the_button() {
    let mut m = signed_out();
    m.start();
    assert!(m.started(Err("Failed to fetch".into())).is_empty());
    assert_eq!(m.phase(), Phase::Failed);
    assert_eq!(m.panel(), Panel::SignIn);
    assert_eq!(m.error.as_deref(), Some("Failed to fetch"));
    assert!(!m.busy);
    assert!(m.reopen().is_empty());
    // Trying again clears it.
    m.start();
    assert_eq!(m.error, None);
    // A flow without a page opens nothing (`window.open(undefined)`).
    let mut m = signed_out();
    m.start();
    let blank = OAuthFlow {
        flow_id: "f".into(),
        auth_url: String::new(),
    };
    assert!(m.started(Ok(blank)).is_empty());
    assert_eq!(m.panel(), Panel::Code);
    assert!(m.reopen().is_empty());
}

#[test]
fn confirm_needs_a_code_and_sends_it_trimmed() {
    // completeLogin, WelcomeSplash.tsx:72-86; Confirm's `disabled`, :186.
    let mut m = signed_out();
    assert!(m.complete().is_empty(), "no flow");
    m.start();
    m.started(Ok(flow()));
    assert!(!m.can_confirm());
    assert!(m.complete().is_empty(), "no code");
    m.set_code(" \u{a0}\t");
    assert!(!m.can_confirm());
    assert!(m.complete().is_empty(), "a blank code");
    assert!(!m.busy);
    m.set_code("  abc#xyz\n");
    assert!(m.can_confirm());
    m.error = Some("old".into());
    assert_eq!(
        m.complete(),
        [WelcomeOut::Complete {
            flow_id: "oauth_0123".into(),
            code: "abc#xyz".into()
        }]
    );
    assert_eq!(m.phase(), Phase::Completing);
    assert_eq!(m.error, None);
    assert!(!m.can_confirm());
    // Enter while busy sends again (only the button is disabled).
    assert_eq!(m.complete().len(), 1);
}

#[test]
fn a_completed_sign_in_drops_the_panels() {
    let mut m = signed_out();
    m.start();
    m.started(Ok(flow()));
    m.set_code("abc#xyz");
    m.complete();
    m.completed(Ok(()));
    assert_eq!(m.has_accounts, Some(true));
    assert_eq!((m.panel(), m.phase()), (Panel::None, Phase::Idle));
    assert_eq!((m.flow.clone(), m.code.as_str(), m.busy), (None, "", false));
    // The sign-in step goes, the others renumber.
    assert_eq!(m.steps()[0].title, "Open your workspace");
    assert_eq!(m.steps().len(), 2);
}

#[test]
fn a_refused_code_starts_over_with_the_error() {
    // WelcomeSplash.tsx:92-98: the flow is spent, back to "Sign in".
    let mut m = signed_out();
    m.start();
    m.started(Ok(flow()));
    m.set_code("abc#xyz");
    m.complete();
    m.completed(Err("flowId, code, label required".into()));
    assert_eq!(m.has_accounts, Some(false));
    assert_eq!((m.panel(), m.phase()), (Panel::SignIn, Phase::Failed));
    assert_eq!(m.error.as_deref(), Some("flowId, code, label required"));
    assert_eq!((m.flow.clone(), m.code.as_str(), m.busy), (None, "", false));
}

#[test]
fn cancel_drops_the_flow_the_code_and_the_error() {
    // WelcomeSplash.tsx:204-208.
    let mut m = signed_out();
    m.start();
    m.started(Ok(flow()));
    m.set_code("abc");
    m.error = Some("x".into());
    m.cancel();
    assert_eq!((m.panel(), m.phase()), (Panel::SignIn, Phase::Idle));
    assert_eq!(
        (m.flow.clone(), m.code.as_str(), m.error.clone()),
        (None, "", None)
    );
    // Mid-complete (Cancel isn't disabled): the answer still lands.
    let mut m = signed_out();
    m.start();
    m.started(Ok(flow()));
    m.set_code("abc");
    m.complete();
    m.cancel();
    assert!(m.busy);
    m.completed(Err("nope".into()));
    assert_eq!(
        (m.phase(), m.error.as_deref()),
        (Phase::Failed, Some("nope"))
    );
}

// ---- the requests ----------------------------------------------------------------

#[test]
fn the_requests_are_the_ts_fetches() {
    let r = request::list_dirs(None, false);
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("GET", "/api/fs/dirs?")
    );
    let r = request::list_dirs(Some("/Users/a b/c&d"), true);
    assert_eq!(r.url, "/api/fs/dirs?path=%2FUsers%2Fa+b%2Fc%26d&ack=1");
    let r = request::create_dir("/h", "x y");
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("POST", "/api/fs/dirs")
    );
    assert_eq!(body(&r), r#"{"parent":"/h","name":"x y"}"#);
    assert_eq!(
        r.headers,
        [("Content-Type".to_owned(), "application/json".to_owned())]
    );
    let r = request::update("wks_1", &json!({"name": "n"}));
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("PATCH", "/api/workspaces/wks_1")
    );
    let r = request::remove("wks_1");
    assert_eq!(
        (r.method.as_str(), r.url.as_str(), r.body.is_none()),
        ("DELETE", "/api/workspaces/wks_1", true)
    );
    let r = request::reorder(&["b".into(), "a".into()]);
    assert_eq!(body(&r), r#"{"ids":["b","a"]}"#);
    let r = request::upload_icon("wks_1", &[0x89, 0x50, 0x4e, 0x47]);
    assert_eq!(r.url, "/api/workspaces/wks_1/icon");
    assert_eq!(body(&r), r#"{"data":"iVBORw=="}"#);
    assert_eq!(
        request::agents("/a b/ü").url,
        "/api/agents?cwd=%2Fa%20b%2F%C3%BC"
    );
    assert_eq!(request::models().url, "/api/models");
    assert_eq!(request::accounts().url, "/api/accounts");
    assert_eq!(
        request::move_preview("w").url,
        "/api/workspaces/w/move-sessions"
    );
    // The welcome sign-in: the Account page's requests (key order of
    // WelcomeSplash.tsx:58, :80-85), the label empty.
    let r = claudius_usage::data::request::oauth_start();
    assert_eq!(
        (r.method.as_str(), r.url.as_str(), body(&r).as_str()),
        ("POST", "/api/accounts/oauth", r#"{"action":"start"}"#)
    );
    assert_eq!(
        r.headers,
        [("Content-Type".to_owned(), "application/json".to_owned())]
    );
    let r =
        claudius_usage::data::request::oauth_complete("oauth_1", "c#s", welcome::COMPLETE_LABEL);
    assert_eq!(
        body(&r),
        r#"{"action":"complete","flowId":"oauth_1","code":"c#s","label":""}"#
    );
}

#[test]
fn the_readers_read_what_the_ts_reads() {
    // create: `err.error ?? HTTP <status>`.
    assert_eq!(
        data::read_create(&res(400, r#"{"error":"name required"}"#)),
        Reply::Failed("name required".into())
    );
    assert_eq!(
        data::read_create(&res(500, "oops")),
        Reply::Failed("HTTP 500".into())
    );
    assert_eq!(
        data::read_create(&res(400, r#"{"error":{"a":1}}"#)),
        Reply::Failed("[object Object]".into())
    );
    assert_eq!(
        data::read_create(&res(201, r#"{"id":"w"}"#)),
        Reply::Ok(json!({"id": "w"}))
    );
    // The picker's list and create-folder answers.
    assert_eq!(
        data::read_dirs(&res(403, r#"{"error":"path outside allowed root"}"#)),
        Err("path outside allowed root".into())
    );
    assert_eq!(data::read_dirs(&res(502, "")), Err("HTTP 502".into()));
    assert!(matches!(
        data::read_dirs(&res(
            200,
            r#"{"needsAck":true,"category":"Desktop","path":"/h/Desktop"}"#
        )),
        Ok(DirsReply::NeedsAck(_))
    ));
    assert!(data::read_dirs(&res(200, "{")).is_err());
    assert_eq!(
        data::read_create_dir(&res(409, r#"{"error":"folder already exists"}"#)),
        Err("folder already exists".into())
    );
    assert_eq!(
        data::read_create_dir(&res(200, r#"{"path":"/h/x"}"#)),
        Ok("/h/x".into())
    );
    // The model list: `models` when an array, else none.
    assert_eq!(
        data::read_models(&res(
            200,
            r#"{"models":[{"value":"opus","displayName":"Opus","description":"d"},{"value":1}]}"#
        ))
        .unwrap()
        .len(),
        1
    );
    assert!(
        data::read_models(&res(200, r#"{"models":{}}"#))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        data::read_models(&res(500, r#"{"error":"boom"}"#)),
        Err("boom".into())
    );
    assert_eq!(
        data::rejection_message("TypeError: Failed to fetch"),
        "Failed to fetch"
    );
    // The sign-in start: no status check, `flow.authUrl` off a null throws.
    assert_eq!(
        data::read_oauth_start(&res(
            200,
            r#"{"flowId":"oauth_1","authUrl":"https://claude.ai/x","state":"s"}"#
        )),
        Ok(OAuthFlow {
            flow_id: "oauth_1".into(),
            auth_url: "https://claude.ai/x".into()
        })
    );
    assert_eq!(
        data::read_oauth_start(&res(500, r#"{"error":"boom"}"#)),
        Ok(OAuthFlow::default())
    );
    assert_eq!(
        data::read_oauth_start(&res(200, "null")),
        Err("Cannot read properties of null (reading 'authUrl')".into())
    );
    assert_eq!(
        data::read_oauth_start(&res(500, "")),
        Err("Unexpected end of JSON input".into())
    );
    // The complete: `data.error ?? "Sign-in failed"` when not ok.
    assert_eq!(
        data::read_oauth_complete(&res(200, r#"{"state":{},"emailAddress":null}"#)),
        Ok(())
    );
    assert_eq!(data::read_oauth_complete(&res(200, "null")), Ok(()));
    assert_eq!(
        data::read_oauth_complete(&res(400, r#"{"error":"flowId, code, label required"}"#)),
        Err("flowId, code, label required".into())
    );
    assert_eq!(
        data::read_oauth_complete(&res(400, r#"{"error":null}"#)),
        Err("Sign-in failed".into())
    );
    assert_eq!(
        data::read_oauth_complete(&res(400, "[1]")),
        Err("Sign-in failed".into())
    );
    assert_eq!(
        data::read_oauth_complete(&res(400, r#"{"error":7}"#)),
        Err("7".into())
    );
    assert_eq!(
        data::read_oauth_complete(&res(400, "null")),
        Err("Cannot read properties of null (reading 'error')".into())
    );
    assert!(data::read_oauth_complete(&res(200, "<html>")).is_err());
    // CC 2.1.330: appealUrl is read only when it's a JSON string.
    let appeal = "https://claude.ai/restricted?ref=TS-01234567-89ab-cdef-0123-456789abcdef";
    assert_eq!(
        data::read_oauth_complete(&res(
            400,
            &json!({"error": "on hold", "appealUrl": appeal}).to_string()
        )),
        Err(welcome::OAuthError::with_appeal("on hold", appeal))
    );
    assert_eq!(
        data::read_oauth_complete(&res(400, r#"{"error":"nope","appealUrl":123}"#)),
        Err(welcome::OAuthError::new("nope"))
    );
    assert_eq!(data::rejection_message("other"), "other");
}

#[test]
fn sign_in_error_parts_and_model_appeal_link() {
    use claudius_core::account_oauth::{ACCOUNT_RESTRICTED_URL, account_on_hold_sign_in_notice};
    use claudius_workspaces_ui::welcome::{OAuthError, SignInErrorParts, sign_in_error_parts};

    let url = "https://claude.ai/restricted?ref=TS-11111111-2222-3333-4444-555555555555";
    let notice = account_on_hold_sign_in_notice(url);
    assert_eq!(
        sign_in_error_parts(&notice, Some(url)),
        SignInErrorParts::WithAppeal {
            prefix: "Your account is on hold and can't sign in to Claude Code. View details or appeal: ",
            appeal_url: url,
            suffix: " (Reference: TS-11111111-2222-3333-4444-555555555555)",
        }
    );
    // Absent, untrusted, or not present in message -> plain text.
    assert_eq!(
        sign_in_error_parts(&notice, None),
        SignInErrorParts::Plain(&notice)
    );
    let untrusted = "https://evil.example/appeal";
    let evil_msg = format!("See {untrusted}");
    assert_eq!(
        sign_in_error_parts(&evil_msg, Some(untrusted)),
        SignInErrorParts::Plain(&evil_msg)
    );
    assert_eq!(
        sign_in_error_parts("Sign-in failed", Some(ACCOUNT_RESTRICTED_URL)),
        SignInErrorParts::Plain("Sign-in failed")
    );

    // WelcomeModel stores appeal_url on completed(Err) and clears it on start/cancel.
    let mut m = signed_out();
    m.start();
    m.started(Ok(flow()));
    m.set_code("abc#xyz");
    m.complete();
    m.completed(Err(OAuthError::with_appeal(notice.clone(), url)));
    assert_eq!(m.error.as_deref(), Some(notice.as_str()));
    assert_eq!(m.appeal_url.as_deref(), Some(url));
    assert_eq!(m.open_appeal(), vec![welcome::Out::Open(url.into())]);

    // Untrusted appeal_url never opens.
    m.error = Some(evil_msg);
    m.appeal_url = Some(untrusted.into());
    assert!(m.open_appeal().is_empty());

    // Starting again clears both error and appeal_url.
    m.start();
    assert_eq!((m.error.as_deref(), m.appeal_url.as_deref()), (None, None));
}

/// `cc-parity-2.1.321-default-permission-mode`, test 1: the unset option's
/// text (WorkspaceForm.tsx:524), and the modes after it (:525-528).
#[test]
fn the_unset_mode_label_is_auto_claudius_default() {
    use claudius_workspaces_ui::form::{MODE_UNSET_LABEL, PERMISSION_MODES};
    assert_eq!(MODE_UNSET_LABEL, "(auto \u{2014} Claudius default)");
    assert!(!MODE_UNSET_LABEL.contains("inherit"));
    assert_eq!(
        PERMISSION_MODES,
        ["default", "acceptEdits", "plan", "bypassPermissions"]
    );
}

#[test]
fn probe_models_reader_and_request() {
    assert_eq!(data::request::probe_models().url, "/api/models/probe");
    let probed = data::read_probe_models(&res(
        200,
        r#"{"results":[{"value":"claude-opus-4-6","displayName":"Opus 4.6","description":"d","ok":true},{"value":"claude-old","displayName":"Old","ok":false,"error":"Not available"},{"value":1}]}"#,
    ))
    .unwrap();
    assert_eq!(probed.len(), 2);
    assert!(probed[0].ok);
    assert!(!probed[1].ok);
    assert_eq!(probed[1].error.as_deref(), Some("Not available"));
    assert_eq!(
        data::read_probe_models(&res(503, r#"{"error":"probe unavailable"}"#)),
        Err("probe unavailable".into())
    );
}

#[test]
fn find_model_entry_matches_exact_and_1m_tagged_models() {
    use claudius_workspaces_ui::types::{ModelOption, find_model_entry};

    let models = vec![
        ModelOption {
            value: "default".into(),
            resolved_model: Some("claude-sonnet-4-6".into()),
            display_name: "Default".into(),
            description: String::new(),
            supports_effort: true,
            supports_fast_mode: false,
        },
        ModelOption {
            value: "opus".into(),
            resolved_model: Some("claude-opus-4-6".into()),
            display_name: "Opus".into(),
            description: String::new(),
            supports_effort: true,
            supports_fast_mode: true,
        },
        ModelOption {
            value: "sonnet".into(),
            resolved_model: Some("claude-sonnet-4-6".into()),
            display_name: "Sonnet".into(),
            description: String::new(),
            supports_effort: true,
            supports_fast_mode: false,
        },
    ];
    assert_eq!(find_model_entry(&models, ""), None);
    assert_eq!(find_model_entry(&models, "opus"), Some(1));
    assert_eq!(find_model_entry(&models, "opus[1m]"), Some(1));
    assert_eq!(find_model_entry(&models, "OPUS[1M]"), Some(1));
    // Resolved match prefers non-"default" row (sonnet over default).
    assert_eq!(find_model_entry(&models, "claude-sonnet-4-6[1m]"), Some(2));
    assert_eq!(find_model_entry(&models, "claude-opus-4-6[1m]"), Some(1));
    // Non-[1m] unknown id does not loosely match.
    assert_eq!(find_model_entry(&models, "claude-opus-4-6"), None);
}

#[test]
fn a_cap_that_isnt_an_amount_is_said_and_nothing_is_sent() {
    let saved = |defaults: Value| {
        let w = ws(
            json!({"kind": "letter", "letter": "Q", "color": "#5588dd"}),
            Some(defaults),
        );
        FormModel::new(Some(w)).0
    };
    for (field, text, label) in [
        (Field::Budget, "0,50", "Spend cap"),
        (Field::Budget, "$5", "Spend cap"),
        (Field::TaskBudget, "0.5", "Token budget"),
        (Field::MaxTurns, "0.5", "Max turns"),
        (Field::MaxTurns, "many", "Max turns"),
    ] {
        let mut f = saved(json!({"maxTurns": 3}));
        f.set_field(field, text);
        assert!(f.submit().is_empty(), "{text}");
        assert!(!f.submitting);
        let said = f.error.clone().unwrap();
        assert!(said.starts_with(label), "{said}");
        f.set_field(field, "20");
        assert_eq!(f.submit().len(), 1);
    }
    // One that is stored so and wasn't changed stays as it is.
    let mut f = saved(json!({"maxTurns": "soon"}));
    assert_eq!(f.submit().len(), 1);
    assert_eq!(f.build_defaults()["maxTurns"], "soon");
}

#[test]
fn the_sandbox_can_keep_every_command() {
    let key = "sandboxDisallowUnsandboxedCommands";
    let mut f = FormModel::new(None).0;
    f.set_toggle(Toggle::Sandbox, true);
    assert_eq!(f.build_defaults().get(key), None);
    f.set_toggle(Toggle::SandboxStayIn, true);
    assert_eq!(f.build_defaults()[key], true);
    f.set_toggle(Toggle::Sandbox, false);
    assert_eq!(f.build_defaults().get(key), None);
}
