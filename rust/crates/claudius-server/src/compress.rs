//! Gzip for the static UI's files and the transcripts, when they go over a
//! network (GP42). `next start` compresses every answer; here only these are:
//! they are the large ones, they hold no credentials and none is a stream.
//! On loopback, where there is nothing to gain, they stay as they are.

use std::io::Write as _;

use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use flate2::Compression;
use flate2::write::GzEncoder;

use crate::AppState;
use crate::finish::Accepted;

/// Below this a packet holds the answer either way.
const MIN_BYTES: usize = 1024;

/// Compresses what [`is_wanted`] and [`fits`] name.
pub async fn layer(State(app): State<AppState>, req: Request, next: Next) -> Response {
    let peer = req.extensions().get::<ConnectInfo<Accepted>>();
    let remote = peer.is_some_and(|ConnectInfo(a)| !a.is_loopback());
    if !remote || !is_wanted(&app, &req) {
        return next.run(req).await;
    }
    let accepts = accepts_gzip(req.headers());
    gzip(next.run(req).await, accepts).await
}

fn is_wanted(app: &AppState, req: &Request) -> bool {
    if req.method() != Method::GET || req.headers().contains_key(header::RANGE) {
        return false;
    }
    let path = req.uri().path();
    match path.strip_prefix("/api/") {
        Some(api) => api
            .strip_prefix("sessions/")
            .is_some_and(|rest| rest.starts_with("transcript/") || rest.ends_with("/transcript")),
        // Without a UI of its own, Next answers, and has compressed it.
        None => app.ui.is_some(),
    }
}

/// Whether `Accept-Encoding` takes gzip: named, or `*`, without `q=0`.
fn accepts_gzip(headers: &HeaderMap) -> bool {
    let values = headers.get_all(header::ACCEPT_ENCODING).iter();
    let mut any = false;
    for item in values
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
    {
        let mut parts = item.split(';').map(str::trim);
        let name = parts.next().unwrap_or_default().to_ascii_lowercase();
        let mut weights = parts.filter_map(|p| p.strip_prefix("q=").or(p.strip_prefix("Q=")));
        let taken = weights.all(|q| q.trim().parse::<f32>().is_ok_and(|q| q > 0.0));
        match name.as_str() {
            "gzip" | "x-gzip" => return taken,
            "*" => any = taken,
            _ => {}
        }
    }
    any
}

/// An answer's extension: its body says when it is read, and the layer must
/// not be the one that reads it.
#[derive(Clone)]
pub struct AsItIs;

/// A whole text answer that isn't compressed yet and sets no cookie.
fn fits(res: &Response) -> bool {
    let h = res.headers();
    let text = |v: &HeaderValue| {
        let kind = v.to_str().unwrap_or_default().split(';').next();
        let kind = kind.unwrap_or_default().trim().to_ascii_lowercase();
        (kind.starts_with("text/") && kind != "text/event-stream")
            || matches!(
                kind.as_str(),
                "application/javascript"
                    | "application/json"
                    | "application/manifest+json"
                    | "application/xml"
                    | "image/svg+xml"
            )
    };
    res.status() == StatusCode::OK
        && res.extensions().get::<AsItIs>().is_none()
        && h.get(header::CONTENT_TYPE).is_some_and(text)
        && !h.contains_key(header::CONTENT_ENCODING)
        && !h.contains_key(header::SET_COOKIE)
}

async fn gzip(res: Response, accepts: bool) -> Response {
    if !fits(&res) {
        return res;
    }
    let (mut parts, body) = res.into_parts();
    // A cache keeps the two apart, whichever this one is.
    let vary = HeaderValue::from_static("accept-encoding");
    parts.headers.append(header::VARY, vary);
    if !accepts {
        return Response::from_parts(parts, body);
    }
    let Ok(plain) = axum::body::to_bytes(body, usize::MAX).await else {
        // As a body that breaks off does: the client sees it cut.
        let cut = futures::stream::once(async { Err::<bytes::Bytes, _>("cut off") });
        return Response::from_parts(parts, Body::from_stream(cut));
    };
    if plain.len() < MIN_BYTES {
        return Response::from_parts(parts, plain.into());
    }
    let bytes = plain.clone();
    let packed = tokio::task::spawn_blocking(move || {
        let mut to = GzEncoder::new(Vec::new(), Compression::default());
        to.write_all(&bytes)?;
        to.finish()
    });
    let Ok(Ok(packed)) = packed.await else {
        return Response::from_parts(parts, plain.into());
    };
    for name in [header::CONTENT_LENGTH, header::ACCEPT_RANGES] {
        parts.headers.remove(name);
    }
    let encoding = HeaderValue::from_static("gzip");
    parts.headers.insert(header::CONTENT_ENCODING, encoding);
    weaken(&mut parts.headers, header::ETAG);
    Response::from_parts(parts, packed.into())
}

