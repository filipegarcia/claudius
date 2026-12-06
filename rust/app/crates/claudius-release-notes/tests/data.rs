//! `loadReleaseNotes()` (lib/client/whats-new.ts): the request, the read
//! of the answer (a non-ok status, a body that isn't JSON), and the shared
//! answer (asked once; a failure is forgotten and asked again), over a
//! scripted transport.

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use claudius_release_notes::data::{
    ReleaseNotesData, TransportReleaseNotesData, read, rejection_message, request,
};
use claudius_transport::{Request, Response, StreamResponse, Transport, TransportError};

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: Bytes::from(body.to_owned()),
    }
}

const FILE: &str = r#"{"version":1,"head":"v0.3.12.1","releases":[{"tag":"v0.3.12.0","previous":"v0.3.11.3","date":"2026-01-02T00:00:00Z","commits":[{"sha":"c1","subject":"chore: bump"}]},{"tag":"v0.3.12.1","previous":"v0.3.12.0","date":"2026-01-03T00:00:00Z","commits":[{"sha":"b1","subject":"feat(chat): a feature"}]}]}"#;

#[test]
fn the_request() {
    let r = request();
    assert_eq!(
        (r.method.as_str(), r.url.as_str(), r.body.is_none()),
        ("GET", "/release-notes.json", true)
    );
    assert!(r.headers.is_empty());
}

#[test]
fn the_reads() {
    let notes = read(&res(200, FILE)).unwrap();
    let tags: Vec<&str> = notes.iter().map(|n| n.tag.as_str()).collect();
    assert_eq!(tags, ["v0.3.12.1", "v0.3.12.0"]);
    // A BOM is dropped, as `res.json()` decodes the body.
    assert_eq!(read(&res(200, &format!("\u{feff}{FILE}"))).unwrap(), notes);
    // 404: the build shipped without notes.
    assert_eq!(
        read(&res(404, "not found (no Next upstream configured)")).unwrap_err(),
        "release notes: HTTP 404"
    );
    assert_eq!(
        read(&res(500, FILE)).unwrap_err(),
        "release notes: HTTP 500"
    );
    // A 2xx is ok.
    assert_eq!(read(&res(203, FILE)).unwrap(), notes);
    assert_eq!(
        read(&res(200, "")).unwrap_err(),
        "Unexpected end of JSON input"
    );
    assert!(
        read(&res(200, "<html>"))
            .unwrap_err()
            .starts_with("Unexpected token")
    );
    // Any JSON parses: a shape that isn't the file is no notes.
    assert_eq!(read(&res(200, "null")).unwrap(), Vec::new());
    assert_eq!(read(&res(200, "[1]")).unwrap(), Vec::new());
}

#[test]
fn rejections_read_as_their_message() {
    assert_eq!(
        rejection_message(&TransportError::Network("refused".into())),
        "Failed to fetch"
    );
    assert_eq!(
        rejection_message(&TransportError::Body("reset".into())),
        "network error"
    );
}

/// Answers each request with the next scripted response (or a rejection),
/// counting what was sent.
struct Scripted {
    answers: Mutex<Vec<Result<(u16, String), TransportError>>>,
    sent: Mutex<Vec<Request>>,
}

#[async_trait::async_trait]
impl Transport for Scripted {
    async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
        self.sent.lock().unwrap().push(req);
        let (status, body) = self.answers.lock().unwrap().remove(0)?;
        Ok(StreamResponse {
            status,
            headers: http::HeaderMap::new(),
            body: Box::pin(futures::stream::once(async move { Ok(Bytes::from(body)) })),
        })
    }

    fn shared(&self) -> Arc<dyn Transport> {
        unreachable!("no event source here")
    }
}

#[test]
fn asked_once_and_a_failure_is_asked_again() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let t = Arc::new(Scripted {
        answers: Mutex::new(vec![
            Ok((404, String::new())),
            Err(TransportError::Network("refused".into())),
            Ok((200, "{".into())),
            Ok((200, FILE.into())),
        ]),
        sent: Mutex::new(Vec::new()),
    });
    let data = TransportReleaseNotesData::new(t.clone(), rt.handle().clone());
    let sent = || t.sent.lock().unwrap().len();
    assert_eq!(
        rt.block_on(data.release_notes()).unwrap_err(),
        "release notes: HTTP 404"
    );
    assert_eq!(
        rt.block_on(data.release_notes()).unwrap_err(),
        "Failed to fetch"
    );
    assert!(rt.block_on(data.release_notes()).is_err());
    assert_eq!(sent(), 3, "each failure is asked again");
    let first = rt.block_on(data.release_notes()).unwrap();
    assert_eq!(first.len(), 2);
    // Answered: every later call shares it, with no request.
    for _ in 0..3 {
        assert_eq!(rt.block_on(data.release_notes()).unwrap(), first);
    }
    assert_eq!(sent(), 4);
}

#[test]
fn calls_in_flight_share_one_request() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let t = Arc::new(Scripted {
        answers: Mutex::new(vec![Ok((200, FILE.into()))]),
        sent: Mutex::new(Vec::new()),
    });
    let data = TransportReleaseNotesData::new(t.clone(), rt.handle().clone());
    let a = data.release_notes();
    let b = data.release_notes();
    let (a, b) = rt.block_on(futures::future::join(a, b));
    assert_eq!(a.unwrap(), b.unwrap());
    assert_eq!(t.sent.lock().unwrap().len(), 1);
}

#[test]
fn a_failure_in_flight_is_forgotten_once() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let t = Arc::new(Scripted {
        answers: Mutex::new(vec![Ok((500, String::new())), Ok((200, FILE.into()))]),
        sent: Mutex::new(Vec::new()),
    });
    let data = TransportReleaseNotesData::new(t.clone(), rt.handle().clone());
    // Two callers share the failed request.
    let a = data.release_notes();
    let b = data.release_notes();
    let (a, b) = rt.block_on(futures::future::join(a, b));
    assert_eq!(a.unwrap_err(), "release notes: HTTP 500");
    assert_eq!(b.unwrap_err(), "release notes: HTTP 500");
    assert_eq!(t.sent.lock().unwrap().len(), 1);
    // The next call asks again, and that answer is kept.
    assert_eq!(rt.block_on(data.release_notes()).unwrap().len(), 2);
    assert_eq!(rt.block_on(data.release_notes()).unwrap().len(), 2);
    assert_eq!(t.sent.lock().unwrap().len(), 2);
}

#[test]
fn a_later_answer_is_not_dropped_by_an_older_failure() {
    // A failure seen after the slot moved on leaves the new request alone
    // (`if (notesPromise === p)`).
    let rt = tokio::runtime::Runtime::new().unwrap();
    let t = Arc::new(Scripted {
        answers: Mutex::new(vec![Ok((500, String::new())), Ok((200, FILE.into()))]),
        sent: Mutex::new(Vec::new()),
    });
    let data = TransportReleaseNotesData::new(t.clone(), rt.handle().clone());
    let a = data.release_notes();
    let b = data.release_notes();
    assert!(rt.block_on(a).is_err());
    // `a` forgot the failure; a new request is cached.
    assert_eq!(rt.block_on(data.release_notes()).unwrap().len(), 2);
    // `b` still holds the failed one: it fails, and must not clear the new.
    assert!(rt.block_on(b).is_err());
    assert_eq!(rt.block_on(data.release_notes()).unwrap().len(), 2);
    assert_eq!(t.sent.lock().unwrap().len(), 2);
}
