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
//! - **No `fetch` at all.** `connect-src 'none'`: no script reads a file of the
//!   workspace, nor calls the app's API. The page's own files still load as what they
//!   are (scripts, styles, images, fonts, media), and only scripts and fonts carry the
//!   CORS header an opaque origin needs to use them ([`needs_cors`]), so no other file
//!   can be read back through one of those. No IPC handler is registered and no script
//!   is injected, so a page has no channel to the app.
//! - **Nothing from the web until the user says so** (GF459). The policy names no
//!   remote host. A page that asks for something over `https:` ([`asks_for_remote`])
//!   gets a "Load remote content" button beside its frame, which loads the page again
//!   under [`CSP_REMOTE`]: `https:` scripts, styles, images, fonts and media, still no
//!   `fetch`. `http:` never loads. On macOS the web view adds guards of its own
//!   ([`crate::native`], [`BLOCK_REMOTE_RULES`]).
//! - **No hidden files.** [`route_for`] refuses a path with a name starting with a dot
//!   (`.env`, `.git/config`), except the folders the page itself is in. The app's
//!   server closure refuses a file whose real path leaves the workspace.
//! - **No navigation away, no new windows.** [`pane_navigation`] allows only the
//!   pane's own scheme; a link navigating anywhere else is denied, and an `http(s)` /
//!   `mailto` target is handed to the app's link routing, which opens it only through
//!   U18c4's `safe_external_url`, and only right after the user clicked in the page
//!   ([`Gesture`], one link a click): a page can't open the browser by itself. The web
//!   view's own "link activated" says nothing here, a script's `click()` reports it too.
//!   `window.open` is denied ([`NewWindow::Deny`]); the CSP sandbox already refuses it
//!   before the handler, as the spike saw. Downloads are refused.
//!
//! Differences from the iframe: the TS's `allow-same-origin` gave the frame the app's
//! origin (its storage and its API); the pane has neither, by the decision. A page that
//! fetches (its own folder included) gets nothing.

use std::time::{Duration, Instant};

use claudius_core::js_string::{decode_uri_component, encode_uri_component};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

/// The pane's custom scheme: its page and every asset the page asks for.
pub const SCHEME: &str = "claudius-preview";

/// The host of every pane URL (WebKit lower-cases hosts, so no ids go there:
/// each pane's handler knows its own workspace).
pub const HOST: &str = "localhost";

/// The policy every response of the pane's scheme is served with, until the user loads
/// the preview's remote content ([`CSP_REMOTE`]).
///
/// `sandbox allow-scripts` gives the page an opaque origin (`origin == "null"`,
/// storage throws) and no forms, popups, modals or top navigation. The fetch
/// directives allow the pane's own files, inline code and `data:` / `blob:` media;
/// `connect-src 'none'`, so no `fetch`, XHR, WebSocket or EventSource reaches
/// anything, the pane's own files included; no frames, objects, workers, form targets
/// or `<base>`.
pub const CSP: &str = concat!(
    "sandbox allow-scripts; ",
    "default-src 'none'; ",
    "script-src 'unsafe-inline' 'unsafe-eval' claudius-preview:; ",
    "style-src 'unsafe-inline' claudius-preview:; ",
    "img-src claudius-preview: data: blob:; ",
    "font-src claudius-preview: data:; ",
    "media-src claudius-preview: data: blob:; ",
    "connect-src 'none'; ",
    "frame-src 'none'; ",
    "worker-src 'none'; ",
    "object-src 'none'; ",
    "form-action 'none'; ",
    "base-uri 'none'",
);

/// [`CSP`] once the user pressed "Load remote content": the same, with `https:`
/// scripts, styles, images, fonts and media (CDNs). Never `http:` (the loopback
/// server), and still no `fetch`.
pub const CSP_REMOTE: &str = concat!(
    "sandbox allow-scripts; ",
    "default-src 'none'; ",
    "script-src 'unsafe-inline' 'unsafe-eval' claudius-preview: https:; ",
    "style-src 'unsafe-inline' claudius-preview: https:; ",
    "img-src claudius-preview: data: blob: https:; ",
    "font-src claudius-preview: data: https:; ",
    "media-src claudius-preview: data: blob: https:; ",
    "connect-src 'none'; ",
    "frame-src 'none'; ",
    "worker-src 'none'; ",
    "object-src 'none'; ",
    "form-action 'none'; ",
    "base-uri 'none'",
);

