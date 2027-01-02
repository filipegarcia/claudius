//! The Keybindings page's rules without GPUI: `keybindingKeyWarning` (the TS
//! unit test, plus cases checked against the TS under node 22), the file as
//! the form reads and writes it, the `GET` answer as the page reads it, the
//! page model's states and flows, and the requests it sends.

use bytes::Bytes;
use claudius_core::js_string;
use claudius_keybindings::data::{self, Reply, request};
use claudius_keybindings::fixture::{demo_file, flat_file};
use claudius_keybindings::page::{KeybindingsPage, Out};
use claudius_keybindings::types::{self, Field, Form, Loaded, keybinding_key_warning};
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

// ---- the file as the form edits it ------------------------------------------------

fn rows(f: &Form) -> Vec<[String; 3]> {
    (f.rows.iter())
        .map(|r| Field::ALL.map(|field| r.text(field)))
        .collect()
}

/// What the form doesn't show goes back as it was, in its place.
#[test]
fn a_file_is_written_back_as_it_was() {
    let file = json!({
        "$schema": "mine", "version": 1,
        "bindings": [
            {"note": "x", "context": "Chat", "bindings": {"ctrl+s": null, "ctrl+e": "chat:externalEditor"}},
            "stray",
            {"context": "Global", "bindings": {}},
            {"context": "Chat", "bindings": {"ctrl+e": 7}}
        ],
        "after": true
    });
    let mut f = Form::read(&file).unwrap();
    assert_eq!(f.others, 1);
    assert_eq!(f.data().unwrap(), file);
    assert_eq!(
        rows(&f),
        [
            ["Chat", "ctrl+s", "null"],
            ["Chat", "ctrl+e", "chat:externalEditor"],
            ["Chat", "ctrl+e", "7"]
        ]
    );
    // A new row joins its context's block; another context moves it.
    f.add();
    f.rows[3].set(Field::Key, "ctrl+k ctrl+t");
    f.rows[3].set(Field::Command, "app:toggleTodos");
    let data = f.data().unwrap();
    assert_eq!(
        data["bindings"][0]["bindings"]["ctrl+k ctrl+t"],
        "app:toggleTodos"
    );
    f.rows[3].set(Field::Context, "Tabs");
    f.rows.remove(2);
    let data = f.data().unwrap();
    assert_eq!(
        js_string::stringify(&data["bindings"]),
        js_string::stringify(&json!([
            file["bindings"][0],
            "stray",
            file["bindings"][2],
            {"context": "Tabs", "bindings": {"ctrl+k ctrl+t": "app:toggleTodos"}}
        ]))
    );
}

#[test]
fn a_new_file_names_its_schema() {
    let mut f = Form::read(&json!({})).unwrap();
    f.add();
    assert_eq!(f.data(), Err("Row 1 has no action.".into()));
    f.rows[0].set(Field::Command, "null");
    assert_eq!(
        js_string::stringify(&f.data().unwrap()),
        "{\"$schema\":\"https://www.schemastore.org/claude-code-keybindings.json\",\"$docs\":\"https://code.claude.com/docs/en/keybindings\",\"bindings\":[{\"context\":\"Chat\",\"bindings\":{\"ctrl+shift+p\":null}}]}"
    );
    f.add();
    f.rows[1].set(Field::Command, "chat:submit");
    assert_eq!(
        f.data(),
        Err("\"ctrl+shift+p\" is bound twice in Chat.".into())
    );
}

