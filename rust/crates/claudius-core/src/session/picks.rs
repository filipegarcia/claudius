//! The model and the effort the user picked for one chat, in its state bag.
//! Not in the TS, whose chats go back to the workspace's model and the saved
//! effort when their process ends (GF551). A chat without a pick still does.

use claudius_agent::{QueryHandle, js};
use serde_json::{Map, Value, json};

use super::Session;
use crate::{effort, sessions_db};

const MODEL_KEY: &str = "pickedModel";
const EFFORT_KEY: &str = "pickedEffort";
const ANSWER: std::time::Duration = std::time::Duration::from_secs(30);

/// The model picked for chat `id`, which runs in `cwd`.
pub fn picked_model(cwd: &str, id: &str) -> Option<String> {
    let model = sessions_db::get_session_state(cwd, id).shift_remove(MODEL_KEY)?;
    model.as_str().filter(|m| !m.is_empty()).map(str::to_owned)
}

pub(super) fn picked_effort(persisted: &Map<String, Value>) -> Option<String> {
    let level = persisted.get(EFFORT_KEY)?.as_str()?;
    effort::EFFORT_LEVELS
        .contains(&level)
        .then(|| level.to_owned())
}

impl Session {
    fn keep_pick(&self, key: &str, pick: Value) {
        if self.with(|st| st.ephemeral) {
            return;
        }
        let was = sessions_db::get_session_state(&self.cwd, &self.id).shift_remove(key);
        if was.unwrap_or(Value::Null) != pick {
            let patch = Map::from_iter([(key.to_owned(), pick)]);
            let _ = sessions_db::merge_session_state(&self.cwd, &self.id, patch);
        }
    }

    /// None, or what isn't a name, is a reset.
    pub(super) fn keep_model_pick(&self, model: Option<&Value>) {
        let name = model.filter(|m| m.is_string() && js::truthy(m));
        self.keep_pick(MODEL_KEY, name.cloned().unwrap_or_default());
    }

    pub(super) fn keep_effort_pick(&self, level: &str) {
        self.keep_pick(EFFORT_KEY, json!(level));
    }

    /// The pick again, for a new process. "auto" too: else it takes the level
    /// that is saved.
    pub(super) async fn apply_picked_effort(&self, h: &QueryHandle, level: &str) {
        let settings = effort::build_effort_flag_settings(level, false);
        // The first message waits for it.
        let _ = tokio::time::timeout(ANSWER, h.apply_flag_settings(settings)).await;
        self.refresh_applied_effort();
    }
}
