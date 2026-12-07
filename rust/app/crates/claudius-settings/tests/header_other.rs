//! The header's rules (U29a: Refresh's re-seed, the mode toggle, Save, the
//! Raw JSON text) and the "Other" section's (U29b: the row kinds, the
//! add-key row's name check and first values, the remove, the number and
//! JSON parses), each against page.tsx. The JS facts (key order, number
//! text, `Object.prototype`'s names, V8's messages) were read off node 22.

use claudius_settings::header::{mode_toggle_label, raw_text, reseeds, save_enabled, save_label};
use claudius_settings::other::{
    NewKey, NewKeyType, OBJECT_PROTOTYPE_KEYS, RowKind, add_key, json_row_lines, json_row_text,
    json_row_value, number_row_value, remove_key,
};
use serde_json::{Value, json};

// ---- header (page.tsx:302-326) ------------------------------------------------

#[test]
fn the_toggle_names_the_other_mode() {
    assert_eq!(mode_toggle_label(false), "Raw JSON");
    assert_eq!(mode_toggle_label(true), "Form");
}

#[test]
fn save_reads_saving_while_in_flight_and_needs_an_edit() {
    assert_eq!(save_label(false), "Save");
    assert_eq!(save_label(true), "Saving…");
    assert!(save_enabled(true, false));
    assert!(!save_enabled(false, false));
    assert!(!save_enabled(true, true));
    assert!(!save_enabled(false, true));
}

