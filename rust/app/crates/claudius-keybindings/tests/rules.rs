//! The Keybindings page's rules without GPUI: `keybindingKeyWarning` (the TS
//! unit test, plus cases checked against the TS under node 22), a binding
//! as the form reads and patches it (JS's spread, `undefined`, `String(v)`),
//! the `GET` answer as the page reads it, the page model's states and
//! flows, and the requests it sends.

use bytes::Bytes;
use claudius_core::js_string;
use claudius_keybindings::data::{self, Reply, request};
use claudius_keybindings::page::{KeybindingsPage, Out};
use claudius_keybindings::types::{
    self, Binding, Field, Loaded, form_data, keybinding_key_warning,
};
use claudius_transport::Response;
use http::HeaderMap;
use serde_json::{Value, json};

fn w(key: &str) -> Option<String> {
    keybinding_key_warning(Some(key))
}

// ---- keybindingKeyWarning (tests/unit/keybinding-keys.test.ts) ----------------

#[test]
fn warns_on_whitespace_next_to_a_plus_between_two_keys_with_the_fixed_form() {
    assert_eq!(
        w("ctrl+ k").as_deref(),
        Some("\"ctrl+ k\" has a space next to \"+\" \u{2014} write it as \"ctrl+k\".")
    );
    assert!(w("ctrl +k").unwrap().contains("write it as \"ctrl+k\""));
    assert!(
        w("ctrl + shift + p")
            .unwrap()
            .contains("write it as \"ctrl+shift+p\"")
    );
}

#[test]
fn a_lone_space_is_the_space_key_and_a_trailing_space_after_plus_names_ctrl_space() {
    assert_eq!(w(" "), None);
    assert_eq!(w("ctrl+ "), None);
}

#[test]
fn well_formed_and_empty_keys_get_no_warning() {
    for key in ["ctrl+k", "shift+tab", "escape", ""] {
        assert_eq!(w(key), None, "{key:?}");
    }
    assert_eq!(keybinding_key_warning(None), None);
}

/// Each key and what the TS answers for it (node 22, `keybindingKeyWarning`
/// from lib/shared/keybinding-keys.ts): JS whitespace on both sides (NBSP,
/// the ideographic space and the BOM are `\s`, NEL and the zero-width space
/// aren't), runs between two `+`, the trim before the replace.
#[test]
fn the_warning_matches_the_ts_on_its_edges() {
    let cases: &[(&str, Option<&str>)] = &[
        (" ctrl + k ", Some("ctrl+k")),
        ("+ k", Some("+k")),
        ("k +", Some("k+")),
        ("ctrl+\u{a0}k", Some("ctrl+k")),
        ("ctrl+\u{3000}k", Some("ctrl+k")),
        ("ctrl+\u{feff}k", Some("ctrl+k")),
        ("ctrl+\u{85}k", None),
        ("ctrl+\tk", Some("ctrl+k")),
        ("a + + b", Some("a++b")),
        ("a ++ b", Some("a++b")),
        ("++ a", Some("++a")),
        ("a+  +b", Some("a++b")),
        ("ctrl  k", None),
        ("ctrl+k + ", Some("ctrl+k+")),
        (" + ", None),
        ("+ +", Some("++")),
        ("ctrl\n+k", Some("ctrl+k")),
        ("\u{2028}+a", None),
        ("a+\u{200b}b", None),
        ("\u{e9} + \u{1F600}", Some("\u{e9}+\u{1F600}")),
        ("ctrl + k\u{a0}", Some("ctrl+k")),
        ("x +  y  z", Some("x+y  z")),
    ];
    for (key, fixed) in cases {
        let want = fixed
            .map(|f| format!("\"{key}\" has a space next to \"+\" \u{2014} write it as \"{f}\"."));
        assert_eq!(w(key), want, "{key:?}");
    }
}

// ---- a binding ------------------------------------------------------------------

