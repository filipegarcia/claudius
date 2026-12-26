//! Link targets (U18d): where a clicked outbound link opens — the system
//! browser or the in-app browser — per Settings → Link target.
//!
//! Port of `electron/ipc/link-target.ts` (and the shared/client preference
//! helpers in `lib/shared/link-target.ts` and `lib/client/link-target.ts`).
//!
//! Three parts live here:
//! - Pure URL classification ([`resolve_link_action`], [`is_internal_app_url`],
//!   [`is_http_url`], [`is_localhost_http_url`]): exact parity with the
//!   Electron main-process rules, using WHATWG URL parsing (`url::Url`).
//! - Cached preference + app-origin state stored as a GPUI [`Global`], synced
//!   from `LocalStore` (`claudius.linkTarget`) on shell startup and on every
//!   `SettingsEvent::LinkTarget` change.
//! - Outbound link dispatch ([`open`]) with a clean seam
//!   ([`set_in_app_handler`]) for the sandboxed in-app browser window (`U18e`).
//!   Until `U18e` installs a handler, [`LinkAction::InApp`] falls back to the
//!   system browser so no click is silently dropped. Every URL that reaches
//!   the OS goes through `claudius_context_menu::open_external` (U18c4), so
//!   only `http`, `https` and `mailto` do; a [`LinkAction::External`] link in
//!   any other scheme is refused, as `electron/main.ts` denies it.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::Arc;

use gpui_kit::{App, Global};
use url::{Host, Url};

/// `localStorage` key (`lib/client/link-target.ts`).
pub const STORAGE_KEY: &str = "claudius.linkTarget";

/// Default until the user chooses otherwise (`electron/ipc/link-target.ts`).
pub const DEFAULT_TARGET: LinkTarget = LinkTarget::External;

/// Mirror of `LinkTarget` in `electron/ipc/link-target.ts` and
/// `lib/shared/link-target.ts`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LinkTarget {
    /// Open links in the OS default browser (`shell.openExternal` / `cx.open_url`).
    #[default]
    External,
    /// Open links in the sandboxed in-app viewer (`U18e`).
    InApp,
}

impl LinkTarget {
    /// Wire / storage representation (`"external"` or `"in-app"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::External => "external",
            Self::InApp => "in-app",
        }
    }

    /// Strict parser mirroring `link-target:set`'s validation: accepts only
    /// `"external"` or `"in-app"`, returning `None` for any other payload.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "external" => Some(Self::External),
            "in-app" => Some(Self::InApp),
            _ => None,
        }
    }

    /// Reads a stored `claudius.linkTarget` value, falling back to
    /// [`DEFAULT_TARGET`] (`External`) when missing or invalid.
    pub fn from_stored(raw: Option<&str>) -> Self {
        raw.and_then(Self::parse).unwrap_or(DEFAULT_TARGET)
    }
}

/// Per-click decision returned by [`resolve_link_action`].
///
/// - [`LinkAction::InternalAllow`]: URL points at the embedded / dev / remote
///   app's exact origin (or one of its loopback equivalents on the same port).
/// - [`LinkAction::External`]: hand to the OS URL handler (`cx.open_url`).
/// - [`LinkAction::InApp`]: open in the sandboxed in-app browser (`U18e`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinkAction {
    InternalAllow,
    External,
    InApp,
}

impl LinkAction {
    /// String label matching `electron/ipc/link-target.ts`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InternalAllow => "internal-allow",
            Self::External => "external",
            Self::InApp => "in-app",
        }
    }
}

