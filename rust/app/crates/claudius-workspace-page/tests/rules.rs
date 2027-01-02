//! The page's rules against page.tsx: the hydrate, the dirty checks, the
//! search, the commit-prefix preview, the notification kinds, the PATCH
//! body, and Save / Delete step by step; the requests and the move's read.

use claudius_transport::Response;
use claudius_workspace_page::data::{read_move, request};
use claudius_workspace_page::fixture::demo_workspace;
use claudius_workspace_page::page::{
    ActiveWorkspace, Field, MoveReply, NOTIFY_KEYWORDS, Out, PATTERN_ERROR, PrefixPreview,
    WorkspacePage, same_kind_set, update_kind_set,
};
use claudius_workspaces_ui::form::{IconKind, PendingImage};
use claudius_workspaces_ui::move_sessions::PreviewCounts;
use serde_json::{Value, json};

fn active(v: Value) -> ActiveWorkspace {
    ActiveWorkspace::from_json(&v).unwrap()
}

/// A bare workspace: a letter icon, no defaults, no commit prefix.
fn bare() -> Value {
    json!({
        "id": "wks_1", "name": "Proj", "rootPath": "/r/proj",
        "icon": {"kind": "letter", "letter": "P", "color": "#2e9d8f"},
        "createdAt": 1, "updatedAt": 2
    })
}

fn page(v: Value) -> WorkspacePage {
    let mut p = WorkspacePage::new();
    p.set_active(Some(active(v)));
    p
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

const DEFAULTS: [&str; 5] = [
    "permission_request",
    "ask_user_question",
    "plan_approval_request",
    "session_idle",
    "scheduled_run_finished",
];

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: Default::default(),
        body: bytes::Bytes::from(body.to_owned()),
    }
}

// ---- hydrate ----------------------------------------------------------------

#[test]
fn hydrates_a_bare_letter_workspace_with_the_ts_defaults() {
    let p = page(bare());
    assert_eq!(p.name, "Proj");
    assert_eq!(p.root_path, "/r/proj");
    assert_eq!(p.icon.kind, IconKind::Letter);
    assert_eq!(p.icon.letter, "P");
    assert_eq!(p.icon.color, "#2e9d8f");
    assert!(!p.icon.has_current_image);
    assert_eq!(p.model, "");
    assert_eq!(p.mode, "");
    assert!(!p.prefix_enabled);
    assert_eq!(p.branch_pattern, "{type}/{id}-{rest}");
    assert_eq!(p.template, "{type} #{id} - ");
    // Default-on: no `notifications` reads as enabled.
    assert!(p.notify_enabled);
    assert_eq!(p.notify_on_click, "jump");
    assert_eq!(p.notify_kinds, strs(&DEFAULTS));
    assert_eq!(p.hydrations, 1);
    assert!(!p.dirty(), "a fresh workspace isn't dirty");
}

#[test]
fn hydrates_an_image_workspace_with_a_derived_letter() {
    let mut v = bare();
    v["name"] = json!("  zeta");
    v["icon"] = json!({"kind": "image", "ext": "png"});
    let p = page(v);
    assert_eq!(p.icon.kind, IconKind::Image);
    // `(name.match(/\S/)?.[0] ?? "C").toUpperCase()`.
    assert_eq!(p.icon.letter, "Z");
    assert_eq!(p.icon.color, "#d97757");
    assert!(p.icon.has_current_image);
    let mut v = bare();
    v["name"] = json!("   ");
    v["icon"] = json!({"kind": "image", "ext": "png"});
    assert_eq!(page(v).icon.letter, "C");
}

