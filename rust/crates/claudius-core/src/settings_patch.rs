//! `lib/shared/settings-patch.ts` (CC 2.1.323, main's `02331e68`): settings
//! saves merge into a fresh read of the file.
//!
//! The Settings page used to `PUT` the whole draft it loaded with the page,
//! so a key edited by hand (or by the CLI) after the page opened was put
//! back on Save, and a file deleted meanwhile came back whole. The page now
//! sends only the top-level keys the user changed ([`diff_settings`]), and
//! `PUT /api/settings/full` applies them to a fresh read
//! ([`apply_settings_patch`]). The granularity is the top-level key: a
//! nested object the user edited (`permissions`, `env`, …) is replaced as a
//! whole. The `/permissions` page's add / remove sends one list's delta
//! instead of its cached list, applied to the file's list by
//! [`apply_rule_delta`] (`settings::update_permission_rule_list`).
//!
//! Values are the settings routes' twins ([`crate::settings`]): ±Infinity
//! is [`db_agents`]'s sentinel, a number to every check here, and
//! [`settings::plain`] is how `JSON.stringify` writes it.

use claudius_agent::js;
use serde_json::{Map, Value, json};

use crate::{db_agents, settings};

/// `SettingsPatch`: `set` (each value replaces the file's whole value for
/// that key) and `unset` (keys to delete).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsPatch {
    pub set: Map<String, Value>,
    pub unset: Vec<String>,
    /// What the page had read for these keys (a key the file lacked is
    /// missing), so that [`merge_settings_patch`] can tell the page's changes
    /// from the file's. Not in the TS.
    pub base: Option<Map<String, Value>>,
}

impl SettingsPatch {
    /// The `patch` of a `PUT /api/settings/full` body: `{set, unset}`.
    pub fn to_json(&self) -> Value {
        let mut v = json!({ "set": Value::Object(self.set.clone()), "unset": self.unset });
        if let Some(base) = &self.base {
            v["base"] = Value::Object(base.clone());
        }
        v
    }
}

/// The keys `applySettingsPatch` never sets.
pub const PROTO_KEYS: [&str; 3] = ["__proto__", "constructor", "prototype"];

/// `same(a, b)`: `JSON.stringify(a) === JSON.stringify(b)` (key order
/// counts; ±Infinity is `null`).
fn same(a: &Value, b: &Value) -> bool {
    js::stringify(&settings::plain(a)) == js::stringify(&settings::plain(b))
}

/// `diffSettings(baseline, next)`: the top-level keys of `next` that
/// `baseline` lacks or holds a different value for (by [`same`]), and the
/// keys of `baseline` that `next` lacks, each in JS key order (array-index
/// keys first). A JS `undefined` value has no JSON form, so a key the
/// client wants removed is simply missing from `next`. A changed
/// `__proto__` never reaches `set`: `set[k] = v` runs the prototype setter
/// there instead of adding the key.
pub fn diff_settings(baseline: &Map<String, Value>, next: &Map<String, Value>) -> SettingsPatch {
    let mut set = Map::new();
    for (k, v) in js::own_keys_order(next) {
        if k != "__proto__" && baseline.get(k).is_none_or(|b| !same(b, v)) {
            set.insert(k.clone(), v.clone());
        }
    }
    let unset = js::own_keys_order(baseline)
        .into_iter()
        .filter(|(k, _)| !next.contains_key(*k))
        .map(|(k, _)| k.clone())
        .collect();
    SettingsPatch {
        set,
        unset,
        base: None,
    }
}

/// `patch` with its [`SettingsPatch::base`] taken from what the page read.
pub fn with_base(mut patch: SettingsPatch, baseline: &Map<String, Value>) -> SettingsPatch {
    let keys = patch.set.keys().chain(&patch.unset);
    patch.base = Some(
        keys.filter_map(|k| Some((k.clone(), baseline.get(k)?.clone())))
            .collect(),
    );
    patch
}

/// `isEmptyPatch(p)`.
pub fn is_empty_patch(p: &SettingsPatch) -> bool {
    p.set.is_empty() && p.unset.is_empty()
}

