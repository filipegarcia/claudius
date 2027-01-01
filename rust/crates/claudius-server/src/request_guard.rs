//! Who may talk to this server: the check that runs before every route
//! (U02e). The Rust mirror of `lib/server/request-guard.ts` (applied by
//! `proxy.ts`); keep the two in sync — same env var, cookie name, cookie
//! derivation and rules, so one login works against either server.
//!
//! The server drives Claude Code with filesystem and shell access and has no
//! login, so three things must not reach it:
//!
//! 1. **Cross-site requests** — a page on another site POSTing to `/api`
//!    (a `text/plain` body skips the CORS preflight).
//! 2. **DNS rebinding** — a page re-pointing its own hostname at 127.0.0.1 so
//!    the browser lets it read responses; only `Host` still names it.
//! 3. **Other machines**, when bound beyond loopback.
//!
//! Rules, in order:
//!
//! - **Token mode** ([`TOKEN_ENV`] / `--token`, 16+ chars): every request
//!   carries the token as `Authorization: Bearer` or the [`ACCESS_COOKIE`]
//!   cookie, which a one-time `GET …?token=<token>` sets (303 to the same URL
//!   without it). `Host` isn't trusted here: a LAN client can send
//!   `Host: localhost`. `main` refuses a non-loopback `--host` without a token,
//!   so token mode is the only way off this machine.
//! - **Local mode** (no token): `Host` must be loopback, and so must every
//!   client and host a proxy names in front ([`names_another_machine`]).
//! - **Both, `/api` only:** refuse `Sec-Fetch-Site: cross-site`, `Origin:
//!   null`, or an `Origin` whose hostname is neither loopback nor the
//!   addressed host (`X-Forwarded-Host` when behind a front door, else `Host`).
//!   Requests without either header (the native client's GETs, curl) pass;
//!   pages stay reachable from links.
//!
//! A refused request ends its connection; any other marks the connection's
//! first request as come ([`crate::finish::Listener`]).
//!
//! Origins compare by hostname, not host:port (previews and the Electron
//! proxy use other ports). The in-process transport sends `Host: localhost`
//! and never runs in token mode, so the desktop app is unaffected.

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Version, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::AppState;
use crate::finish::Accepted;

pub const TOKEN_ENV: &str = "CLAUDIUS_ACCESS_TOKEN";
pub const ACCESS_COOKIE: &str = "claudius.access";
pub const TOKEN_QUERY_PARAM: &str = "token";
/// Shorter tokens are refused (`main`) or ignored ([`configured_token`]).
pub const MIN_TOKEN_LENGTH: usize = 16;

/// The token from a raw setting: trimmed, or `None` when unset, blank or too
/// short (TS `configuredAccessToken`; lengths in chars, as JS `length` is
/// for the ASCII tokens anyone would use).
pub fn configured_token(raw: Option<&str>) -> Option<String> {
    let t = raw?.trim();
    (t.chars().count() >= MIN_TOKEN_LENGTH).then(|| t.to_owned())
}

/// Hostname part of a `Host` value (`[::1]:3000` → `[::1]`), lowercased.
pub fn hostname_of(host: &str) -> Option<String> {
    let h = host.trim().to_ascii_lowercase();
    if h.is_empty() {
        return None;
    }
    if h.starts_with('[') {
        let end = h.find(']')?;
        return Some(h[..=end].to_owned());
    }
    Some(match h.rfind(':') {
        Some(i) => h[..i].to_owned(),
        None => h,
    })
}