#[test]
fn hydrates_the_stored_defaults_prefix_and_notifications() {
    let p = page(demo_workspace());
    assert_eq!(p.model, "claude-opus-4-7");
    assert_eq!(p.mode, "acceptEdits");
    assert!(p.prefix_enabled);
    assert_eq!(p.notify_kinds.len(), 6);
    let mut v = bare();
    v["defaults"] = json!({"notifications": {"enabled": false, "onClick": "dismiss", "enabledKinds": ["session_error"]}});
    v["commitPrefix"] = json!({"enabled": true, "branchPattern": "{id}", "template": "#{id} "});
    let p = page(v);
    assert!(!p.notify_enabled);
    assert_eq!(p.notify_on_click, "dismiss");
    assert_eq!(p.notify_kinds, strs(&["session_error"]));
    assert_eq!(p.branch_pattern, "{id}");
    assert_eq!(p.template, "#{id} ");
    assert!(!p.dirty());
    // Only an explicit `false` turns it off.
    let mut v = bare();
    v["defaults"] = json!({"notifications": {"enabled": null}});
    assert!(page(v).notify_enabled);
}

// CC 2.1.353 (cc-parity-2.1.353-notification-previews): "Show previews in
// notifications", on unless `showPreviews` is explicitly `false`; a change
// dirties the form and the save carries it.
#[test]
fn show_previews_hydrates_dirties_and_saves() {
    let p = page(bare());
    assert!(p.notify_show_previews);
    for (stored, want) in [
        (json!(false), false),
        (json!(true), true),
        (json!(null), true),
        (json!(0), true),
        (json!("false"), true),
    ] {
        let mut v = bare();
        v["defaults"] = json!({"notifications": {"showPreviews": stored}});
        let p = page(v);
        assert_eq!(p.notify_show_previews, want, "{stored}");
        assert!(!p.notify_dirty(), "{stored}");
    }
    let mut p = page(bare());
    p.notify_show_previews = false;
    assert!(p.notify_dirty());
    assert!(p.dirty());
    let body = p.patch(&active(bare()));
    assert_eq!(body["defaults"]["notifications"]["showPreviews"], false);
    p.notify_show_previews = true;
    assert!(!p.notify_dirty());
    // The section's search words (page.tsx:384).
    for w in ["preview", "previews", "reply"] {
        assert!(NOTIFY_KEYWORDS.split(' ').any(|k| k == w), "{w}");
    }
}

#[test]
fn the_same_workspace_keeps_the_edits_another_rehydrates() {
    let mut p = page(bare());
    p.set_field(Field::Name, "Edited");
    let mut v = bare();
    v["updatedAt"] = json!(3);
    p.set_active(Some(active(v)));
    assert_eq!(p.name, "Edited");
    assert_eq!(p.hydrations, 1);
    let mut other = bare();
    other["id"] = json!("wks_2");
    other["name"] = json!("Other");
    p.set_active(Some(active(other)));
    assert_eq!(p.name, "Other");
    assert_eq!(p.hydrations, 2);
    // The list losing it leaves the form; "No active workspace." shows.
    p.set_active(None);
    assert!(p.active.is_none());
    assert_eq!(p.name, "Other");
}

// ---- dirty ------------------------------------------------------------------

type Edit = Box<dyn Fn(&mut WorkspacePage)>;

#[test]
fn every_field_makes_the_page_dirty() {
    let base = page(demo_workspace());
    let cases: Vec<(&str, Edit)> = vec![
        ("name", Box::new(|p| p.set_field(Field::Name, "X"))),
        ("root", Box::new(|p| p.set_field(Field::Root, "/elsewhere"))),
        ("kind", Box::new(|p| p.icon.kind = IconKind::Image)),
        ("letter", Box::new(|p| p.set_field(Field::Letter, "Q"))),
        ("color", Box::new(|p| p.icon.color = "#cc5577".into())),
        (
            "pending",
            Box::new(|p| {
                p.pick_image(PendingImage {
                    bytes: vec![1],
                    name: "a.png".into(),
                })
            }),
        ),
        ("model", Box::new(|p| p.set_field(Field::Model, "haiku"))),
        ("mode", Box::new(|p| p.mode = "plan".into())),
        ("prefix", Box::new(|p| p.prefix_enabled = false)),
        ("pattern", Box::new(|p| p.set_field(Field::Pattern, "{a}"))),
        ("template", Box::new(|p| p.set_field(Field::Template, "x"))),
        ("notify", Box::new(|p| p.notify_enabled = false)),
        (
            "on-click",
            Box::new(|p| p.notify_on_click = "dismiss".into()),
        ),
        ("kinds", Box::new(|p| p.toggle_kind("session_idle", false))),
    ];
    for (name, f) in cases {
        let mut p = base.clone();
        assert!(!p.dirty());
        f(&mut p);
        assert!(p.dirty(), "{name} should make it dirty");
        assert!(!p.save_disabled(), "{name}: Save enables");
    }
}

