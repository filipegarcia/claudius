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
//! `<tmp>/claudius-assets/<hash>.<ext>` (the extension from the media type,
//! [`open_ext`]). The browser tab only ever shows a file; the system's
//! default handler can run one, so only an inert, viewable type (PDF, text,
//! audio, video, a raster image: [`VIEWABLE`]) is opened, and anything else
//! is revealed in the file manager instead (U12d2, [`open_mode`]). A tool
//! card's "Open" follows the same rule ([`local_open_plan`], GF458).

use std::sync::Arc;

use claudius_assets::{AssetsData, AssetsEvent, AssetsScreen, RouteInfo};
use gpui_kit::{AnyElement, AppContext as _, Context, Entity, IntoElement, Subscription};

use crate::route::{Route, WorkspacePage};
use crate::shell::Shell;

/// The shell's Assets page: its data, then its screen.
#[derive(Default)]
pub(crate) struct AssetsSlot {
    screen: Option<(Entity<AssetsScreen>, Subscription)>,
    data: Option<Arc<dyn AssetsData>>,
}

/// The file "Open" writes: `<tmp>/claudius-assets/<hash>.<ext>`, the hash
/// and the extension ([`open_ext`]) kept to ASCII letters and digits
/// (`None` when the hash has none).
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
    let ext = clean(&open_ext(media_type));
    let ext = if ext.is_empty() {
        "bin".to_owned()
    } else {
        ext
    };
    Some(tmp.join("claudius-assets").join(format!("{name}.{ext}")))
}

/// The extension "Open" writes for `media_type`: the viewable text, audio
/// and video types by name (HTML as `txt`: a browser would run its
/// scripts), else the store's own (`ext_for`: the images, PDF, `bin`).
pub fn open_ext(media_type: &str) -> String {
    let essence = media_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let ext = match essence.as_str() {
        "text/plain" => "txt",
        "text/markdown" | "text/x-markdown" => "md",
        "application/json" | "text/json" => "json",
        "text/csv" => "csv",
        "text/x-log" => "log",
        "text/html" | "application/xhtml+xml" => "txt",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/mp4" | "audio/x-m4a" | "audio/aac" => "m4a",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/aiff" | "audio/x-aiff" => "aiff",
        "audio/ogg" => "ogg",
        "video/mp4" => "mp4",
        "video/quicktime" => "mov",
        "video/x-m4v" => "m4v",
        "video/webm" => "webm",
        _ => return claudius_core::asset_store::ext_for(media_type),
    };
    ext.to_owned()
}

/// The inert, viewable extensions "Open" hands to the system: PDF, text,
/// audio, video and the raster images (an SVG is a document a browser runs
/// scripts in).
pub const VIEWABLE: [&str; 23] = [
    "pdf", "txt", "md", "json", "csv", "log", "mp3", "wav", "m4a", "flac", "aiff", "ogg", "mp4",
    "mov", "m4v", "webm", "png", "jpg", "jpeg", "gif", "webp", "heic", "avif",
];

/// Extensions the system would run (an app, a script, an installer, a
/// workflow): never opened, whatever list they reach.
pub const NEVER_OPEN: [&str; 8] = [
    "app", "command", "sh", "terminal", "pkg", "dmg", "scpt", "workflow",
];

/// What "Open" does with the file it wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    /// Opened with the system's default handler.
    Open,
    /// Selected in the file manager (`open -R`), never launched.
    Reveal,
}

/// A file the system would run: an extension on [`NEVER_OPEN`], or none.
pub fn never_open(ext: &str) -> bool {
    let ext = ext.to_ascii_lowercase();
    ext.is_empty() || NEVER_OPEN.contains(&ext.as_str())
}

/// U12d2: [`OpenMode::Open`] only for a [`VIEWABLE`] extension that isn't
/// [`never_open`] (case-insensitive); everything else is revealed.
pub fn open_mode(ext: &str) -> OpenMode {
    let lower = ext.to_ascii_lowercase();
    if !never_open(&lower) && VIEWABLE.contains(&lower.as_str()) {
        OpenMode::Open
    } else {
        OpenMode::Reveal
    }
}

/// The file "Open" writes ([`open_path`]) and what it does with it
/// ([`open_mode`] of its extension).
pub fn open_plan(
    tmp: &std::path::Path,
    hash: &str,
    media_type: &str,
) -> Option<(std::path::PathBuf, OpenMode)> {
    let path = open_path(tmp, hash, media_type)?;
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some((path, open_mode(&ext)))
}

