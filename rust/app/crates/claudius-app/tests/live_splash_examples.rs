//! The live chat's splash request (T07b2d): [`LiveTranscripts`] asks the
//! mounted chat's transport for `GET /api/splash-examples` (the splash's
//! `useSplashExamples`), as the page's other hooks fetch, and hands the
//! answer back; with no chat mounted it asks nothing (the splash keeps the
//! built-in chips).

#[path = "support/canned.rs"]
mod canned;

use std::sync::Arc;
use std::time::Duration;

use canned::{CannedTransport, Reply};
use claudius_app::chat::LiveChat;
use claudius_app::transcripts::LiveTranscripts;
use claudius_chat::TranscriptSource;
use claudius_client::effect::FetchOutcome;

const BODY: &str = r#"{"examples":["Ship it"],"customized":true,"defaults":[],"limits":{"maxLen":240,"maxCount":12,"nameMaxLen":60},"displayName":{"override":"Ada","fallback":null}}"#;

#[test]
fn the_splash_asks_the_mounted_chats_transport() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let canned = CannedTransport::new(None);
    canned.route("**/api/splash-examples", |_| Some(Reply::json(BODY)));
    let transcripts = LiveTranscripts::new();
    assert!(transcripts.splash_examples().is_none(), "no chat mounted");
    assert_eq!(canned.count(None, "**/api/splash-examples"), 0);

    let (chat, _effects) = LiveChat::spawn(
        rt.handle(),
        Arc::new(canned.clone()),
        "ws-splash",
        "http://localhost/ws-splash",
        "/ws-splash",
    );
    transcripts.set_chat(Some(chat));
    let rx = transcripts.splash_examples().expect("a request");
    let outcome = rt
        .block_on(async { tokio::time::timeout(Duration::from_secs(10), rx).await })
        .expect("answered in time")
        .expect("not dropped");
    assert_eq!(
        outcome,
        FetchOutcome::Response {
            status: 200,
            body: BODY.into()
        }
    );
    let asked: Vec<_> = canned
        .requests()
        .into_iter()
        .filter(|r| r.url.contains("splash"))
        .collect();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(
        (
            asked[0].method.as_str(),
            asked[0].url.as_str(),
            &asked[0].body
        ),
        ("GET", "/api/splash-examples", &None)
    );
}