#[test]
fn dirty_compares_trimmed_text_and_kinds_as_a_set() {
    let mut p = page(demo_workspace());
    p.set_field(Field::Name, "  Claudius  ");
    p.set_field(Field::Root, " /Users/demo/projects/claudius ");
    p.set_field(Field::Model, " claude-opus-4-7 ");
    assert!(!p.dirty());
    assert!(p.save_disabled());
    // Untrimmed pattern / template are compared as typed.
    p.set_field(Field::Pattern, "{type}/{id}-{rest} ");
    assert!(p.prefix_dirty());
    let mut p = page(demo_workspace());
    // Off then on again re-sorts but is the same set.
    p.toggle_kind("permission_request", false);
    p.toggle_kind("permission_request", true);
    assert!(!p.notify_dirty());
    // A letter change on an image workspace isn't an identity change.
    let mut v = bare();
    v["icon"] = json!({"kind": "image", "ext": "png"});
    let mut p = page(v);
    p.set_field(Field::Letter, "Q");
    assert!(!p.identity_dirty());
    p.icon.kind = IconKind::Letter;
    assert!(p.identity_dirty());
    // A new image for an image workspace: only the pending upload differs.
    let mut v = bare();
    v["icon"] = json!({"kind": "image", "ext": "png"});
    let mut p = page(v);
    assert!(!p.dirty());
    p.pick_image(PendingImage {
        bytes: vec![7],
        name: "new.png".into(),
    });
    assert!(p.identity_dirty());
    p.remove_pending();
    assert!(!p.dirty());
}

#[test]
fn the_letter_field_keeps_two_utf16_units() {
    let mut p = page(bare());
    p.set_field(Field::Letter, "ABC");
    assert_eq!(p.icon.letter, "AB");
    assert_eq!(p.icon.swatch_text(), "AB");
    p.set_field(Field::Letter, "");
    assert_eq!(p.icon.swatch_text(), "?");
}

#[test]
fn saved_shows_after_a_save_until_the_next_edit() {
    let mut p = page(bare());
    assert!(!p.shows_saved());
    p.saved_tick = 1;
    assert!(p.shows_saved());
    p.set_field(Field::Name, "Changed");
    assert!(!p.shows_saved());
    assert_eq!(p.save_label(), "Save");
    p.saving = true;
    assert_eq!(p.save_label(), "Saving\u{2026}");
    assert!(p.save_disabled());
}

// ---- search -----------------------------------------------------------------

#[test]
fn the_search_filters_sections_by_their_keywords() {
    let mut p = page(bare());
    let v = p.visible();
    assert!(v.identity && v.defaults && v.commit && v.notify && !v.no_matches);
    p.set_field(Field::Search, "  ICON ");
    let v = p.visible();
    assert!(v.identity && !v.defaults && !v.commit && !v.notify);
    p.set_field(Field::Search, "plan");
    let v = p.visible();
    assert!(!v.identity && v.defaults && !v.commit && v.notify);
    p.set_field(Field::Search, "git");
    let v = p.visible();
    assert!(!v.identity && !v.defaults && v.commit && !v.notify);
    p.set_field(Field::Search, "Zebra ");
    let v = p.visible();
    assert!(!v.identity && !v.defaults && !v.commit && !v.notify && v.no_matches);
    assert_eq!(
        p.no_matches_text(),
        "No settings match \u{201c}Zebra \u{201d}."
    );
    // Whitespace only is no query.
    p.set_field(Field::Search, "   ");
    assert!(!p.visible().no_matches);
    assert!(p.visible().identity);
    // A phrase spans words.
    p.set_field(Field::Search, "new chats");
    assert!(p.visible().defaults && !p.visible().identity);
}

