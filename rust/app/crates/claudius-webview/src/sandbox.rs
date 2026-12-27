//! The HTML preview pane's sandbox (U06c), as data and pure decisions.
//!
//! The TS shows an HTML file in `<iframe src="/api/workspaces/{id}/files/preview/{rel}"
//! sandbox="allow-scripts allow-same-origin">` (`FilePreview.tsx`, `Markdown.tsx`'s
//! `MarkdownFilePreview`). The native pane is a WKWebView, which paints its page itself;
//! U00's spike validated the policy kept here (ADR "AskUserQuestion HTML preview"):
//!
//! - **Content from the preview route only.** The page is loaded from the pane's own
//!   scheme, `claudius-preview://localhost/{rel}`, whose handler maps every request to
//!   `/api/workspaces/{id}/files/preview/{path}` of the pane's workspace
//!   ([`route_for`]) and fetches it over the chat's transport. Relative assets resolve
//!   against that URL as they do against the route's in the browser.
//! - **Origin `null`, no storage.** Every response carries [`CSP`], whose `sandbox
//!   allow-scripts` is the header form of `<iframe sandbox="allow-scripts">` without
//!   `allow-same-origin`: an opaque origin, so `localStorage` and `indexedDB` throw;
//!   no forms, no popups, no top navigation. The web view's data store is
//!   non-persistent (`incognito`).
//! - **No `fetch` to the app's API.** `connect-src` names only the pane's own scheme,
//!   which serves the preview route of its own workspace and nothing else; the other
//!   fetch directives allow the pane's files, `data:` and `https:` (CDN scripts,
//!   styles, images and fonts, which the iframe loads too) but never `http:` (the
//!   loopback server). No IPC handler is registered and no script is injected, so a
//!   page has no channel to the app.
//! - **No navigation away, no new windows.** [`pane_navigation`] allows only the
//!   pane's own scheme; a link (or a script) navigating anywhere else is denied, and an
//!   `http(s)` / `mailto` target is handed to the app's link routing, which opens it
//!   only through U18c4's `safe_external_url`, at most once a second per pane
//!   ([`may_open`]). `window.open` is denied ([`NewWindow::Deny`]); the CSP sandbox
//!   already refuses it before the handler, as the spike saw. Downloads are refused.
//!
//! Differences from the iframe: the TS's `allow-same-origin` gave the frame the app's
//! origin (its storage and its API); the pane has neither, by the decision. A page that
//! fetches from the network (other than its own folder) gets nothing.

use std::time::{Duration, Instant};

use claudius_core::js_string::{decode_uri_component, encode_uri_component};

/// The pane's custom scheme: its page and every asset the page asks for.
pub const SCHEME: &str = "claudius-preview";

/// The host of every pane URL (WebKit lower-cases hosts, so no ids go there:
/// each pane's handler knows its own workspace).
pub const HOST: &str = "localhost";

/// The policy every response of the pane's scheme is served with.
///
/// `sandbox allow-scripts` gives the page an opaque origin (`origin == "null"`,
/// storage throws) and no forms, popups, modals or top navigation. The fetch
/// directives allow the pane's own files, inline code, `data:` / `blob:` media and
/// `https:` subresources; `connect-src` only the pane's scheme, so no `fetch`, XHR,
/// WebSocket or EventSource reaches the app's server; no frames, objects, workers,
/// form targets or `<base>`.
pub const CSP: &str = concat!(
    "sandbox allow-scripts; ",
    "default-src 'none'; ",
    "script-src 'unsafe-inline' 'unsafe-eval' claudius-preview: https:; ",
    "style-src 'unsafe-inline' claudius-preview: https:; ",
    "img-src claudius-preview: data: blob: https:; ",
    "font-src claudius-preview: data: https:; ",
    "media-src claudius-preview: data: blob: https:; ",
    "connect-src claudius-preview:; ",
    "frame-src 'none'; ",
    "worker-src 'none'; ",
    "object-src 'none'; ",
    "form-action 'none'; ",
    "base-uri 'none'",
);

