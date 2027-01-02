//! `/export`'s download (U07i): ChatSurface's `window.open(
//! "/api/sessions/export/<id>", "_blank")` (ChatSurface.tsx:1326), saved
//! natively.
//!
//! In the desktop app that `window.open` is an app URL, so Electron's
//! window-open policy lets it open a child window (`internal-allow`,
//! electron/main.ts:467); the route answers with an `attachment`, which
//! turns the load into a download. Electron has no `will-download` handler
//! (none in `electron/`), so it does what `DownloadItem.setSavePath`'s docs
//! say happens without one: the save dialog, opening in the Downloads
//! folder with the `Content-Disposition` file name. So here: the request
//! the browser makes, over the chat's transport (the engine's ported route
//! answers it); then GPUI's save panel ([`SaveTo::Dialog`], in
//! `~/Downloads`, the name filled in), and the body written there byte for
//! byte. Cancelling the panel saves nothing.
//!
//! An error has no TS toast: the child window shows the route's error body
//! (`failed to export session`) or Chromium's error page. Here that text
//! is the chat's toast. The blank child window Electron leaves is not
//! reproduced.
//!
//! Seams for tests: [`Shell::set_save_to`] ([`SaveTo::Dir`]: straight into
//! a directory, never the user's) and [`Shell::set_page_fetch`] (the
//! response, for a shell with no live chat).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::BoxFuture;
use gpui_kit::{Context, Window};

use crate::sessions::live::attachment_filename;
use crate::shell::Shell;

/// The page URLs that are downloads (the `/export` route's).
pub const EXPORT_PREFIX: &str = "/api/sessions/export/";

/// A page's response, as a download reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageResponse {
    pub status: u16,
    /// The `Content-Disposition` header's bytes, if any.
    pub content_disposition: Option<Vec<u8>>,
    pub body: Vec<u8>,
}

/// The page's GET of a URL (origin-relative): the response, or the page's
/// rejection text (`Failed to fetch`).
pub type PageFetch =
    Arc<dyn Fn(&str) -> BoxFuture<'static, Result<PageResponse, String>> + Send + Sync>;

/// Where a download goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveTo {
    /// The save panel, opening in this folder with the file's name.
    Dialog(PathBuf),
    /// Straight into this folder under the file's name (tests).
    Dir(PathBuf),
}

impl Default for SaveTo {
    /// The panel in the Downloads folder (Electron's `app.getPath("downloads")`).
    fn default() -> Self {
        SaveTo::Dialog(claudius_core::paths::home_dir().join("Downloads"))
    }
}

/// How a download ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Downloaded {
    /// Written to this path.
    Saved(PathBuf),
    /// The save panel was cancelled.
    Cancelled,
    /// It failed; the toast's text.
    Failed(String),
}

/// The shell's downloads: the seams and what happened last.
#[derive(Default)]
pub(crate) struct Downloads {
    fetch: Option<PageFetch>,
    save: SaveTo,
    done: Vec<(String, Downloaded)>,
}

/// Whether a page URL is a download this module saves.
pub fn is_download(url: &str) -> bool {
    url.starts_with(EXPORT_PREFIX)
}

/// The file's name: the `Content-Disposition` `filename` (what the TS's
/// route sends: `claudius-session-<id>.txt`), else the URL's last path
/// segment; made safe to put in a folder (Chromium replaces the
/// characters a file name can't hold): no path separators, `:` or
/// control characters, and never empty, `.` or `..`.
pub fn file_name(url: &str, content_disposition: Option<&[u8]>) -> String {
    let from_header = content_disposition.and_then(attachment_filename);
    let raw = from_header.unwrap_or_else(|| {
        let path = url.split(['?', '#']).next().unwrap_or_default();
        path.rsplit('/').next().unwrap_or_default().to_owned()
    });
    let safe: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let safe = safe.trim();
    if safe.is_empty() || safe == "." || safe == ".." {
        "download".into()
    } else {
        safe.to_owned()
    }
}

/// The toast for a response that isn't a download (`!res.ok`): the body
/// the child window would show, else its status.
pub fn error_text(res: &PageResponse) -> String {
    let text = String::from_utf8_lossy(&res.body);
    let text = text.trim();
    if text.is_empty() {
        format!("HTTP {}", res.status)
    } else {
        text.to_owned()
    }
}

/// `dir` joined with a [`file_name`], checked to stay in `dir`.
fn in_dir(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let target = dir.join(name);
    if target.parent() != Some(dir) {
        return Err(format!("Export failed: {name} isn't a file name"));
    }
    Ok(target)
}

