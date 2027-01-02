//! The Cost page's requests, as the TS builds them, and its reads of the
//! answers (the error texts it shows), over a scripted transport.

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use claudius_cost::data::{
    CostData, Saved, TransportCostData, parse_json, read_cost, read_limits, read_loops,
    read_price_status, read_saved, refresh_outcome, rejection_message, request,
};
use claudius_cost::types::{LimitsInput, PricingStatus};
use claudius_transport::{Request, Response, StreamResponse, Transport, TransportError};
use serde_json::json;

fn res(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: http::HeaderMap::new(),
        body: Bytes::from(body.to_owned()),
    }
}

#[test]
fn the_requests() {
    let r = request::cost("/Users/demo/src/my project");
    assert_eq!(
        (r.method.as_str(), r.url.as_str()),
        ("GET", "/api/cost?cwd=%2FUsers%2Fdemo%2Fsrc%2Fmy%20project")
    );
    assert_eq!(request::cost("").url, "/api/cost");
    assert_eq!(request::loops("/a").url, "/api/cost/loops?cwd=%2Fa");
    assert_eq!(request::loops("").url, "/api/cost/loops");
    let s = request::price_status();
    assert_eq!(
        (s.method.as_str(), s.url.as_str()),
        ("GET", "/api/cost/refresh-prices")
    );
    let p = request::refresh_prices();
    assert_eq!(
        (p.method.as_str(), p.url.as_str(), p.body.is_none()),
        ("POST", "/api/cost/refresh-prices", true)
    );
    // useLimits always sends the cwd, an empty one too.
    assert_eq!(request::limits("").url, "/api/limits?cwd=");
    assert_eq!(request::limits("/a b").url, "/api/limits?cwd=%2Fa%20b");
    let save = request::save_limits(
        "/a",
        LimitsInput {
            project_daily_usd: 2.5,
            session_usd: 0.0,
            max_web_searches: 50.0,
            max_subagents: 10.0,
            base: None,
        },
    );
    assert_eq!(save.method, "PUT");
    assert_eq!(save.url, "/api/limits?cwd=%2Fa");
    assert_eq!(
        save.headers,
        vec![("Content-Type".to_owned(), "application/json".to_owned())]
    );
    assert_eq!(
        save.body.as_deref(),
        Some(&b"{\"projectDailyUsd\":2.5,\"sessionUsd\":0,\"maxWebSearches\":50,\"maxSubagents\":10}"[..])
    );
    let edit = LimitsInput {
        session_usd: 1.0,
        base: Some([0.0, 2.0, 0.0, 0.0]),
        ..LimitsInput::default()
    };
    assert_eq!(
        edit.to_json(),
        r#"{"projectDailyUsd":0,"sessionUsd":1,"maxWebSearches":0,"maxSubagents":0,"base":{"projectDailyUsd":0,"sessionUsd":2,"maxWebSearches":0,"maxSubagents":0}}"#
    );
}

