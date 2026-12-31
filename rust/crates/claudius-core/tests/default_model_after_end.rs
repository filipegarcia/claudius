//! GF136: picking the Default model once the CLI has ended. TS still reads the
//! ended query's model list, so a saved model the Default row resolves to is
//! kept, and any other is dropped. Alone in its binary: it writes the user
//! settings file.

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::sync::Arc;

use claudius_core::paths;
use claudius_core::session::{RuntimeOptions, SessionOptions};
use claudius_core::session_manager::SessionManager;
use serde_json::{Value, json};

#[tokio::test]
async fn default_after_the_end_keeps_the_model_it_resolves_to() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("home/.claude");
    let cwd = root.path().join("project");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    assert!(paths::set_home_override(root.path().join("home")));
    assert!(paths::set_config_dir_override(config.clone()));
    let settings = config.join("settings.json");
    let saved =
        || -> Value { serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap() };

    let script = json!({"initialize": {"models": [
        {"value": "default", "resolvedModel": "claude-sonnet-5-6"},
        {"value": "sonnet", "resolvedModel": "claude-sonnet-5-6"},
        {"value": "opus", "resolvedModel": "claude-opus-5-6"},
    ]}});
    let mgr = Arc::new(SessionManager::default());
    *mgr.runtime.lock().unwrap() = RuntimeOptions {
        claude_bin: Some(test_bins::fake_claude()),
        env_override: Some(HashMap::from([
            ("PATH".to_owned(), std::env::var("PATH").unwrap_or_default()),
            ("FAKE_CLAUDE_SCRIPT".to_owned(), script.to_string()),
        ])),
    };
    for (model, kept) in [("sonnet", true), ("opus", false)] {
        std::fs::write(&settings, json!({"model": model}).to_string()).unwrap();
        let s = mgr
            .create(SessionOptions {
                cwd: Some(cwd.display().to_string()),
                ..Default::default()
            })
            .await
            .unwrap();
        // The CLI has answered `initialize`, then ends.
        s.query_handle().unwrap().supported_models().await.unwrap();
        s.end().await;
        s.set_model(Some("default".into()), "picker").await.unwrap();
        let want = if kept {
            json!({"model": model})
        } else {
            json!({})
        };
        assert_eq!(saved(), want, "{model}");
        mgr.remove(&s.id).await;
    }
}
