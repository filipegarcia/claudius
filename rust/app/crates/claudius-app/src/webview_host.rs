//! The native web views in the app (U06c, U18e, U21p11f3), over
//! `claudius-webview` (the only crate that links wry).
//!
//! - [`install`], at launch only (never `crate::init`, which the tests call:
//!   a web view needs a window on screen): wry makes the HTML preview panes'
//!   web views; the in-app browser is link-target's in-app handler (U18d's
//!   seam); and a click on a link anywhere in the app's text goes through
//!   [`crate::link_target::open`], as Electron's `setWindowOpenHandler`
//!   routes every renderer link click (so Settings → Link target applies to
//!   the transcript's links too). "Open Link in Browser" keeps going to the
//!   OS, as `context-menu.ts`'s `openExternal`.
//! - [`open_in_app`]: `openInAppBrowser(url)`, or `open_external` when the
//!   viewer can't take it (the TS's `null` fallback).
//! - [`route_child`]: the viewer's own `setWindowOpenHandler`, per click.
//! - [`sync`]: the bound transcript's previews fetch the preview route over
//!   the live chat's transport ([`preview_server_over`]), which refuses a
//!   file that really is outside the workspace ([`stays_inside`], GF459).

use std::rc::Rc;
use std::sync::Arc;

use claudius_chat::TranscriptView;
use claudius_core::{js_string, node_path, workspace_roots};
use claudius_transport::Transport;
use claudius_webview::browser::{self, ChildOpen, Chrome};
use claudius_webview::{PreviewServer, Served};
use futures::channel::oneshot;
use gpui_kit::{App, Context, Entity, Global, InteractiveElement as _};

use crate::link_target::{self, LinkTarget};
use crate::shell::Shell;

/// Makes the web views real: the preview panes' wry factory, the in-app
/// browser behind link-target, and the app's routing for link clicks.
pub fn install(cx: &mut App) {
    claudius_webview::install(cx);
    link_target::set_in_app_handler(Some(Arc::new(open_in_app)), cx);
    claudius_context_menu::set_click_opener(
        Some(Rc::new(|url: &str, cx: &mut App| {
            link_target::open(url, cx);
        })),
        cx,
    );
}

/// `openInAppBrowser(url)`: a new viewer window; a URL it can't take (not
/// `http(s)`), or a window that couldn't be made, goes to the OS through
/// `open_external` instead.
pub fn open_in_app(url: &str, cx: &mut App) {
    if browser::open(url, Rc::new(route_child), chrome(), cx).is_none() {
        claudius_context_menu::open_external(url, cx);
    }
}

/// What a URL a page inside the viewer asks to open does: another viewer
/// while the preference is still "in-app", else the OS (only what
/// `safe_external_url` allows); anything else is refused.
pub fn route_child(url: &str, cx: &mut App) {
    match browser::child_open(url, link_target::get(cx) == LinkTarget::InApp) {
        ChildOpen::InApp => open_in_app(url, cx),
        ChildOpen::External => {
            claudius_context_menu::open_external(url, cx);
        }
        ChildOpen::Refuse => {
            eprintln!("[in-app-browser] refused to open a non-http(s)/mailto link: {url}");
        }
    }
}

/// The viewer's root closes on Close Window (⌘W), as the app's windows do. On
/// macOS the menu bar has the chord, also while the page has the keyboard: a
/// child web view leaves ⌘ chords to the menu (wry's `performKeyEquivalent`).
#[doc(hidden)]
pub fn chrome() -> Chrome {
    Rc::new(|root| {
        root.key_context(crate::shortcuts::WINDOW_CONTEXT)
            .on_action(|_: &crate::menu_bar::CloseWindow, window, _| window.remove_window())
            .on_action(|_: &crate::shortcuts::CloseTab, window, _| window.remove_window())
    })
}

/// The preview route over `transport`: what
/// `/api/workspaces/{id}/files/preview/{path}` answers (its status, type and
/// body), `None` when the transport fails. Nothing but that route is asked
/// (the pane's scheme maps nothing else; checked again here). `local`: the
/// server is the engine in this process ([`is_local`]), so the workspace is on
/// this disk and the real file is checked first ([`stays_inside`]).
pub fn preview_server_over(
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
    local: bool,
) -> PreviewServer {
    Arc::new(move |route: &str| {
        let (tx, rx) = oneshot::channel();
        let (transport, route) = (transport.clone(), route.to_owned());
        rt.spawn(async move {
            let _ = tx.send(fetch_preview(&*transport, &route, local).await);
        });
        rx
    })
}