#[test]
fn a_binding_shows_its_fields_as_the_inputs_do() {
    let b = Binding::from_value(&json!({
        "chord": "ctrl+k", "key": "ctrl+c", "command": "/clear",
        "when": "input.focused", "args": {"model": "opus", "n": 1.5}
    }));
    assert_eq!(b.text(Field::Chord), "ctrl+k");
    assert_eq!(b.text(Field::Key), "ctrl+c");
    assert_eq!(b.text(Field::Command), "/clear");
    assert_eq!(b.text(Field::When), "input.focused");
    // `JSON.stringify(b.args)`.
    assert_eq!(b.text(Field::Args), "{\"model\":\"opus\",\"n\":1.5}");

    // Missing and null show nothing; a string args shows quoted; other
    // values as `String(v)`.
    let b = Binding::from_value(&json!({
        "key": 5, "command": null, "when": true, "args": "x", "chord": ["a", null, "b"]
    }));
    assert_eq!(b.text(Field::Key), "5");
    assert_eq!(b.text(Field::Command), "");
    assert_eq!(b.text(Field::When), "true");
    assert_eq!(b.text(Field::Args), "\"x\"");
    assert_eq!(b.text(Field::Chord), "a,,b");
    let b = Binding::from_value(&json!({"key": {"a": 1}, "args": null}));
    assert_eq!(b.text(Field::Key), "[object Object]");
    assert_eq!(b.text(Field::Args), "");
    assert_eq!(b.text(Field::Chord), "");
    // `args: false` / `0` aren't `== null`.
    let b = Binding::from_value(&json!({"args": false}));
    assert_eq!(b.text(Field::Args), "false");
    // A non-object entry has no properties.
    for v in [json!("ctrl+k"), json!(3), json!(null), json!(["a"])] {
        let b = Binding::from_value(&v);
        for f in Field::ALL {
            assert_eq!(b.text(f), "", "{v} {f:?}");
        }
        assert_eq!(b.to_value(), v);
    }
}

#[test]
fn a_patch_keeps_known_keys_in_place_and_adds_new_ones_last() {
    let mut b = Binding::from_value(&json!({"chord": "x", "key": "a", "1": "one"}));
    // Array-index keys first, as JS enumerates them.
    assert_eq!(
        js_string::stringify(&b.to_value()),
        "{\"1\":\"one\",\"chord\":\"x\",\"key\":\"a\"}"
    );
    b.patch("chord", None);
    assert_eq!(b.get("chord"), None);
    assert_eq!(b.text(Field::Chord), "");
    assert_eq!(
        js_string::stringify(&b.to_value()),
        "{\"1\":\"one\",\"key\":\"a\"}"
    );
    // An `undefined` property keeps its place.
    b.patch("chord", Some(json!("y")));
    assert_eq!(
        js_string::stringify(&b.to_value()),
        "{\"1\":\"one\",\"chord\":\"y\",\"key\":\"a\"}"
    );
    b.patch("when", Some(json!("w")));
    b.patch("key", Some(json!("b")));
    assert_eq!(
        js_string::stringify(&b.to_value()),
        "{\"1\":\"one\",\"chord\":\"y\",\"key\":\"b\",\"when\":\"w\"}"
    );
}

#[test]
fn a_non_object_entry_spreads_when_the_form_edits_it() {
    // `{ ..."ab", key: "k" }` (node: `{"0":"a","1":"b","key":"k"}`).
    let mut b = Binding::from_value(&json!("ab"));
    b.patch("key", Some(json!("k")));
    assert_eq!(
        js_string::stringify(&b.to_value()),
        "{\"0\":\"a\",\"1\":\"b\",\"key\":\"k\"}"
    );
    let mut b = Binding::from_value(&json!(["p"]));
    b.patch("command", Some(json!("c")));
    assert_eq!(b.to_value(), json!({"0": "p", "command": "c"}));
    let mut b = Binding::from_value(&json!(7));
    b.patch("key", Some(json!("k")));
    assert_eq!(b.to_value(), json!({"key": "k"}));
}

#[test]
fn the_new_row_is_ctrl_shift_p_with_no_command() {
    let b = Binding::new_row();
    assert_eq!(
        js_string::stringify(&b.to_value()),
        "{\"key\":\"ctrl+shift+p\",\"command\":\"\"}"
    );
    assert!(b.warnings().is_empty());
}