// ---- the commit prefix ------------------------------------------------------

#[test]
fn the_pattern_error_and_the_preview() {
    let mut p = page(bare());
    assert_eq!(p.pattern_error(), None);
    assert_eq!(p.prefix_preview(), PrefixPreview::Empty);
    p.set_field(Field::Sample, "feat/4715-add-search-filter");
    assert_eq!(
        p.prefix_preview(),
        PrefixPreview::Prefix("feat #4715 - ".into())
    );
    p.set_field(Field::Sample, "feat/4729");
    assert_eq!(
        p.prefix_preview(),
        PrefixPreview::Prefix("feat #4729 - ".into())
    );
    p.set_field(Field::Sample, "main");
    assert_eq!(p.prefix_preview(), PrefixPreview::NoMatch);
    // The preview renders even with the prefix switched off.
    assert!(!p.prefix_enabled);
    p.set_field(Field::Pattern, "{a}/{a}");
    assert_eq!(p.pattern_error(), Some(PATTERN_ERROR));
    p.set_field(Field::Pattern, "no placeholders");
    assert_eq!(p.pattern_error(), Some(PATTERN_ERROR));
    p.set_field(Field::Pattern, "   ");
    assert_eq!(p.pattern_error(), None);
    p.set_field(Field::Sample, "feat/1-x");
    assert_eq!(p.prefix_preview(), PrefixPreview::NoMatch);
    // An empty template renders nothing.
    p.set_field(Field::Pattern, "{type}/{id}-{rest}");
    p.set_field(Field::Template, "");
    assert_eq!(p.prefix_preview(), PrefixPreview::NoMatch);
}

// ---- notification kinds -----------------------------------------------------

#[test]
fn kind_sets_keep_the_canonical_order() {
    let cur = strs(&["session_idle", "permission_request"]);
    assert_eq!(
        update_kind_set(&cur, "session_error", true),
        strs(&["permission_request", "session_idle", "session_error"])
    );
    assert_eq!(
        update_kind_set(&cur, "permission_request", false),
        strs(&["session_idle"])
    );
    assert_eq!(
        update_kind_set(&cur, "session_idle", true),
        strs(&["permission_request", "session_idle"])
    );
    assert!(same_kind_set(None, &strs(&DEFAULTS)));
    let mut rev = strs(&DEFAULTS);
    rev.reverse();
    assert!(same_kind_set(None, &rev));
    assert!(!same_kind_set(None, &strs(&DEFAULTS[..4])));
    assert!(!same_kind_set(Some(&strs(&["a", "b"])), &strs(&["a", "c"])));
    assert!(same_kind_set(Some(&[]), &[]));
}

// ---- the PATCH body ---------------------------------------------------------