/// GF266: the web page's list reads as rows, and is written as Claude Code
/// reads it.
#[test]
fn a_flat_list_is_converted() {
    let f = Form::read(&flat_file()).unwrap();
    assert_eq!((f.flat, f.dropped, f.others), (5, 2, 0));
    assert_eq!(
        f.data().unwrap(),
        json!({
            "$schema": "https://www.schemastore.org/claude-code-keybindings.json",
            "$docs": "https://code.claude.com/docs/en/keybindings",
            "version": 1,
            "bindings": [{"context": "Chat", "bindings": {
                "ctrl+s": "submit",
                "ctrl+k ctrl+c": "command:clear",
                "escape": "interrupt",
                "ctrl+ m": "command:model",
                "ctrl + x ctrl+e": "command:export"
            }}]
        })
    );
    let f = Form::read(&json!({"bindings": [
        {"key": "ctrl+t", "command": "app:toggleTodos"},
        {"context": "Tabs", "bindings": {"x": "tabs:next"}},
        {"key": " ", "command": "tabs:previous"}
    ]}));
    assert_eq!(
        f.unwrap().data().unwrap()["bindings"],
        json!([
            {"context": "Tabs", "bindings": {"x": "tabs:next", "space": "tabs:previous"}},
            {"context": "Global", "bindings": {"ctrl+t": "app:toggleTodos"}}
        ])
    );
}

#[test]
fn a_row_warns_about_what_claude_code_would_not_read() {
    let f = Form::read(&json!({"bindings": [
        {"context": "chat", "bindings": {"ctrl + x": "submit"}},
        {"context": "Chat", "bindings": {"ctrl+k ctrl+s": "chat:submit", "a": null}}
    ]}))
    .unwrap();
    assert_eq!(
        f.rows[0].warnings(),
        [
            "\"ctrl + x\" has a space next to \"+\" \u{2014} write it as \"ctrl+x\".",
            "Claude Code has no context \"chat\", such as Chat or Global.",
            "\"submit\" isn't an action, such as chat:submit or command:clear.",
        ]
    );
    assert!(f.rows[1].warnings().is_empty() && f.rows[2].warnings().is_empty());
}

#[test]
fn a_file_the_form_cant_hold_has_none() {
    for (data, why) in [
        (json!(["p"]), "The file isn't a JSON object."),
        (
            json!({"bindings": {"a": "b"}}),
            "The file's \"bindings\" isn't a list.",
        ),
    ] {
        assert_eq!(Form::read(&data), Err(why.to_owned()));
    }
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
    assert_eq!(
        d.raw(),
        "{\n  \"2\": \"two\",\n  \"z\": 1,\n  \"bindings\": [\n    {\n      \"key\": \"a\",\n      \"command\": \"b\"\n    }\n  ],\n  \"a\": 2\n}"
    );
}

#[test]
fn a_missing_file_or_odd_data_reads_as_nothing() {
    // `data` missing or null: `{}`.
    for v in [
        json!({"path": "/p", "exists": false, "data": {}}),
        json!({"path": "/p"}),
        json!({"path": "/p", "data": null}),
    ] {
        let d = Loaded::from_json(&v).unwrap();
        assert!(!d.exists);
        assert_eq!(d.raw(), "{}");
        assert!(Form::read(&d.data).unwrap().rows.is_empty());
    }
    let d = Loaded::from_json(&json!({"data": ["p", "q"]})).unwrap();
    assert_eq!(d.raw(), "[\n  \"p\",\n  \"q\"\n]");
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
    let p = page_with(demo_file());
    assert!(!p.loading && p.exists && !p.dirty);
    assert_eq!(p.path, "/h/.claude/keybindings.json");
    assert_eq!(p.total(), 5);
    assert_eq!(p.text(1, Field::Key), "ctrl+k ctrl+c");
    assert_eq!(p.text(3, Field::Context), "Global");
    assert_eq!(p.text(3, Field::Command), "null");
    assert_eq!(p.text(9, Field::Key), "");
    assert_eq!(p.warnings(2).len(), 1);
    assert!(p.warnings(0).is_empty() && p.warnings(9).is_empty());
    assert_eq!(p.raw_draft, js_string::stringify_pretty(&demo_file()));
    assert_eq!(p.error, None);
    assert!(p.notices().is_empty());
}

