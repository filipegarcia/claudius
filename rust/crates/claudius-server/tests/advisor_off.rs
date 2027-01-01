//! The advisor's routes from the date it turns off: nothing is reported or
//! announced, and what the settings file holds stays there.
#![cfg(unix)]

#[path = "../../claudius-agent/tests/support/test_bins.rs"]
mod test_bins;

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use claudius_core::session::RuntimeOptions;
use claudius_core::session_manager::SessionManager;
use claudius_core::{advisor, paths, workspaces};
use claudius_server::{AppState, app};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn call(router: &axum::Router, method: &str, path: &str, body: Value) -> (u16, Value) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:3000")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = router.clone().oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn a_saved_advisor_is_kept_and_not_reported() {
    let root = tempfile::tempdir().unwrap();
    let [home, config, project] = ["home", "config", "project"].map(|d| {
        let p = root.path().join(d);
        std::fs::create_dir_all(&p).unwrap();
        p
    });
    let file = home.join(".claude/settings.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, r#"{"advisorModel":"claude-opus-4-8"}"#).unwrap();
    paths::set_home_override(home);
    paths::set_config_dir_override(config);
    let project = project.canonicalize().unwrap().display().to_string();
    workspaces::create(workspaces::NewWorkspace {
        name: "P".into(),
        root_path: project.clone(),
        icon: None,
        defaults: None,
    })
    .unwrap();
    let start = |env: &[(&str, &str)]| {
        let mgr = Arc::new(SessionManager::default());
        let mut envmap: HashMap<String, String> = env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        envmap.insert("PATH".into(), std::env::var("PATH").unwrap_or_default());
        *mgr.runtime.lock().unwrap() = RuntimeOptions {
            claude_bin: Some(test_bins::fake_claude()),
            env_override: Some(envmap),
        };
        app(AppState::new(mgr, None, true))
    };
    let chat = async |router: &axum::Router| {
        let body = json!({"cwd": project, "model": "claude-fable-5"});
        let (st, r) = call(router, "POST", "/api/sessions", body).await;
        assert_eq!(st, 200, "{r}");
        format!("/api/sessions/{}", r["id"].as_str().unwrap())
    };

    advisor::fix_clock(Some(advisor::OFF_AT_MS));
    let router = start(&[]);
    let s = chat(&router).await;
    let (_, r) = call(&router, "GET", &format!("{s}/advisor"), Value::Null).await;
    assert_eq!(r, json!({"model": null, "available": false}));
    // Neither the start on a model without advisors nor a switch clears it.
    let (st, r) = call(
        &router,
        "POST",
        &format!("{s}/model"),
        json!({"model": "claude-sonnet-5"}),
    )
    .await;
    assert_eq!(st, 200, "{r}");
    let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved["advisorModel"], "claude-opus-4-8");
    // What the page sends is still taken.
    let pick = json!({"model": "claude-sonnet-5"});
    let (_, r) = call(&router, "POST", &format!("{s}/advisor"), pick).await;
    assert_eq!(r, json!({"ok": true, "model": "claude-sonnet-5"}));
    let (_, r) = call(&router, "GET", &format!("{s}/advisor"), Value::Null).await;
    assert_eq!(r, json!({"model": null, "available": false}));

    // Kept by its variable: reported as before.
    let router = start(&[("CLAUDE_CODE_ENABLE_DEPRECATED_ADVISOR", "1")]);
    let body = json!({"cwd": project, "model": "claude-sonnet-5"});
    let (_, r) = call(&router, "POST", "/api/sessions", body).await;
    let s = format!("/api/sessions/{}", r["id"].as_str().unwrap());
    let (_, r) = call(&router, "GET", &format!("{s}/advisor"), Value::Null).await;
    assert_eq!(r, json!({"model": "claude-sonnet-5", "available": true}));
    advisor::fix_clock(None);
}