/// Decide what to do with a URL the app is trying to open. Pure — no GPUI,
/// no OS calls.
///
/// The internal carve-out wins regardless of `pref`: URLs that resolve to the
/// same origin as `app_origin` (with loopback equivalence on the SAME port)
/// return [`LinkAction::InternalAllow`]. A loopback link to a *different* port
/// (e.g. `http://localhost:81/admin` when `app_origin` is
/// `http://localhost:3000`) is NOT internal and follows `pref`.
///
/// Unsupported / non-HTTP schemes (`file://`, `mailto:`, `claudius://`,
/// `javascript:`, `ftp://`, etc.) and empty URLs always fall back to
/// [`LinkAction::External`], whose opener then takes only `mailto:` of them
/// ([`open`]).
pub fn resolve_link_action(url: &str, pref: LinkTarget, app_origin: &str) -> LinkAction {
    if url.is_empty() {
        return LinkAction::External;
    }
    if is_internal_app_url(url, app_origin) {
        return LinkAction::InternalAllow;
    }
    if pref == LinkTarget::InApp && is_http_url(url) {
        return LinkAction::InApp;
    }
    LinkAction::External
}

/// True iff `url` points at the same origin as `app_origin` — i.e. the
/// embedded server, the dev server, or the configured remote backend.
///
/// Uses WHATWG URL parsing (`url::Url`, not `starts_with`) so lookalikes such
/// as `http://attacker.example/?host=127.0.0.1` or
/// `https://localhost.example.com` cannot match.
///
/// Loopback equivalence: when BOTH `app_origin` and `url` use a loopback
/// hostname (`127.0.0.1`, `localhost`, `[::1]`) and share the same scheme and
/// port, they are treated as the same internal server. A remote-backend origin
/// never gets this carve-out.
pub fn is_internal_app_url(url: &str, app_origin: &str) -> bool {
    let (Ok(target), Ok(app)) = (Url::parse(url), Url::parse(app_origin)) else {
        return false;
    };
    if target.scheme() != app.scheme() {
        return false;
    }
    // Exact origin match (same scheme, host, and effective port). For opaque
    // origins (`mailto:`, `javascript:`, etc.), `url::Origin::Opaque` carries
    // a unique nonce per parse, so two opaque origins never compare equal.
    if target.origin() == app.origin() {
        return true;
    }
    // Loopback equivalence only when BOTH origins are loopback hostnames and
    // share the same port.
    if target.port_or_known_default() != app.port_or_known_default() {
        return false;
    }
    target.host().is_some_and(is_loopback_host) && app.host().is_some_and(is_loopback_host)
}

fn is_loopback_host(host: Host<&str>) -> bool {
    match host {
        Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => ip == Ipv4Addr::LOCALHOST,
        Host::Ipv6(ip) => ip == Ipv6Addr::LOCALHOST,
    }
}

/// Legacy helper retained for parity with `electron/ipc/link-target.ts`.
/// NOT used by [`resolve_link_action`] — see [`is_internal_app_url`].
pub fn is_localhost_http_url(url: &str) -> bool {
    url.starts_with("http://127.0.0.1")
        || url.starts_with("http://localhost")
        || url.starts_with("http://[::1]")
}

/// True only for `http://` and `https://` URLs. The in-app browser can only
/// render web schemes; anything else (`file://`, `mailto:`, `claudius://`,
/// `javascript:`, etc.) is left to [`LinkAction::External`], which opens
/// only the `mailto:` ones (U18c4).
pub fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Callback invoked when [`open`] resolves a URL to [`LinkAction::InApp`].
///
/// Installed by the in-app browser (`U18e`) via [`set_in_app_handler`].
pub type InAppHandler = Arc<dyn Fn(&str, &mut App) + Send + Sync>;

/// Callback invoked when [`open`] resolves a URL to
/// [`LinkAction::InternalAllow`].
pub type InternalHandler = Arc<dyn Fn(&str, &mut App) + Send + Sync>;

#[derive(Default)]
struct LinkTargetState {
    target: LinkTarget,
    app_origin: String,
    in_app_handler: Option<InAppHandler>,
    internal_handler: Option<InternalHandler>,
}

impl Global for LinkTargetState {}

/// Initialize the link-target global at the conservative default (`External`).
/// Call once from [`crate::init`].
pub fn init(cx: &mut App) {
    cx.set_global(LinkTargetState::default());
}

/// Current cached link-target preference.
pub fn get(cx: &App) -> LinkTarget {
    cx.try_global::<LinkTargetState>()
        .map(|s| s.target)
        .unwrap_or(DEFAULT_TARGET)
}

