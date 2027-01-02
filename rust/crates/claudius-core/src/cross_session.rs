//! `crossSessionInbound`: what a chat does with a message from another one.
//! Claudius hands the user's value to each CLI at its start (session.ts), where
//! it stands above the settings files. A changed value therefore goes to the
//! open chats too (GF689).

use claudius_agent::js;
use serde_json::{Map, Value, json};

use crate::log;
use crate::session::inbound_policy;
use crate::session_manager::SessionManager;
use crate::settings::{self, Scope};

const KEY: &str = "crossSessionInbound";

/// The value in `settings`, if it's one Claudius hands on.
pub fn of(settings: &Map<String, Value>) -> Option<&Value> {
    let known = |v: &&Value| matches!(v.as_str(), Some("accept" | "hold" | "refuse"));
    settings.get(KEY).filter(known)
}

/// The user's value as it's saved now; `None` when the file can't be read.
pub fn saved() -> Option<Option<Value>> {
    let dir = crate::paths::home_dir();
    let read = settings::read_settings_js(Scope::User, &dir.to_string_lossy());
    let read = read.ok()?.unwrap_or_default();
    Some(of(&read).cloned())
}

/// After a save: tells every open chat if the value is no longer `before`.
/// In the background, as a CLI can take its time to answer.
pub fn tell_chats(mgr: &SessionManager, before: Option<Option<Value>>) {
    let (Some(before), Some(now)) = (before, saved()) else {
        return;
    };
    if before == now {
        return;
    }
    for chat in mgr.list_with_starting() {
        // The folder's own, when it is stricter (GF241). `null` takes the key
        // out, and the settings files decide.
        let folder = |scope| {
            let used = chat.options().restricted_mode != Some(true);
            let read = used.then(|| settings::read_settings_value(scope, &chat.cwd).ok())??;
            of(read.as_object()?).cloned()
        };
        let (project, local) = (folder(Scope::Project), folder(Scope::Local));
        let policy = inbound_policy(now.as_ref(), project.as_ref(), local.as_ref());
        let value = json!({ KEY: policy.map(Value::from).or_else(|| now.clone()) });
        tokio::spawn(async move {
            let Some(h) = chat.handle() else {
                return;
            };
            if let Err(e) = h.apply_flag_settings(value.clone()).await {
                let value = js::stringify(&value);
                tracing::warn!(target: log::API, id = %chat.id, "[settings] {value} not taken: {e}");
            }
        });
    }
}