/// `applySettingsPatch(current, patch)`: `{ ...current }` (a fresh read,
/// any JSON value: [`settings::spread_twin`]), each `set` key assigned
/// except [`PROTO_KEYS`], then each `unset` key deleted. `unset` has no such
/// guard, so it removes a file's own `__proto__` or `constructor` key; a key
/// in both lists ends up deleted.
pub fn apply_settings_patch(current: &Value, patch: &SettingsPatch) -> Map<String, Value> {
    let mut out = settings::spread_twin(current);
    for (k, v) in &patch.set {
        if PROTO_KEYS.contains(&k.as_str()) {
            continue;
        }
        // `out[k] = v`: a key already there keeps its place.
        out.insert(k.clone(), v.clone());
    }
    for k in &patch.unset {
        out.shift_remove(k);
    }
    out
}

/// What to do with a value changed on both sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clash {
    /// Refuse: what the page read is known.
    Refuse,
    /// Refuse to replace a list or a group. A single value (a switch, a name)
    /// is the user's choice and loses nothing else, so it is saved as the TS
    /// saves it: what the page read is only guessed.
    RefuseLists,
    /// The page's value wins.
    Replace,
}

/// One value merged three ways: what the page read (`base`), what it saves
/// (`mine`) and what the file holds (`theirs`), each `None` when absent.
/// Objects are merged entry by entry; anything else changed on both sides is
/// `Err`, or `mine` as `clash` says.
fn merge_value(
    base: Option<&Value>,
    mine: Option<&Value>,
    theirs: Option<&Value>,
    clash: Clash,
) -> Result<Option<Value>, ()> {
    let eq = |a: Option<&Value>, b: Option<&Value>| match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => same(a, b),
        _ => false,
    };
    if eq(theirs, base) {
        return Ok(mine.cloned());
    }
    if eq(mine, base) || eq(mine, theirs) {
        return Ok(theirs.cloned());
    }
    let entries = |v: Option<&Value>| match v {
        None => Some(Map::new()),
        Some(Value::Object(m)) => Some(m.clone()),
        Some(_) => None,
    };
    let (Some(b), Some(m), Some(t)) = (entries(base), entries(mine), entries(theirs)) else {
        let single = |v: Option<&Value>| !v.is_some_and(|v| v.is_object() || v.is_array());
        let wins = match clash {
            Clash::Refuse => false,
            Clash::RefuseLists => single(mine) && single(theirs),
            Clash::Replace => true,
        };
        return if wins { Ok(mine.cloned()) } else { Err(()) };
    };
    let mut out = Map::new();
    for k in t.keys().chain(m.keys().filter(|k| !t.contains_key(*k))) {
        if let Some(v) = merge_value(b.get(k), m.get(k), t.get(k), clash)? {
            out.insert(k.clone(), v);
        }
    }
    let gone = out.is_empty() && (mine.is_none() || theirs.is_none());
    Ok((!gone).then_some(Value::Object(out)))
}

/// [`apply_settings_patch`] that keeps what changed in the file since the
/// page read `base` (GF984): the TS replaces a grouped setting as a whole, so
/// an entry added to it meanwhile is lost. `Err` names the key that changed
/// on both sides, where `clash` doesn't let the page's value win.
pub fn merge_settings_patch(
    current: &Value,
    patch: &SettingsPatch,
    base: &Map<String, Value>,
    clash: Clash,
) -> Result<Map<String, Value>, String> {
    let now = settings::spread_twin(current);
    let mut merged = SettingsPatch::default();
    let set = patch.set.iter().map(|(k, v)| (k, Some(v)));
    let unset = patch.unset.iter().map(|k| (k, None));
    for (k, mine) in set.chain(unset) {
        // A page sends only what it changed. What this base has already means
        // another base was the page's, and there is nothing to merge with.
        let grouped = |v: Option<&Value>| v.is_some_and(Value::is_object);
        let as_read = match (mine, base.get(k)) {
            (Some(m), Some(b)) => same(m, b),
            (m, b) => m.is_none() && b.is_none(),
        };
        if as_read && !(grouped(mine) && grouped(now.get(k))) {
            match mine {
                Some(m) => _ = merged.set.insert(k.clone(), m.clone()),
                None => merged.unset.push(k.clone()),
            }
            continue;
        }
        match merge_value(base.get(k), mine, now.get(k), clash).map_err(|()| k.clone())? {
            Some(v) => {
                merged.set.insert(k.clone(), v);
            }
            None => merged.unset.push(k.clone()),
        }
    }
    Ok(apply_settings_patch(current, &merged))
}