#[test]
fn the_warnings_are_the_chords_then_the_keys_for_strings_only() {
    let b = Binding::from_value(&json!({"chord": "ctrl + x", "key": "ctrl+ e"}));
    assert_eq!(
        b.warnings(),
        [
            "\"ctrl + x\" has a space next to \"+\" \u{2014} write it as \"ctrl+x\".",
            "\"ctrl+ e\" has a space next to \"+\" \u{2014} write it as \"ctrl+e\".",
        ]
    );
    let b = Binding::from_value(&json!({"key": "ctrl+ e"}));
    assert_eq!(b.warnings().len(), 1);
    let b = Binding::from_value(&json!({"chord": "ctrl + x", "key": "ctrl+e"}));
    assert_eq!(b.warnings().len(), 1);
    let b = Binding::from_value(&json!({"chord": ["ctrl + x"], "key": 5, "when": "a + b"}));
    assert!(b.warnings().is_empty());
}

// ---- the GET answer ---------------------------------------------------------------

#[test]
fn the_answer_reads_as_the_page_reads_it() {
    let d = Loaded::from_json(&json!({
        "path": "/h/.claude/keybindings.json", "exists": true,
        "data": {"2": "two", "z": 1, "bindings": [{"key": "a", "command": "b"}], "a": 2}
    }))
    .unwrap();
    assert_eq!(d.path, "/h/.claude/keybindings.json");
    assert!(d.exists);
    assert_eq!(d.bindings().len(), 1);
    let extras = d.extras();
    assert_eq!(
        extras.keys().map(String::as_str).collect::<Vec<_>>(),
        ["2", "z", "a"]
    );
    assert_eq!(
        d.raw(),
        "{\n  \"2\": \"two\",\n  \"z\": 1,\n  \"bindings\": [\n    {\n      \"key\": \"a\",\n      \"command\": \"b\"\n    }\n  ],\n  \"a\": 2\n}"
    );
    // `{ ...rest, bindings }`: node writes
    // `{"2":"two","z":1,"a":2,"bindings":[...]}`.
    assert_eq!(
        js_string::stringify(&form_data(&extras, &d.bindings())),
        "{\"2\":\"two\",\"z\":1,\"a\":2,\"bindings\":[{\"key\":\"a\",\"command\":\"b\"}]}"
    );
}

#[test]
fn a_missing_file_or_odd_data_reads_as_nothing() {
    let d = Loaded::from_json(&json!({"path": "/p", "exists": false, "data": {}})).unwrap();
    assert!(!d.exists);
    assert!(d.bindings().is_empty());
    assert!(d.extras().is_empty());
    assert_eq!(d.raw(), "{}");
    // `data` missing or null: `{}`.
    for v in [json!({"path": "/p"}), json!({"path": "/p", "data": null})] {
        let d = Loaded::from_json(&v).unwrap();
        assert_eq!(d.raw(), "{}");
        assert!(d.extras().is_empty() && d.bindings().is_empty());
        assert!(!d.exists);
    }
    // `bindings` that isn't an array: none, and it isn't an extra.
    let d = Loaded::from_json(&json!({"data": {"bindings": {"key": "a"}, "x": 1}})).unwrap();
    assert!(d.bindings().is_empty());
    assert_eq!(d.extras(), *json!({"x": 1}).as_object().unwrap());
    // An array file: its indices are the extras (node: `{"0":"p","1":"q",
    // "bindings":[]}`).
    let d = Loaded::from_json(&json!({"data": ["p", "q"]})).unwrap();
    assert!(d.bindings().is_empty());
    assert_eq!(
        js_string::stringify(&form_data(&d.extras(), &d.bindings())),
        "{\"0\":\"p\",\"1\":\"q\",\"bindings\":[]}"
    );
    assert_eq!(d.raw(), "[\n  \"p\",\n  \"q\"\n]");
    // A string file: its code units; a number: nothing.
    let d = Loaded::from_json(&json!({"data": "ab"})).unwrap();
    assert_eq!(
        d.extras(),
        *json!({"0": "a", "1": "b"}).as_object().unwrap()
    );
    assert_eq!(d.raw(), "\"ab\"");
    let d = Loaded::from_json(&json!({"data": 3})).unwrap();
    assert!(d.extras().is_empty());
    assert_eq!(d.raw(), "3");
}