#[test]
fn the_patch_carries_the_defaults_forward_in_order() {
    let mut v = bare();
    v["defaults"] =
        json!({"model": "opus", "agent": "rev", "permissionMode": "plan", "maxTurns": 3});
    let mut p = page(v.clone());
    p.set_field(Field::Name, " Renamed ");
    p.set_field(Field::Model, "  ");
    p.mode = "bypassPermissions".into();
    p.set_field(Field::Pattern, " {id} ");
    p.set_field(Field::Template, " #{id} ");
    let body = p.patch(&active(v));
    assert_eq!(
        claudius_agent::js::stringify(&body),
        concat!(
            r##"{"name":"Renamed","rootPath":"/r/proj","##,
            r##""defaults":{"agent":"rev","permissionMode":"bypassPermissions","maxTurns":3,"##,
            r##""notifications":{"enabled":true,"onClick":"jump","enabledKinds":["permission_request","ask_user_question","plan_approval_request","session_idle","scheduled_run_finished"],"showPreviews":true}},"##,
            r##""commitPrefix":{"enabled":false,"branchPattern":"{id}","template":" #{id} "},"##,
            r##""icon":{"kind":"letter","letter":"P","color":"#2e9d8f"}}"##
        )
    );
    // A model set on bare defaults is appended; the mode deleted.
    let mut p = page(bare());
    p.set_field(Field::Model, " haiku ");
    let body = p.patch(&active(bare()));
    assert_eq!(body["defaults"]["model"], "haiku");
    assert!(body["defaults"].get("permissionMode").is_none());
}

#[test]
fn the_patch_icon_follows_the_kind_and_the_pending_image() {
    let mut img = bare();
    img["icon"] = json!({"kind": "image", "ext": "webp"});
    // Image kept: the stored icon goes back.
    let p = page(img.clone());
    assert_eq!(
        p.patch(&active(img.clone()))["icon"],
        json!({"kind": "image", "ext": "webp"})
    );
    // A new image pending: no icon (the upload sets it).
    let mut p = page(img.clone());
    p.pick_image(PendingImage {
        bytes: vec![1, 2],
        name: "x.png".into(),
    });
    assert!(p.patch(&active(img.clone())).get("icon").is_none());
    // Letter → Image with nothing picked: no icon.
    let mut p = page(bare());
    p.icon.kind = IconKind::Image;
    assert!(p.patch(&active(bare())).get("icon").is_none());
    // Image → Letter: the letter icon.
    let mut p = page(img.clone());
    p.icon.kind = IconKind::Letter;
    assert_eq!(
        p.patch(&active(img))["icon"],
        json!({"kind": "letter", "letter": "P", "color": "#d97757"})
    );
}

#[test]
fn removed_kinds_are_diffed_against_the_stored_set() {
    let p = page(bare());
    let mut q = p.clone();
    q.toggle_kind("session_idle", false);
    q.toggle_kind("session_error", true);
    assert_eq!(q.removed_kinds(&active(bare())), strs(&["session_idle"]));
    assert!(p.removed_kinds(&active(bare())).is_empty());
}

// ---- save -------------------------------------------------------------------

#[test]
fn save_needs_a_name_and_a_root() {
    let mut p = page(bare());
    p.set_field(Field::Name, "  ");
    assert!(p.save(None).is_empty());
    assert_eq!(p.error.as_deref(), Some("Name is required."));
    assert!(!p.saving);
    p.set_field(Field::Name, "N");
    p.set_field(Field::Root, " ");
    assert!(p.save(None).is_empty());
    assert_eq!(p.error.as_deref(), Some("Root folder is required."));
    // No workspace: nothing.
    let mut p = WorkspacePage::new();
    assert!(p.save(None).is_empty());
    assert_eq!(p.error, None);
}

#[test]
fn a_plain_save_patches_then_reports_saved() {
    let mut p = page(bare());
    p.error = Some("old".into());
    p.set_field(Field::Model, "opus");
    let out = p.save(None);
    assert!(p.saving);
    assert_eq!(p.error, None);
    let [Out::Update { id, patch }] = out.as_slice() else {
        panic!("{out:?}")
    };
    assert_eq!(id, "wks_1");
    assert_eq!(patch["defaults"]["model"], "opus");
    let out = p.update_settled(true);
    assert_eq!(out, vec![Out::Refresh]);
    assert!(!p.saving);
    assert_eq!(p.saved_tick, 1);
    assert_eq!(p.error, None);
}