/// `parseSettingsPatch(raw)`: `raw` must be a plain object; `set ?? {}`
/// a plain object, `unset ?? []` an array of strings. `None` is the route's
/// 400 `invalid patch`.
pub fn parse_settings_patch(raw: &Value) -> Option<SettingsPatch> {
    let Value::Object(r) = raw else {
        return None;
    };
    let set = match r.get("set") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => return None,
    };
    let unset = match r.get("unset") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|k| db_agents::as_str(k).map(str::to_owned))
            .collect::<Option<Vec<_>>>()?,
        Some(_) => return None,
    };
    let base = match r.get("base") {
        None | Some(Value::Null) => None,
        Some(Value::Object(m)) => Some(m.clone()),
        Some(_) => return None,
    };
    Some(SettingsPatch { set, unset, base })
}

/// `applyRuleDelta(current, {add, remove})`: the file's list (`current ??
/// []`) without the strings in `remove`, in the file's order, duplicates
/// and non-string entries kept; then each `add` string not already in it
/// (once, in order). `Err` is V8's `TypeError` for a list that isn't an
/// array (`"Bash"`, `{}`, `5`, `false`, ±Infinity).
pub fn apply_rule_delta(
    current: Option<&Value>,
    add: &[String],
    remove: &[String],
) -> Result<Vec<Value>, String> {
    let items: &[Value] = match current {
        None | Some(Value::Null) => &[],
        Some(Value::Array(items)) => items,
        Some(_) => return Err("(current ?? []).filter is not a function".into()),
    };
    let removed = |r: &Value| db_agents::as_str(r).is_some_and(|s| remove.iter().any(|x| x == s));
    let mut out: Vec<Value> = items.iter().filter(|r| !removed(r)).cloned().collect();
    for r in add {
        if !out.iter().any(|x| db_agents::as_str(x) == Some(r)) {
            out.push(Value::String(r.clone()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => panic!("not an object"),
        }
    }

    fn patch(set: Value, unset: &[&str]) -> SettingsPatch {
        SettingsPatch {
            set: map(set),
            unset: unset.iter().map(|s| (*s).to_owned()).collect(),
            base: None,
        }
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    /// GF984.
    #[test]
    fn a_grouped_setting_is_merged_entry_by_entry() {
        let merge = |base: Value, set: Value, unset: &[&str], now: Value, force| {
            merge_settings_patch(
                &now,
                &patch(set, unset),
                &map(base),
                if force { Clash::Replace } else { Clash::Refuse },
            )
            .map(Value::Object)
        };
        let env = |v: Value| json!({ "env": v });
        let (a, ab) = (json!({"A": "1"}), json!({"A": "1", "B": "2"}));
        // Added on both sides, and removed here while added there.
        assert_eq!(
            merge(
                env(a.clone()),
                env(json!({"A": "1", "C": "3"})),
                &[],
                env(ab.clone()),
                false
            ),
            Ok(env(json!({"A": "1", "B": "2", "C": "3"})))
        );
        assert_eq!(
            merge(env(a.clone()), json!({}), &["env"], env(ab.clone()), false),
            Ok(env(json!({"B": "2"})))
        );
        assert_eq!(
            merge(env(a.clone()), json!({}), &["env"], env(a.clone()), false),
            Ok(json!({}))
        );
        // The same entry on both sides, one level down as well.
        let (mine, theirs) = (env(json!({"A": "x"})), env(json!({"A": "y", "B": "2"})));
        assert_eq!(
            merge(env(a.clone()), mine.clone(), &[], theirs.clone(), false),
            Err("env".into())
        );
        assert_eq!(
            merge(env(a), mine, &[], theirs, true),
            Ok(env(json!({"A": "x", "B": "2"})))
        );
        // A list is one value.
        let list = |v: &[&str]| json!({ "group": { "list": v } });
        assert_eq!(
            merge(
                list(&["a"]),
                list(&["a", "b"]),
                &[],
                list(&["a", "c"]),
                false
            ),
            Err("group".into())
        );
    }

    /// `cc-parity-2.1.323-settings-patch.test.ts`.
    #[test]
    fn a_save_keeps_a_key_hand_edited_after_the_page_loaded() {
        let baseline = map(json!({"model": "opus", "theme": "dark", "env": {"A": "1"}}));
        let mut draft = baseline.clone();
        draft.insert("theme".into(), json!("light"));
        let p = diff_settings(&baseline, &draft);
        assert_eq!(p, patch(json!({"theme": "light"}), &[]));
        let on_disk =
            json!({"model": "sonnet", "theme": "dark", "env": {"A": "1"}, "verbose": true});
        assert_eq!(
            Value::Object(apply_settings_patch(&on_disk, &p)),
            json!({"model": "sonnet", "theme": "light", "env": {"A": "1"}, "verbose": true})
        );
    }

    #[test]
    fn a_removed_key_is_unset_and_a_key_gone_from_the_file_stays_gone() {
        let baseline = map(json!({"model": "opus", "outputStyle": "Explanatory"}));
        let p = diff_settings(&baseline, &map(json!({"model": "opus"})));
        assert_eq!(p, patch(json!({}), &["outputStyle"]));
        assert_eq!(
            Value::Object(apply_settings_patch(
                &json!({"outputStyle": "Explanatory"}),
                &p
            )),
            json!({})
        );
    }

    #[test]
    fn nested_values_compare_by_their_json_text() {
        let d = |a: Value, b: Value| diff_settings(&map(a), &map(b));
        assert!(is_empty_patch(&d(
            json!({"env": {"A": "1"}}),
            json!({"env": {"A": "1"}})
        )));
        assert_eq!(
            d(json!({"env": {"A": "1"}}), json!({"env": {"A": "2"}})),
            patch(json!({"env": {"A": "2"}}), &[])
        );
        // Key order is part of the text; array-index keys sort first.
        assert!(!is_empty_patch(&d(
            json!({"e": {"a": 1, "b": 2}}),
            json!({"e": {"b": 2, "a": 1}})
        )));
        assert!(is_empty_patch(&d(
            json!({"e": {"b": 2, "1": 1}}),
            json!({"e": {"1": 1, "b": 2}})
        )));
        // `unset` follows `Object.keys(baseline)`.
        assert_eq!(
            d(json!({"b": 1, "10": 2, "2": 3}), json!({})).unset,
            strings(&["2", "10", "b"])
        );
        // ±Infinity is `null` to `JSON.stringify`.
        let inf = db_agents::json_parse(r#"{"a":1e400}"#).unwrap();
        assert!(is_empty_patch(&diff_settings(
            &map(inf),
            &map(json!({"a": null}))
        )));
    }

    #[test]
    fn prototype_keys_are_never_set_but_can_be_unset() {
        let set =
            db_agents::json_parse(r#"{"__proto__":{"x":1},"constructor":1,"prototype":2,"ok":2}"#)
                .unwrap();
        assert_eq!(
            Value::Object(apply_settings_patch(&json!({}), &patch(set.clone(), &[]))),
            json!({"ok": 2})
        );
        let file =
            db_agents::json_parse(r#"{"__proto__":{"y":1},"constructor":"c","k":1}"#).unwrap();
        assert_eq!(
            Value::Object(apply_settings_patch(&file, &patch(set, &[]))),
            db_agents::json_parse(r#"{"__proto__":{"y":1},"constructor":"c","k":1,"ok":2}"#)
                .unwrap()
        );
        assert_eq!(
            Value::Object(apply_settings_patch(
                &file,
                &patch(json!({}), &["__proto__", "constructor"])
            )),
            json!({"k": 1})
        );
    }

    #[test]
    fn the_fresh_read_is_spread_like_js() {
        let p = patch(json!({"a": 1, "k": 2}), &["k", "missing"]);
        assert_eq!(
            Value::Object(apply_settings_patch(&json!(null), &p)),
            json!({"a": 1})
        );
        assert_eq!(
            Value::Object(apply_settings_patch(&json!(["x", {"y": 1}]), &p)),
            json!({"0": "x", "1": {"y": 1}, "a": 1})
        );
        assert_eq!(
            Value::Object(apply_settings_patch(&json!("ab"), &p)),
            json!({"0": "a", "1": "b", "a": 1})
        );
        let inf = db_agents::json_parse("1e400").unwrap();
        for v in [json!(5), json!(true), inf] {
            assert_eq!(Value::Object(apply_settings_patch(&v, &p)), json!({"a": 1}));
        }
        // A key already there keeps its place; `set` then `unset`.
        let file = json!({"x": 1, "a": 0, "z": 2});
        let out = apply_settings_patch(&file, &patch(json!({"n": 3, "a": 4, "z": 5}), &["z"]));
        assert_eq!(js::stringify(&Value::Object(out)), r#"{"x":1,"a":4,"n":3}"#);
    }

    #[test]
    fn parse_accepts_set_and_unset_and_rejects_bad_shapes() {
        assert_eq!(
            parse_settings_patch(&json!({"set": {"a": 1}, "unset": ["b"]})),
            Some(patch(json!({"a": 1}), &["b"]))
        );
        assert_eq!(
            parse_settings_patch(&json!({"set": {"a": 1}})),
            Some(patch(json!({"a": 1}), &[]))
        );
        for ok in [
            json!({}),
            json!({"set": null, "unset": null}),
            json!({"x": 1}),
        ] {
            assert_eq!(
                parse_settings_patch(&ok),
                Some(SettingsPatch::default()),
                "{ok}"
            );
        }
        let inf = db_agents::json_parse("1e400").unwrap();
        let bad = [
            json!(null),
            json!([]),
            json!("x"),
            json!(5),
            json!(true),
            json!(false),
            json!(0),
            json!(""),
            inf,
            json!({"set": []}),
            json!({"set": false}),
            json!({"set": 0}),
            json!({"set": "x"}),
            json!({"unset": [1]}),
            json!({"unset": "a"}),
            json!({"unset": {}}),
            json!({"unset": [null]}),
            db_agents::json_parse(r#"{"set":1e400}"#).unwrap(),
            db_agents::json_parse(r#"{"unset":[1e400]}"#).unwrap(),
        ];
        for b in bad {
            assert_eq!(parse_settings_patch(&b), None, "{b}");
        }
    }

    #[test]
    fn a_rule_delta_keeps_rules_added_to_the_file_since() {
        let d = |current: Option<Value>, add: &[&str], remove: &[&str]| {
            apply_rule_delta(current.as_ref(), &strings(add), &strings(remove)).map(Value::Array)
        };
        assert_eq!(
            d(
                Some(json!(["Bash(ls)", "Read(**)"])),
                &["Bash(git status)"],
                &[]
            ),
            Ok(json!(["Bash(ls)", "Read(**)", "Bash(git status)"]))
        );
        assert_eq!(
            d(Some(json!(["Bash(ls)", "Read(**)"])), &[], &["Bash(ls)"]),
            Ok(json!(["Read(**)"]))
        );
        assert_eq!(d(None, &["A", "A"], &[]), Ok(json!(["A"])));
        assert_eq!(d(Some(json!(null)), &["A"], &[]), Ok(json!(["A"])));
        assert_eq!(d(Some(json!(["A"])), &["A"], &[]), Ok(json!(["A"])));
        // Removed first, then added back at the end; duplicates and
        // non-strings in the file stay.
        assert_eq!(
            d(
                Some(json!(["A", "B", "B", 1, null, "A"])),
                &["A", "1"],
                &["A", "x"]
            ),
            Ok(json!(["B", "B", 1, null, "A", "1"]))
        );
        // An Infinity in the file is a number: kept, never matched.
        let inf = db_agents::json_parse(r#"[1e400,"a"]"#).unwrap();
        assert_eq!(
            apply_rule_delta(Some(&inf), &strings(&["b"]), &strings(&["a"])).map(Value::Array),
            Ok(json!([inf[0], "b"]))
        );
        let inf = db_agents::json_parse("1e400").unwrap();
        for v in [
            json!("Bash"),
            json!(""),
            json!({}),
            json!(5),
            json!(0),
            json!(false),
            json!(true),
            inf,
        ] {
            assert_eq!(
                d(Some(v.clone()), &["A"], &[]),
                Err("(current ?? []).filter is not a function".into()),
                "{v}"
            );
        }
    }

    #[test]
    fn a_patch_serializes_as_the_body_holds_it() {
        assert_eq!(
            patch(json!({"a": 1}), &["b"]).to_json(),
            json!({"set": {"a": 1}, "unset": ["b"]})
        );
    }
}