fn state_mut(cx: &mut App) -> &mut LinkTargetState {
    if cx.try_global::<LinkTargetState>().is_none() {
        cx.set_global(LinkTargetState::default());
    }
    cx.global_mut::<LinkTargetState>()
}

/// Update the cached link-target preference.
pub fn set(target: LinkTarget, cx: &mut App) {
    state_mut(cx).target = target;
}

/// Update the cached preference from a raw string (`"external"` / `"in-app"`).
///
/// Mirrors `registerLinkTargetHandlers` in `electron/ipc/link-target.ts`:
/// valid payloads update the cache and return `true`; invalid payloads are
/// ignored without changing the cached preference and return `false`.
pub fn set_from_raw(raw: &str, cx: &mut App) -> bool {
    let Some(parsed) = LinkTarget::parse(raw) else {
        return false;
    };
    set(parsed, cx);
    true
}

/// Currently configured app origin (empty when running the in-process engine).
pub fn app_origin(cx: &App) -> &str {
    cx.try_global::<LinkTargetState>()
        .map(|s| s.app_origin.as_str())
        .unwrap_or("")
}

/// Set the app's backend origin (e.g. `CLAUDIUS_APP_REMOTE`), used by
/// [`open`] for the [`LinkAction::InternalAllow`] check.
pub fn set_app_origin(origin: impl Into<String>, cx: &mut App) {
    state_mut(cx).app_origin = origin.into();
}

/// Install (or clear with `None`) the in-app browser handler (`U18e` seam).
pub fn set_in_app_handler(handler: Option<InAppHandler>, cx: &mut App) {
    state_mut(cx).in_app_handler = handler;
}

/// Install (or clear with `None`) the internal-origin link handler.
pub fn set_internal_handler(handler: Option<InternalHandler>, cx: &mut App) {
    state_mut(cx).internal_handler = handler;
}