#[test]
fn a_failed_patch_says_so() {
    let mut p = page(bare());
    p.set_field(Field::Name, "X");
    p.save(None);
    assert!(p.update_settled(false).is_empty());
    assert_eq!(p.error.as_deref(), Some("Save failed."));
    assert!(!p.saving);
    assert_eq!(p.saved_tick, 0);
    // A late answer after the run ended does nothing.
    assert!(p.update_settled(true).is_empty());
    assert!(p.reads_settled().is_empty());
    assert!(p.upload_settled(true).is_empty());
    assert!(p.preview_settled(None).is_empty());
    assert_eq!(p.saved_tick, 0);
}

#[test]
fn turned_off_kinds_are_marked_read_after_the_patch() {
    let mut p = page(bare());
    p.toggle_kind("ask_user_question", false);
    p.toggle_kind("session_idle", false);
    p.save(None);
    let out = p.update_settled(true);
    assert_eq!(
        out,
        vec![
            Out::Refresh,
            Out::ReadByKind {
                workspace_id: "wks_1".into(),
                kinds: strs(&["ask_user_question", "session_idle"]),
            }
        ]
    );
    assert!(p.saving);
    assert!(p.reads_settled().is_empty());
    assert!(!p.saving);
    assert_eq!(p.saved_tick, 1);
}

#[test]
fn a_pending_image_uploads_last() {
    let mut p = page(bare());
    p.pick_image(PendingImage {
        bytes: vec![9, 9],
        name: "i.png".into(),
    });
    let out = p.save(None);
    let Out::Update { patch, .. } = &out[0] else {
        panic!()
    };
    assert!(patch.get("icon").is_none());
    assert_eq!(
        p.update_settled(true),
        vec![
            Out::Refresh,
            Out::UploadIcon {
                id: "wks_1".into(),
                bytes: vec![9, 9]
            }
        ]
    );
    assert_eq!(p.upload_settled(true), vec![Out::Refresh]);
    assert!(p.icon.pending.is_none());
    assert_eq!(p.saved_tick, 1);
    assert!(!p.saving);
    // A failed upload keeps the image and says so.
    let mut p = page(bare());
    p.pick_image(PendingImage {
        bytes: vec![1],
        name: "i.png".into(),
    });
    p.save(None);
    p.update_settled(true);
    assert!(p.upload_settled(false).is_empty());
    assert_eq!(p.error.as_deref(), Some("Saved, but icon upload failed."));
    assert!(p.icon.pending.is_some());
    assert_eq!(p.saved_tick, 0);
    assert!(!p.saving);
}

#[test]
fn a_new_root_asks_first_unless_the_old_one_is_empty() {
    let mut p = page(bare());
    p.set_field(Field::Root, " /r/new ");
    assert_eq!(p.save(None), vec![Out::Preview { id: "wks_1".into() }]);
    assert!(p.saving);
    // No sessions: straight to the PATCH.
    let out = p.preview_settled(Some(PreviewCounts {
        count: Some(0),
        busy: 0,
        shared_with: vec![],
    }));
    let [Out::Update { patch, .. }] = out.as_slice() else {
        panic!("{out:?}")
    };
    assert_eq!(patch["rootPath"], "/r/new");
    assert!(p.move_prompt.is_none());
    // Sessions: the prompt, the save ends for now.
    let mut p = page(bare());
    p.set_field(Field::Root, "/r/new");
    p.save(None);
    assert!(
        p.preview_settled(Some(PreviewCounts {
            count: Some(2),
            busy: 1,
            shared_with: vec!["Twin".into()],
        }))
        .is_empty()
    );
    assert!(!p.saving);
    let prompt = p.move_prompt.clone().unwrap();
    assert_eq!(prompt.count, Some(2));
    assert_eq!(prompt.busy, 1);
    assert_eq!(prompt.from, "/r/proj");
    assert_eq!(prompt.to, "/r/new");
    assert_eq!(prompt.shared_with, strs(&["Twin"]));
    // A failed preview asks with an unknown count.
    let mut p = page(bare());
    p.set_field(Field::Root, "/r/new");
    p.save(None);
    p.preview_settled(None);
    assert_eq!(p.move_prompt.as_ref().unwrap().count, None);
    // Cancel closes it.
    p.move_cancel();
    assert!(p.move_prompt.is_none());
    assert!(!p.saving);
}