/// GF295: a file that can't be read is never replaced.
#[test]
fn nothing_is_saved_over_a_file_that_cant_be_read() {
    let (mut p, _) = KeybindingsPage::mount();
    assert!(!p.can_add(), "not before the first read");
    p.read_settled(1, Err("keybindings.json can't be read: bad".into()));
    assert_eq!(
        p.error.as_deref(),
        Some("keybindings.json can't be read: bad")
    );
    p.add();
    p.toggle_raw();
    p.edit_raw("{}");
    assert!(!p.can_save());
    assert_eq!(p.save(), []);
    // Nor over one that stopped being readable: the text waits.
    let mut p = page_with(demo_file());
    p.type_text(0, Field::Key, "ctrl+t");
    p.refresh();
    p.read_settled(2, Err("gone".into()));
    assert_eq!(p.text(0, Field::Key), "ctrl+t");
    assert!(p.dirty && !p.can_save());
    // One the form can't hold opens as raw JSON only.
    let mut p = page_with(json!({"bindings": "x"}));
    assert!(!p.can_add());
    assert_eq!(
        p.notices(),
        ["The file's \"bindings\" isn't a list. Edit it as raw JSON."]
    );
    p.toggle_raw();
    p.edit_raw("{\"bindings\": []}");
    assert_eq!(write_data(&p.save()), json!({"bindings": []}));
}

#[test]
fn a_newer_read_aborts_the_older_one() {
    let (mut p, _) = KeybindingsPage::mount();
    assert_eq!(p.refresh(), [Out::Read { seq: 2 }]);
    p.read_settled(1, Ok(loaded(demo_file())));
    assert!(p.loading);
    assert_eq!(p.total(), 0);
    p.read_settled(1, Err("boom".into()));
    assert_eq!(p.error, None);
    p.read_settled(2, Ok(loaded(json!({}))));
    assert!(!p.loading);
}

/// Unsaved text stays over a later read, which says so when the file isn't
/// the one it was typed over.
#[test]
fn a_file_changed_under_unsaved_text_is_told() {
    let mut p = page_with(demo_file());
    p.type_text(0, Field::Key, "ctrl+t");
    p.resume();
    p.read_settled(2, Ok(loaded(demo_file())));
    assert!(p.dirty && !p.changed);
    p.resume();
    p.read_settled(3, Ok(loaded(json!({"bindings": []}))));
    assert_eq!(p.text(0, Field::Key), "ctrl+t");
    assert_eq!(p.notices(), [types::CHANGED]);
    assert_eq!(p.discard(), [Out::Read { seq: 4 }]);
    p.read_settled(4, Ok(loaded(json!({"bindings": []}))));
    assert!(!p.dirty && !p.changed);
    assert_eq!(p.total(), 0);
}

#[test]
fn the_toggle_carries_what_was_typed() {
    let mut p = page_with(flat_file());
    // Untouched, the raw JSON is the file's.
    p.toggle_raw();
    assert_eq!(p.raw_draft, js_string::stringify_pretty(&flat_file()));
    let mut p = page_with(demo_file());
    p.type_text(0, Field::Command, "chat:newline");
    assert_eq!(p.toggle_raw(), []);
    assert_eq!(p.toggle_label(), "Form");
    assert!(p.raw_draft.contains("\"ctrl+s\": \"chat:newline\""));
    p.edit_raw("{");
    p.toggle_raw();
    assert!(p.show_raw && p.error.as_ref().unwrap().starts_with("raw JSON: "));
    p.edit_raw("{\"bindings\": [{\"context\": \"Chat\", \"bindings\": {\"a\": null}}]}");
    p.toggle_raw();
    assert!(!p.show_raw && p.dirty && p.error.is_none());
    assert_eq!((p.total(), p.text(0, Field::Key)), (1, "a".into()));
    // A row that can't be written yet keeps the form.
    p.add();
    p.toggle_raw();
    assert!(!p.show_raw);
    assert_eq!(p.error.as_deref(), Some("Row 2 has no action."));
}

#[test]
fn add_and_remove_change_the_rows() {
    let mut p = page_with(demo_file());
    p.add();
    assert!(p.dirty);
    assert_eq!(p.text(5, Field::Context), "Chat");
    assert_eq!(p.text(5, Field::Key), "ctrl+shift+p");
    p.remove(0);
    assert_eq!(p.total(), 5);
    assert_eq!(p.text(0, Field::Key), "ctrl+k ctrl+c");
    p.remove(4);
    p.toggle_raw();
    assert!(!p.can_add());
    p.add();
    assert_eq!(p.total(), 4);
}