/// How often a pane may hand a denied navigation to the link routing.
pub const OPEN_INTERVAL: Duration = Duration::from_secs(1);

/// What a `window.open` gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewWindow {
    /// No window, and the URL goes nowhere.
    Deny,
    /// No window; the URL is handed to the app's routing (the in-app browser's
    /// children, U18e).
    Route,
}

/// Every setting the pane's web view is built with, as data: the wry builder is made
/// from this ([`crate::native`]), and the tests assert it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneConfig {
    /// The page: `claudius-preview://localhost/{rel}`.
    pub url: String,
    /// The custom scheme the handler serves.
    pub scheme: &'static str,
    /// The `Content-Security-Policy` of every response.
    pub csp: &'static str,
    /// A non-persistent data store (`WKWebsiteDataStore.nonPersistentDataStore`):
    /// nothing is kept, nothing is shared with another web view.
    pub incognito: bool,
    /// The Web Inspector (wry turns it on in debug builds unless told not to).
    pub devtools: bool,
    /// Zoom by hotkeys or pinch.
    pub hotkeys_zoom: bool,
    /// Swipe back / forward.
    pub back_forward_gestures: bool,
    /// Media playing without a gesture.
    pub autoplay: bool,
    /// Clipboard access for the page (Linux / Windows; macOS always has it).
    pub clipboard: bool,
    /// Whether a download may start.
    pub downloads: bool,
    /// Whether a `window.ipc` handler is registered (the page's channel to the app).
    pub ipc_handler: bool,
    /// Scripts injected into every page.
    pub initialization_scripts: Vec<String>,
    /// What `window.open` gets.
    pub new_windows: NewWindow,
    /// Shown when built: hidden until the element places it.
    pub visible: bool,
}

/// The pane's configuration for a file of the workspace (`rel_path`, relative to the
/// workspace root); `None` when the path can't be a URL (an empty path, a lone
/// surrogate, a `.` / `..` segment).
pub fn pane_config(rel_path: &str) -> Option<PaneConfig> {
    Some(PaneConfig {
        url: pane_url(rel_path)?,
        scheme: SCHEME,
        csp: CSP,
        incognito: true,
        devtools: false,
        hotkeys_zoom: false,
        back_forward_gestures: false,
        autoplay: false,
        clipboard: false,
        downloads: false,
        ipc_handler: false,
        initialization_scripts: Vec::new(),
        new_windows: NewWindow::Deny,
        visible: false,
    })
}

/// `claudius-preview://localhost/{rel}`, each segment of `rel_path` encoded as
/// `encodeURIComponent` does.
pub fn pane_url(rel_path: &str) -> Option<String> {
    let rel = rel_path.trim_start_matches('/');
    if rel.is_empty() {
        return None;
    }
    let mut out = format!("{SCHEME}://{HOST}");
    for segment in rel.split('/') {
        if segment == "." || segment == ".." {
            return None;
        }
        out.push('/');
        out.push_str(&encode_uri_component(segment)?);
    }
    Some(out)
}