/// `localhost`, `*.localhost` (browsers pin it to loopback), 127.0.0.0/8, or
/// `[::1]`.
pub fn is_loopback_hostname(hostname: &str) -> bool {
    let h = hostname.to_ascii_lowercase();
    let h = h.strip_suffix('.').unwrap_or(&h);
    if h == "localhost" || h.ends_with(".localhost") || h == "[::1]" || h == "::1" {
        return true;
    }
    let parts: Vec<&str> = h.split('.').collect();
    parts.len() == 4
        && parts[0] == "127"
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The value the access cookie holds: derived from the token, so a copied
/// cookie doesn't reveal the token itself. Same derivation as TS.
pub fn access_cookie_value(token: &str) -> String {
    let digest = Sha256::digest(format!("claudius.access:{token}").as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Constant-time equality: compare equal-length digests without
/// short-circuiting.
fn safe_eq(a: &str, b: &str) -> bool {
    let (da, db) = (Sha256::digest(a.as_bytes()), Sha256::digest(b.as_bytes()));
    da.iter()
        .zip(db.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DenyCode {
    TokenRequired,
    LanNeedsToken,
    CrossSite,
}

impl DenyCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            DenyCode::TokenRequired => "token-required",
            DenyCode::LanNeedsToken => "lan-needs-token",
            DenyCode::CrossSite => "cross-site",
        }
    }

    fn status(&self) -> StatusCode {
        match self {
            DenyCode::TokenRequired => StatusCode::UNAUTHORIZED,
            _ => StatusCode::FORBIDDEN,
        }
    }

    pub fn message(&self) -> &'static str {
        match self {
            DenyCode::LanNeedsToken => {
                "Claudius only answers requests addressed to this computer (localhost / 127.0.0.1). \
                 To use it from another device, set CLAUDIUS_ACCESS_TOKEN (16+ characters) and open \
                 http://<this-computer>:<port>/?token=<your token> once on that device."
            }
            DenyCode::TokenRequired => {
                "This Claudius server requires an access token. Open any page once with ?token=<token> \
                 (the link `make up` prints), or send Authorization: Bearer <token>."
            }
            DenyCode::CrossSite => {
                "Cross-site request refused: Claudius' API only accepts requests from its own pages."
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// A valid `?token=` on a GET/HEAD: set the cookie, redirect without it.
    Login {
        cookie_value: String,
    },
    Deny(DenyCode),
}

/// The request facts the rules look at.
#[derive(Debug, Default, Clone)]
pub struct Facts<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub host: Option<&'a str>,
    /// `X-Forwarded-Host`, set by a front door that rewrites `Host`.
    pub forwarded_host: Option<&'a str>,
    /// [`names_another_machine`].
    pub from_afar: bool,
    pub origin: Option<&'a str>,
    pub sec_fetch_site: Option<&'a str>,
    pub authorization: Option<&'a str>,
    pub cookie: Option<&'a str>,
    pub query_token: Option<&'a str>,
}

fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

fn origin_hostname(origin: &str) -> Option<String> {
    let uri: axum::http::Uri = origin.parse().ok()?;
    uri.scheme()?;
    uri.host().map(|h| h.to_ascii_lowercase())
}

fn is_cross_site(f: &Facts) -> bool {
    if f.sec_fetch_site
        .is_some_and(|s| s.eq_ignore_ascii_case("cross-site"))
    {
        return true;
    }
    let Some(origin) = f.origin else { return false };
    if origin == "null" {
        return true;
    }
    let Some(oh) = origin_hostname(origin) else {
        return true;
    };
    if is_loopback_hostname(&oh) {
        return false;
    }
    // Compare against the host the browser addressed: a front door's
    // X-Forwarded-Host when there is one (as Next's own Server Action origin
    // check does). A cross-site page can't add that header without a CORS
    // preflight, which this guard refuses; a DNS-rebinding page is already
    // stopped by the plain Host check in `decide`.
    let addressed = f
        .forwarded_host
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(f.host);
    addressed.and_then(hostname_of).as_deref() != Some(oh.as_str())
}

fn cookie_value<'a>(cookie_header: Option<&'a str>, name: &str) -> Option<&'a str> {
    cookie_header?.split(';').find_map(|part| {
        let (k, v) = part.split_once('=')?;
        (k.trim() == name).then(|| v.trim())
    })
}

fn bearer(authorization: Option<&str>) -> Option<&str> {
    let a = authorization?.trim();
    let (scheme, rest) = a.split_once(char::is_whitespace)?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let t = rest.trim();
    (!t.is_empty() && !t.contains(char::is_whitespace)).then_some(t)
}

pub fn decide(f: &Facts, token: Option<&str>) -> Decision {
    if let Some(token) = token {
        if let Some(q) = f.query_token {
            let read =
                f.method.eq_ignore_ascii_case("GET") || f.method.eq_ignore_ascii_case("HEAD");
            if read && safe_eq(q, token) {
                return Decision::Login {
                    cookie_value: access_cookie_value(token),
                };
            }
            return Decision::Deny(DenyCode::TokenRequired);
        }
        let authed = bearer(f.authorization).is_some_and(|b| safe_eq(b, token))
            || cookie_value(f.cookie, ACCESS_COOKIE)
                .is_some_and(|c| safe_eq(c, &access_cookie_value(token)));
        if !authed {
            return Decision::Deny(DenyCode::TokenRequired);
        }
    } else if !f
        .host
        .and_then(hostname_of)
        .is_some_and(|h| is_loopback_hostname(&h))
        || f.from_afar
    {
        return Decision::Deny(DenyCode::LanNeedsToken);
    }
    if is_api_path(f.path) && is_cross_site(f) {
        return Decision::Deny(DenyCode::CrossSite);
    }
    Decision::Allow
}

/// `127.0.0.1:80`, `[::1]:80`, `::1`, `::ffff:127.0.0.1` or a loopback name.
fn is_this_machine(node: &str) -> bool {
    let bare = node
        .strip_prefix('[')
        .and_then(|n| n.split(']').next())
        .unwrap_or(node);
    if let Ok(ip) = bare.parse::<std::net::IpAddr>() {
        return ip.to_canonical().is_loopback();
    }
    hostname_of(node).is_some_and(|h| is_loopback_hostname(&h))
}

/// Whether a proxy's headers (`X-Forwarded-Host`, `X-Forwarded-For`,
/// `X-Real-IP`, `Forwarded`) name a client or a host that isn't this machine.
/// A proxy that adds none of them can't be told from a local client.
pub fn names_another_machine(h: &HeaderMap) -> bool {
    let other = |node: &str| {
        let node = node.trim().trim_matches('"').trim();
        !node.is_empty() && !is_this_machine(node)
    };
    let any = |name: &str, test: &dyn Fn(&str) -> bool| {
        h.get_all(name)
            .iter()
            .any(|v| v.to_str().map_or(true, |v| v.split(',').any(test)))
    };
    ["x-forwarded-host", "x-forwarded-for", "x-real-ip"]
        .iter()
        .any(|name| any(name, &other))
        || any("forwarded", &|element| {
            element.split(';').any(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or(("", ""));
                let key = key.trim().to_ascii_lowercase();
                matches!(key.as_str(), "for" | "host") && other(value)
            })
        })
}

