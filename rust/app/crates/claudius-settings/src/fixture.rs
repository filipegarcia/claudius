//! The bundled settings for the fixture shell: the same answers the route
//! gives for a small workspace, so the page has something to show offline.
//! Saves land in memory, so the page reads back what it wrote; a patch is
//! merged into the scope's value as the route merges it into the file. The
//! import answers a scripted list of progresses, one per request.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use claudius_core::settings_patch::{SettingsPatch, apply_settings_patch};
use futures::future::FutureExt as _;
use serde_json::{Value, json};

use crate::data::{SaveFuture, Scope, SettingsData, SettingsFuture};

pub struct FixtureSettingsData {
    scopes: Mutex<HashMap<Scope, Value>>,
    /// The patches saved, in order (for the tests).
    patches: Mutex<Vec<(Scope, String, SettingsPatch)>>,
    /// What the import and its resolves answer next; `{state: "done"}` once
    /// it runs out.
    import_script: Mutex<VecDeque<Value>>,
    /// Each `(import id, wsIndex, decision)` resolved, and each id cancelled.
    resolved: Mutex<Vec<(String, i64, Value)>>,
    cancelled: Mutex<Vec<String>>,
    /// Each bundle text posted to the import.
    imported: Mutex<Vec<String>>,
    /// The `/api/models` probe's answer.
    access: Mutex<(bool, bool)>,
}

impl FixtureSettingsData {
    pub fn new(scopes: HashMap<Scope, Value>) -> Self {
        FixtureSettingsData {
            scopes: Mutex::new(scopes),
            patches: Mutex::new(Vec::new()),
            import_script: Mutex::new(VecDeque::new()),
            resolved: Mutex::new(Vec::new()),
            cancelled: Mutex::new(Vec::new()),
            imported: Mutex::new(Vec::new()),
            access: Mutex::new((false, false)),
        }
    }

    /// A demo user file, a project file and a local file.
    pub fn demo() -> Self {
        let scopes = HashMap::from([
            (
                Scope::User,
                json!({ "model": "opus", "includeCoAuthoredBy": true, "theme": "dark" }),
            ),
            (
                Scope::Project,
                json!({ "permissions": { "allow": ["Bash(bun run lint:*)"] } }),
            ),
            (Scope::Local, json!({})),
        ]);
        FixtureSettingsData::new(scopes)
    }

    /// The import answers these progresses, in order (the start, then each
    /// resolve).
    pub fn with_import(self, script: Vec<Value>) -> Self {
        *self.import_script.lock().expect("fixture import lock") = script.into();
        self
    }

    /// The advisor probe's answer: `(authoritative, fableAccess)`.
    pub fn with_advisor_access(self, authoritative: bool, fable: bool) -> Self {
        *self.access.lock().expect("fixture access lock") = (authoritative, fable);
        self
    }

    /// The patches saved so far: `(scope, cwd, patch)`, each without its
    /// `base` ([`Self::bases`]).
    pub fn patches(&self) -> Vec<(Scope, String, SettingsPatch)> {
        let mut all = self.patches.lock().expect("fixture patches lock").clone();
        all.iter_mut().for_each(|p| p.2.base = None);
        all
    }

    /// The `base` of each patch saved so far.
    pub fn bases(&self) -> Vec<Option<serde_json::Map<String, Value>>> {
        let all = self.patches.lock().expect("fixture patches lock");
        all.iter().map(|p| p.2.base.clone()).collect()
    }

    /// The resolves posted so far: `(import id, wsIndex, decision)`.
    pub fn resolved(&self) -> Vec<(String, i64, Value)> {
        self.resolved.lock().expect("fixture resolved lock").clone()
    }

    /// The imports cancelled so far.
    pub fn cancelled(&self) -> Vec<String> {
        self.cancelled
            .lock()
            .expect("fixture cancelled lock")
            .clone()
    }

    /// The bundle texts posted so far.
    pub fn imported(&self) -> Vec<String> {
        self.imported.lock().expect("fixture imported lock").clone()
    }

    /// `scope`'s value now.
    pub fn value(&self, scope: Scope) -> Value {
        self.scopes
            .lock()
            .expect("fixture settings lock")
            .get(&scope)
            .cloned()
            .unwrap_or_else(|| json!({}))
    }

    fn next_progress(&self) -> Value {
        self.import_script
            .lock()
            .expect("fixture import lock")
            .pop_front()
            .unwrap_or_else(|| json!({ "state": "done" }))
    }
}

impl SettingsData for FixtureSettingsData {
    fn settings(&self, scope: Scope, _cwd: &str) -> SettingsFuture<Value> {
        let value = self.value(scope);
        async move { Ok(value) }.boxed()
    }

