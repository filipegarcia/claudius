//! The Assets route (U12d): claudius-assets' [`AssetsScreen`] as the content
//! area on `/<ws>/assets`, once [`Shell::set_assets_data`] gave it data (the
//! route draws its placeholder without). Each frame the screen is told the
//! route's workspace and its root (`useActiveCwd`): another workspace is a
//! new page, even over the same root, and a new root under the same workspace
//! (its `rootPath` moved by another client, seen at the shell's next list
//! read) keeps the page and runs its `[cwd]` code again (U21p6i4). `None`
//! elsewhere unmounts the page, as leaving the React route does, and so does
//! a workspace the list doesn't hold while `WorkspaceIdGuard` renders nothing
//! for it (components/nav/WorkspaceRedirects.tsx:183). One the guard keeps
//! once the list drops it (another client's delete, U21p6i6) keeps the page,
//! which then reads the active workspace's root, as `useActiveCwd` follows
//! `activeId` (U21p6b7). Its links ("Chat", a use's `/?session=…&at=…`) go
//! through the shell's router. The detail's "Open" for a file that isn't an
//! image (a new browser tab on the route in the TS) writes the bytes to
//! `<tmp>/claudius-assets/<hash>.<ext>` and opens that with the system.

use std::sync::Arc;

use claudius_assets::{AssetsData, AssetsEvent, AssetsScreen, RouteInfo};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Assets page: its screen, once it has data.
#[derive(Default)]
pub(crate) struct AssetsSlot {
    screen: Option<(Entity<AssetsScreen>, Subscription)>,
    data: Option<Arc<dyn AssetsData>>,
}

/// The file "Open" writes: `<tmp>/claudius-assets/<hash>.<ext>`, the hash
/// and the extension kept to ASCII letters and digits (`None` when the
/// hash has none).
pub fn open_path(
    tmp: &std::path::Path,
    hash: &str,
    media_type: &str,
) -> Option<std::path::PathBuf> {
    let clean = |s: &str| -> String { s.chars().filter(char::is_ascii_alphanumeric).collect() };
    let name = clean(hash);
    if name.is_empty() {
        return None;
    }
    let ext = clean(&claudius_core::asset_store::ext_for(media_type));
    let ext = if ext.is_empty() {
        "bin".to_owned()
    } else {
        ext
    };
    Some(tmp.join("claudius-assets").join(format!("{name}.{ext}")))
}

impl Shell {
    /// Puts the Assets page on `/<ws>/assets`, over `data`.
    pub fn set_assets_data(&mut self, data: Arc<dyn AssetsData>, cx: &mut Context<Self>) {
        let screen = cx.new(|cx| AssetsScreen::new(data.clone(), cx));
        let sub = cx.subscribe(
            &screen,
            |this: &mut Shell, _, ev: &AssetsEvent, cx| match ev {
                AssetsEvent::Navigate(url) => this.open_url(url, cx),
                AssetsEvent::Open {
                    cwd,
                    hash,
                    media_type,
                } => {
                    let Some(data) = this.assets.data.clone() else {
                        return;
                    };
                    let Some(path) = open_path(&std::env::temp_dir(), hash, media_type) else {
                        return;
                    };
                    let fut = data.image(cwd, hash);
                    cx.spawn(async move |_, cx| {
                        let Some((bytes, _)) = fut.await else {
                            return;
                        };
                        let written = path
                            .parent()
                            .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
                            && std::fs::write(&path, bytes).is_ok();
                        if written {
                            let url = format!("file://{}", path.display());
                            cx.update(|cx| cx.open_url(&url));
                        }
                    })
                    .detach();
                }
            },
        );
        self.assets = AssetsSlot {
            screen: Some((screen, sub)),
            data: Some(data),
        };
        cx.notify();
    }

    /// The Assets page's screen, when the shell has one.
    pub fn assets_screen(&self) -> Option<Entity<AssetsScreen>> {
        self.assets.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// Tells the screen the route's workspace and its root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(screen) = shell.assets_screen() else {
        return;
    };
    let state = shell.state();
    // The route's page over `useActiveCwd()`: on a workspace the list
    // dropped that the guard keeps, the active workspace's root (U21p6b7).
    let route = match state.route() {
        Route::Workspace {
            page: WorkspacePage::Assets,
            ..
        } => state.page_workspace().map(|p| RouteInfo {
            workspace: p.route.to_owned(),
            cwd: p.cwd(),
        }),
        _ => None,
    };
    let theme = shell.theme;
    screen.update(cx, |s, cx| s.sync(route, theme, cx));
}

/// The content area on the Assets route, when the shell has the screen.
pub(crate) fn element(shell: &Shell) -> Option<AnyElement> {
    shell
        .assets
        .screen
        .as_ref()
        .map(|(s, _)| s.clone().into_any_element())
}

#[cfg(test)]
mod tests {
    use super::open_path;
    use std::path::Path;

    #[test]
    fn open_writes_under_its_own_folder() {
        let tmp = Path::new("/tmp/x");
        assert_eq!(
            open_path(tmp, "ab12", "application/pdf").unwrap(),
            Path::new("/tmp/x/claudius-assets/ab12.pdf")
        );
        assert_eq!(
            open_path(tmp, "ab12", "application/zip").unwrap(),
            Path::new("/tmp/x/claudius-assets/ab12.bin")
        );
        // A hash or a type can't leave the folder.
        assert_eq!(
            open_path(tmp, "../../etc/passwd", "image/png").unwrap(),
            Path::new("/tmp/x/claudius-assets/etcpasswd.png")
        );
        assert_eq!(
            open_path(tmp, "x", "__proto__").unwrap(),
            Path::new("/tmp/x/claudius-assets/x.objectObject")
        );
        assert_eq!(open_path(tmp, "/..", "image/png"), None);
    }
}
