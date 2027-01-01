//! The request guard over real HTTP: `app(state)` served on a loopback port,
//! requests sent with the headers a browser (or an attacker's page, or a LAN
//! device) would send. The decision table itself is unit-tested in
//! `src/request_guard.rs`; this checks the wiring — that the layer is
//! outermost, answers before any route runs, and shapes its responses the way
//! the TS `proxy.ts` does.

use std::sync::Arc;

use bytes::Bytes;
use claudius_core::session_manager::SessionManager;
use claudius_server::request_guard::{ACCESS_COOKIE, access_cookie_value};
use claudius_server::{AppState, app};
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use serde_json::Value;

type HttpClient = Client<HttpConnector, Full<Bytes>>;

/// A dummy 32-char token, built at runtime so secret scanners stay quiet.
fn token() -> String {
    format!("{:x<32}", "test-token-")
}

struct Answer {
    status: u16,
    headers: hyper::HeaderMap,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

async fn serve(token: Option<String>) -> String {
    let state =
        AppState::new(Arc::new(SessionManager::default()), None, false).with_access_token(token);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app(state)).await.unwrap() });
    format!("http://{addr}")
}

async fn send(base: &str, method: &str, path: &str, headers: &[(&str, &str)]) -> Answer {
    let c: HttpClient = Client::builder(TokioExecutor::new()).build(HttpConnector::new());
    let mut req = hyper::Request::builder()
        .method(method)
        .uri(format!("{base}{path}"));
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = c
        .request(req.body(Full::new(Bytes::new())).unwrap())
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    Answer {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).into(),
    }
}

const HEALTH: &str = "/api/rust/health";

#[tokio::test]
async fn local_mode_lets_same_origin_and_headerless_calls_through() {
    let base = serve(None).await;
    // The client fills Host with 127.0.0.1:<port>.
    let plain = send(&base, "GET", HEALTH, &[]).await;
    assert_eq!(plain.status, 200, "{}", plain.body);
    assert_eq!(plain.json()["ok"], true);

    let same_origin = send(
        &base,
        "GET",
        HEALTH,
        &[
            ("host", "localhost:3100"),
            ("origin", "http://localhost:3100"),
            ("sec-fetch-site", "same-origin"),
        ],
    )
    .await;
    assert_eq!(same_origin.status, 200);

    // A loopback Origin on another port (the Electron proxy, previews).
    let other_port = send(
        &base,
        "GET",
        HEALTH,
        &[
            ("origin", "https://127.0.0.1:52000"),
            ("sec-fetch-site", "same-site"),
        ],
    )
    .await;
    assert_eq!(other_port.status, 200);
}

#[tokio::test]
async fn local_mode_refuses_cross_site_api_calls_with_json() {
    let base = serve(None).await;
    for headers in [
        &[("sec-fetch-site", "cross-site")][..],
        &[("origin", "https://evil.example")][..],
        &[("origin", "null")][..],
    ] {
        let a = send(&base, "POST", "/api/settings/permissions", headers).await;
        assert_eq!(a.status, 403, "{headers:?}");
        assert_eq!(a.json()["code"], "cross-site", "{headers:?}");
    }
    // Pages are exempt: a link from elsewhere still opens Claudius (here the
    // page itself 404s — no proxy — but the guard let it through).
    let page = send(&base, "GET", "/", &[("sec-fetch-site", "cross-site")]).await;
    assert_ne!(page.status, 403);
}

#[tokio::test]
async fn local_mode_refuses_rebinding_and_lan_hosts() {
    let base = serve(None).await;
    let api = send(&base, "GET", HEALTH, &[("host", "evil.example:3100")]).await;
    assert_eq!(api.status, 403);
    assert_eq!(api.json()["code"], "lan-needs-token");
    assert!(
        api.json()["error"]
            .as_str()
            .unwrap()
            .contains("CLAUDIUS_ACCESS_TOKEN")
    );

    let page = send(&base, "GET", "/", &[("host", "192.168.0.185:3100")]).await;
    assert_eq!(page.status, 403);
    assert!(
        page.header("content-type")
            .unwrap()
            .starts_with("text/html")
    );
    assert!(page.body.contains("&lt;this-computer&gt;"), "{}", page.body);
    assert!(!page.body.contains("192.168.0.185"));
}

#[tokio::test]
async fn token_mode_requires_the_token_even_from_loopback() {
    let t = token();
    let base = serve(Some(t.clone())).await;

    let none = send(&base, "GET", HEALTH, &[]).await;
    assert_eq!(none.status, 401);
    assert_eq!(none.json()["code"], "token-required");

    let wrong = send(
        &base,
        "GET",
        HEALTH,
        &[("authorization", "Bearer nope-nope-nope-nope")],
    )
    .await;
    assert_eq!(wrong.status, 401);

    let bearer = format!("Bearer {t}");
    let ok = send(
        &base,
        "GET",
        HEALTH,
        &[("host", "192.168.0.185:3100"), ("authorization", &bearer)],
    )
    .await;
    assert_eq!(ok.status, 200, "{}", ok.body);

    let cookie = format!("a=1; {ACCESS_COOKIE}={}", access_cookie_value(&t));
    let ok = send(&base, "GET", HEALTH, &[("cookie", &cookie)]).await;
    assert_eq!(ok.status, 200);

    // The raw token in the cookie isn't the derived value.
    let raw = format!("{ACCESS_COOKIE}={t}");
    assert_eq!(
        send(&base, "GET", HEALTH, &[("cookie", &raw)]).await.status,
        401
    );

    // An authenticated browser still can't be driven cross-site.
    let cross = send(
        &base,
        "POST",
        "/api/settings/permissions",
        &[("cookie", &cookie), ("origin", "https://evil.example")],
    )
    .await;
    assert_eq!(cross.status, 403);
    assert_eq!(cross.json()["code"], "cross-site");
}

