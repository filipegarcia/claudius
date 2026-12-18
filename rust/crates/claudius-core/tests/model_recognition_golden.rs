//! Replays `fixtures/model_recognition_golden.json`, recorded from the TS
//! sources by `rust/scripts/model-recognition-golden.mjs` (U21c1):
//! lib/shared/model-recognition.ts (`isRecognizedModel`,
//! `unknownModelWarningText`, `unknownModelWarningSuppressed`,
//! `unknownModelWarning`), model-id.ts's `stripOneMTag`, and the real
//! `Session.unrecognizedModelWarningFor` over settings files and process env
//! gates (`merged`). A missing argument is `undefined`; `threw` is a
//! `TypeError`.

use std::path::{Path, PathBuf};

use claudius_core::model_id::strip_one_m_tag;
use claudius_core::model_recognition::{
    self as mr, JsObject, is_recognized_model, unknown_model_warning,
    unknown_model_warning_suppressed, unknown_model_warning_text,
};
use claudius_core::paths;
use serde_json::{Value, json};

fn fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/model_recognition_golden.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn cases<'a>(fx: &'a Value, key: &str) -> &'a [Value] {
    let cases = fx[key].as_array().unwrap();
    assert!(!cases.is_empty(), "{key}");
    cases
}

/// A JSON object argument as the TS reads it: its own keys.
fn obj(v: &Value) -> JsObject {
    JsObject::from_map(v.as_object().unwrap().clone())
}

/// A settings argument: `undefined` / `null` is `settings ?? {}`'s nothing.
fn settings(v: Option<&Value>) -> Option<JsObject> {
    v.filter(|v| !v.is_null()).map(obj)
}

/// `out`, or `Err(())` for a recorded throw.
fn want(c: &Value) -> Result<Value, ()> {
    if c["threw"] == true {
        Err(())
    } else {
        Ok(c["out"].clone())
    }
}

#[test]
fn constants_match() {
    let fx = fixture();
    assert_eq!(
        fx["constants"],
        json!({
            "UNKNOWN_MODEL_WINDOW_DOCS_URL": mr::UNKNOWN_MODEL_WINDOW_DOCS_URL,
            "UNKNOWN_MODEL_WINDOW_LINK_TEXT": mr::UNKNOWN_MODEL_WINDOW_LINK_TEXT,
            "UNKNOWN_MODEL_ASSUMED_WINDOW": mr::UNKNOWN_MODEL_ASSUMED_WINDOW as u64,
            "UNKNOWN_MODEL_ASSUMED_WINDOW_NO_1M": mr::UNKNOWN_MODEL_ASSUMED_WINDOW_NO_1M as u64,
        })
    );
}

#[test]
fn strip_one_m_tag_matches() {
    let fx = fixture();
    for c in cases(&fx, "strip") {
        assert_eq!(strip_one_m_tag(c["id"].as_str().unwrap()), c["out"], "{c}");
    }
}

#[test]
fn is_recognized_model_matches() {
    let fx = fixture();
    let (catalogs, overrides) = (&fx["catalogs"], &fx["overrides"]);
    let at = |list: &Value, key: &str, c: &Value| -> Option<Value> {
        c.get(key)
            .map(|i| list[i.as_u64().unwrap() as usize].clone())
    };
    let mut threw = 0;
    for c in cases(&fx, "recognized") {
        let models = at(catalogs, "catalog", c);
        let o = at(overrides, "overrides", c);
        let got = is_recognized_model(c["id"].as_str(), models.as_ref(), o.as_ref())
            .map(Value::Bool)
            .map_err(|_| ());
        assert_eq!(got, want(c), "{c} catalog {models:?} overrides {o:?}");
        threw += usize::from(got.is_err());
    }
    assert!(threw > 0, "the fixture holds throws");
}

#[test]
fn warning_text_matches() {
    let fx = fixture();
    for c in cases(&fx, "text") {
        // The TS default parameter.
        let window = c
            .get("window")
            .map_or(mr::UNKNOWN_MODEL_ASSUMED_WINDOW, |w| w.as_f64().unwrap());
        assert_eq!(
            unknown_model_warning_text(c["model"].as_str().unwrap(), window),
            c["out"],
            "{c}"
        );
    }
}

#[test]
fn suppression_matches() {
    let fx = fixture();
    for c in cases(&fx, "suppressed") {
        let got = unknown_model_warning_suppressed(
            c["model"].as_str().unwrap(),
            &obj(&c["env"]),
            settings(c.get("settings")).as_ref(),
        );
        assert_eq!(Value::Bool(got), c["out"], "{c}");
    }
}

#[test]
fn warning_matches() {
    let fx = fixture();
    for c in cases(&fx, "warning") {
        let got = unknown_model_warning(
            c["model"].as_str(),
            c.get("models"),
            &obj(&c["env"]),
            settings(c.get("settings")).as_ref(),
        )
        .map(|w| w.map_or(Value::Null, Value::String))
        .map_err(|_| ());
        assert_eq!(got, want(c), "{c}");
    }
}

/// Writes `content` (text, or `{"dir": true}` for a directory) at `path`;
/// nothing when the case has no such file.
fn place(path: &Path, content: Option<&Value>) {
    match content {
        None => {}
        Some(Value::String(text)) => std::fs::write(path, text).unwrap(),
        Some(v) => {
            assert_eq!(v, &json!({"dir": true}));
            std::fs::create_dir(path).unwrap();
        }
    }
}

#[test]
fn the_session_merge_matches() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let user_dir = home.join(".claude");
    assert!(paths::set_home_override(home));
    let fx = fixture();
    for (i, c) in cases(&fx, "merged").iter().enumerate() {
        let project = root.path().join(format!("p{i}"));
        std::fs::create_dir_all(project.join(".claude")).unwrap();
        let _ = std::fs::remove_dir_all(&user_dir);
        std::fs::create_dir_all(&user_dir).unwrap();
        let files = &c["files"];
        place(&user_dir.join("settings.json"), files.get("user"));
        place(&project.join(".claude/settings.json"), files.get("project"));
        place(
            &project.join(".claude/settings.local.json"),
            files.get("local"),
        );
        let env = c["processEnv"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()));
        let got = mr::warning_for_cwd(
            project.to_str().unwrap(),
            c["model"].as_str(),
            c.get("models"),
            JsObject::from_env(env),
        )
        .map(|w| w.map_or(Value::Null, Value::String))
        .map_err(|_| ());
        assert_eq!(got, want(c), "{}", c["name"]);
    }
}