#[test]
fn dont_move_saves_the_root_alone() {
    let mut p = page(bare());
    p.set_field(Field::Root, "/r/new");
    p.save(None);
    p.preview_settled(None);
    let out = p.move_keep();
    assert!(p.move_prompt.is_none());
    let [Out::Update { patch, .. }] = out.as_slice() else {
        panic!("{out:?}")
    };
    assert_eq!(patch["rootPath"], "/r/new");
}

#[test]
fn move_carries_the_sessions_then_patches() {
    let mut p = page(bare());
    p.set_field(Field::Root, "/r/new");
    p.save(None);
    p.preview_settled(None);
    assert_eq!(
        p.move_confirm(),
        vec![Out::Move {
            id: "wks_1".into(),
            to: "/r/new".into()
        }]
    );
    assert!(p.saving);
    let out = p.move_settled(MoveReply::Answered {
        ok: true,
        status: 200,
        body: json!({"moved": 1, "failed": [{"sessionId": "s", "error": "EBUSY"}, {"sessionId": "t", "error": "x"}], "dataError": "db locked"}),
    });
    assert!(matches!(out.as_slice(), [Out::Update { .. }]));
    // The warning waits for the rest of the save.
    assert_eq!(p.error, None);
    p.update_settled(true);
    assert_eq!(
        p.error.as_deref(),
        Some("Saved, but 2 sessions couldn't be moved (EBUSY); db locked.")
    );
    assert_eq!(p.saved_tick, 1);
    assert!(!p.saving);
}

#[test]
fn a_refused_move_ends_the_save() {
    for (reply, error) in [
        (
            MoveReply::Answered {
                ok: false,
                status: 409,
                body: json!({"error": "1 chat is still working in this workspace."}),
            },
            Some("1 chat is still working in this workspace."),
        ),
        (
            MoveReply::Answered {
                ok: false,
                status: 500,
                body: json!({}),
            },
            Some("Moving sessions failed (HTTP 500)."),
        ),
        (MoveReply::Rejected, None),
    ] {
        let mut p = page(bare());
        p.set_field(Field::Root, "/r/new");
        p.save(Some(true));
        assert!(p.move_settled(reply).is_empty());
        assert_eq!(p.error.as_deref(), error);
        assert!(!p.saving);
        assert_eq!(p.saved_tick, 0);
    }
}

#[test]
fn an_unchanged_root_never_moves() {
    let mut p = page(bare());
    p.set_field(Field::Name, "N");
    let out = p.save(Some(true));
    assert!(matches!(out.as_slice(), [Out::Update { .. }]));
}

// ---- delete -----------------------------------------------------------------

#[test]
fn delete_confirms_then_removes() {
    let mut p = page(bare());
    p.delete();
    assert!(p.confirm_delete);
    assert_eq!(
        p.delete_confirm_text(),
        "Delete workspace \"Proj\"? Sessions and files on disk are unaffected."
    );
    assert!(p.delete_answered(false).is_empty());
    assert!(!p.confirm_delete);
    p.delete();
    assert_eq!(
        p.delete_answered(true),
        vec![Out::Remove { id: "wks_1".into() }]
    );
    assert!(p.remove_settled(false).is_empty());
    assert_eq!(p.error.as_deref(), Some("Delete failed."));
    assert_eq!(p.remove_settled(true), vec![Out::Deleted]);
    // Nothing to delete without a workspace.
    let mut p = WorkspacePage::new();
    p.delete();
    assert!(!p.confirm_delete);
    assert!(p.delete_answered(true).is_empty());
}