#[test]
fn path_and_exists_read_as_react_shows_them() {
    let d = Loaded::from_json(&json!({"path": 12, "exists": 1})).unwrap();
    assert_eq!(d.path, "12");
    assert!(d.exists);
    let d = Loaded::from_json(&json!({"path": true, "exists": ""})).unwrap();
    assert_eq!(d.path, "");
    assert!(!d.exists);
    let d = Loaded::from_json(&json!({"path": null, "exists": "yes"})).unwrap();
    assert_eq!(d.path, "");
    assert!(d.exists);
    // A non-object answer reads as nothing; `null` throws on `d.path`.
    let d = Loaded::from_json(&json!([1])).unwrap();
    assert_eq!(
        d,
        Loaded {
            path: String::new(),
            exists: false,
            data: Value::Null
        }
    );
    assert_eq!(
        Loaded::from_json(&Value::Null),
        Err("Cannot read properties of null (reading 'path')".into())
    );
}

// ---- the page --------------------------------------------------------------------

fn loaded(data: Value) -> Loaded {
    Loaded {
        path: "/h/.claude/keybindings.json".into(),
        exists: true,
        data,
    }
}

fn demo() -> Value {
    json!({
        "version": 1,
        "bindings": [
            {"key": "ctrl+s", "command": "submit"},
            {"chord": "ctrl+k", "key": "ctrl+c", "command": "/clear"},
            {"key": "ctrl+ m", "command": "/model", "args": {"model": "opus"}}
        ]
    })
}

/// A page whose first read answered `data`.
fn page_with(data: Value) -> KeybindingsPage {
    let (mut p, _) = KeybindingsPage::mount();
    p.read_settled(1, Ok(loaded(data)));
    p
}

fn write_data(outs: &[Out]) -> Value {
    match outs {
        [Out::Write { data }] => data.clone(),
        o => panic!("not one write: {o:?}"),
    }
}

#[test]
fn mounting_reads_the_file_and_shows_loading_and_no_file() {
    let (p, outs) = KeybindingsPage::mount();
    assert_eq!(outs, [Out::Read { seq: 1 }]);
    assert!(p.loading);
    // `exists` starts false: "— file does not exist yet" shows meanwhile.
    assert!(!p.exists);
    assert_eq!(p.path, "");
    assert_eq!(p.total(), 0);
    assert!(!p.dirty && !p.saving && !p.show_raw);
    assert_eq!(p.error, None);
    assert!(!p.can_save());
    assert_eq!(p.toggle_label(), "Raw JSON");
    assert_eq!(p.save_label(), "Save");
}

#[test]
fn a_read_that_lands_fills_the_page() {
    let p = page_with(demo());
    assert!(!p.loading && p.exists);
    assert_eq!(p.path, "/h/.claude/keybindings.json");
    assert_eq!(p.total(), 3);
    assert_eq!(p.text(1, Field::Chord), "ctrl+k");
    assert_eq!(p.text(2, Field::Args), "{\"model\":\"opus\"}");
    assert_eq!(p.text(9, Field::Key), "");
    assert_eq!(p.warnings(2).len(), 1);
    assert!(p.warnings(0).is_empty() && p.warnings(9).is_empty());
    assert_eq!(p.extras, *json!({"version": 1}).as_object().unwrap());
    assert_eq!(p.raw_draft, js_string::stringify_pretty(&demo()));
    assert!(!p.dirty);
    assert_eq!(p.error, None);
}

#[test]
fn a_failed_read_shows_its_message_and_keeps_the_rest() {
    let mut p = page_with(demo());
    p.type_text(0, Field::Key, "ctrl+t");
    let outs = p.refresh();
    assert_eq!(outs, [Out::Read { seq: 2 }]);
    assert!(p.loading);
    p.read_settled(2, Err("HTTP 500".into()));
    assert_eq!(p.error.as_deref(), Some("HTTP 500"));
    assert!(!p.loading);
    assert_eq!(p.total(), 3);
    assert_eq!(p.text(0, Field::Key), "ctrl+t");
    assert!(p.dirty);
    assert!(p.exists);

    // The first read failing: nothing loaded, the empty strip.
    let (mut p, _) = KeybindingsPage::mount();
    p.read_settled(1, Err("Failed to fetch".into()));
    assert_eq!(p.error.as_deref(), Some("Failed to fetch"));
    assert!(!p.loading && !p.exists);
    assert_eq!(p.path, "");
}

