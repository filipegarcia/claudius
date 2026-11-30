//! The bundled settings for the fixture shell: the same answers the route
//! gives for a small workspace, so the page has something to show offline.
//! Saves land in memory, so the page reads back what it wrote.

use std::collections::HashMap;
use std::sync::Mutex;

use futures::future::FutureExt as _;
use serde_json::{Value, json};

use crate::data::{Scope, SettingsData, SettingsFuture};

pub struct FixtureSettingsData {
    scopes: Mutex<HashMap<Scope, Value>>,
}

impl FixtureSettingsData {
    pub fn new(scopes: HashMap<Scope, Value>) -> Self {
        FixtureSettingsData {
            scopes: Mutex::new(scopes),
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
}

impl SettingsData for FixtureSettingsData {
    fn settings(&self, scope: Scope, _cwd: &str) -> SettingsFuture<Value> {
        let value = self
            .scopes
            .lock()
            .expect("fixture settings lock")
            .get(&scope)
            .cloned()
            .unwrap_or_else(|| json!({}));
        async move { Ok(value) }.boxed()
    }

    fn import_bundle(&self, _text: String) -> SettingsFuture<Value> {
        async move { Ok(json!({ "state": "done" })) }.boxed()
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

    fn save(&self, scope: Scope, _cwd: &str, settings: Value) -> SettingsFuture<()> {
        self.scopes
            .lock()
            .expect("fixture settings lock")
            .insert(scope, settings);
        async move { Ok(()) }.boxed()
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
}