/// The preview route a request of the pane maps to: for
/// `claudius-preview://localhost/{path}`, `/api/workspaces/{id}/files/preview/{path}`
/// (the query and fragment dropped). `None` for any other URL, and for a segment
/// that decodes to a `/`, a `\`, `.` or `..` (the route resolves and checks the path
/// itself too: `resolve()` + `startsWith(root + sep)`, a 403 past the root).
pub fn route_for(uri: &str, workspace_id: &str) -> Option<String> {
    let url = url::Url::parse(uri).ok()?;
    if url.scheme() != SCHEME || url.host_str() != Some(HOST) || url.port().is_some() {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let mut route = format!(
        "/api/workspaces/{}/files/preview",
        encode_uri_component(workspace_id)?
    );
    let mut any = false;
    for segment in url.path_segments()? {
        let decoded = decode_uri_component(segment)?;
        if decoded == "." || decoded == ".." || decoded.contains(['/', '\\']) {
            return None;
        }
        route.push('/');
        route.push_str(segment);
        any |= !segment.is_empty();
    }
    any.then_some(route)
}

/// What the preview route answered (over the chat's transport).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Served {
    pub status: u16,
    /// The response's `Content-Type`, if any.
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// The response the pane's scheme gives for what the route answered (`None`: no
/// answer, the transport failed): the status, type and body as served, with [`CSP`],
/// `Cache-Control: no-store` (the route's own) and `Access-Control-Allow-Origin: *`
/// (the page's opaque origin may `fetch` its own folder, and nothing else).
pub fn response(served: Option<Served>) -> wry::http::Response<Vec<u8>> {
    let served = served.unwrap_or_else(|| Served {
        status: 502,
        content_type: Some("text/plain; charset=utf-8".into()),
        body: b"preview unavailable".to_vec(),
    });
    let status = wry::http::StatusCode::from_u16(served.status)
        .unwrap_or(wry::http::StatusCode::BAD_GATEWAY);
    let content_type = served
        .content_type
        .filter(|t| wry::http::HeaderValue::from_str(t).is_ok())
        .unwrap_or_else(|| "application/octet-stream".into());
    wry::http::Response::builder()
        .status(status)
        .header("Content-Type", content_type)
        .header("Content-Security-Policy", CSP)
        .header("Cache-Control", "private, no-store")
        .header("Access-Control-Allow-Origin", "*")
        .header("X-Content-Type-Options", "nosniff")
        .body(served.body)
        .unwrap_or_else(|_| {
            let mut fallback = wry::http::Response::new(Vec::new());
            *fallback.status_mut() = wry::http::StatusCode::BAD_GATEWAY;
            fallback
        })
}

/// What the navigation handler decides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Nav {
    Allow,
    /// Denied; `open` is a URL to hand to the app's link routing (an `http(s)` or
    /// `mailto` one, U18c4's allowlist), else nothing happens.
    Deny {
        open: Option<String>,
    },
}

/// The pane's navigation policy: its own scheme on its own host loads (the page, a
/// relative link to a sibling file); anything else is denied. A denied `http:`,
/// `https:` or `mailto:` target goes on to the link routing (the decision's "links go
/// through `safe_external_url`"); `file:`, `javascript:`, `data:`, `about:` and custom
/// schemes go nowhere.
pub fn pane_navigation(url: &str) -> Nav {
    if url::Url::parse(url)
        .is_ok_and(|u| u.scheme() == SCHEME && u.host_str() == Some(HOST) && u.port().is_none())
    {
        return Nav::Allow;
    }
    Nav::Deny {
        open: claudius_context_menu::safe_external_url(url).then(|| url.to_owned()),
    }
}

