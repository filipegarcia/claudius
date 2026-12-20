//! The Doctor page's requests, as the TS builds them, and its reads of the
//! answers (the error texts it shows), over a scripted transport.

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use claudius_doctor::data::{
    DoctorData, TransportDoctorData, read_connectivity, read_fix, read_report, request,
};
use claudius_doctor::types::Status;
use claudius_transport::{Request, Response, StreamResponse, Transport, TransportError};

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: Bytes::from(body.to_owned()),
    }
}

#[test]
fn the_requests() {
    let r = request::report();
    assert_eq!(
        (r.method.as_str(), r.url.as_str(), r.body.is_none()),
        ("GET", "/api/doctor", true)
    );
    assert!(r.headers.is_empty());
    let c = request::connectivity();
    assert_eq!(
        (c.method.as_str(), c.url.as_str(), c.body.is_none()),
        ("GET", "/api/doctor/connectivity", true)
    );
    assert!(c.headers.is_empty());
    let f = request::fix("projects-dir");
    assert_eq!(
        (f.method.as_str(), f.url.as_str()),
        ("POST", "/api/doctor/fix")
    );
    assert_eq!(
        f.headers,
        vec![("Content-Type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(f.body.as_deref(), Some(&b"{\"id\":\"projects-dir\"}"[..]));
    // `JSON.stringify` escapes.
    let f = request::fix("a\"b\u{2028}");
    assert_eq!(
        f.body.as_deref(),
        Some("{\"id\":\"a\\\"b\u{2028}\"}".as_bytes())
    );
}

#[test]
fn the_report_reads() {
    let r = read_report(&res(
        200,
        r#"{"runtime":{"node":"22.1.0","platform":"linux","arch":"x64"},"sdk":{"version":null},"checks":[{"id":"git","label":"git","status":"warn","detail":"git not on PATH"}]}"#,
    ))
    .unwrap()
    .unwrap();
    assert_eq!(r.runtime.platform, "linux");
    assert_eq!(r.sdk_shown(), "\u{2014}");
    assert_eq!(r.checks[0].status, Status::Warn);
    // `if (!res.ok) throw new Error(\`HTTP ${res.status}\`)`, whatever the
    // body.
    assert_eq!(read_report(&res(500, "")).unwrap_err(), "HTTP 500");
    assert_eq!(
        read_report(&res(404, r#"{"error":"nope"}"#)).unwrap_err(),
        "HTTP 404"
    );
    assert_eq!(
        read_report(&res(200, "")).unwrap_err(),
        "Unexpected end of JSON input"
    );
    assert!(
        read_report(&res(200, "<html>"))
            .unwrap_err()
            .starts_with("Unexpected token")
    );
    // A falsy body draws nothing.
    assert_eq!(read_report(&res(200, "null")).unwrap(), None);
    assert_eq!(read_report(&res(200, "false")).unwrap(), None);
    assert_eq!(read_report(&res(200, "0")).unwrap(), None);
    assert!(read_report(&res(200, "{}")).unwrap().is_some());
    // A BOM is dropped, as `res.json()` does.
    assert!(read_report(&res(200, "\u{feff}{}")).unwrap().is_some());
}

#[test]
fn the_connectivity_reads() {
    let c = read_connectivity(&res(
        200,
        r#"{"tested":true,"passed":true,"lines":["Reachable: HTTP 200 in 42 ms"]}"#,
    ))
    .unwrap()
    .unwrap();
    assert!(c.tested && c.passed);
    assert_eq!(c.lines, ["Reachable: HTTP 200 in 42 ms"]);
    assert_eq!(c.hint, None);
    // Missing optional fields degrade cleanly.
    let minimal = read_connectivity(&res(200, "{}")).unwrap().unwrap();
    assert!(!minimal.tested && !minimal.passed && minimal.lines.is_empty());
    assert_eq!(read_connectivity(&res(500, "")).unwrap_err(), "HTTP 500");
    assert_eq!(read_connectivity(&res(200, "null")).unwrap(), None);
}

#[test]
fn the_fix_reads() {
    // The route's answers.
    assert_eq!(
        read_fix(&res(
            200,
            r#"{"ok":true,"id":"projects-dir","path":"/h/.claude/projects"}"#
        )),
        Ok(())
    );
    assert_eq!(
        read_fix(&res(
            400,
            r#"{"ok":false,"error":"Unknown or non-fixable check id"}"#
        )),
        Err("Unknown or non-fixable check id".into())
    );
    assert_eq!(
        read_fix(&res(400, r#"{"ok":false,"error":"Invalid JSON body"}"#)),
        Err("Invalid JSON body".into())
    );
    assert_eq!(
        read_fix(&res(
            500,
            r#"{"ok":false,"id":"claude-dir","error":"EACCES: permission denied, mkdir '/h/.claude'"}"#
        )),
        Err("EACCES: permission denied, mkdir '/h/.claude'".into())
    );
    // Next's empty 500 (a throw): the body is read first, and isn't JSON.
    assert_eq!(
        read_fix(&res(500, "")),
        Err("Unexpected end of JSON input".into())
    );
    // `data.error ?? \`HTTP ${res.status}\``.
    assert_eq!(
        read_fix(&res(200, r#"{"ok":false}"#)),
        Err("HTTP 200".into())
    );
    assert_eq!(
        read_fix(&res(502, r#"{"ok":false,"error":null}"#)),
        Err("HTTP 502".into())
    );
    assert_eq!(
        read_fix(&res(200, r#"{"ok":0,"error":5}"#)),
        Err("5".into())
    );
    assert_eq!(
        read_fix(&res(200, r#"{"error":{"a":1}}"#)),
        Err("[object Object]".into())
    );
    // `!res.ok ||` first: a non-ok answer fails even with `ok: true`.
    assert_eq!(
        read_fix(&res(500, r#"{"ok":true}"#)),
        Err("HTTP 500".into())
    );
    assert_eq!(read_fix(&res(200, r#"{"ok":1}"#)), Ok(()));
    assert_eq!(read_fix(&res(200, r#"{"ok":"yes"}"#)), Ok(()));
    // A primitive body: `data.ok` and `data.error` are undefined.
    assert_eq!(read_fix(&res(200, "5")), Err("HTTP 200".into()));
    assert_eq!(read_fix(&res(200, r#""ok""#)), Err("HTTP 200".into()));
    // `null`: reading a property throws (which one depends on `res.ok`).
    assert_eq!(
        read_fix(&res(200, "null")),
        Err("Cannot read properties of null (reading 'ok')".into())
    );
    assert_eq!(
        read_fix(&res(500, "null")),
        Err("Cannot read properties of null (reading 'error')".into())
    );
}

/// Answers each request with the next scripted response (or a rejection),
/// logging what was sent.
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
fn over_a_transport() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let t = Arc::new(Scripted {
        answers: Mutex::new(vec![
            Ok((200, r#"{"checks":[{"id":"node","status":"ok"}]}"#.into())),
            Err(TransportError::Network("refused".into())),
            Ok((
                200,
                r#"{"ok":true,"id":"claude-dir","path":"/h/.claude"}"#.into(),
            )),
            Ok((
                400,
                r#"{"ok":false,"error":"Unknown or non-fixable check id"}"#.into(),
            )),
            Err(TransportError::Body("reset".into())),
        ]),
        sent: Mutex::new(Vec::new()),
    });
    let data = TransportDoctorData::new(t.clone(), rt.handle().clone());
    let r = rt.block_on(data.report()).unwrap().unwrap();
    assert_eq!(r.checks[0].id, "node");
    assert_eq!(rt.block_on(data.report()).unwrap_err(), "Failed to fetch");
    assert_eq!(rt.block_on(data.fix("claude-dir")), Ok(()));
    assert_eq!(
        rt.block_on(data.fix("git")).unwrap_err(),
        "Unknown or non-fixable check id"
    );
    assert_eq!(
        rt.block_on(data.fix("projects-dir")).unwrap_err(),
        "network error"
    );
    let sent: Vec<(String, String, Option<String>)> = t
        .sent
        .lock()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r.method.clone(),
                r.url.clone(),
                r.body
                    .as_ref()
                    .map(|b| String::from_utf8(b.to_vec()).unwrap()),
            )
        })
        .collect();
    let fix = |id: &str| {
        (
            "POST".to_owned(),
            "/api/doctor/fix".to_owned(),
            Some(format!("{{\"id\":\"{id}\"}}")),
        )
    };
    assert_eq!(
        sent,
        [
            ("GET".to_owned(), "/api/doctor".to_owned(), None),
            ("GET".to_owned(), "/api/doctor".to_owned(), None),
            fix("claude-dir"),
            fix("git"),
            fix("projects-dir"),
        ]
    );
}