#[test]
fn a_newer_read_aborts_the_older_one() {
    let (mut p, _) = KeybindingsPage::mount();
    assert_eq!(p.refresh(), [Out::Read { seq: 2 }]);
    // The aborted read's answer is dropped, loading and all.
    p.read_settled(1, Ok(loaded(demo())));
    assert!(p.loading);
    assert_eq!(p.total(), 0);
    p.read_settled(1, Err("boom".into()));
    assert_eq!(p.error, None);
    p.read_settled(2, Ok(loaded(json!({}))));
    assert!(!p.loading);
}

#[test]
fn a_read_that_lands_clears_the_error_and_dirty_and_resets_the_drafts() {
    let mut p = page_with(demo());
    p.type_text(0, Field::Key, "x");
    p.edit_raw("{");
    p.error = Some("save failed: 400".into());
    p.refresh();
    // A refresh alone keeps the error (only a landed read clears it).
    assert_eq!(p.error.as_deref(), Some("save failed: 400"));
    p.read_settled(2, Ok(loaded(json!({"bindings": []}))));
    assert_eq!(p.error, None);
    assert!(!p.dirty);
    assert_eq!(p.total(), 0);
    assert_eq!(p.raw_draft, "{\n  \"bindings\": []\n}");
}

#[test]
fn the_toggle_flips_without_syncing_the_form_and_the_raw_draft() {
    let mut p = page_with(demo());
    let raw = p.raw_draft.clone();
    p.type_text(0, Field::Command, "send");
    assert_eq!(p.toggle_raw(), []);
    assert!(p.show_raw);
    assert_eq!(p.toggle_label(), "Form");
    assert_eq!(p.raw_draft, raw);
    p.edit_raw("{\"bindings\": []}");
    p.toggle_raw();
    assert!(!p.show_raw);
    assert_eq!(p.text(0, Field::Command), "send");
    assert_eq!(p.total(), 3);
}

#[test]
fn add_appends_the_new_row_and_is_off_in_the_raw_json() {
    let mut p = page_with(json!({}));
    assert!(p.can_add());
    p.add();
    assert!(p.dirty);
    assert_eq!(p.total(), 1);
    assert_eq!(p.text(0, Field::Key), "ctrl+shift+p");
    assert_eq!(p.text(0, Field::Command), "");
    p.toggle_raw();
    assert!(!p.can_add());
    p.add();
    assert_eq!(p.total(), 1);
}

#[test]
fn remove_drops_the_row_and_the_rows_below_move_up() {
    let mut p = page_with(demo());
    p.remove(0);
    assert!(p.dirty);
    assert_eq!(p.total(), 2);
    assert_eq!(p.text(0, Field::Chord), "ctrl+k");
    assert_eq!(p.text(1, Field::Command), "/model");
}

#[test]
fn typing_patches_the_binding_as_the_inputs_do() {
    let mut p = page_with(demo());
    // chord / when: an empty one is `undefined`.
    p.type_text(1, Field::Chord, "");
    assert_eq!(p.bindings[1].get("chord"), None);
    p.type_text(1, Field::Chord, "ctrl+j");
    assert_eq!(
        p.bindings[1].to_value(),
        json!({"chord": "ctrl+j", "key": "ctrl+c", "command": "/clear"})
    );
    p.type_text(0, Field::When, "input.focused");
    p.type_text(0, Field::When, "");
    assert_eq!(
        p.bindings[0].to_value(),
        json!({"key": "ctrl+s", "command": "submit"})
    );
    // key / command: an empty one stays `""`.
    p.type_text(0, Field::Key, "");
    p.type_text(0, Field::Command, "");
    assert_eq!(p.bindings[0].to_value(), json!({"key": "", "command": ""}));
    // A space is a value (the space key).
    p.type_text(0, Field::Chord, " ");
    assert_eq!(p.text(0, Field::Chord), " ");
    assert!(p.dirty);
}