/// Whether a pane that last handed a URL on at `last` may hand another at `now`: a
/// page that navigates in a loop opens one page a second, not hundreds.
pub fn may_open(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= OPEN_INTERVAL)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The decision's sandbox, setting by setting (U06c).
    #[test]
    fn the_panes_config_is_the_sandbox() {
        let config = pane_config("site/index.html").unwrap();
        assert_eq!(
            config,
            PaneConfig {
                url: "claudius-preview://localhost/site/index.html".into(),
                scheme: "claudius-preview",
                csp: CSP,
                incognito: true,
                devtools: false,
                hotkeys_zoom: false,
                back_forward_gestures: false,
                autoplay: false,
                clipboard: false,
                downloads: false,
                ipc_handler: false,
                initialization_scripts: Vec::new(),
                new_windows: NewWindow::Deny,
                visible: false,
            }
        );
        // The CSP: an opaque origin with scripts on (no `allow-same-origin`, no
        // `allow-top-navigation`, `allow-popups`, `allow-forms`, `allow-modals`).
        let directives: Vec<&str> = CSP.split("; ").collect();
        assert_eq!(directives[0], "sandbox allow-scripts");
        assert!(!CSP.contains("allow-same-origin"));
        assert!(!CSP.contains("allow-top-navigation"));
        assert!(!CSP.contains("allow-popups"));
        assert!(!CSP.contains("allow-forms"));
        assert!(directives.contains(&"default-src 'none'"));
        // `fetch` reaches only the pane's own scheme: never `http:` (the loopback
        // server), `https:` (a remote backend) or a wildcard.
        assert!(directives.contains(&"connect-src claudius-preview:"));
        for d in &directives {
            assert!(!d.contains('*'), "{d}");
            assert!(!d.split(' ').any(|s| s == "http:"), "{d}");
            assert!(!d.contains("'self'"), "{d}");
            assert!(!d.contains("localhost") && !d.contains("127.0.0.1"), "{d}");
        }
        for frame in [
            "frame-src 'none'",
            "object-src 'none'",
            "form-action 'none'",
        ] {
            assert!(directives.contains(&frame), "{frame}");
        }
    }

    #[test]
    fn pane_urls_encode_each_segment() {
        assert_eq!(
            pane_url("docs/caf\u{e9} page.html").as_deref(),
            Some("claudius-preview://localhost/docs/caf%C3%A9%20page.html")
        );
        assert_eq!(
            pane_url("/a#b?.html").as_deref(),
            Some("claudius-preview://localhost/a%23b%3F.html")
        );
        assert_eq!(pane_url(""), None);
        assert_eq!(pane_url("/"), None);
        assert_eq!(pane_url("../secret.html"), None);
        assert_eq!(pane_url("a/./b.html"), None);
    }

    /// Every request maps under the pane's workspace's preview route, and only there:
    /// a script can't reach another route of the app through the pane's scheme.
    #[test]
    fn requests_map_to_the_preview_route_only() {
        let route = |uri: &str| route_for(uri, "ws1");
        assert_eq!(
            route("claudius-preview://localhost/site/index.html").as_deref(),
            Some("/api/workspaces/ws1/files/preview/site/index.html")
        );
        // A relative asset, resolved by the page's URL.
        assert_eq!(
            route("claudius-preview://localhost/site/css/a%20b.css?v=2#x").as_deref(),
            Some("/api/workspaces/ws1/files/preview/site/css/a%20b.css")
        );
        // Dot segments resolve at the root and stay under the route.
        assert_eq!(
            route("claudius-preview://localhost/site/../../../api/sessions").as_deref(),
            Some("/api/workspaces/ws1/files/preview/api/sessions")
        );
        assert_eq!(
            route("claudius-preview://localhost/%2e%2e/%2E%2E/etc/passwd").as_deref(),
            Some("/api/workspaces/ws1/files/preview/etc/passwd")
        );
        // An encoded separator would become `..` / `/` at the route.
        for uri in [
            "claudius-preview://localhost/a%2F..%2F..%2Fsecret",
            "claudius-preview://localhost/a%5C..%5Csecret",
            "claudius-preview://localhost/%E0%A4%A",
        ] {
            assert_eq!(route(uri), None, "{uri}");
        }
        // Anything but the pane's scheme on its host: no route at all.
        for uri in [
            "http://127.0.0.1:3000/api/sessions",
            "https://example.com/a.html",
            "file:///etc/passwd",
            "claudius-preview://evil/a.html",
            "claudius-preview://localhost:8080/a.html",
            "claudius-preview://user@localhost/a.html",
            "claudius-preview://localhost/",
            "claudius-preview:a.html",
            "not a url",
        ] {
            assert_eq!(route(uri), None, "{uri}");
        }
        // The workspace id is a path segment of its own.
        assert_eq!(
            route_for("claudius-preview://localhost/a.html", "w/../x").as_deref(),
            Some("/api/workspaces/w%2F..%2Fx/files/preview/a.html")
        );
    }

    #[test]
    fn responses_carry_the_policy() {
        let res = response(Some(Served {
            status: 200,
            content_type: Some("text/html; charset=utf-8".into()),
            body: b"<p>hi</p>".to_vec(),
        }));
        assert_eq!(res.status(), 200);
        let header = |res: &wry::http::Response<Vec<u8>>, name: &str| {
            res.headers()
                .get(name)
                .map(|v| v.to_str().unwrap().to_owned())
        };
        assert_eq!(
            header(&res, "content-type").as_deref(),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(
            header(&res, "content-security-policy").as_deref(),
            Some(CSP)
        );
        assert_eq!(
            header(&res, "cache-control").as_deref(),
            Some("private, no-store")
        );
        assert_eq!(res.body(), b"<p>hi</p>");
        // The route's own errors pass through, policy and all.
        let res = response(Some(Served {
            status: 403,
            content_type: None,
            body: b"path escapes workspace root".to_vec(),
        }));
        assert_eq!(res.status(), 403);
        assert_eq!(
            header(&res, "content-type").as_deref(),
            Some("application/octet-stream")
        );
        assert_eq!(
            header(&res, "content-security-policy").as_deref(),
            Some(CSP)
        );
        // No answer: a 502 with the policy.
        let res = response(None);
        assert_eq!(res.status(), 502);
        assert_eq!(res.body(), b"preview unavailable");
        assert_eq!(
            header(&res, "content-security-policy").as_deref(),
            Some(CSP)
        );
        // A bad status or type from the transport doesn't fail the response.
        let res = response(Some(Served {
            status: 42,
            content_type: Some("text/html\n".into()),
            body: Vec::new(),
        }));
        assert_eq!(res.status(), 502);
        assert_eq!(
            header(&res, "content-type").as_deref(),
            Some("application/octet-stream")
        );
    }

    /// The navigation handler's decisions, against local pages and the app's own
    /// server (the live check, a link click in a real web view, is the owner's).
    #[test]
    fn navigation_stays_in_the_pane() {
        assert_eq!(
            pane_navigation("claudius-preview://localhost/site/index.html"),
            Nav::Allow
        );
        assert_eq!(
            pane_navigation("claudius-preview://localhost/site/other.html#top"),
            Nav::Allow
        );
        // The app's server, local files and anything a scheme handler would run.
        for url in [
            "file:///Users/me/Projects/site/index.html",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "about:blank",
            "about:srcdoc",
            "blob:claudius-preview://localhost/uuid",
            "vscode://file/tmp/a.ts",
            "claudius://session/abc",
            "claudius-preview://evil/a.html",
            "claudius-preview://localhost:3000/a.html",
            "",
        ] {
            assert_eq!(pane_navigation(url), Nav::Deny { open: None }, "{url}");
        }
        // A web or mail link leaves the pane through the link routing.
        for url in [
            "https://example.com/docs",
            "http://localhost:3000/api/sessions",
            "mailto:hi@example.com",
            "HTTPS://EXAMPLE.COM/",
        ] {
            assert_eq!(
                pane_navigation(url),
                Nav::Deny {
                    open: Some(url.to_owned())
                },
                "{url}"
            );
        }
    }

    #[test]
    fn a_pane_opens_at_most_one_link_a_second() {
        let t0 = Instant::now();
        assert!(may_open(None, t0));
        assert!(!may_open(Some(t0), t0));
        assert!(!may_open(Some(t0), t0 + Duration::from_millis(999)));
        assert!(may_open(Some(t0), t0 + OPEN_INTERVAL));
        // A clock that went backwards never opens early.
        assert!(!may_open(Some(t0 + OPEN_INTERVAL), t0));
    }
}