/// Writes `bytes` as `<stem>.<ext>` in `dir`, or as `<stem> (1).<ext>` and so
/// on when that name is taken: no file is replaced. Returns the name.
pub(crate) fn write_new(
    dir: &Path,
    stem: &str,
    ext: &str,
    bytes: &[u8],
) -> std::io::Result<String> {
    use std::io::{ErrorKind, Write as _};
    for n in 0..1000 {
        let name = match n {
            0 => format!("{stem}.{ext}"),
            n => format!("{stem} ({n}).{ext}"),
        };
        let path = dir.join(&name);
        let mut new = std::fs::OpenOptions::new();
        new.write(true).create_new(true);
        // A backup holds keys and tokens: the owner's alone.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
        match new.open(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes) {
                    // Half a backup isn't one.
                    let _ = std::fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(name);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

impl Shell {
    /// Where downloads go (default: the save panel in `~/Downloads`).
    pub fn set_save_to(&mut self, save: SaveTo) {
        self.downloads.save = save;
    }

    /// Fetches the downloads' pages with `fetch` instead of the live
    /// chat's transport.
    pub fn set_page_fetch(&mut self, fetch: PageFetch) {
        self.downloads.fetch = Some(fetch);
    }

    /// The downloads that ended, oldest first: the URL and how.
    pub fn downloads(&self) -> &[(String, Downloaded)] {
        &self.downloads.done
    }

    /// `window.open(url, "_blank")` on a download: fetch it, ask where
    /// (or put it in the test's folder), write the body. `false` (nothing
    /// started) with nothing to fetch it over: no live chat, no seam.
    pub(crate) fn download(
        &mut self,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let url = url.to_owned();
        let fetch = match (&self.downloads.fetch, self.live_chat()) {
            (Some(f), _) => f(&url),
            (None, Some(chat)) => {
                let rx = chat.get(&url);
                Box::pin(async move {
                    match rx.await {
                        Ok(Ok(res)) => Ok(PageResponse {
                            status: res.status,
                            content_disposition: res
                                .headers
                                .get("content-disposition")
                                .map(|v| v.as_bytes().to_vec()),
                            body: res.body.to_vec(),
                        }),
                        Ok(Err(e)) => Err(e.page_text().to_owned()),
                        // The chat went before it answered.
                        Err(_) => Err(claudius_transport::FAILED_TO_FETCH.to_owned()),
                    }
                })
            }
            (None, None) => return false,
        };
        let save = self.downloads.save.clone();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = async {
                let res = fetch.await.map_err(Downloaded::Failed)?;
                if !(200..300).contains(&res.status) {
                    return Err(Downloaded::Failed(error_text(&res)));
                }
                let name = file_name(&url, res.content_disposition.as_deref());
                let path = match save {
                    SaveTo::Dir(dir) => in_dir(&dir, &name).map_err(Downloaded::Failed)?,
                    SaveTo::Dialog(dir) => {
                        let asked = cx
                            .update(|_, cx| cx.prompt_for_new_path(&dir, Some(&name)))
                            .map_err(|e| Downloaded::Failed(e.to_string()))?;
                        match asked.await {
                            Ok(Ok(Some(p))) => p,
                            Ok(Err(e)) => return Err(Downloaded::Failed(e.to_string())),
                            _ => return Err(Downloaded::Cancelled),
                        }
                    }
                };
                let body = res.body;
                let at = path.clone();
                cx.background_executor()
                    .spawn(async move { std::fs::write(&at, body) })
                    .await
                    .map_err(|e| Downloaded::Failed(format!("Export failed: {e}")))?;
                Ok(path)
            }
            .await;
            let done = match outcome {
                Ok(path) => Downloaded::Saved(path),
                Err(d) => d,
            };
            this.update(cx, |this, cx| {
                if let Downloaded::Failed(text) = &done
                    && let Some(c) = this.composer()
                {
                    let text = text.clone();
                    c.update(cx, |c, cx| c.show_toast(text, cx));
                }
                this.downloads.done.push((url, done));
                cx.notify();
            })
            .ok();
        })
        .detach();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_written_file_is_its_owner_s_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let name = write_new(dir.path(), "backup", "json", b"{}").unwrap();
        let meta = std::fs::metadata(dir.path().join(name)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn the_name_is_the_attachment_s_filename() {
        // The route: `attachment; filename="claudius-session-${id}.txt"`.
        let cd = b"attachment; filename=\"claudius-session-s1.txt\"";
        assert_eq!(
            file_name("/api/sessions/export/s1", Some(cd)),
            "claudius-session-s1.txt"
        );
        // No header (or no filename in it): the URL's last segment.
        assert_eq!(file_name("/api/sessions/export/s1?dir=%2Fa", None), "s1");
        assert_eq!(
            file_name("/api/sessions/export/s1#x", Some(b"attachment")),
            "s1"
        );
    }

    #[test]
    fn the_name_can_t_leave_the_folder() {
        for (cd, want) in [
            (
                &b"attachment; filename=\"../../evil.txt\""[..],
                ".._.._evil.txt",
            ),
            (b"attachment; filename=\"a\\\\b:c.txt\"", "a_b_c.txt"),
            (b"attachment; filename=\"a\tb.txt\"", "a_b.txt"),
            (b"attachment; filename=\"..\"", "download"),
            (b"attachment; filename=\" . \"", "download"),
            (b"attachment; filename=\" x.txt \"", "x.txt"),
        ] {
            assert_eq!(
                file_name("/api/sessions/export/s1", Some(cd)),
                want,
                "{cd:?}"
            );
        }
        assert_eq!(file_name("/api/sessions/export/", None), "download");
        let dir = Path::new("/tmp/dl");
        assert_eq!(in_dir(dir, "a.txt"), Ok(dir.join("a.txt")));
        assert!(in_dir(dir, "../a.txt").is_err());
        assert!(in_dir(dir, "a/b.txt").is_err());
    }

    #[test]
    fn an_error_shows_the_body_the_window_would() {
        let res = |status, body: &[u8]| PageResponse {
            status,
            content_disposition: None,
            body: body.to_vec(),
        };
        assert_eq!(
            error_text(&res(500, b"failed to export session")),
            "failed to export session"
        );
        assert_eq!(error_text(&res(404, b"  \n")), "HTTP 404");
        assert_eq!(error_text(&res(502, b"bad \xff")), "bad \u{fffd}");
    }

    #[test]
    fn only_the_export_route_is_a_download() {
        assert!(is_download("/api/sessions/export/s1"));
        assert!(!is_download("/api/sessions/s1/export"));
        assert!(!is_download("/settings"));
    }

    #[test]
    fn downloads_ask_in_the_downloads_folder_by_default() {
        assert_eq!(
            SaveTo::default(),
            SaveTo::Dialog(claudius_core::paths::home_dir().join("Downloads"))
        );
    }
}