/// Route a clicked outbound URL according to the cached preference and app
/// origin, returning the [`LinkAction`] that was chosen.
///
/// - [`LinkAction::InternalAllow`] calls the installed internal handler, or
///   falls back to the system browser.
/// - [`LinkAction::InApp`] calls the installed in-app browser handler (`U18e`),
///   or falls back to the system browser when none is installed.
/// - [`LinkAction::External`] hands `url` to the system.
///
/// The system's handler is only ever reached through
/// `claudius_context_menu::open_external` (U18c4): an `http`, `https` or
/// `mailto` URL opens, any other scheme (`file:`, `javascript:`, a custom
/// app scheme) is refused and logged. The returned action is still the
/// routing decision ([`resolve_link_action`]), as the TS's is.
pub fn open(url: &str, cx: &mut App) -> LinkAction {
    let (pref, origin, in_app, internal) = cx
        .try_global::<LinkTargetState>()
        .map(|s| {
            (
                s.target,
                s.app_origin.clone(),
                s.in_app_handler.clone(),
                s.internal_handler.clone(),
            )
        })
        .unwrap_or_else(|| (DEFAULT_TARGET, String::new(), None, None));

    let action = resolve_link_action(url, pref, &origin);
    match action {
        LinkAction::InternalAllow => {
            if let Some(handler) = internal {
                handler(url, cx);
            } else {
                claudius_context_menu::open_external(url, cx);
            }
        }
        LinkAction::InApp => {
            if let Some(handler) = in_app {
                handler(url, cx);
            } else {
                claudius_context_menu::open_external(url, cx);
            }
        }
        LinkAction::External => {
            claudius_context_menu::open_external(url, cx);
        }
    }
    action
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    const APP_ORIGIN: &str = "http://localhost:3000";

    #[test]
    fn internal_app_origin_ignores_preference() {
        for url in [
            "http://127.0.0.1:3000/",
            "http://localhost:3000/api/sessions",
            "http://[::1]:3000/",
            "http://[::1]:3000/workspace/abc?tab=1#top",
        ] {
            assert_eq!(
                resolve_link_action(url, LinkTarget::External, APP_ORIGIN),
                LinkAction::InternalAllow,
                "url={url}"
            );
            assert_eq!(
                resolve_link_action(url, LinkTarget::InApp, APP_ORIGIN),
                LinkAction::InternalAllow,
                "url={url}"
            );
        }
    }

    #[test]
    fn loopback_on_different_port_follows_preference() {
        let admin_url = "http://localhost:81/admin";
        assert_eq!(
            resolve_link_action(admin_url, LinkTarget::External, APP_ORIGIN),
            LinkAction::External
        );
        assert_eq!(
            resolve_link_action(admin_url, LinkTarget::InApp, APP_ORIGIN),
            LinkAction::InApp
        );

        // Bare-host links (implicit port 80) do not match an explicit :3000 origin.
        assert_eq!(
            resolve_link_action(
                "http://localhost/whatever",
                LinkTarget::External,
                APP_ORIGIN
            ),
            LinkAction::External
        );
        assert_eq!(
            resolve_link_action("http://localhost/whatever", LinkTarget::InApp, APP_ORIGIN),
            LinkAction::InApp
        );
    }

    #[test]
    fn external_http_and_https_follow_preference() {
        assert_eq!(
            resolve_link_action("https://anthropic.com", LinkTarget::External, APP_ORIGIN),
            LinkAction::External
        );
        assert_eq!(
            resolve_link_action("http://example.com/path", LinkTarget::External, APP_ORIGIN),
            LinkAction::External
        );
        assert_eq!(
            resolve_link_action("https://anthropic.com", LinkTarget::InApp, APP_ORIGIN),
            LinkAction::InApp
        );
        assert_eq!(
            resolve_link_action("http://example.com", LinkTarget::InApp, APP_ORIGIN),
            LinkAction::InApp
        );
    }

    #[test]
    fn non_http_schemes_always_fall_back_to_external() {
        for url in [
            "mailto:hi@example.com",
            "claudius://session/abc",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ftp://example.com",
            "vscode://file/tmp/a.rs",
            "data:text/html,<h1>hi</h1>",
        ] {
            assert_eq!(
                resolve_link_action(url, LinkTarget::External, APP_ORIGIN),
                LinkAction::External,
                "url={url}"
            );
            assert_eq!(
                resolve_link_action(url, LinkTarget::InApp, APP_ORIGIN),
                LinkAction::External,
                "url={url}"
            );
        }
    }

    #[test]
    fn malicious_lookalikes_do_not_match_internal_carve_out() {
        assert_eq!(
            resolve_link_action(
                "http://attacker.example/?host=127.0.0.1",
                LinkTarget::External,
                APP_ORIGIN
            ),
            LinkAction::External
        );
        assert_eq!(
            resolve_link_action(
                "http://attacker.example/?host=127.0.0.1",
                LinkTarget::InApp,
                APP_ORIGIN
            ),
            LinkAction::InApp
        );
        assert_eq!(
            resolve_link_action(
                "https://localhost.example.com",
                LinkTarget::InApp,
                APP_ORIGIN
            ),
            LinkAction::InApp
        );
        assert_eq!(
            resolve_link_action(
                "http://localhost:3000@evil.example/",
                LinkTarget::InApp,
                APP_ORIGIN
            ),
            LinkAction::InApp
        );
        assert_eq!(
            resolve_link_action(
                "http://127.0.0.1.evil.example:3000/",
                LinkTarget::InApp,
                APP_ORIGIN
            ),
            LinkAction::InApp
        );
    }

    #[test]
    fn remote_backend_origin_does_not_treat_loopback_as_internal() {
        let remote_origin = "https://devbox.example.com:8443";
        assert_eq!(
            resolve_link_action(
                "http://localhost:3000/",
                LinkTarget::External,
                remote_origin
            ),
            LinkAction::External
        );
        assert_eq!(
            resolve_link_action("http://localhost:3000/", LinkTarget::InApp, remote_origin),
            LinkAction::InApp
        );
        assert_eq!(
            resolve_link_action("https://localhost:8443/", LinkTarget::InApp, remote_origin),
            LinkAction::InApp
        );
        assert_eq!(
            resolve_link_action(
                "https://devbox.example.com:8443/api/x",
                LinkTarget::External,
                remote_origin
            ),
            LinkAction::InternalAllow
        );
        assert_eq!(
            resolve_link_action(
                "https://devbox.example.com:8443/api/x",
                LinkTarget::InApp,
                remote_origin
            ),
            LinkAction::InternalAllow
        );
    }

    #[test]
    fn empty_url_and_empty_app_origin_edge_cases() {
        assert_eq!(
            resolve_link_action("", LinkTarget::External, APP_ORIGIN),
            LinkAction::External
        );
        assert_eq!(
            resolve_link_action("", LinkTarget::InApp, APP_ORIGIN),
            LinkAction::External
        );
        // Empty app_origin (in-process engine): no URL is internal.
        assert_eq!(
            resolve_link_action("http://localhost:3000/", LinkTarget::External, ""),
            LinkAction::External
        );
        assert_eq!(
            resolve_link_action("http://localhost:3000/", LinkTarget::InApp, ""),
            LinkAction::InApp
        );
    }

    #[test]
    fn is_internal_app_url_cases() {
        assert!(is_internal_app_url("http://localhost:3000/foo", APP_ORIGIN));
        assert!(!is_internal_app_url(
            "http://localhost:3001/foo",
            APP_ORIGIN
        ));

        // Loopback hostname equivalence on the same port.
        assert!(is_internal_app_url("http://127.0.0.1:3000/", APP_ORIGIN));
        assert!(is_internal_app_url("http://[::1]:3000/", APP_ORIGIN));
        // Default port equivalence (explicit :80 vs implicit :80).
        assert!(is_internal_app_url(
            "http://127.0.0.1:80/foo",
            "http://localhost"
        ));
        // Non-127.0.0.1 loopback address is not in LOOPBACK_HOSTNAMES.
        assert!(!is_internal_app_url("http://127.0.0.2:3000/", APP_ORIGIN));

        // Loopback equivalence does NOT apply across ports.
        assert!(!is_internal_app_url("http://127.0.0.1:8080/", APP_ORIGIN));
        assert!(!is_internal_app_url(
            "http://localhost:81/admin",
            APP_ORIGIN
        ));

        // Non-loopback hostname on the same port is NOT internal.
        assert!(!is_internal_app_url(
            "http://anything-else.example:3000/",
            APP_ORIGIN
        ));

        // Scheme mismatch is never internal.
        assert!(!is_internal_app_url("https://localhost:3000/", APP_ORIGIN));

        // Malformed URLs return false.
        assert!(!is_internal_app_url("not a url", APP_ORIGIN));
        assert!(!is_internal_app_url("http://", APP_ORIGIN));
        assert!(!is_internal_app_url("http://localhost:3000/", "not a url"));
        // Opaque origins never match each other.
        assert!(!is_internal_app_url("mailto:a@b.com", "mailto:c@d.com"));
    }

    #[test]
    fn url_classifiers_match_electron() {
        assert!(is_localhost_http_url("http://127.0.0.1"));
        assert!(is_localhost_http_url("http://127.0.0.1:3000"));
        assert!(is_localhost_http_url("http://localhost"));
        assert!(is_localhost_http_url("http://localhost:3000/api"));
        assert!(is_localhost_http_url("http://[::1]:3000"));
        assert!(!is_localhost_http_url("https://127.0.0.1"));
        assert!(!is_localhost_http_url("https://localhost"));
        assert!(!is_localhost_http_url("ftp://localhost"));

        assert!(is_http_url("http://example.com"));
        assert!(is_http_url("https://example.com"));
        assert!(!is_http_url("file:///etc/passwd"));
        assert!(!is_http_url("mailto:x@example.com"));
        assert!(!is_http_url("claudius://x"));
        assert!(!is_http_url("javascript:alert(1)"));
        assert!(!is_http_url(""));
    }

    #[test]
    fn link_target_parsing_and_storage() {
        assert_eq!(LinkTarget::default(), LinkTarget::External);
        assert_eq!(LinkTarget::External.as_str(), "external");
        assert_eq!(LinkTarget::InApp.as_str(), "in-app");
        assert_eq!(LinkTarget::parse("external"), Some(LinkTarget::External));
        assert_eq!(LinkTarget::parse("in-app"), Some(LinkTarget::InApp));
        assert_eq!(LinkTarget::parse("INVALID"), None);
        assert_eq!(LinkTarget::parse(""), None);
        assert_eq!(LinkTarget::from_stored(None), LinkTarget::External);
        assert_eq!(LinkTarget::from_stored(Some("in-app")), LinkTarget::InApp);
        assert_eq!(
            LinkTarget::from_stored(Some("external")),
            LinkTarget::External
        );
        assert_eq!(
            LinkTarget::from_stored(Some("garbage")),
            LinkTarget::External
        );
    }

    #[gpui::test]
    fn global_state_and_routing_seam(cx: &mut gpui::TestAppContext) {
        let in_app_urls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let internal_urls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

        cx.update(|cx| {
            init(cx);
            assert_eq!(get(cx), LinkTarget::External);

            // Valid payloads update the cache; invalid payloads are ignored.
            assert!(set_from_raw("in-app", cx));
            assert_eq!(get(cx), LinkTarget::InApp);
            assert!(!set_from_raw("INVALID", cx));
            assert!(!set_from_raw("", cx));
            assert_eq!(get(cx), LinkTarget::InApp);
            assert!(set_from_raw("external", cx));
            assert_eq!(get(cx), LinkTarget::External);

            // Without an in-app handler installed, InApp falls back to cx.open_url.
            set(LinkTarget::InApp, cx);
            let action = open("https://example.com/fallback", cx);
            assert_eq!(action, LinkAction::InApp);
        });
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://example.com/fallback")
        );

        // Install U18e in-app handler and internal handler seams.
        let in_app_log = in_app_urls.clone();
        let internal_log = internal_urls.clone();
        cx.update(|cx| {
            set_app_origin(APP_ORIGIN, cx);
            set_in_app_handler(
                Some(Arc::new(move |url, _cx| {
                    in_app_log.lock().unwrap().push(url.to_owned());
                })),
                cx,
            );
            set_internal_handler(
                Some(Arc::new(move |url, _cx| {
                    internal_log.lock().unwrap().push(url.to_owned());
                })),
                cx,
            );

            // External HTTP in in-app mode routes to the in-app handler.
            assert_eq!(open("https://anthropic.com/docs", cx), LinkAction::InApp);
            // App origin (and loopback equivalent) routes to the internal handler.
            assert_eq!(
                open("http://127.0.0.1:3000/api/sessions", cx),
                LinkAction::InternalAllow
            );
            // Non-HTTP scheme always routes to system open_url, not in-app.
            assert_eq!(open("mailto:hi@example.com", cx), LinkAction::External);
        });
        assert_eq!(cx.opened_url().as_deref(), Some("mailto:hi@example.com"));

        // U18c4: an External link in any other scheme is refused, whatever
        // the preference (nothing reaches the OS, nor the in-app handler).
        cx.update(|cx| {
            for url in [
                "file:///Applications/Calculator.app",
                "javascript:alert(1)",
                "  javascript:alert(1)",
                "vscode://file/tmp/a.rs",
                "claudius://session/abc",
                "smb://evil.example/share",
                "data:text/html,<b>x</b>",
            ] {
                assert_eq!(open(url, cx), LinkAction::External, "{url}");
            }
        });
        assert_eq!(cx.opened_url().as_deref(), Some("mailto:hi@example.com"));

        cx.update(|cx| {
            // Switching back to External routes HTTP to system open_url.
            set(LinkTarget::External, cx);
            assert_eq!(open("https://example.com/ext", cx), LinkAction::External);
            assert_eq!(open("file:///etc/passwd", cx), LinkAction::External);
        });

        assert_eq!(
            *in_app_urls.lock().unwrap(),
            vec!["https://anthropic.com/docs".to_owned()]
        );
        assert_eq!(
            *internal_urls.lock().unwrap(),
            vec!["http://127.0.0.1:3000/api/sessions".to_owned()]
        );
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/ext"));
    }
}