#[test]
fn the_reads() {
    // useCost.
    let ok = read_cost(&res(200, r#"{"totalUsd":1.5,"todayUsd":0.25,"byDay":[],"bySession":[{"sessionId":"s1","numTurns":3,"totalUsd":0.5,"model":"m"}],"byModel":[],"pricingOverrideActive":1,"accountsConfigured":2,"note":"n"}"#)).unwrap();
    assert_eq!(ok.total_usd, 1.5);
    assert!(ok.pricing_override_active);
    assert_eq!(ok.accounts_configured, 2.0);
    assert_eq!(ok.by_session[0].model.as_deref(), Some("m"));
    assert_eq!(ok.by_session[0].title, None);
    assert_eq!(ok.note.as_deref(), Some("n"));
    assert_eq!(read_cost(&res(500, "")).unwrap_err(), "HTTP 500");
    assert_eq!(
        read_cost(&res(400, r#"{"error":"unknown cwd"}"#)).unwrap_err(),
        "HTTP 400"
    );
    assert_eq!(
        read_cost(&res(200, "")).unwrap_err(),
        "Unexpected end of JSON input"
    );
    assert!(
        read_cost(&res(200, "<html>"))
            .unwrap_err()
            .starts_with("Unexpected token")
    );
    // A BOM is dropped, as `res.json()` does.
    assert!(parse_json(&res(200, "\u{feff}{}")).is_ok());
    // LoopsBreakdown: `d.loops`.
    let loops = read_loops(&res(200, r#"{"loops":[{"sessionId":"a","sessionTitle":null,"runCount":14,"totalTokens":182000,"tokensPerRun":13000,"lastRun":5,"lastPrompt":"p"}]}"#)).unwrap().unwrap();
    assert_eq!(
        (loops[0].run_count, loops[0].session_title.clone()),
        (14.0, None)
    );
    assert_eq!(read_loops(&res(200, "{}")).unwrap(), None);
    assert_eq!(read_loops(&res(503, "{}")).unwrap_err(), "HTTP 503");
    // loadPriceStatus: anything but an ok, truthy body is ignored.
    assert_eq!(
        read_price_status(&res(
            200,
            r#"{"source":"cache","models":87,"fetchedAt":"x"}"#
        )),
        Some(PricingStatus {
            source: "cache".into(),
            models: json!(87),
            fetched_at: Some("x".into()),
        })
    );
    assert_eq!(read_price_status(&res(500, r#"{"source":"cache"}"#)), None);
    assert_eq!(read_price_status(&res(200, "null")), None);
    assert_eq!(read_price_status(&res(200, "nope")), None);
    // useLimits.
    let l = read_limits(&res(
        200,
        r#"{"limits":{"sessionUsd":5},"overrides":{},"audit":[]}"#,
    ))
    .unwrap()
    .unwrap();
    assert_eq!(l.limits.session_usd, Some(5.0));
    assert_eq!(l.limits.project_daily_usd, None);
    assert_eq!(read_limits(&res(200, "null")).unwrap(), None);
    assert_eq!(read_limits(&res(400, "{}")).unwrap_err(), "HTTP 400");
    // useLimits.save (CC 2.1.327, `7f30ba2a`): non-ok surfaces body.error or HTTP status.
    assert_eq!(read_saved(&res(400, "{}")).unwrap_err(), "HTTP 400");
    assert_eq!(
        read_saved(&res(500, r#"{"error":"Couldn't save limits: EACCES"}"#)).unwrap_err(),
        "Couldn't save limits: EACCES"
    );
    assert_eq!(
        read_saved(&res(500, r#"{"error":""}"#)).unwrap_err(),
        "HTTP 500"
    );
    assert_eq!(read_saved(&res(503, "not json")).unwrap_err(), "HTTP 503");
    assert_eq!(read_saved(&res(200, "null")).unwrap(), Saved::Ok(None));
    assert!(matches!(
        read_saved(&res(200, r#"{"limits":{}}"#)).unwrap(),
        Saved::Ok(Some(_))
    ));
    assert_eq!(
        read_saved(&res(200, "")).unwrap_err(),
        "Unexpected end of JSON input"
    );
}

#[test]
fn the_refresh_outcome() {
    assert_eq!(
        refresh_outcome(&json!({"ok": true, "models": 87})),
        Ok("Updated 87 prices".into())
    );
    assert_eq!(
        refresh_outcome(&json!({"ok": 1})),
        Ok("Updated undefined prices".into())
    );
    assert_eq!(
        refresh_outcome(&json!({"ok": false, "reason": "offline"})),
        Err("offline".into())
    );
    assert_eq!(
        refresh_outcome(&json!({"ok": false, "reason": null})),
        Err("Refresh failed".into())
    );
    assert_eq!(
        refresh_outcome(&json!({"ok": false, "reason": 7})),
        Err("7".into())
    );
    assert_eq!(refresh_outcome(&json!({})), Err("Refresh failed".into()));
    assert_eq!(refresh_outcome(&json!(5)), Err("Refresh failed".into()));
    assert_eq!(
        refresh_outcome(&json!(null)),
        Err("Cannot read properties of null (reading 'ok')".into())
    );
}

#[test]
fn rejections_read_as_their_message() {
    assert_eq!(
        rejection_message(&TransportError::Network("refused".into())),
        "Failed to fetch"
    );
    assert_eq!(
        rejection_message(&TransportError::Invalid("url".into())),
        "Failed to fetch"
    );
    assert_eq!(
        rejection_message(&TransportError::Body("reset".into())),
        "network error"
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
            Ok((200, r#"{"totalUsd":2}"#.into())),
            Err(TransportError::Network("refused".into())),
            Ok((
                502,
                r#"{"ok":false,"models":84,"source":"x","reason":"down"}"#.into(),
            )),
            Ok((200, r#"{"loops":[]}"#.into())),
            Ok((500, String::new())),
            Ok((200, r#"{"limits":{"maxSubagents":10}}"#.into())),
            Err(TransportError::Body("reset".into())),
        ]),
        sent: Mutex::new(Vec::new()),
    });
    let data = TransportCostData::new(t.clone(), rt.handle().clone());
    assert_eq!(rt.block_on(data.cost("/a")).unwrap().total_usd, 2.0);
    assert_eq!(rt.block_on(data.cost("/a")).unwrap_err(), "Failed to fetch");
    // The POST's body is read whatever its status.
    assert_eq!(
        rt.block_on(data.refresh_prices()).unwrap()["reason"],
        "down"
    );
    assert_eq!(rt.block_on(data.loops("/a")).unwrap(), Some(Vec::new()));
    assert_eq!(rt.block_on(data.price_status()), None);
    let saved = rt
        .block_on(data.save_limits("/a", LimitsInput::default()))
        .unwrap();
    assert!(matches!(saved, Saved::Ok(Some(s)) if s.limits.max_subagents == Some(10.0)));
    assert_eq!(rt.block_on(data.limits("/a")).unwrap_err(), "network error");
    let sent: Vec<(String, String)> = t
        .sent
        .lock()
        .unwrap()
        .iter()
        .map(|r| (r.method.clone(), r.url.clone()))
        .collect();
    assert_eq!(
        sent,
        [
            ("GET", "/api/cost?cwd=%2Fa"),
            ("GET", "/api/cost?cwd=%2Fa"),
            ("POST", "/api/cost/refresh-prices"),
            ("GET", "/api/cost/loops?cwd=%2Fa"),
            ("GET", "/api/cost/refresh-prices"),
            ("PUT", "/api/limits?cwd=%2Fa"),
            ("GET", "/api/limits?cwd=%2Fa"),
        ]
        .map(|(m, u)| (m.to_owned(), u.to_owned()))
    );
}