// ---- the requests -----------------------------------------------------------

#[test]
fn the_page_requests() {
    let r = request::move_sessions("wks_1", "/r/new");
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "/api/workspaces/wks_1/move-sessions");
    assert_eq!(r.body.as_deref(), Some(&br#"{"to":"/r/new"}"#[..]));
    assert!(
        r.headers
            .iter()
            .any(|(k, v)| k == "Content-Type" && v == "application/json")
    );
    let r = request::read_by_kind("wks_1", "session_idle");
    assert_eq!(r.method, "POST");
    assert_eq!(r.url, "/api/notifications/read-by-kind");
    assert_eq!(
        r.body.as_deref(),
        Some(&br#"{"workspaceId":"wks_1","kind":"session_idle"}"#[..])
    );
}

#[test]
fn the_move_read_takes_a_bad_body_as_empty() {
    assert_eq!(
        read_move(&res(500, "<html>")),
        MoveReply::Answered {
            ok: false,
            status: 500,
            body: json!({})
        }
    );
    assert_eq!(
        read_move(&res(200, r#"{"moved":2}"#)),
        MoveReply::Answered {
            ok: true,
            status: 200,
            body: json!({"moved": 2})
        }
    );
}

/// `cc-parity-2.1.321-default-permission-mode` :57-63: the unset radio says
/// what new chats get, not "Inherit (default) · Use the machine-level
/// setting." (page.tsx:669-670), and the listed modes follow it.
#[test]
fn the_unset_mode_radio_says_new_chats_start_in_default() {
    use claudius_workspace_page::page::{MODE_UNSET_DESCRIPTION, MODE_UNSET_LABEL};
    assert_eq!(MODE_UNSET_LABEL, "Not set");
    assert_eq!(
        MODE_UNSET_DESCRIPTION,
        "New chats start in Default; settings.json defaultMode isn't used"
    );
    assert!(MODE_UNSET_DESCRIPTION.contains("New chats start in Default"));
    assert!(MODE_UNSET_DESCRIPTION.contains("settings.json defaultMode isn't used"));
    // The radios' texts, in the page's order: none is the old "Inherit".
    let mut texts = vec![(MODE_UNSET_LABEL, MODE_UNSET_DESCRIPTION)];
    texts.extend(
        claudius_status::modes::MODE_META
            .iter()
            .map(|m| (m.label, m.description)),
    );
    for (label, description) in &texts {
        assert!(!label.contains("Inherit"), "{label}");
        assert!(!description.contains("machine-level"), "{description}");
    }
    let labels: Vec<&str> = texts.iter().map(|t| t.0).collect();
    assert_eq!(labels[0], "Not set");
    assert!(labels[1..].contains(&"Auto"));
    assert!(labels[1..].contains(&"Default"));
}

/// The same spec, :52 and :65-66: a workspace stamped with `auto` hydrates
/// on Auto; one with no mode hydrates unset.
#[test]
fn a_stamped_auto_mode_hydrates_as_auto() {
    let mut v = bare();
    v["defaults"] = json!({"permissionMode": "auto"});
    let p = page(v);
    assert_eq!(p.mode, "auto");
    assert!(!p.dirty());
    assert_eq!(page(bare()).mode, "");
}

/// GF772: an icon of a kind this version doesn't know isn't sent back as a
/// letter, so the stored one stays.
#[test]
fn a_save_leaves_an_unknown_icon_kind_alone() {
    let mut ws = bare();
    ws["icon"] = json!({"kind": "sparkle", "hue": 3});
    let mut p = page(ws.clone());
    assert!(!p.dirty());
    p.set_field(Field::Name, "Proj 2");
    let patch = p.patch(&active(ws));
    assert_eq!(patch["name"], "Proj 2");
    assert!(patch.get("icon").is_none(), "{patch}");
}