    fn import_bundle(&self, text: String) -> SettingsFuture<Value> {
        self.imported
            .lock()
            .expect("fixture imported lock")
            .push(text);
        let next = self.next_progress();
        async move { Ok(next) }.boxed()
    }

    fn export_bundle(&self) -> SettingsFuture<Vec<u8>> {
        let bundle = json!({
            "version": 1,
            "exportedAt": "2026-11-30T00:00:00.000Z",
            "scopes": self.scopes.lock().expect("fixture settings lock").clone()
                .into_iter()
                .map(|(scope, value)| (scope.as_str().to_owned(), value))
                .collect::<std::collections::BTreeMap<_, _>>(),
        });
        let text = serde_json::to_string_pretty(&bundle).unwrap_or_default();
        async move { Ok(text.into_bytes()) }.boxed()
    }

    fn save(&self, scope: Scope, _cwd: &str, settings: Value) -> SaveFuture {
        self.scopes
            .lock()
            .expect("fixture settings lock")
            .insert(scope, settings);
        async move { Ok(()) }.boxed()
    }

    fn save_patch(&self, scope: Scope, cwd: &str, patch: SettingsPatch) -> SaveFuture {
        let mut scopes = self.scopes.lock().expect("fixture settings lock");
        let current = scopes.get(&scope).cloned().unwrap_or_else(|| json!({}));
        let next = apply_settings_patch(&current, &patch);
        scopes.insert(scope, Value::Object(next));
        self.patches
            .lock()
            .expect("fixture patches lock")
            .push((scope, cwd.to_owned(), patch));
        async move { Ok(()) }.boxed()
    }

    fn resolve_import(
        &self,
        import_id: &str,
        ws_index: i64,
        decision: Value,
    ) -> SettingsFuture<Value> {
        self.resolved.lock().expect("fixture resolved lock").push((
            import_id.to_owned(),
            ws_index,
            decision,
        ));
        let next = self.next_progress();
        async move { Ok(next) }.boxed()
    }

    fn cancel_import(&self, import_id: &str) -> SettingsFuture<()> {
        self.cancelled
            .lock()
            .expect("fixture cancelled lock")
            .push(import_id.to_owned());
        async move { Ok(()) }.boxed()
    }

    fn advisor_access(&self) -> SettingsFuture<(bool, bool)> {
        let access = *self.access.lock().expect("fixture access lock");
        async move { Ok(access) }.boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_scope_answers_its_own_file() {
        let data = FixtureSettingsData::demo();
        let user = futures::executor::block_on(data.settings(Scope::User, "/x")).unwrap();
        assert_eq!(user["model"], "opus");
        let local = futures::executor::block_on(data.settings(Scope::Local, "/x")).unwrap();
        assert_eq!(local, json!({}));
    }

    #[test]
    fn a_save_reads_back() {
        let data = FixtureSettingsData::demo();
        let saved = json!({ "model": "sonnet" });
        futures::executor::block_on(data.save(Scope::User, "/x", saved.clone())).unwrap();
        let read = futures::executor::block_on(data.settings(Scope::User, "/x")).unwrap();
        assert_eq!(read, saved);
    }

    #[test]
    fn a_patch_merges_into_the_value_and_is_recorded() {
        let data = FixtureSettingsData::demo();
        let mut set = serde_json::Map::new();
        set.insert("model".into(), json!("sonnet"));
        let patch = SettingsPatch {
            set,
            unset: vec!["theme".into()],
            base: None,
        };
        futures::executor::block_on(data.save_patch(Scope::User, "/x", patch.clone())).unwrap();
        assert_eq!(
            data.value(Scope::User),
            json!({ "model": "sonnet", "includeCoAuthoredBy": true })
        );
        assert_eq!(data.patches(), vec![(Scope::User, "/x".to_owned(), patch)]);
    }

    #[test]
    fn the_import_answers_its_script_then_done() {
        let data = FixtureSettingsData::demo().with_import(vec![json!({ "state": "paused" })]);
        let first = futures::executor::block_on(data.import_bundle("{}".into())).unwrap();
        assert_eq!(first["state"], "paused");
        assert_eq!(data.imported(), vec!["{}".to_owned()]);
        let next =
            futures::executor::block_on(data.resolve_import("i", 0, json!({ "kind": "skip" })))
                .unwrap();
        assert_eq!(next["state"], "done");
        assert_eq!(
            data.resolved(),
            vec![("i".to_owned(), 0, json!({ "kind": "skip" }))]
        );
        futures::executor::block_on(data.cancel_import("i")).unwrap();
        assert_eq!(data.cancelled(), vec!["i".to_owned()]);
    }
}