/// What a card's "Open" does with a file on this computer when the editor is the
/// system default (GF458): the file `path` really is (links followed, so its
/// type is checked on what opens, not on the name it was given), and
/// [`open_mode`] of it. The error says why it can't be opened: the path isn't
/// absolute, or no regular file is there.
pub fn local_open_plan(path: &str) -> Result<(std::path::PathBuf, OpenMode), String> {
    let given = std::path::Path::new(path);
    // `//host/share` is another computer on Windows: looking at it signs in there.
    if !given.is_absolute() || path.starts_with("//") || path.starts_with(r"\\") {
        return Err(format!("Can't open {path}: it isn't a full path."));
    }
    let real = given
        .canonicalize()
        .map_err(|_| format!("Can't open {path}: it isn't on this computer."))?;
    if !real.is_file() {
        return Err(format!("Can't open {path}: it isn't a file."));
    }
    let ext = real
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mode = open_mode(&ext);
    Ok((real, mode))
}

/// Hands the file to the system: opened through the app-built
/// `file:` URL's door ([`claudius_context_menu::open_app_url`]), or
/// revealed in the file manager (GPUI's `reveal_path`: `NSWorkspace`'s
/// select-in-Finder on macOS, no process spawned).
pub(crate) fn hand_to_system(path: &std::path::Path, mode: OpenMode, cx: &mut gpui_kit::App) {
    match mode {
        OpenMode::Open => {
            if let Ok(url) = url::Url::from_file_path(path) {
                claudius_context_menu::open_app_url(url.as_str(), &["file"], cx);
            }
        }
        OpenMode::Reveal => cx.reveal_path(path),
    }
}

impl Shell {
    /// Puts the Assets page on `/<ws>/assets`, over `data`.
    pub fn set_assets_data(&mut self, data: Arc<dyn AssetsData>, cx: &mut Context<Self>) {
        self.assets = AssetsSlot {
            data: Some(data),
            screen: None,
        };
        cx.notify();
    }

    /// The Assets page's screen, when the shell has one.
    pub fn assets_screen(&self) -> Option<Entity<AssetsScreen>> {
        self.assets.screen.as_ref().map(|(s, _)| s.clone())
    }
}

/// The page's screen, made on its first visit.
fn make(
    shell: &mut Shell,
    data: Arc<dyn AssetsData>,
    cx: &mut Context<Shell>,
) -> Entity<AssetsScreen> {
    let screen = cx.new(|cx| AssetsScreen::new(data, cx));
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
                let Some((path, mode)) = open_plan(&std::env::temp_dir(), hash, media_type) else {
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
                        cx.update(|cx| hand_to_system(&path, mode, cx));
                    }
                })
                .detach();
            }
        },
    );
    shell.assets.screen = Some((screen.clone(), sub));
    screen
}

