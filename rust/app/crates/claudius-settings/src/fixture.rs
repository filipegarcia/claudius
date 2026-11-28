//! The bundled settings for the fixture shell: the same answers the route
//! gives for a small workspace, so the page has something to show offline.

use std::collections::HashMap;

use futures::future::FutureExt as _;
use serde_json::{Value, json};

use crate::data::{Scope, SettingsData, SettingsFuture};

pub struct FixtureSettingsData {
    scopes: HashMap<Scope, Value>,
}

impl FixtureSettingsData {
    pub fn new(scopes: HashMap<Scope, Value>) -> Self {
        FixtureSettingsData { scopes }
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
            .get(&scope)
            .cloned()
            .unwrap_or_else(|| json!({}));
        async move { Ok(value) }.boxed()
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
}
