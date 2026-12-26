//! The live chat's splash request (T07b2d): [`LiveTranscripts`] asks the
//! mounted chat's transport for `GET /api/splash-examples` (the splash's
//! `useSplashExamples`), as the page's other hooks fetch, and hands the
//! answer back; with no chat mounted it asks nothing (the splash keeps the
//! built-in chips). The editor's Save and "Reset to defaults" (T07b2d1)
//! go the same way: `PUT` with the JSON body and its content type, and a
//! bare `DELETE`.

#[path = "support/canned.rs"]
mod canned;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use canned::{CannedTransport, Reply};
use claudius_app::chat::LiveChat;
use claudius_app::transcripts::LiveTranscripts;
use claudius_chat::TranscriptSource;
use claudius_chat::splash::SplashSave;
use claudius_client::effect::FetchOutcome;
use claudius_transport::{Request, StreamResponse, Transport, TransportError};
use futures::channel::oneshot;
use http::{HeaderMap, HeaderValue};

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

const SAVED: &str = r#"{"examples":["Ship it"],"customized":true,"displayName":{"override":null,"fallback":"Ada"}}"#;
const RESET: &str = r#"{"examples":["Improve test coverage"],"customized":false}"#;

/// Each splash request with its headers, answered as the route answers
/// `PUT` and `DELETE` (anything else: 404).
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Request>>>);

#[async_trait]
impl Transport for Recorder {
    async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
        let splash = req.url == "/api/splash-examples";
        let (status, body) = match req.method.as_str() {
            "PUT" if splash => (200, SAVED),
            "DELETE" if splash => (200, RESET),
            _ => (404, "{}"),
        };
        if splash {
            self.0.lock().unwrap().push(req);
        }
        let mut headers = HeaderMap::new();
        headers.insert("content-type", HeaderValue::from_static("application/json"));
        Ok(StreamResponse {
            status,
            headers,
            body: Box::pin(futures::stream::once(async move {
                Ok(Bytes::from_static(body.as_bytes()))
            })),
        })
    }

    fn shared(&self) -> Arc<dyn Transport> {
        Arc::new(self.clone())
    }
}

#[test]
fn save_and_reset_go_to_the_mounted_chats_transport() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let recorder = Recorder::default();
    let canned = CannedTransport::new(Some(Arc::new(recorder.clone())));
    let transcripts = LiveTranscripts::new();
    let save = SplashSave {
        examples: vec!["Ship it".into()],
        display_name: None,
    };
    assert!(transcripts.splash_save(&save).is_none(), "no chat mounted");
    assert!(transcripts.splash_reset().is_none(), "no chat mounted");
    assert!(recorder.0.lock().unwrap().is_empty());

    let (chat, _effects) = LiveChat::spawn(
        rt.handle(),
        Arc::new(canned.clone()),
        "ws-splash",
        "http://localhost/ws-splash",
        "/ws-splash",
    );
    transcripts.set_chat(Some(chat));
    let wait = |rx: oneshot::Receiver<FetchOutcome>| {
        rt.block_on(async { tokio::time::timeout(Duration::from_secs(10), rx).await })
            .expect("answered in time")
            .expect("not dropped")
    };
    let saved = wait(transcripts.splash_save(&save).expect("a request"));
    assert_eq!(
        saved,
        FetchOutcome::Response {
            status: 200,
            body: SAVED.into()
        }
    );
    let reset = wait(transcripts.splash_reset().expect("a request"));
    assert_eq!(
        reset,
        FetchOutcome::Response {
            status: 200,
            body: RESET.into()
        }
    );
    let seen: Vec<_> = recorder
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r.method.clone(),
                r.url.clone(),
                r.headers.clone(),
                r.body
                    .as_ref()
                    .map(|b| String::from_utf8_lossy(b).into_owned()),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (
                "PUT".to_owned(),
                "/api/splash-examples".to_owned(),
                vec![("content-type".to_owned(), "application/json".to_owned())],
                Some(r#"{"examples":["Ship it"],"displayName":null}"#.to_owned()),
            ),
            (
                "DELETE".to_owned(),
                "/api/splash-examples".to_owned(),
                vec![],
                None,
            ),
        ]
    );
}
