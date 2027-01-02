//! Links to the app's own address (GF60): with `CLAUDIUS_APP_REMOTE` a reply
//! or a file can link to a page of that server (`internal-allow` in
//! `electron/main.ts`, whose window shows it). Here the main window goes to
//! the page. What is no page (a route under `/api`, a file) opens in the
//! system browser, as before.

use std::sync::Arc;

use gpui_kit::{App, Entity};
use url::{Position, Url};

use crate::route::{self, Route, WorkspacePage, Workspaces};
use crate::shell::Shell;
use crate::{deep_links, link_target, main_window};

/// Sends the clicks on links to the app's own address to `shell`.
pub fn install(shell: &Entity<Shell>, cx: &mut App) {
    let shell = shell.downgrade();
    let open = move |url: &str, cx: &mut App| {
        let (shell, url) = (shell.clone(), url.to_owned());
        // The click can come from inside the shell's own update.
        cx.defer(move |cx| {
            let opened = shell.update(cx, |shell, cx| {
                let Some(path) = page(&url, shell.state()) else {
                    return false;
                };
                deep_links::open_page(shell, &path, cx);
                true
            });
            if opened.unwrap_or(false) {
                main_window::show_main(cx);
            } else {
                claudius_context_menu::open_external(&url, cx);
            }
        });
    };
    link_target::set_internal_handler(Some(Arc::new(open)), cx);
}

/// The path, query and fragment of a link to one of the app's pages.
fn page(url: &str, known: &dyn Workspaces) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let path = &url[Position::BeforePath..];
    // Any other first segment would be a workspace's id.
    if let Some(Route::Workspace { id, .. }) = Route::parse(path)
        && !route::is_workspace_id(&id)
        && !known.exists(&id)
    {
        return None;
    }
    (!matches!(route::resolve(path, known), Route::NotFound { .. })).then(|| path.to_owned())
}

/// The chat session a page's URL names, and its workspace.
pub(crate) fn named_session(path: &str) -> Option<(String, String)> {
    match Route::parse(path)? {
        Route::Workspace {
            id,
            page: WorkspacePage::Chat { session: Some(s) },
        } => Some((id, s)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct One;

    impl Workspaces for One {
        fn exists(&self, id: &str) -> bool {
            id == "wks_0123456789ab"
        }
        fn active(&self) -> Option<String> {
            self.first()
        }
        fn first(&self) -> Option<String> {
            Some("wks_0123456789ab".into())
        }
    }

    #[test]
    fn only_pages_open_in_the_app() {
        let of = |path: &str| page(&format!("http://studio:3000{path}"), &One);
        for path in [
            "/",
            "/settings#self-update",
            "/sessions",
            "/wks_0123456789ab?session=s1",
            "/wks_0123456789ab/files?path=a%20b.rs",
            // A workspace that is gone: the app's start page.
            "/wks_ba9876543210",
        ] {
            assert_eq!(of(path).as_deref(), Some(path));
        }
        for path in ["/api/sessions", "/api/files", "/favicon.ico", "/a/b/c/d"] {
            assert_eq!(of(path), None, "{path}");
        }
        assert_eq!(page("not a link", &One), None);
    }
}