fn header_str<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

/// `token`'s value in a query string (`application/x-www-form-urlencoded`).
fn query_param(query: Option<&str>, name: &str) -> Option<String> {
    query?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (form_decode(k) == name).then(|| form_decode(v))
    })
}

fn form_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => match (
                bytes.get(i + 1).and_then(|&b| hex(b)),
                bytes.get(i + 2).and_then(|&b| hex(b)),
            ) {
                (Some(hi), Some(lo)) => {
                    out.push(hi << 4 | lo);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The URL to redirect to after a login: the same path and query minus every
/// `token` parameter.
fn without_token(path: &str, query: Option<&str>) -> String {
    let kept: Vec<&str> = query
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
        .filter(|p| form_decode(p.split_once('=').map_or(p, |(k, _)| k)) != TOKEN_QUERY_PARAM)
        .collect();
    if kept.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{}", kept.join("&"))
    }
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn denied(path: &str, code: DenyCode) -> Response {
    if is_api_path(path) {
        return (
            code.status(),
            axum::Json(json!({"error": code.message(), "code": code.as_str()})),
        )
            .into_response();
    }
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Claudius</title>\n\
         <body style=\"font:15px/1.5 system-ui;max-width:40rem;margin:4rem auto;padding:0 1rem;color:#ddd;background:#0a0a0a\">\n\
         <h1 style=\"font-size:1.2rem\">Claudius isn't reachable from here</h1><p>{}</p></body>",
        escape_html(code.message())
    );
    (
        code.status(),
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

/// The axum middleware: [`decide`] on the request, then answer or pass on.
pub async fn layer(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let token = state.access_token.as_deref();
    let uri = req.uri().clone();
    let path = uri.path();
    let query_token = token.and_then(|_| query_param(uri.query(), TOKEN_QUERY_PARAM));
    let h = req.headers();
    let facts = Facts {
        method: req.method().as_str(),
        path,
        host: header_str(h, "host"),
        forwarded_host: header_str(h, "x-forwarded-host"),
        from_afar: token.is_none() && names_another_machine(h),
        origin: header_str(h, "origin"),
        sec_fetch_site: header_str(h, "sec-fetch-site"),
        authorization: header_str(h, "authorization"),
        cookie: header_str(h, "cookie"),
        query_token: query_token.as_deref(),
    };
    let decision = decide(&facts, token);
    if !matches!(decision, Decision::Deny(_))
        && let Some(ConnectInfo(first)) = req.extensions().get::<ConnectInfo<Accepted>>()
    {
        first.mark();
    }
    match decision {
        Decision::Allow => next.run(req).await,
        Decision::Deny(code) => {
            let mut res = denied(path, code);
            // HTTP/2 has no such header.
            if req.version() < Version::HTTP_2 {
                let close = HeaderValue::from_static("close");
                res.headers_mut().insert(header::CONNECTION, close);
            }
            res
        }
        Decision::Login { cookie_value } => {
            let secure = uri.scheme_str() == Some("https")
                || header_str(h, "x-forwarded-proto")
                    .and_then(|v| v.split(',').next())
                    .is_some_and(|p| p.trim().eq_ignore_ascii_case("https"));
            let cookie = format!(
                "{ACCESS_COOKIE}={cookie_value}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax{}",
                60 * 60 * 24 * 365,
                if secure { "; Secure" } else { "" }
            );
            let location = without_token(path, uri.query());
            let mut res = StatusCode::SEE_OTHER.into_response();
            let hs = res.headers_mut();
            if let Ok(v) = HeaderValue::from_str(&location) {
                hs.insert(header::LOCATION, v);
            }
            if let Ok(v) = HeaderValue::from_str(&cookie) {
                hs.insert(header::SET_COOKIE, v);
            }
            hs.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            res
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "test-token-xxxxxxxxxxxxxxxxxxxxx";

    fn facts<'a>() -> Facts<'a> {
        Facts {
            method: "GET",
            path: "/api/workspaces",
            host: Some("localhost:3100"),
            ..Facts::default()
        }
    }

    #[test]
    fn hostnames() {
        assert_eq!(hostname_of("localhost:3100").as_deref(), Some("localhost"));
        assert_eq!(hostname_of("[::1]:3100").as_deref(), Some("[::1]"));
        assert_eq!(hostname_of("Example.COM").as_deref(), Some("example.com"));
        for h in [
            "localhost",
            "a.localhost",
            "127.0.0.1",
            "127.9.9.9",
            "[::1]",
            "LOCALHOST.",
        ] {
            assert!(is_loopback_hostname(h), "{h}");
        }
        for h in [
            "192.168.0.5",
            "0.0.0.0",
            "evil.example",
            "localhost.evil.example",
            "128.0.0.1",
            "127.0.0.1.evil",
            "",
        ] {
            assert!(!is_loopback_hostname(h), "{h}");
        }
    }

    #[test]
    fn configured() {
        assert_eq!(configured_token(None), None);
        assert_eq!(configured_token(Some("   ")), None);
        assert_eq!(configured_token(Some("short")), None);
        assert_eq!(
            configured_token(Some(&format!(" {TOKEN} "))).as_deref(),
            Some(TOKEN)
        );
    }

    #[test]
    fn cookie_matches_ts_derivation() {
        // `accessCookieValue("abc")` in lib/server/request-guard.ts, so a login
        // against either server is honoured by the other.
        assert_eq!(
            access_cookie_value("abc"),
            "4f7c94d54aaa003ec72d9f58fa5c414e82e0147b7ae87d38578f0fba91621b58"
        );
    }

    #[test]
    fn local_mode() {
        assert_eq!(decide(&facts(), None), Decision::Allow);
        let rebind = Facts {
            host: Some("evil.example:3100"),
            origin: Some("http://evil.example:3100"),
            ..facts()
        };
        assert_eq!(
            decide(&rebind, None),
            Decision::Deny(DenyCode::LanNeedsToken)
        );
        let lan = Facts {
            host: Some("192.168.0.185:3100"),
            path: "/",
            ..facts()
        };
        assert_eq!(decide(&lan, None), Decision::Deny(DenyCode::LanNeedsToken));
        let no_host = Facts {
            host: None,
            ..facts()
        };
        assert_eq!(
            decide(&no_host, None),
            Decision::Deny(DenyCode::LanNeedsToken)
        );
        let other_port = Facts {
            origin: Some("https://127.0.0.1:52000"),
            sec_fetch_site: Some("same-site"),
            ..facts()
        };
        assert_eq!(decide(&other_port, None), Decision::Allow);
        assert_eq!(
            decide(
                &Facts {
                    query_token: Some("x"),
                    ..facts()
                },
                None
            ),
            Decision::Allow
        );
    }

    #[test]
    fn cross_site_api_only() {
        for f in [
            Facts {
                method: "POST",
                sec_fetch_site: Some("cross-site"),
                ..facts()
            },
            Facts {
                method: "POST",
                origin: Some("https://evil.example"),
                ..facts()
            },
            Facts {
                method: "POST",
                origin: Some("null"),
                ..facts()
            },
            Facts {
                method: "POST",
                origin: Some("not a url"),
                ..facts()
            },
            Facts {
                path: "/api",
                sec_fetch_site: Some("cross-site"),
                ..facts()
            },
        ] {
            assert_eq!(
                decide(&f, None),
                Decision::Deny(DenyCode::CrossSite),
                "{f:?}"
            );
        }
        let page = Facts {
            path: "/wks_0123456789ab/git",
            sec_fetch_site: Some("cross-site"),
            ..facts()
        };
        assert_eq!(decide(&page, None), Decision::Allow);
    }

    #[test]
    fn forwarded_host_for_origin_check() {
        let bearer = format!("Bearer {TOKEN}");
        let token = Some(TOKEN);
        let via_proxy = Facts {
            authorization: Some(&bearer),
            method: "POST",
            host: Some("127.0.0.1:3100"),
            forwarded_host: Some("192.168.0.185:3100"),
            origin: Some("http://192.168.0.185:3100"),
            sec_fetch_site: Some("same-origin"),
            ..facts()
        };
        assert_eq!(decide(&via_proxy, token), Decision::Allow);
        // Comma-separated proxy chain: first entry is the addressed host.
        assert_eq!(
            decide(
                &Facts {
                    forwarded_host: Some("192.168.0.185:3100, 10.0.0.1"),
                    ..via_proxy.clone()
                },
                token
            ),
            Decision::Allow
        );
        // Foreign Origin is still refused.
        assert_eq!(
            decide(
                &Facts {
                    origin: Some("https://evil.example"),
                    ..via_proxy.clone()
                },
                token
            ),
            Decision::Deny(DenyCode::CrossSite)
        );
        // Without X-Forwarded-Host the same Origin is cross-site.
        assert_eq!(
            decide(
                &Facts {
                    forwarded_host: None,
                    ..via_proxy.clone()
                },
                token
            ),
            Decision::Deny(DenyCode::CrossSite)
        );
        // Empty / blank / leading-comma X-Forwarded-Host falls back to Host.
        for blank in ["", "   ", ", 10.0.0.1"] {
            assert_eq!(
                decide(
                    &Facts {
                        forwarded_host: Some(blank),
                        ..via_proxy.clone()
                    },
                    token
                ),
                Decision::Deny(DenyCode::CrossSite),
                "blank={blank:?}"
            );
        }
        // DNS rebinding is still stopped by the plain Host check even if
        // X-Forwarded-Host claims localhost.
        assert_eq!(
            decide(
                &Facts {
                    host: Some("evil.example:3100"),
                    forwarded_host: Some("localhost:3100"),
                    origin: Some("http://evil.example:3100"),
                    ..facts()
                },
                None
            ),
            Decision::Deny(DenyCode::LanNeedsToken)
        );
        // Token mode behind a front door rewriting Host to loopback.
        let cookie = format!("{ACCESS_COOKIE}={}", access_cookie_value(TOKEN));
        assert_eq!(
            decide(
                &Facts {
                    authorization: None,
                    cookie: Some(&cookie),
                    ..via_proxy
                },
                Some(TOKEN)
            ),
            Decision::Allow
        );
    }

    #[test]
    fn a_proxy_for_other_machines_needs_a_token() {
        let named = |name: &'static str, value: &str| {
            let mut h = HeaderMap::new();
            h.append(name, HeaderValue::from_str(value).unwrap());
            names_another_machine(&h)
        };
        for (name, value) in [
            ("x-forwarded-host", "claudius.example"),
            ("x-forwarded-host", "localhost:3000, claudius.example"),
            ("x-forwarded-for", "192.168.0.7"),
            ("x-forwarded-for", "127.0.0.1, 2001:db8::7"),
            ("x-real-ip", "192.168.0.7"),
            ("forwarded", "proto=http;For=\"[2001:db8::7]:4711\""),
            ("forwarded", "for=127.0.0.1;host=claudius.example"),
            ("forwarded", "for=127.0.0.1, for=unknown"),
        ] {
            assert!(named(name, value), "{name}: {value}");
        }
        for (name, value) in [
            ("x-forwarded-host", "localhost:3000"),
            ("x-forwarded-host", "app.localhost, "),
            ("x-forwarded-for", "127.0.0.1, ::1, ::ffff:127.0.0.1"),
            ("x-forwarded-for", "127.0.0.1:5000, [::1]:5000"),
            (
                "forwarded",
                "for=\"[::1]:4711\";host=localhost:3000;by=10.0.0.1",
            ),
            ("x-forwarded-proto", "https"),
        ] {
            assert!(!named(name, value), "{name}: {value}");
        }
        let afar = Facts {
            from_afar: true,
            ..facts()
        };
        for path in ["/", "/api/workspaces"] {
            let f = Facts {
                path,
                ..afar.clone()
            };
            assert_eq!(decide(&f, None), Decision::Deny(DenyCode::LanNeedsToken));
        }
        let bearer = format!("Bearer {TOKEN}");
        let f = Facts {
            authorization: Some(&bearer),
            ..afar
        };
        assert_eq!(decide(&f, Some(TOKEN)), Decision::Allow);
    }

    #[test]
    fn token_mode() {
        let t = Some(TOKEN);
        assert_eq!(decide(&facts(), t), Decision::Deny(DenyCode::TokenRequired));
        let bearer = format!("Bearer {TOKEN}");
        assert_eq!(
            decide(
                &Facts {
                    authorization: Some(&bearer),
                    ..facts()
                },
                t
            ),
            Decision::Allow
        );
        let cookie = format!("a=1; {ACCESS_COOKIE}={}; b=2", access_cookie_value(TOKEN));
        let lan = Facts {
            host: Some("192.168.0.185:3100"),
            cookie: Some(&cookie),
            ..facts()
        };
        assert_eq!(decide(&lan, t), Decision::Allow);
        let raw = format!("{ACCESS_COOKIE}={TOKEN}");
        assert_eq!(
            decide(
                &Facts {
                    cookie: Some(&raw),
                    ..facts()
                },
                t
            ),
            Decision::Deny(DenyCode::TokenRequired)
        );
        assert_eq!(
            decide(
                &Facts {
                    query_token: Some(TOKEN),
                    path: "/",
                    ..facts()
                },
                t
            ),
            Decision::Login {
                cookie_value: access_cookie_value(TOKEN)
            }
        );
        assert_eq!(
            decide(
                &Facts {
                    method: "POST",
                    query_token: Some(TOKEN),
                    ..facts()
                },
                t
            ),
            Decision::Deny(DenyCode::TokenRequired)
        );
        let xs = Facts {
            method: "POST",
            cookie: Some(&cookie),
            origin: Some("https://evil.example"),
            ..facts()
        };
        assert_eq!(decide(&xs, t), Decision::Deny(DenyCode::CrossSite));
    }

    #[test]
    fn query_and_redirect() {
        assert_eq!(
            query_param(Some("a=1&token=x%2By&b"), "token").as_deref(),
            Some("x+y")
        );
        assert_eq!(query_param(Some("a=1"), "token"), None);
        assert_eq!(query_param(Some("token=%"), "token").as_deref(), Some("%"));
        assert_eq!(
            query_param(Some("token=%e2%9c%93%zz"), "token").as_deref(),
            Some("✓%zz")
        );
        assert_eq!(without_token("/p", Some("x=1&token=abc&y=2")), "/p?x=1&y=2");
        assert_eq!(without_token("/p", Some("token=abc")), "/p");
        assert_eq!(without_token("/", None), "/");
    }
}