/// A strong tag names the bytes as they were.
fn weaken(headers: &mut HeaderMap, name: HeaderName) {
    let Some(tag) = headers.get(&name).and_then(|t| t.to_str().ok()) else {
        return;
    };
    if !tag.starts_with("W/")
        && let Ok(weak) = HeaderValue::from_str(&format!("W/{tag}"))
    {
        headers.insert(name, weak);
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use super::*;

    fn answer(kind: &'static str, body: &str) -> Response {
        Response::builder()
            .header(header::CONTENT_TYPE, kind)
            .header(header::CONTENT_LENGTH, body.len())
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::ETAG, "\"abc\"")
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    async fn bytes(res: Response) -> Vec<u8> {
        axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec()
    }

    #[tokio::test]
    async fn a_long_text_is_smaller_and_decodes_to_the_same() {
        let text = "const a = 1;\n".repeat(1000);
        let res = gzip(answer("text/javascript; charset=utf-8", &text), true).await;
        let h = res.headers();
        assert_eq!(h[header::CONTENT_ENCODING], "gzip");
        assert_eq!(h[header::VARY], "accept-encoding");
        assert_eq!(h[header::ETAG], "W/\"abc\"");
        assert!(!h.contains_key(header::CONTENT_LENGTH));
        assert!(!h.contains_key(header::ACCEPT_RANGES));
        let packed = bytes(res).await;
        assert!(packed.len() * 10 < text.len(), "{}", packed.len());
        let mut back = String::new();
        flate2::read::GzDecoder::new(&packed[..])
            .read_to_string(&mut back)
            .unwrap();
        assert_eq!(back, text);
    }

    #[tokio::test]
    async fn the_rest_goes_out_as_it_is() {
        let long = "x".repeat(5000);
        for (kind, body, accepts) in [
            ("text/event-stream", long.as_str(), true),
            ("image/png", &long, true),
            ("text/css", "short", true),
            ("text/css", &long, false),
        ] {
            let res = gzip(answer(kind, body), accepts).await;
            assert!(!res.headers().contains_key(header::CONTENT_ENCODING));
            assert_eq!(res.headers()[header::ETAG], "\"abc\"", "{kind}");
            assert_eq!(bytes(res).await, body.as_bytes(), "{kind}");
        }
        let mut signed_in = answer("text/html", &long);
        let cookie = HeaderValue::from_static("a=b");
        signed_in.headers_mut().insert(header::SET_COOKIE, cookie);
        assert!(!fits(&signed_in));
    }

    #[test]
    fn gzip_has_to_be_accepted() {
        for (value, want) in [
            ("gzip, deflate, br", true),
            ("br, GZIP;q=0.5", true),
            ("gzip;q=0", false),
            ("*", true),
            ("*, gzip;q=0", false),
            ("gzip;q=0, *", false),
            ("br", false),
            ("", false),
        ] {
            let mut h = HeaderMap::new();
            h.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(value));
            assert_eq!(accepts_gzip(&h), want, "{value}");
        }
        assert!(!accepts_gzip(&HeaderMap::new()));
    }

    /// Only over a network, and only what the module names.
    #[tokio::test]
    async fn loopback_ranges_and_other_routes_stay_plain() {
        use tower::ServiceExt as _;

        let state = AppState::new(Default::default(), None, false);
        let long = || async {
            (
                [(header::CONTENT_TYPE, "application/json")],
                "1".repeat(9000),
            )
        };
        let app = axum::Router::new()
            .fallback(long)
            .layer(axum::middleware::from_fn_with_state(state, layer));
        let chat = "/api/sessions/a/transcript";
        for (path, loopback, range, want) in [
            (chat, false, false, true),
            ("/api/sessions/transcript/a", false, false, true),
            (chat, true, false, false),
            (chat, false, true, false),
            ("/api/accounts", false, false, false),
            ("/", false, false, false),
        ] {
            let mut req = Request::builder()
                .uri(path)
                .header(header::ACCEPT_ENCODING, "gzip");
            if range {
                req = req.header(header::RANGE, "bytes=0-1");
            }
            let mut req = req.body(Body::empty()).unwrap();
            let peer = ConnectInfo(Accepted::of(loopback));
            req.extensions_mut().insert(peer);
            let res = app.clone().oneshot(req).await.unwrap();
            let packed = res.headers().contains_key(header::CONTENT_ENCODING);
            assert_eq!(packed, want, "{path} {loopback} {range}");
        }
    }

    /// Through the whole server, as a browser elsewhere asks for the page.
    #[tokio::test]
    async fn the_server_packs_its_ui_for_another_machine() {
        use tower::ServiceExt as _;

        let text = "const a = 1;\n".repeat(1000);
        let mut files = crate::static_ui::MemoryUi::new();
        files.insert("_next/static/a.js", text.clone(), None);
        let ui = crate::static_ui::StaticUi::from_memory(files);
        let app = crate::app(AppState::new(Default::default(), None, false).with_ui(Some(ui)));
        for (loopback, packed) in [(false, true), (true, false)] {
            let mut req = Request::builder()
                .uri("/_next/static/a.js")
                .header(header::HOST, "localhost:3000")
                .header(header::ACCEPT_ENCODING, "gzip, br")
                .body(Body::empty())
                .unwrap();
            let peer = ConnectInfo(Accepted::of(loopback));
            req.extensions_mut().insert(peer);
            let res = app.clone().oneshot(req).await.unwrap();
            assert_eq!(res.status(), StatusCode::OK);
            let encoding = res.headers().get(header::CONTENT_ENCODING);
            assert_eq!(encoding.is_some(), packed, "{loopback}");
            let sent = bytes(res).await.len();
            assert_eq!(sent * 10 < text.len(), packed, "{sent}");
        }
    }
}