#[test]
fn args_parse_as_json_blank_is_undefined_and_a_bad_one_changes_nothing() {
    let mut p = page_with(demo());
    p.type_text(2, Field::Args, "{\"model\":\"sonnet\"}");
    assert_eq!(p.bindings[2].get("args"), Some(&json!({"model": "sonnet"})));
    assert!(p.dirty);
    // Mid-typing: not JSON, nothing changes (not even dirty).
    let mut q = page_with(demo());
    let before = q.clone();
    q.type_text(2, Field::Args, "{\"model\":");
    assert_eq!(q, before);
    // A trailing space parses: the input shows `JSON.stringify` of it.
    q.type_text(0, Field::Args, "12 ");
    assert_eq!(q.text(0, Field::Args), "12");
    // `null` is kept (and shows nothing).
    q.type_text(0, Field::Args, "null");
    assert_eq!(q.bindings[0].get("args"), Some(&Value::Null));
    assert_eq!(q.text(0, Field::Args), "");
    // Blank (JS whitespace) clears it.
    q.type_text(2, Field::Args, " \u{a0}\t");
    assert_eq!(q.bindings[2].get("args"), None);
    assert_eq!(
        q.bindings[2].to_value(),
        json!({"key": "ctrl+ m", "command": "/model"})
    );
    assert!(q.dirty);
}

#[test]
fn save_is_on_when_dirty_and_not_saving() {
    let mut p = page_with(demo());
    assert!(!p.can_save());
    assert_eq!(p.save(), []);
    p.type_text(0, Field::Key, "ctrl+t");
    assert!(p.can_save());
    let outs = p.save();
    assert!(p.saving);
    assert_eq!(p.save_label(), "Saving\u{2026}");
    assert!(!p.can_save());
    // The form's file: the other keys, then the bindings.
    assert_eq!(
        js_string::stringify(&write_data(&outs)),
        "{\"version\":1,\"bindings\":[{\"key\":\"ctrl+t\",\"command\":\"submit\"},{\"chord\":\"ctrl+k\",\"key\":\"ctrl+c\",\"command\":\"/clear\"},{\"key\":\"ctrl+ m\",\"command\":\"/model\",\"args\":{\"model\":\"opus\"}}]}"
    );
    assert_eq!(p.save(), []);
}

#[test]
fn an_ok_save_rereads_and_ends_saving_while_dirty_waits_for_the_read() {
    let mut p = page_with(demo());
    p.add();
    p.save();
    let outs = p.write_settled(Reply::Ok);
    assert_eq!(outs, [Out::Read { seq: 2 }]);
    assert!(!p.saving && p.loading);
    // `setDirty(false)` comes with the read, so Save is on meanwhile.
    assert!(p.dirty && p.can_save());
    p.read_settled(
        2,
        Ok(loaded(json!({"bindings": [{"key": "a", "command": "b"}]}))),
    );
    assert!(!p.dirty && !p.loading);
    assert_eq!(p.total(), 1);
}

#[test]
fn a_refused_save_shows_its_status_and_a_rejected_one_only_ends_saving() {
    let mut p = page_with(demo());
    p.add();
    p.save();
    assert_eq!(p.write_settled(Reply::Failed(400)), []);
    assert_eq!(p.error.as_deref(), Some("save failed: 400"));
    assert!(!p.saving && p.dirty && !p.loading);
    // The next save doesn't clear the error.
    p.save();
    assert_eq!(p.error.as_deref(), Some("save failed: 400"));
    assert_eq!(
        p.write_settled(Reply::Rejected("Failed to fetch".into())),
        []
    );
    assert!(!p.saving && p.dirty);
    assert_eq!(p.error.as_deref(), Some("save failed: 400"));
}

#[test]
fn the_raw_json_saves_what_it_parses_to() {
    let mut p = page_with(demo());
    p.toggle_raw();
    p.edit_raw("{\"bindings\":[{\"key\":\"ctrl+q\",\"command\":\"quit\"}],\"x\":true}");
    assert!(p.dirty);
    let outs = p.save();
    assert_eq!(
        js_string::stringify(&write_data(&outs)),
        "{\"bindings\":[{\"key\":\"ctrl+q\",\"command\":\"quit\"}],\"x\":true}"
    );
    // Any JSON goes out; the route refuses what isn't an object.
    let mut p = page_with(demo());
    p.toggle_raw();
    p.edit_raw("[1]");
    assert_eq!(write_data(&p.save()), json!([1]));
    let mut p = page_with(demo());
    p.toggle_raw();
    p.edit_raw("\"x\"");
    assert_eq!(write_data(&p.save()), json!("x"));
}