/// Tells the screen the route's workspace and its root (each frame).
pub(crate) fn sync(shell: &mut Shell, cx: &mut Context<Shell>) {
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
    let screen = match (&shell.assets.screen, &shell.assets.data) {
        (Some((s, _)), _) => s.clone(),
        (None, Some(data)) if shell.on_page(|p| matches!(p, WorkspacePage::Assets)) => {
            make(shell, data.clone(), cx)
        }
        _ => return,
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
    use super::{OpenMode, local_open_plan, never_open, open_ext, open_mode, open_path, open_plan};
    use std::path::Path;

    /// GF458: a card's file opens only as a viewable type, checked on the file
    /// a link leads to; a path that isn't one says why.
    #[cfg(unix)]
    #[test]
    fn a_cards_file_opens_by_what_it_really_is() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let at = |name: &str| root.join(name).to_str().unwrap().to_owned();
        for name in [
            "notes.txt",
            "PHOTO.PNG",
            "run.tool",
            "main.rs",
            "a.webloc",
            "bare",
        ] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        std::fs::create_dir(root.join("Thing.pdf")).unwrap();
        for (link, to) in [("safe.txt", "run.tool"), ("tool.command", "notes.txt")] {
            std::os::unix::fs::symlink(root.join(to), root.join(link)).unwrap();
        }
        for (name, real, mode) in [
            ("notes.txt", "notes.txt", OpenMode::Open),
            ("PHOTO.PNG", "PHOTO.PNG", OpenMode::Open),
            ("run.tool", "run.tool", OpenMode::Reveal),
            ("main.rs", "main.rs", OpenMode::Reveal),
            ("a.webloc", "a.webloc", OpenMode::Reveal),
            ("bare", "bare", OpenMode::Reveal),
            ("safe.txt", "run.tool", OpenMode::Reveal),
            ("tool.command", "notes.txt", OpenMode::Open),
        ] {
            assert_eq!(
                local_open_plan(&at(name)),
                Ok((root.join(real), mode)),
                "{name}"
            );
        }
        for (path, why) in [
            (at("gone.txt"), "it isn't on this computer."),
            (at("run.tool#.txt"), "it isn't on this computer."),
            (at("Thing.pdf"), "it isn't a file."),
            ("~/notes.txt".to_owned(), "it isn't a full path."),
            ("notes.txt".to_owned(), "it isn't a full path."),
            ("//host/share/a.txt".to_owned(), "it isn't a full path."),
        ] {
            assert_eq!(
                local_open_plan(&path),
                Err(format!("Can't open {path}: {why}"))
            );
        }
    }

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

    #[test]
    fn open_names_the_viewable_types_by_their_media_type() {
        let tmp = Path::new("/tmp/x");
        let name = |t: &str| open_path(tmp, "ab12", t).unwrap();
        assert_eq!(
            name("text/plain"),
            Path::new("/tmp/x/claudius-assets/ab12.txt")
        );
        assert_eq!(
            name("Text/Markdown; charset=utf-8"),
            Path::new("/tmp/x/claudius-assets/ab12.md")
        );
        // HTML as text: a browser would run it.
        assert_eq!(
            name("text/html"),
            Path::new("/tmp/x/claudius-assets/ab12.txt")
        );
        assert_eq!(open_ext("application/json"), "json");
        assert_eq!(open_ext("text/csv"), "csv");
        assert_eq!(open_ext("audio/mpeg"), "mp3");
        assert_eq!(open_ext("video/quicktime"), "mov");
        // The rest is the store's own naming.
        assert_eq!(open_ext("application/pdf"), "pdf");
        assert_eq!(open_ext("image/png"), "png");
        assert_eq!(open_ext("image/svg+xml"), "svg");
        assert_eq!(open_ext("application/x-sh"), "bin");
        assert_eq!(open_ext("application/x-apple-diskimage"), "bin");
    }

    #[test]
    fn only_inert_viewable_types_are_opened_the_rest_is_revealed() {
        // U12d2: the allowlist opens...
        for ext in [
            "pdf", "txt", "md", "json", "csv", "log", "mp3", "wav", "m4a", "mp4", "mov", "webm",
            "png", "jpg", "gif", "webp", "heic", "PDF", "Txt",
        ] {
            assert_eq!(open_mode(ext), OpenMode::Open, "{ext}");
        }
        // ...and nothing the system would run, or an unknown type, is.
        for ext in [
            "app",
            "command",
            "sh",
            "terminal",
            "pkg",
            "dmg",
            "scpt",
            "workflow",
            "APP",
            "Command",
            "",
            "bin",
            "svg",
            "html",
            "htm",
            "zip",
            "exe",
            "jar",
            "py",
            "webloc",
            "fileloc",
            "objectObject",
        ] {
            assert_eq!(open_mode(ext), OpenMode::Reveal, "{ext:?}");
        }
        for ext in [
            "app", "command", "sh", "terminal", "pkg", "dmg", "scpt", "workflow", "",
        ] {
            assert!(never_open(ext), "{ext:?}");
        }
        assert!(never_open("SH"));
        assert!(!never_open("rs"));
        assert!(!never_open("pdf"));
    }

    #[test]
    fn the_plan_follows_the_written_extension() {
        let tmp = Path::new("/tmp/x");
        let plan = |t: &str| open_plan(tmp, "ab12", t).unwrap();
        assert_eq!(
            plan("application/pdf"),
            (
                Path::new("/tmp/x/claudius-assets/ab12.pdf").to_path_buf(),
                OpenMode::Open
            )
        );
        assert_eq!(plan("text/html").1, OpenMode::Open);
        assert_eq!(plan("audio/mpeg").1, OpenMode::Open);
        // A zip, a script, a disk image, an SVG: written, then revealed.
        for t in [
            "application/zip",
            "application/x-sh",
            "application/x-apple-diskimage",
            "application/octet-stream",
            "image/svg+xml",
            "__proto__",
            "constructor",
        ] {
            assert_eq!(plan(t).1, OpenMode::Reveal, "{t}");
        }
        assert_eq!(open_plan(tmp, "/..", "application/pdf"), None);
    }
}