/// The pane's policy: [`CSP_REMOTE`] once its remote content is loaded.
pub fn csp(remote: bool) -> &'static str {
    if remote { CSP_REMOTE } else { CSP }
}

/// The WebKit content rules of a pane whose remote content isn't loaded: every load is
/// blocked but the pane's own scheme and the data it carries itself.
pub const BLOCK_REMOTE_RULES: &str = concat!(
    r#"[{"trigger":{"url-filter":".*"},"action":{"type":"block"}},"#,
    r#"{"trigger":{"url-filter":"^claudius-preview:"},"action":{"type":"ignore-previous-rules"}},"#,
    r#"{"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}},"#,
    r#"{"trigger":{"url-filter":"^blob:"},"action":{"type":"ignore-previous-rules"}}]"#,
);

/// How long after a click in the page a link it follows may still open.
pub const GESTURE_WINDOW: Duration = Duration::from_secs(1);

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
    /// The content rules the web view gets before it loads anything
    /// ([`BLOCK_REMOTE_RULES`]); none once the user loaded the remote content.
    pub rules: Option<&'static str>,
    /// Whether the page has WebRTC.
    pub webrtc: bool,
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
/// surrogate, a `.` / `..` segment). `remote`: the user loaded its remote content.
pub fn pane_config(rel_path: &str, remote: bool) -> Option<PaneConfig> {
    Some(PaneConfig {
        url: pane_url(rel_path)?,
        scheme: SCHEME,
        csp: csp(remote),
        rules: (!remote).then_some(BLOCK_REMOTE_RULES),
        webrtc: false,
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

/// What the preview route's params drop from the front of a segment (Next's
/// separator): `_NEXTSEP_.env` would name `.env` there.
const PARAM_SEPARATOR: &str = "_NEXTSEP_";

/// The preview route a request of the pane maps to: for
/// `claudius-preview://localhost/{path}`, `/api/workspaces/{id}/files/preview/{path}`
/// (the query and fragment dropped). `None` for any other URL, for a segment that
/// decodes to a `/`, a `\`, `.` or `..` (the route resolves and checks the path itself
/// too: `resolve()` + `startsWith(root + sep)`, a 403 past the root), and for a hidden
/// file: a name starting with a dot, unless it is a folder `page` (the pane's file,
/// relative to the root) is in, or `page` itself.
pub fn route_for(uri: &str, workspace_id: &str, page: &str) -> Option<String> {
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
    let mut path = Vec::new();
    for segment in url.path_segments()? {
        let decoded = decode_uri_component(segment)?;
        if decoded == "." || decoded == ".." || decoded.contains(['/', '\\']) {
            return None;
        }
        if decoded.starts_with(PARAM_SEPARATOR) {
            return None;
        }
        route.push('/');
        route.push_str(segment);
        path.push(decoded);
    }
    let page: Vec<&str> = page.trim_start_matches('/').split('/').collect();
    if path.iter().all(String::is_empty) || hidden(&path, &page) {
        return None;
    }
    Some(route)
}

/// Whether `path` goes through a name starting with a dot that isn't one of the
/// folders `page` is in (`page` itself is what the user opened).
fn hidden(path: &[String], page: &[&str]) -> bool {
    if path == page {
        return false;
    }
    let folders = &page[..page.len().saturating_sub(1)];
    let shared = path.iter().zip(folders).take_while(|(a, b)| a == b).count();
    path[shared..].iter().any(|name| name.starts_with('.'))
}

/// What the preview route answered (over the chat's transport).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Served {
    pub status: u16,
    /// The response's `Content-Type`, if any.
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// Whether a file of this type is served with `Access-Control-Allow-Origin`: the
/// page's origin is opaque, so its fonts and module scripts need it to load. Nothing
/// else does, and with it a script could read an image, a stylesheet or a JSON file.
pub fn needs_cors(content_type: &str) -> bool {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    essence == "text/javascript" || essence.starts_with("font/")
}

/// The response the pane's scheme gives for what the route answered (`None`: no
/// answer, the transport failed): the status, type and body as served, with the
/// pane's policy ([`csp`]), `Cache-Control: no-store` (the route's own) and, for the
/// types that [need it](needs_cors), `Access-Control-Allow-Origin: *`.
pub fn response(served: Option<Served>, remote: bool) -> wry::http::Response<Vec<u8>> {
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
    let mut builder = wry::http::Response::builder()
        .status(status)
        .header("Content-Security-Policy", csp(remote))
        .header("Cache-Control", "private, no-store")
        .header("X-Content-Type-Options", "nosniff");
    if needs_cors(&content_type) {
        builder = builder.header("Access-Control-Allow-Origin", "*");
    }
    builder
        .header("Content-Type", content_type)
        .body(served.body)
        .unwrap_or_else(|_| {
            let mut fallback = wry::http::Response::new(Vec::new());
            *fallback.status_mut() = wry::http::StatusCode::BAD_GATEWAY;
            fallback
        })
}

/// Whether a file of the page asks for something over `https:`, so the preview offers
/// "Load remote content": a stylesheet or a script that names such an address, or a
/// page ([`html_asks`]). It reads the text, so a script's comment counts too: a button
/// that loads nothing more is better than content missing without a word. A script that
/// names only the scheme (`"https:" + host`, `https:\/\/`) may build an address of it
/// (GF672).
pub fn asks_for_remote(content_type: Option<&str>, body: &[u8]) -> bool {
    let essence = content_type
        .and_then(|t| t.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match essence.as_str() {
        "text/html" => html_asks(&String::from_utf8_lossy(body)),
        "text/css" => names_remote(&String::from_utf8_lossy(body)),
        "text/javascript" => names_scheme(&String::from_utf8_lossy(body)),
        _ => false,
    }
}

/// `https://` anywhere in `text`, in any case.
fn names_remote(text: &str) -> bool {
    names(text, b"https://")
}

/// `https:` anywhere in a script, in any case.
fn names_scheme(text: &str) -> bool {
    names(text, b"https:")
}

fn names(text: &str, what: &[u8]) -> bool {
    text.as_bytes()
        .windows(what.len())
        .any(|w| w.eq_ignore_ascii_case(what))
}

/// Whether a page loads anything over `https:`: an attribute that loads (`src`,
/// `srcset`, `poster`, ..., a stylesheet's `href`), its inline styles and its scripts.
/// Links to other pages, and addresses in its text, load nothing.
fn html_asks(html: &str) -> bool {
    let mut tokenizer = Tokenizer::new(RemoteScan::default(), TokenizerOpts::default());
    let mut input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let _ = tokenizer.feed(&mut input);
    tokenizer.end();
    tokenizer.sink.found
}

#[derive(Default)]
struct RemoteScan {
    found: bool,
    /// Inside a `<style>` or `<script>`.
    code: bool,
    /// Inside a `<script>`.
    script: bool,
}

impl TokenSink for RemoteScan {
    type Handle = ();

    fn process_token(&mut self, token: Token, _: u64) -> TokenSinkResult<()> {
        match token {
            Token::TagToken(tag) if tag.kind == TagKind::StartTag => {
                self.found |= tag_asks(&tag);
                let raw = match &*tag.name {
                    "script" => RawKind::ScriptData,
                    "style" => RawKind::Rawtext,
                    "title" | "textarea" => RawKind::Rcdata,
                    _ => return TokenSinkResult::Continue,
                };
                self.script = &*tag.name == "script";
                self.code = self.script || &*tag.name == "style";
                return TokenSinkResult::RawData(raw);
            }
            Token::TagToken(_) => self.code = false,
            Token::CharacterTokens(text) if self.code => {
                self.found |= if self.script {
                    names_scheme(&text)
                } else {
                    names_remote(&text)
                };
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// Whether a tag loads something over `https:` by itself.
fn tag_asks(tag: &Tag) -> bool {
    let attr = |name: &str| {
        tag.attrs
            .iter()
            .find(|a| &*a.name.local == name)
            .map(|a| &*a.value)
    };
    // A link names other pages of the site too (`canonical`, `alternate`).
    let hrefs_load = match &*tag.name {
        "a" | "area" | "base" => false,
        "link" => attr("rel").is_some_and(|rel| {
            rel.split_ascii_whitespace().any(|r| {
                ["stylesheet", "preload", "modulepreload"]
                    .iter()
                    .any(|loads| r.eq_ignore_ascii_case(loads))
            })
        }),
        _ => true,
    };
    tag.attrs.iter().any(|a| {
        let name = &*a.name.local;
        let loads = match name {
            "href" | "xlink:href" => hrefs_load,
            "src" | "srcset" | "imagesrcset" | "poster" | "data" | "background" | "style" => true,
            _ => name.starts_with("on"),
        };
        loads && names_remote(&a.value)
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

/// The user's last click in a page (or Return on a link that has the keyboard), which
/// lets the page open one link.
#[derive(Debug, Default)]
pub struct Gesture(Option<Instant>);

impl Gesture {
    /// The user clicked in the page at `now`.
    pub fn press(&mut self, now: Instant) {
        self.0 = Some(now);
    }

    /// Whether what the page does at `now` follows a click ([`GESTURE_WINDOW`]); the
    /// click is spent either way.
    pub fn take(&mut self, now: Instant) -> bool {
        self.0
            .take()
            .is_some_and(|t| now.saturating_duration_since(t) <= GESTURE_WINDOW)
    }
}

/// [`pane_navigation`] for a page that navigates at `now`: a denied link is handed on
/// only right after the user's click, which every navigation spends.
pub fn follow(url: &str, gesture: &mut Gesture, now: Instant) -> Nav {
    let clicked = gesture.take(now);
    match pane_navigation(url) {
        Nav::Deny { open } => Nav::Deny {
            open: open.filter(|_| clicked),
        },
        Nav::Allow => Nav::Allow,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The decision's sandbox, setting by setting (U06c).
    #[test]
    fn the_panes_config_is_the_sandbox() {
        let config = pane_config("site/index.html", false).unwrap();
        assert_eq!(
            config,
            PaneConfig {
                url: "claudius-preview://localhost/site/index.html".into(),
                scheme: "claudius-preview",
                csp: CSP,
                rules: Some(BLOCK_REMOTE_RULES),
                webrtc: false,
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
        // With its remote content loaded, only the policy's hosts and the rules change.
        let loaded = pane_config("site/index.html", true).unwrap();
        assert_eq!((loaded.csp, loaded.rules), (CSP_REMOTE, None));
        assert_eq!(
            PaneConfig {
                csp: config.csp,
                rules: config.rules,
                ..loaded
            },
            config
        );
        // The CSP: an opaque origin with scripts on (no `allow-same-origin`, no
        // `allow-top-navigation`, `allow-popups`, `allow-forms`, `allow-modals`).
        for policy in [CSP, CSP_REMOTE] {
            let directives: Vec<&str> = policy.split("; ").collect();
            assert_eq!(directives[0], "sandbox allow-scripts");
            for d in &directives {
                assert!(!d.contains('*'), "{d}");
                assert!(!d.split(' ').any(|s| s == "http:"), "{d}");
                assert!(!d.contains("'self'"), "{d}");
                assert!(!d.contains("localhost") && !d.contains("127.0.0.1"), "{d}");
            }
            // Nothing is fetched, the pane's own files included.
            for none in [
                "default-src 'none'",
                "connect-src 'none'",
                "frame-src 'none'",
                "object-src 'none'",
                "form-action 'none'",
            ] {
                assert!(directives.contains(&none), "{none}");
            }
        }
        // No remote host until the user loads them; then the same policy but `https:`.
        assert!(!CSP.contains("https:"));
        assert_eq!(CSP_REMOTE.replace(" https:", ""), CSP);
        assert!(serde_json::from_str::<serde_json::Value>(BLOCK_REMOTE_RULES).is_ok());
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
        let route = |uri: &str| route_for(uri, "ws1", "site/index.html");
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
            route_for("claudius-preview://localhost/a.html", "w/../x", "a.html").as_deref(),
            Some("/api/workspaces/w%2F..%2Fx/files/preview/a.html")
        );
    }

    #[test]
    fn hidden_files_have_no_route() {
        let served = |path: &str, page: &str| {
            route_for(&format!("claudius-preview://localhost/{path}"), "w", page).is_some()
        };
        for path in [
            ".env",
            "%2Eenv",
            "%2eenv",
            ".git/config",
            "site/.env.local",
            "site/.cache/x.js",
            // The route drops this prefix from a segment.
            "_NEXTSEP_.env",
            "site/_NEXTSEP_%2Eenv",
        ] {
            assert!(!served(path, "site/index.html"), "{path}");
        }
        assert!(served("site/a.b.css", "site/index.html"));
        // A page the user opened in a hidden folder still gets its own files, and no
        // other hidden one.
        let page = ".out/report/index.html";
        for path in [page, ".out/report/css/a.css", ".out/shared.js", "logo.png"] {
            assert!(served(path, page), "{path}");
        }
        for path in [".env", ".out/.env", ".out/report/.env", "x/.out/a.css"] {
            assert!(!served(path, page), "{path}");
        }
        assert!(served("docs/.draft.html", "docs/.draft.html"));
        assert!(!served("docs/.env", "docs/.draft.html"));
    }

    #[test]
    fn only_fonts_and_scripts_are_shared_with_the_page() {
        let shared = |ty: &str| {
            response(
                Some(Served {
                    status: 200,
                    content_type: Some(ty.into()),
                    body: Vec::new(),
                }),
                false,
            )
            .headers()
            .contains_key("access-control-allow-origin")
        };
        for ty in ["font/woff2", "font/ttf", "text/javascript; charset=utf-8"] {
            assert!(shared(ty), "{ty}");
        }
        for ty in [
            "text/html; charset=utf-8",
            "text/css; charset=utf-8",
            "text/plain; charset=utf-8",
            "application/json; charset=utf-8",
            "application/octet-stream",
            "image/png",
            "image/svg+xml",
        ] {
            assert!(!shared(ty), "{ty}");
        }
    }

    #[test]
    fn a_page_that_asks_for_remote_content_is_seen() {
        let html = |s: &str| asks_for_remote(Some("text/html; charset=utf-8"), s.as_bytes());
        for page in [
            "<img src=https://x.test/a.png>",
            "<IMG SRC='HTTPS://x.test/a.png'>",
            "<img srcset='a.png 1x, https://x.test/b.png 2x'>",
            "<img src='&#104;ttps://x.test/a.png'>",
            "<script src=\"https://cdn.test/a.js\"></script>",
            "<link rel='preload stylesheet' href='https://x.test/a.css'>",
            "<style>@import 'https://x.test/a.css';</style>",
            "<p style=\"background:url(https://x.test/a.png)\">",
            "<script>load(\"https://x.test/a.js\")</script>",
            "<svg><image xlink:href='https://x.test/a.png'/></svg>",
            "<video poster=https://x.test/a.png>",
            // An address built at run time (GF672).
            "<script>img.src = 'https:' + '//' + host</script>",
            r#"<script>load("https:\/\/x.test\/a.js")</script>"#,
        ] {
            assert!(html(page), "{page}");
        }
        for page in [
            "<p>See https://x.test</p>",
            "<a href='https://x.test'>x</a><img src=a.png>",
            "<link rel=canonical href='https://x.test/'>",
            "<meta property=og:url content='https://x.test/'>",
            "<!-- <img src=https://x.test/a.png> -->",
            "<title><img src=https://x.test/a.png></title>",
            // Never loaded, with or without the button.
            "<img src=http://x.test/a.png>",
            "<script>1</script> https://x.test",
            "<style>/* https: */</style>",
        ] {
            assert!(!html(page), "{page}");
        }
        let css = b"@font-face{src:url(https://x.test/a.woff2)}";
        assert!(asks_for_remote(Some("text/css; charset=utf-8"), css));
        assert!(asks_for_remote(
            Some("text/javascript"),
            b"import 'https://x.test/a.js'"
        ));
        assert!(!asks_for_remote(Some("text/plain"), css));
        assert!(!asks_for_remote(None, css));
    }

    #[test]
    fn responses_carry_the_policy() {
        let response = |served| response(served, false);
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

    /// A page that navigates itself opens no browser; a click lets it open one link.
    #[test]
    fn a_link_opens_only_after_a_click_in_the_page() {
        let t0 = Instant::now();
        let web = "https://example.com/docs";
        let opened = Nav::Deny {
            open: Some(web.to_owned()),
        };
        let stopped = Nav::Deny { open: None };
        let mut gesture = Gesture::default();
        assert_eq!(follow(web, &mut gesture, t0), stopped, "no click");
        gesture.press(t0);
        assert_eq!(follow(web, &mut gesture, t0 + GESTURE_WINDOW), opened);
        assert_eq!(follow(web, &mut gesture, t0), stopped, "one a click");
        gesture.press(t0);
        let late = t0 + GESTURE_WINDOW + Duration::from_millis(1);
        assert_eq!(follow(web, &mut gesture, late), stopped, "too late");
        // A link to another page of the folder spends its click: that page can't use it.
        gesture.press(t0);
        let sibling = "claudius-preview://localhost/site/other.html";
        assert_eq!(follow(sibling, &mut gesture, t0), Nav::Allow);
        assert_eq!(follow(web, &mut gesture, t0), stopped);
        // A click opens nothing the allowlist refuses.
        gesture.press(t0);
        assert_eq!(follow("file:///etc/passwd", &mut gesture, t0), stopped);
    }
}
