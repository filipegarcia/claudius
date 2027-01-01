//! Which of a folder's open chats the app's pages act on (GF682): the one
//! last in front. The web pages take the oldest. The MCP, Plugins,
//! Permissions and Agents pages pick the first of the folder's rows in the
//! sessions list, so it is enough to put that chat first.

use std::sync::{Mutex, PoisonError};

use serde_json::Value;

/// The last ones in front, newest first.
static USED: Mutex<Vec<String>> = Mutex::new(Vec::new());
const KEPT: usize = 200;

/// `id` is the chat in front.
pub fn used(id: &str) {
    let mut used = USED.lock().unwrap_or_else(PoisonError::into_inner);
    used.retain(|u| u != id);
    used.insert(0, id.to_owned());
    used.truncate(KEPT);
}

/// Where a chat goes in the list: the last used first, the others after them
/// in the order they have.
pub fn rank(id: Option<&str>) -> usize {
    let used = USED.lock().unwrap_or_else(PoisonError::into_inner);
    used.iter()
        .position(|u| Some(u.as_str()) == id)
        .unwrap_or(KEPT)
}

/// The body of `GET /api/sessions` in that order.
pub fn first(mut sessions: Value) -> Value {
    if let Value::Array(rows) = &mut sessions {
        rows.sort_by_key(|r| rank(r.get("id").and_then(Value::as_str)));
    }
    sessions
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_chat_last_in_front_comes_first() {
        let rows = json!([{"id": "lc-a"}, null, {"id": "lc-b"}, {"id": "lc-c"}]);
        assert_eq!(first(rows.clone()), rows);
        used("lc-b");
        used("lc-c");
        let want = json!([{"id": "lc-c"}, {"id": "lc-b"}, {"id": "lc-a"}, null]);
        assert_eq!(first(rows), want);
        assert_eq!(first(json!({"error": "x"})), json!({"error": "x"}));
    }
}
