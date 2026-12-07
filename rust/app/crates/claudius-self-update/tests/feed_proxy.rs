//! A loopback feed (a dev or test one) is reached directly even when the
//! environment names a proxy: a proxy couldn't reach the client's own
//! loopback. Its own test binary, with one test, because it sets the
//! process's proxy variables (reqwest reads them when the client is built).

use axum::Router;
use axum::routing::get;
use claudius_self_update::{FeedClient, Running};

#[tokio::test]
async fn a_loopback_feed_skips_the_environments_proxy() {
    // A proxy nothing listens on: going through it would be refused.
    let dead = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    };
    // SAFETY: this binary's only test sets them before any thread reads the
    // environment.
    unsafe {
        for name in ["HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "ALL_PROXY"] {
            std::env::set_var(name, &dead);
        }
        std::env::remove_var("NO_PROXY");
        std::env::remove_var("no_proxy");
    }

    let app = Router::new()
        .route(
            "/filipegarcia/claudius/releases/latest",
            get(|| async { r#"{"tag_name":"v0.3.327.2"}"# }),
        )
        .route(
            "/filipegarcia/claudius/releases/download/v0.3.327.2/latest-native-mac.yml",
            get(|| async { "version: 0.3.327\n" }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let feed = FeedClient::from_env(|name| match name {
        "CLAUDIUS_DEV" => Some("1".to_string()),
        "CLAUDIUS_DEV_UPDATE_FEED_BASE" => Some(base.clone()),
        _ => None,
    });
    let got = feed
        .check(&Running {
            version: "0.3.327",
            release: Some(2.),
            installed: None,
            platform: "darwin",
            arch: "arm64",
        })
        .await;
    assert_eq!(
        got.status.to_json(),
        r#"{"kind":"up-to-date","version":"0.3.327.2"}"#
    );
}