/// Whether `route` is a path of the preview route (with no dot segment that
/// would climb out of it; the pane's scheme never makes one).
pub fn is_preview_route(route: &str) -> bool {
    route
        .strip_prefix("/api/workspaces/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(id, rest)| !id.is_empty() && rest.starts_with("files/preview/"))
        && !route.split('/').any(|seg| seg == "." || seg == "..")
}

/// Whether the app's server is the engine in this process.
pub fn is_local(cx: &App) -> bool {
    link_target::app_origin(cx).is_empty()
}

/// Whether the file a preview route names really is in its workspace, and
/// not a hidden one a link leads to. A workspace or a file that isn't there is
/// the route's to answer.
fn stays_inside(route: &str) -> bool {
    let named = route
        .strip_prefix("/api/workspaces/")
        .and_then(|rest| rest.split_once("/files/preview/"));
    let Some((id, rel)) = named else {
        return false;
    };
    let decode = |s: &str| {
        s.split('/')
            .map(js_string::decode_uri_component)
            .collect::<Option<Vec<_>>>()
            .map(|s| s.join("/"))
    };
    let (Some(id), Some(rel)) = (decode(id), decode(rel)) else {
        return false;
    };
    match workspace_roots::resolve_workspace_root(&id, None) {
        Ok(Some(r)) => file_stays_inside(&r.root.abs_path, &rel),
        _ => true,
    }
}

fn file_stays_inside(root: &str, rel: &str) -> bool {
    let target = node_path::resolve(&[root, rel]);
    if !target.starts_with(&format!("{root}/")) {
        return false;
    }
    let (Ok(real), Ok(root)) = (std::fs::canonicalize(&target), std::fs::canonicalize(root)) else {
        return true;
    };
    let Ok(real) = real.strip_prefix(&root) else {
        return false;
    };
    // The page's own hidden folders were let through by name.
    let hidden = |p: &std::path::Path| {
        p.components()
            .filter(|c| c.as_os_str().to_string_lossy().starts_with('.'))
            .count()
    };
    real == std::path::Path::new(rel) || hidden(real) == 0
}

async fn fetch_preview(transport: &dyn Transport, route: &str, local: bool) -> Option<Served> {
    if !is_preview_route(route) {
        return None;
    }
    if local {
        let named = route.to_owned();
        let inside = tokio::task::spawn_blocking(move || stays_inside(&named)).await;
        if !inside.unwrap_or(false) {
            return Some(Served {
                status: 403,
                content_type: Some("text/plain;charset=UTF-8".into()),
                body: b"path escapes workspace root".to_vec(),
            });
        }
    }
    let res = transport
        .fetch(claudius_transport::Request::get(route))
        .await
        .ok()?;
    let content_type = res
        .headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    Some(Served {
        status: res.status,
        content_type,
        body: res.body.to_vec(),
    })
}

/// The preview server over the last live chat's transport (one per
/// transport, so the views keep their panes while it lasts).
#[derive(Default)]
struct Servers(Option<(Arc<dyn Transport>, PreviewServer)>);

impl Global for Servers {}

/// The preview server for the live chat's transport, if there is one; the
/// last one while no chat is live (its server still answers).
fn server(shell: &Shell, cx: &mut App) -> Option<PreviewServer> {
    if let Some((transport, rt)) = shell.live_chat().map(|c| c.transport()) {
        let same = cx
            .try_global::<Servers>()
            .and_then(|s| s.0.as_ref())
            .is_some_and(|(t, _)| Arc::ptr_eq(t, &transport));
        if !same {
            let server = preview_server_over(transport.clone(), rt, is_local(cx));
            cx.set_global(Servers(Some((transport, server))));
        }
    }
    cx.try_global::<Servers>()
        .and_then(|s| s.0.as_ref())
        .map(|(_, s)| s.clone())
}

/// Hands the bound transcript view its preview server.
pub(crate) fn sync(shell: &Shell, view: &Entity<TranscriptView>, cx: &mut Context<Shell>) {
    let server = server(shell, cx);
    view.update(cx, |v, cx| v.set_preview_server(server, cx));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_workspace_isnt_followed() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        // The workspace is reached through a link itself, as one under /tmp is.
        let real = dir.path().join("real");
        std::fs::create_dir_all(real.join(".out/site")).unwrap();
        std::fs::create_dir_all(dir.path().join("elsewhere")).unwrap();
        for file in [
            "real/a.css",
            "real/.env",
            "real/.out/site/a.css",
            "elsewhere/key",
        ] {
            std::fs::write(dir.path().join(file), "x").unwrap();
        }
        symlink(&real, dir.path().join("ws")).unwrap();
        for (to, link) in [
            ("a.css", "b.css"),
            (".env", "c.css"),
            ("../elsewhere/key", "d.css"),
            ("../elsewhere", "folder"),
        ] {
            symlink(to, real.join(link)).unwrap();
        }
        let root = dir.path().join("ws").to_str().unwrap().to_owned();
        for rel in ["a.css", "b.css", ".out/site/a.css", "not-there.css"] {
            assert!(file_stays_inside(&root, rel), "{rel}");
        }
        for rel in ["c.css", "d.css", "folder/key", "../elsewhere/key"] {
            assert!(!file_stays_inside(&root, rel), "{rel}");
        }
    }

    #[test]
    fn only_the_preview_route_is_fetched() {
        assert!(is_preview_route(
            "/api/workspaces/ws1/files/preview/site/index.html"
        ));
        for route in [
            "/api/sessions",
            "/api/workspaces/ws1/files?path=a&serve=1",
            "/api/workspaces//files/preview/a.html",
            "/api/workspaces/ws1/files/previewx/a.html",
            "/api/workspaces/ws1/files/preview/../../../sessions",
            "/api/workspaces/ws1/files/preview/./a.html",
            "https://example.com/api/workspaces/w/files/preview/a",
            "",
        ] {
            assert!(!is_preview_route(route), "{route}");
        }
    }
}