#[test]
fn save_sends_the_form_s_file_once() {
    let mut p = page_with(demo_file());
    assert!(!p.can_save());
    assert_eq!(p.save(), []);
    p.type_text(0, Field::Key, "ctrl+t");
    let outs = p.save();
    assert!(p.saving && !p.can_save());
    assert_eq!(p.save_label(), "Saving\u{2026}");
    let mut want = demo_file();
    want["bindings"][0]["bindings"] = json!({
        "ctrl+t": "chat:submit", "ctrl+k ctrl+c": "command:clear", "ctrl+ m": "chat:modelPicker"
    });
    assert_eq!(
        js_string::stringify(&write_data(&outs)),
        js_string::stringify(&want)
    );
    assert_eq!(p.save(), []);
    assert_eq!(p.write_settled(Reply::Ok), [Out::Read { seq: 2 }]);
    p.read_settled(2, Ok(loaded(want)));
    assert!(!p.dirty && !p.loading && !p.saving);
}

/// GF266: a flat list can be converted as it stands.
#[test]
fn a_flat_list_can_be_saved_untouched() {
    let mut p = page_with(flat_file());
    assert_eq!(p.notices(), [types::FLAT, types::DROPPED]);
    assert!(!p.dirty && p.can_save());
    let data = write_data(&p.save());
    p.write_settled(Reply::Ok);
    p.read_settled(2, Ok(loaded(data)));
    assert!(p.notices().is_empty() && !p.can_save());
}

/// GF373: what is typed while the file is saved stays, unsaved.
#[test]
fn text_typed_while_a_save_runs_stays_unsaved() {
    let mut p = page_with(demo_file());
    p.type_text(0, Field::Key, "ctrl+t");
    let sent = write_data(&p.save());
    p.type_text(0, Field::Key, "ctrl+y");
    p.write_settled(Reply::Ok);
    p.read_settled(2, Ok(loaded(sent)));
    assert!(p.dirty && !p.changed);
    assert_eq!(p.text(0, Field::Key), "ctrl+y");
    let next = write_data(&p.save());
    let keys = next["bindings"][0]["bindings"].as_object().unwrap();
    assert!(keys.contains_key("ctrl+y") && !keys.contains_key("ctrl+t"));
}

#[test]
fn a_save_that_fails_says_why_and_keeps_the_text() {
    for reply in [
        Reply::Failed("no room".into()),
        Reply::Rejected("no room".into()),
    ] {
        let mut p = page_with(demo_file());
        p.type_text(0, Field::Key, "ctrl+t");
        p.save();
        assert_eq!(p.write_settled(reply), []);
        assert_eq!(p.error.as_deref(), Some("save failed: no room"));
        assert!(p.dirty && p.can_save());
    }
}

#[test]
fn the_raw_json_saves_what_it_parses_to() {
    for raw in ["{\"x\":true,\"bindings\":[1]}", "[1]", "\"x\""] {
        let mut p = page_with(demo_file());
        p.toggle_raw();
        p.edit_raw(raw);
        assert_eq!(js_string::stringify(&write_data(&p.save())), raw);
    }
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
        let mut p = page_with(demo_file());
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
    assert_eq!(
        data::read_loaded(&res(500, "")),
        Err("keybindings.json can't be read: HTTP 500".into())
    );
    assert_eq!(
        data::read_loaded(&res(500, "{\"error\":\"EACCES\"}")),
        Err("keybindings.json can't be read: EACCES".into())
    );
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
        Reply::Failed("data required".into())
    );
    assert_eq!(data::read_reply(&res(500, "")), Reply::Failed("500".into()));
    assert_eq!(
        data::rejection_message("TypeError: Failed to fetch"),
        "Failed to fetch"
    );
    assert_eq!(data::rejection_message("network error"), "network error");
}