#[test]
fn the_raw_text_is_json_stringify_with_two_spaces() {
    // `JSON.stringify({ b: 1.0, 10: [1, { x: null }], a: {}, c: [] }, null, 2)`.
    let value: Value =
        serde_json::from_str(r#"{"b":1.0,"10":[1,{"x":null}],"a":{},"c":[]}"#).unwrap();
    assert_eq!(
        raw_text(&value),
        "{\n  \"10\": [\n    1,\n    {\n      \"x\": null\n    }\n  ],\n  \"b\": 1,\n  \"a\": {},\n  \"c\": []\n}"
    );
    assert_eq!(raw_text(&json!({})), "{}");
}

#[test]
fn a_read_re_seeds_only_when_it_differs() {
    let shown = json!({ "model": "opus", "theme": "dark" });
    // The first read always seeds.
    assert!(reseeds(None, &shown, false, false));
    // The same file: nothing, even when a Refresh asked for it.
    for (dirty, forced) in [(false, false), (true, false), (false, true), (true, true)] {
        assert!(!reseeds(Some(&shown), &shown.clone(), dirty, forced));
    }
    let changed = json!({ "model": "haiku", "theme": "dark" });
    assert!(reseeds(Some(&shown), &changed, false, false));
    // An unsaved edit is kept, unless a Refresh asked to drop it.
    assert!(!reseeds(Some(&shown), &changed, true, false));
    assert!(reseeds(Some(&shown), &changed, true, true));
}

#[test]
fn a_reordered_file_is_a_different_file() {
    // The React key is `JSON.stringify(settings)`, so a reorder re-seeds.
    let shown: Value = serde_json::from_str(r#"{"a":1,"b":2}"#).unwrap();
    let read: Value = serde_json::from_str(r#"{"b":2,"a":1}"#).unwrap();
    assert!(reseeds(Some(&shown), &read, false, false));
    assert!(!reseeds(Some(&shown), &read, true, false));
}

// ---- "Other" (page.tsx:1505-1712) --------------------------------------------

#[test]
fn a_row_is_drawn_by_its_value_type() {
    assert_eq!(RowKind::of(&json!(true)), RowKind::Boolean);
    assert_eq!(RowKind::of(&json!(3.5)), RowKind::Number);
    assert_eq!(RowKind::of(&json!("x")), RowKind::String);
    for v in [json!(null), json!([1]), json!({ "a": 1 })] {
        assert_eq!(RowKind::of(&v), RowKind::Json, "{v}");
    }
}

#[test]
fn the_new_key_types_and_their_first_values() {
    let labels: Vec<&str> = NewKeyType::ALL.iter().map(|t| t.label()).collect();
    assert_eq!(labels, ["string", "boolean", "number", "json"]);
    let firsts: Vec<Value> = NewKeyType::ALL.iter().map(|t| t.initial()).collect();
    assert_eq!(firsts, [json!(""), json!(true), json!(0), json!({})]);
}

#[test]
fn the_name_is_trimmed_and_checked_against_the_draft() {
    let draft = json!({ "fooBar": 1 });
    let k = NewKey::of(&draft, " \u{a0}myKey\u{feff}\n");
    assert_eq!(k.trimmed, "myKey");
    assert!(!k.duplicate);
    assert!(k.addable());
    assert_eq!(k.title(), None);

    let k = NewKey::of(&draft, "  fooBar ");
    assert!(k.duplicate);
    assert!(!k.addable());
    assert_eq!(k.title(), Some("Key already exists"));

    let k = NewKey::of(&draft, "   ");
    assert_eq!(k.trimmed, "");
    assert!(!k.duplicate);
    assert!(!k.addable());
    assert_eq!(k.title(), None);
    // `"" in draft` holds for a draft with an empty key: disabled, titled.
    let k = NewKey::of(&json!({ "": 1 }), "");
    assert!(k.duplicate && !k.addable());
}

#[test]
fn object_prototype_names_count_as_taken() {
    // `Object.getOwnPropertyNames(Object.prototype)` in node 22.
    assert_eq!(
        OBJECT_PROTOTYPE_KEYS,
        [
            "constructor",
            "__defineGetter__",
            "__defineSetter__",
            "hasOwnProperty",
            "__lookupGetter__",
            "__lookupSetter__",
            "isPrototypeOf",
            "propertyIsEnumerable",
            "toString",
            "valueOf",
            "__proto__",
            "toLocaleString",
        ]
    );
    for name in OBJECT_PROTOTYPE_KEYS {
        let k = NewKey::of(&json!({}), name);
        assert!(k.duplicate && !k.addable(), "{name}");
        assert_eq!(add_key(&json!({}), name, NewKeyType::String), None);
    }
    // Only the exact names: `in` is case-sensitive.
    assert!(NewKey::of(&json!({}), "ToString").addable());
}

#[test]
fn add_key_appends_the_trimmed_name_with_its_first_value() {
    let draft = json!({ "b": 1, "a": "x" });
    let next = add_key(&draft, "  zed ", NewKeyType::Json).unwrap();
    assert_eq!(
        next.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["b", "a", "zed"]
    );
    assert_eq!(next["zed"], json!({}));
    assert_eq!(next["b"], json!(1));
    assert_eq!(
        add_key(&draft, "n", NewKeyType::Number).unwrap()["n"],
        json!(0)
    );
    assert_eq!(
        add_key(&draft, "t", NewKeyType::Boolean).unwrap()["t"],
        json!(true)
    );
    assert_eq!(
        add_key(&draft, "s", NewKeyType::String).unwrap()["s"],
        json!("")
    );
    assert_eq!(add_key(&draft, " b", NewKeyType::String), None);
    assert_eq!(add_key(&draft, "", NewKeyType::String), None);
    // A draft that isn't an object takes nothing.
    assert_eq!(add_key(&json!(null), "k", NewKeyType::String), None);
}

#[test]
fn remove_drops_the_key_and_keeps_the_order() {
    let draft: Value = serde_json::from_str(r#"{"c":1,"b":2,"a":3}"#).unwrap();
    let next = remove_key(&draft, "b").unwrap();
    assert_eq!(serde_json::to_string(&next).unwrap(), r#"{"c":1,"a":3}"#);
    assert_eq!(remove_key(&draft, "zz").unwrap(), draft);
}

#[test]
fn the_number_row_takes_finite_numbers_only() {
    assert_eq!(number_row_value(""), None);
    assert_eq!(number_row_value("  "), None);
    assert_eq!(number_row_value("abc"), None);
    assert_eq!(number_row_value("Infinity"), None);
    assert_eq!(number_row_value("12"), Some(json!(12)));
    assert_eq!(number_row_value(" 2.5 "), Some(json!(2.5)));
    assert_eq!(number_row_value("1e3"), Some(json!(1000)));
    assert_eq!(number_row_value("-4"), Some(json!(-4)));
}

#[test]
fn the_json_row_round_trips_and_names_v8s_error() {
    assert_eq!(
        json_row_text(&json!({ "a": [1, 2] })),
        "{\n  \"a\": [\n    1,\n    2\n  ]\n}"
    );
    assert_eq!(json_row_text(&json!(null)), "null");
    assert_eq!(
        json_row_value(" [1, {\"b\": null}] ").unwrap(),
        json!([1, { "b": null }])
    );
    assert_eq!(
        json_row_value("{").unwrap_err(),
        "Expected property name or '}' in JSON at position 1 (line 1 column 2)"
    );
    assert_eq!(
        json_row_value("{\"a\": 1,}").unwrap_err(),
        "Expected double-quoted property name in JSON at position 8 (line 1 column 9)"
    );
}

#[test]
fn the_json_row_is_two_to_ten_lines_tall() {
    assert_eq!(json_row_lines("{}"), 2);
    assert_eq!(json_row_lines("a\nb\nc"), 3);
    assert_eq!(json_row_lines(&"x\n".repeat(30)), 10);
}