#[tokio::test]
async fn token_link_sets_the_cookie_and_strips_the_param() {
    let t = token();
    let base = serve(Some(t.clone())).await;

    let login = send(
        &base,
        "GET",
        &format!("/wks_0123456789ab/git?x=1&token={t}&y=%20"),
        &[("host", "192.168.0.185:3100")],
    )
    .await;
    assert_eq!(login.status, 303);
    assert_eq!(
        login.header("location"),
        Some("/wks_0123456789ab/git?x=1&y=%20")
    );
    let set_cookie = login.header("set-cookie").unwrap();
    assert!(
        set_cookie.starts_with(&format!("{ACCESS_COOKIE}={}", access_cookie_value(&t))),
        "{set_cookie}"
    );
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Lax"));
    assert!(!set_cookie.contains(&t));
    assert_eq!(login.header("cache-control"), Some("no-store"));

    // Never a login on a write, nor with a wrong value.
    let post = send(&base, "POST", &format!("{HEALTH}?token={t}"), &[]).await;
    assert_eq!(post.status, 401);
    let wrong = send(&base, "GET", "/?token=wrong", &[]).await;
    assert_eq!(wrong.status, 401);

    // Behind a TLS-terminating proxy, X-Forwarded-Proto: https sets Secure.
    let https_login = send(
        &base,
        "GET",
        &format!("/?token={t}"),
        &[
            ("host", "192.168.0.185:3100"),
            ("x-forwarded-proto", "https"),
        ],
    )
    .await;
    assert_eq!(https_login.status, 303);
    assert!(
        https_login
            .header("set-cookie")
            .unwrap()
            .contains("; Secure")
    );
}

#[tokio::test]
async fn forwarded_host_allows_same_origin_api_calls_behind_a_front_door() {
    let bearer = format!("Bearer {}", token());
    let base = serve(Some(token())).await;
    // Matching X-Forwarded-Host lets a same-origin API call through even when
    // Host was rewritten to 127.0.0.1:<port>.
    let ok = send(
        &base,
        "GET",
        HEALTH,
        &[
            ("authorization", &bearer),
            ("x-forwarded-host", "192.168.0.185:3100"),
            ("origin", "http://192.168.0.185:3100"),
            ("sec-fetch-site", "same-origin"),
        ],
    )
    .await;
    assert_eq!(ok.status, 200, "{}", ok.body);

    // Comma-separated chain uses the first host.
    let chain = send(
        &base,
        "GET",
        HEALTH,
        &[
            ("authorization", &bearer),
            ("x-forwarded-host", "192.168.0.185:3100, 10.0.0.1"),
            ("origin", "http://192.168.0.185:3100"),
            ("sec-fetch-site", "same-origin"),
        ],
    )
    .await;
    assert_eq!(chain.status, 200, "{}", chain.body);

    // Foreign Origin is still refused with 403 cross-site.
    let foreign = send(
        &base,
        "GET",
        HEALTH,
        &[
            ("authorization", &bearer),
            ("x-forwarded-host", "192.168.0.185:3100"),
            ("origin", "https://evil.example"),
        ],
    )
    .await;
    assert_eq!(foreign.status, 403);
    assert_eq!(foreign.json()["code"], "cross-site");

    // Without X-Forwarded-Host, the LAN Origin doesn't match loopback Host.
    let missing = send(
        &base,
        "GET",
        HEALTH,
        &[
            ("authorization", &bearer),
            ("origin", "http://192.168.0.185:3100"),
            ("sec-fetch-site", "same-origin"),
        ],
    )
    .await;
    assert_eq!(missing.status, 403);
    assert_eq!(missing.json()["code"], "cross-site");
}

#[tokio::test]
async fn without_a_token_a_proxy_serves_only_this_machine() {
    let base = serve(None).await;
    for header in [
        ("x-forwarded-for", "192.168.0.7"),
        ("x-forwarded-host", "claudius.example"),
        ("forwarded", "for=192.168.0.7"),
    ] {
        for path in [HEALTH, "/"] {
            let a = send(&base, "GET", path, &[header]).await;
            assert_eq!(a.status, 403, "{header:?} {path}");
        }
    }
    let local = [
        ("x-forwarded-for", "127.0.0.1"),
        ("x-forwarded-host", "localhost:3000"),
    ];
    assert_eq!(send(&base, "GET", HEALTH, &local).await.status, 200);
}
