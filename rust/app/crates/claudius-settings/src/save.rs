//! Saves send what changed (CC 2.1.323, main's `688d32a6`; U33's Settings
//! half). The page keeps, per scope, the file as read when the draft was
//! seeded (the `baseline`, page.tsx:78); Save sends `diffSettings(baseline,
//! draft)` as `{scope, cwd, patch}` and the route merges it into a fresh
//! read of the file (`claudius_core::settings_patch`), so a key edited by
//! hand after the page loaded survives. An empty patch sends nothing and
//! counts as saved (`useSettings.save`, useSettings.ts:57). A successful save
//! makes the written document the next baseline (page.tsx:156).

use std::collections::HashMap;

use claudius_core::settings_patch::{SettingsPatch, diff_settings, is_empty_patch, with_base};
use serde_json::{Map, Value};

use crate::data::Scope;

/// What Save does for a scope.
#[derive(Clone, Debug, PartialEq)]
pub enum SavePlan {
    /// Nothing changed: no request, and it counts as saved.
    Nothing,
    /// `PUT /api/settings/full` with this patch.
    Patch(SettingsPatch),
}

/// The top-level keys of a settings value: an object's own, nothing for
/// anything else (`Object.entries(null)` throws in the TS; the page never
/// seeds a draft from one, since the route answers `{}` for a missing or
/// unreadable file).
fn keys_of(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

/// The save of `next` against `baseline`.
pub fn plan_save(baseline: &Value, next: &Value) -> SavePlan {
    let patch = diff_settings(&keys_of(baseline), &keys_of(next));
    if is_empty_patch(&patch) {
        SavePlan::Nothing
    } else {
        SavePlan::Patch(patch)
    }
}

/// The "Raw JSON" text as a settings document (page.tsx:136): `JSON.parse`'s
/// message when it isn't JSON, and a refusal when it isn't an object (the
/// save is a patch of top-level keys, so `null` or an array would read as
/// "remove every key").
pub fn parse_raw(text: &str) -> Result<Value, String> {
    let parsed = claudius_core::js_string::parse(text)?;
    if !parsed.is_object() {
        return Err("Settings must be a JSON object".to_owned());
    }
    Ok(parsed)
}

/// The baselines, one per scope.
#[derive(Clone, Debug, Default)]
pub struct Baselines {
    by_scope: HashMap<Scope, Value>,
}

impl Baselines {
    /// `scope`'s baseline, when it has one.
    pub fn get(&self, scope: Scope) -> Option<&Value> {
        self.by_scope.get(&scope)
    }

    /// A read of `scope` landed (page.tsx:120): it re-seeds the baseline
    /// unless an edit is in progress (`dirty`), which is never re-seeded
    /// over.
    pub fn read(&mut self, scope: Scope, value: &Value, dirty: bool) {
        if !dirty || !self.by_scope.contains_key(&scope) {
            self.by_scope.insert(scope, value.clone());
        }
    }

    /// A save of `written` succeeded: it is the next patch's baseline.
    pub fn saved(&mut self, scope: Scope, written: &Value) {
        self.by_scope.insert(scope, written.clone());
    }

    /// The page moved to another workspace: `scope`'s file is another one.
    pub fn forget(&mut self, scope: Scope) {
        self.by_scope.remove(&scope);
    }

    /// The save of `next` for `scope`. A scope never read has an empty
    /// baseline (the page's `useState({})`). What the changed keys were goes
    /// with it, so the server keeps the entries this page never saw (GF984);
    /// the web page doesn't send that.
    pub fn plan(&self, scope: Scope, next: &Value) -> SavePlan {
        let empty = Value::Object(Map::new());
        let baseline = self.by_scope.get(&scope).unwrap_or(&empty);
        match plan_save(baseline, next) {
            SavePlan::Patch(p) => SavePlan::Patch(with_base(p, &keys_of(baseline))),
            nothing => nothing,
        }
    }
}
