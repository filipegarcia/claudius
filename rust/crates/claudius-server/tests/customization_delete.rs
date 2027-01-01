//! Deleting a customization waits for nobody's work to be lost (GF445): not
//! while a chat works in it or its app is being built, and the entry stays
//! while the folder does. The preview's end is in `customization_preview.rs`.
#![cfg(unix)]

#[path = "support/chat.rs"]
mod chat;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use axum::body::Body;
use chat::Chat;
use claudius_core::customization_build;
use claudius_core::customizations::Store;
use claudius_core::session::TurnStatus;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

/// A customization `id` with one file.
fn customization(id: &str) -> PathBuf {
    let store = Store::from_env();
    let src = PathBuf::from(store.customization_src_dir(id));
    assert!(
        src.starts_with(std::env::temp_dir().canonicalize().unwrap())
            || src.starts_with(std::env::temp_dir())
    );
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.txt"), "mine").unwrap();
    let index = PathBuf::from(store.root()).join("index.json");
    let mut all: Value = std::fs::read_to_string(&index).map_or_else(
        |_| json!({"version": 1, "customizations": [], "publishes": []}),
        |t| serde_json::from_str(&t).unwrap(),
    );
    let list = all["customizations"].as_array_mut().unwrap();
    list.push(json!({"id": id, "name": id}));
    std::fs::write(index, all.to_string()).unwrap();
    src
}

async fn delete(c: &Chat, id: &str) -> (u16, String) {
    let req = axum::http::Request::delete(format!("/api/customizations/{id}"))
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let resp = c.router.clone().oneshot(req).await.unwrap();
    let status = resp.status().as_u16();
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&body).into_owned())
}

fn listed(id: &str) -> bool {
    Store::from_env().get_customization(id).unwrap().is_some()
}

/// One test: they share the index.
#[tokio::test(flavor = "multi_thread")]
async fn a_delete_loses_nobodys_work() {
    let c = Chat::new();

    // A chat in it, at work and then idle.
    let src = customization("cust_chat");
    c.cli(&json!({"turns": [{"steps": [{"$text": "one"}, {"$wait_file": "go"}]}]}));
    let (status, body) = c
        .post("/api/sessions", json!({"cwd": src.to_str().unwrap()}))
        .await;
    assert_eq!(status, 200, "{body}");
    let id = body["id"].as_str().unwrap().to_owned();
    let session = c.mgr.get(&id).unwrap();
    let (status, body) = c
        .post(&format!("/api/sessions/{id}/input"), json!({"text": "hi"}))
        .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = delete(&c, "cust_chat").await;
    assert_eq!(status, 409, "{body}");
    assert!(body.contains("chat"), "{body}");
    assert!(src.join("a.txt").exists() && listed("cust_chat"));
    std::fs::write(src.join("go"), "").unwrap();
    c.until("the turn's end", |_| session.status() == TurnStatus::Idle)
        .await;
    assert_eq!(delete(&c, "cust_chat").await.0, 200);
    assert!(c.mgr.get(&id).is_none(), "its chat ended");
    assert!(!src.exists() && !listed("cust_chat"));

    // A build of it.
    let src = customization("cust_build");
    let live = c.root().join("live");
    std::fs::create_dir_all(live.join("scripts")).unwrap();
    std::fs::write(live.join("electron-builder.yml"), "").unwrap();
    std::fs::write(
        live.join("scripts/build-app-local.mjs"),
        "setTimeout(() => {}, 1500);",
    )
    .unwrap();
    let started =
        customization_build::start_build(&Store::from_env(), live.to_str().unwrap(), "cust_build");
    if let Err(e) = started {
        eprintln!("skipped the build: {e}");
    } else {
        let (status, body) = delete(&c, "cust_build").await;
        assert_eq!(status, 409, "{body}");
        assert!(body.contains("An app build") && src.exists(), "{body}");
        c.until("the build's end", |_| {
            customization_build::get_build_state("cust_build").unwrap()["status"] != "building"
        })
        .await;
    }
    assert_eq!(delete(&c, "cust_build").await.0, 200);

    // A folder that can't be removed.
    let src = customization("cust_kept");
    let lock = |mode| {
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    lock(0o555);
    let (status, body) = delete(&c, "cust_kept").await;
    if status == 200 {
        return; // root removes anything
    }
    lock(0o755);
    assert_eq!(status, 500, "{body}");
    assert!(src.join("a.txt").exists() && listed("cust_kept"));
    assert_eq!(delete(&c, "cust_kept").await.0, 200);
}