#[test]
fn raw_json_that_doesnt_parse_shows_v8s_message() {
    for (draft, message) in [
        (
            "{",
            "Expected property name or '}' in JSON at position 1 (line 1 column 2)",
        ),
        ("", "Unexpected end of JSON input"),
        (
            "{\"a\":1,}",
            "Expected double-quoted property name in JSON at position 7 (line 1 column 8)",
        ),
        ("x", "Unexpected token 'x', \"x\" is not valid JSON"),
    ] {
        let mut p = page_with(demo());
        p.toggle_raw();
        p.edit_raw(draft);
        assert_eq!(p.save(), [], "{draft:?}");
        assert_eq!(p.error, Some(format!("raw JSON: {message}")), "{draft:?}");
        assert!(!p.saving && p.dirty);
    }
}

#[test]
fn the_chat_link_goes_home() {
    let (mut p, _) = KeybindingsPage::mount();
    assert_eq!(p.chat_link(), [Out::Navigate("/".into())]);
}

#[test]
fn the_labels_are_the_tss() {
    assert_eq!(types::NO_FILE, "\u{2014} file does not exist yet");
    assert_eq!(types::LOADING, "loading\u{2026}");
    assert_eq!(
        types::EMPTY.concat(),
        "No bindings yet. Click Add to create one."
    );
    assert_eq!(
        Field::ALL.map(Field::placeholder),
        [
            "chord (optional)",
            "key (e.g. ctrl+s)",
            "command (e.g. submit, interrupt, /clear)",
            "when (optional, e.g. \"input.focused\")",
            "args JSON (optional)",
        ]
    );
}

// ---- the requests ----------------------------------------------------------------

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: HeaderMap::new(),
        body: Bytes::from(body.to_owned()),
    }
}

#[test]
fn the_requests_are_the_tss() {
    let r = request::read();
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("GET", "/api/keybindings")
    );
    assert!(r.body.is_none() && r.headers.is_empty());
    let r = request::write(&json!({"version": 1, "bindings": [{"key": "\u{e9}", "command": ""}]}));
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("PUT", "/api/keybindings")
    );
    assert_eq!(
        r.headers,
        [("Content-Type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(
        std::str::from_utf8(r.body.as_ref().unwrap()).unwrap(),
        "{\"data\":{\"version\":1,\"bindings\":[{\"key\":\"\u{e9}\",\"command\":\"\"}]}}"
    );
    // A lone surrogate read from the file goes back as its escape.
    let lone = js_string::parse("{\"key\":\"\\ud800\"}").unwrap();
    let r = request::write(&lone);
    assert_eq!(
        std::str::from_utf8(r.body.as_ref().unwrap()).unwrap(),
        "{\"data\":{\"key\":\"\\ud800\"}}"
    );
}

#[test]
fn the_answers_read_as_the_page_reads_them() {
    assert_eq!(data::read_loaded(&res(500, "")), Err("HTTP 500".into()));
    assert_eq!(
        data::read_loaded(&res(200, "<html>")),
        Err("Unexpected token '<', \"<html>\" is not valid JSON".into())
    );
    let d = data::read_loaded(&res(
        200,
        "\u{feff}{\"path\":\"/p\",\"exists\":true,\"data\":{\"bindings\":[]}}",
    ))
    .unwrap();
    assert_eq!(d.path, "/p");
    assert!(d.exists);
    assert_eq!(
        data::read_loaded(&res(200, "null")),
        Err("Cannot read properties of null (reading 'path')".into())
    );
    assert_eq!(data::read_reply(&res(200, "{\"ok\":true}")), Reply::Ok);
    assert_eq!(
        data::read_reply(&res(400, "{\"error\":\"data required\"}")),
        Reply::Failed(400)
    );
    assert_eq!(data::read_reply(&res(500, "")), Reply::Failed(500));
    assert_eq!(
        data::rejection_message("TypeError: Failed to fetch"),
        "Failed to fetch"
    );
    assert_eq!(data::rejection_message("network error"), "network error");
}
