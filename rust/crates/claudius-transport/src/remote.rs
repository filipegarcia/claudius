//! [`RemoteTransport`]: HTTP/1.1 to a `claudius` server's origin, with the
//! same requests as [`crate::InProcessTransport`] (see the crate docs).
//!
//! **What the server checks** (`claudius-server`'s `request_guard`, U02e):
//! its `Host` must be loopback unless the server runs in token mode; in token
//! mode every request needs the token; and `/api` refuses cross-site
//! requests (a foreign `Origin` / `Sec-Fetch-Site: cross-site`). This sends
//! what a page's `fetch` sends, `Origin` included (same-origin, so it
//! passes), plus `Authorization: Bearer <token>` when built with
//! [`RemoteTransport::with_access_token`]. The server binds `127.0.0.1`
//! unless started with `--host` / `CLAUDIUS_RS_HOST`, and refuses a
//! non-loopback bind without a token.
//!
//! **Dead connections (GF452).** A sleeping computer or a changed network
//! can end a connection without either side hearing of it. Connecting has a
//! limit, idle connections are probed (TCP keepalive), and an event stream
//! that misses three of the server's pings is opened again
//! ([`Transport::stream_idle_limit`]). A request that waits for its answer
//! has no limit, as in the page: some take minutes.
//!
//! The client is hyper's pooled one (`hyper-util` legacy, as the server's
//! tests use), with `TCP_NODELAY`; `https://` isn't supported (the server
//! serves plain HTTP; TLS would come from a proxy in front of it).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;

use crate::{
    CookieJar, Origin, Request, StreamResponse, Target, Transport, TransportError, Writes, Writing,
    build,
};

/// The server's streams each send `: ping` every 15 s: three missed.
const STREAM_IDLE: Duration = Duration::from_secs(45);
const CONNECT_LIMIT: Duration = Duration::from_secs(10);

/// A `claudius` server at an `http://` origin. Clones share the connection
/// pool and the cookies.
#[derive(Clone)]
pub struct RemoteTransport {
    client: Client<HttpConnector, Full<Bytes>>,
    origin: Arc<Origin>,
    jar: Arc<CookieJar>,
    writes: Writes,
    /// `Authorization: Bearer` value for a server in token mode.
    bearer: Option<http::HeaderValue>,
}

impl std::fmt::Debug for RemoteTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteTransport")
            .field("origin", &self.origin.serialized)
            .finish_non_exhaustive()
    }
}

impl RemoteTransport {
    /// The server at `base` (`http://127.0.0.1:3100`; a path in it is
    /// ignored: requests are origin-relative).
    pub fn new(base: &str) -> Result<Self, TransportError> {
        let origin = Origin::parse(base)?;
        let mut connector = HttpConnector::new();
        connector.set_nodelay(true);
        connector.set_connect_timeout(Some(CONNECT_LIMIT));
        connector.set_keepalive(Some(Duration::from_secs(15)));
        connector.set_keepalive_interval(Some(Duration::from_secs(5)));
        connector.set_keepalive_retries(Some(3));
        let client = Client::builder(TokioExecutor::new()).build(connector);
        Ok(Self {
            client,
            origin: Arc::new(origin),
            jar: Arc::new(CookieJar::new()),
            writes: Writes::default(),
            bearer: None,
        })
    }

    /// Send `token` as `Authorization: Bearer` on every request (a server in
    /// token mode). Blank leaves requests as they were.
    pub fn with_access_token(mut self, token: Option<&str>) -> Result<Self, TransportError> {
        self.bearer = match token.map(str::trim).filter(|t| !t.is_empty()) {
            None => None,
            Some(t) => {
                let mut v = http::HeaderValue::from_str(&format!("Bearer {t}"))
                    .map_err(|_| TransportError::Invalid("invalid access token".into()))?;
                v.set_sensitive(true);
                Some(v)
            }
        };
        Ok(self)
    }

    /// Use `jar` for the page's cookies.
    pub fn with_cookie_jar(mut self, jar: Arc<CookieJar>) -> Self {
        self.jar = jar;
        self
    }

    /// Count its writes in `writes` (its clones do already).
    pub fn with_writes(mut self, writes: Writes) -> Self {
        self.writes = writes;
        self
    }

    pub fn cookie_jar(&self) -> &Arc<CookieJar> {
        &self.jar
    }

    /// The server's origin (`http://127.0.0.1:3100`).
    pub fn origin(&self) -> &str {
        &self.origin.serialized
    }
}

#[async_trait]
impl Transport for RemoteTransport {
    async fn send(&self, req: Request) -> Result<StreamResponse, TransportError> {
        let _writing = self.writes.begin(&req.method, &req.url);
        let mut req = build(&self.origin, &self.jar, req, Target::Absolute)?.map(Full::new);
        if let Some(bearer) = &self.bearer {
            req.headers_mut()
                .entry(http::header::AUTHORIZATION)
                .or_insert_with(|| bearer.clone());
        }
        let res = self
            .client
            .request(req)
            .await
            .map_err(|e| TransportError::Network(error_chain(&e)))?;
        let (parts, body) = res.into_parts();
        self.jar.store_from(&parts.headers);
        Ok(StreamResponse {
            status: parts.status.as_u16(),
            headers: parts.headers,
            body: Box::pin(body_stream(body)),
        })
    }

    fn writing(&self, method: &str, url: &str) -> Option<Writing> {
        self.writes.begin(method, url)
    }

    fn shared(&self) -> Arc<dyn Transport> {
        Arc::new(self.clone())
    }

    fn stream_idle_limit(&self) -> Option<Duration> {
        Some(STREAM_IDLE)
    }
}

/// hyper's body as data chunks; it ends after an error.
fn body_stream(
    body: Incoming,
) -> impl futures::Stream<Item = Result<Bytes, TransportError>> + Send {
    futures::stream::unfold(Some(body), |body| async move {
        let mut body = body?;
        loop {
            match body.frame().await {
                None => return None,
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        return Some((Ok(data), Some(body)));
                    }
                }
                Some(Err(e)) => {
                    return Some((Err(TransportError::Body(error_chain(&e))), None));
                }
            }
        }
    })
}

/// An error and its sources, `a: b: c`.
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        s.push_str(": ");
        s.push_str(&c.to_string());
        cur = c.source();
    }
    s
}
