//! The static UI (N05): Next's `output: "export"` build of the React app
//! (N04) served by this binary, so pages no longer need a Next server.
//!
//! [`crate::pages`] runs N02's rules first and hands what they let through
//! to [`StaticUi::serve`] when the binary has a UI ([`crate::AppState::ui`]):
//! - a directory (`--ui-dir`), through tower-http's `ServeFile` (the
//!   single-file `ServeDir`): `Last-Modified`, `If-Modified-Since` → 304,
//!   `If-Unmodified-Since` → 412, `Range` and `HEAD`;
//! - or the bundle built into the binary (the `embed-ui` feature,
//!   rust-embed): a strong `ETag` (the file's SHA-256), `Last-Modified` when
//!   rust-embed recorded one, `If-None-Match` / `If-Modified-Since` → 304 and
//!   `HEAD`, no ranges.
//!
//! Without one, pages are proxied to Next as before. With neither a UI nor
//! Next (the native app's in-process engine, `--no-next --no-ui`),
//! [`RELEASE_NOTES`] alone is still answered, from the copy of
//! `public/release-notes.json` built into the binary (U14e3, build.rs),
//! through a one-file memory UI, so with the memory UI's headers.
//!
//! **URL → file**, in the layout `next build` exports with
//! `trailingSlash: false` (`export/index.js`):
//! - a page `/<p>` → `<p>.html`; `/` → `index.html`;
//! - its navigation payload `/<p>.txt` (`/index.txt` for `/`) → `<p>.txt`
//!   (`router-reducer/fetch-server-response.js`);
//! - a prefetched segment `/<p>/__next.<key>.txt` → `<p>/__next.<key>.txt`
//!   (`segment-cache/cache.js`); at the root, `/__next.<key>.txt`;
//! - anything else (`_next/**`, `public/`, the app's metadata icons) as
//!   written.
//!
//! Page files follow Next's `normalizePagePath`: `/` is `index`, and a page
//! under `/index` would be `index/index…`. A `.txt` file name with no page
//! behind it (`/robots.txt`) resolves to itself, as `<p>.txt` is the name.
//!
//! **Placeholders.** Export mode prerenders each dynamic segment once, with
//! one placeholder value from N04's `generateStaticParams`. A page is looked
//! up as written first (`/customize/settings` is a static sibling and wins),
//! then with its ids replaced:
//! - `/wks_<12 hex>/…` → `__ws__/…`, and `/<ws>/sessions/<id>/…` →
//!   `__ws__/sessions/__sid__/…`;
//! - `/customize/<id>/…` → `customize/__cust__/…`;
//! - `/sessions/<rest…>`, `/dev/<rest…>` (the bare `[[...rest]]` stubs) →
//!   `sessions` / `dev`, their empty match. N02's R2 redirects every GET and
//!   HEAD there before a file is looked up, so only another method gets here.
//!
//! A page whose own path has a `_`-led segment is never served: Next doesn't
//! route private folders or its internal `/_not-found`, and the placeholder
//! files are only reached through the mapping above. Neither is `/404` (the
//! export's `404.html` is the not-found page, not a route) nor a `.html` URL,
//! which Next doesn't have either.
//!
//! **Not found.** A document path no file answers gets `404.html` with a
//! 404, as Next's own server renders its not-found page with a 404 (and the
//! static hosts its docs name, `serve` and nginx's `error_page`, do the
//! same). The root shell (an SPA's 200 fallback) would hydrate the root page
//! under another URL. An asset, payload or segment miss is a bare 404: the
//! router treats any non-OK payload as "load the document instead".
//! A method other than GET / HEAD on a file is a 405 with `Allow: GET, HEAD`
//! (Next's answer for a static file); on no file, the same 404s.
//!
//! **Cache headers.** `_next/static/**` is content-hashed: `public,
//! max-age=31536000, immutable`, Next's own (`router-server.js`). HTML and
//! the `.txt` payloads: `no-cache` (revalidate every time; the validators
//! make that a 304). Next sends prerendered pages `s-maxage=31536000`, a
//! CDN directive that browsers can only revalidate since Next sends no
//! `Last-Modified`; this server does send one, which would let a browser
//! cache a stale shell heuristically across an update. Anything else
//! (`public/`, the icons) gets `public, max-age=0`, as Next's `send` does.
//! 404s are `no-cache` too.
//!
//! **Path safety.** URL segments are percent-decoded one by one (as
//! `ServeDir` does), and a segment that is empty, `.`-led (`.`, `..`,
//! dotfiles) or decodes to `/`, `\` or NUL ends the lookup. The disk sink
//! then resolves each candidate against the root with Node's `path.resolve`
//! and checks it is inside, right above the `fs` calls (PORT_PLAN's Security
//! rules).

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use claudius_core::node_path;
use sha2::{Digest, Sha256};
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::pages::is_workspace_id;

/// `_next/static/**`: content-hashed, so cached for a year.
pub const IMMUTABLE: &str = "public, max-age=31536000, immutable";
/// HTML, the router payloads and every 404: revalidate each time.
pub const NO_CACHE: &str = "no-cache";
/// The rest (`public/`, the metadata icons): Next's `send` default.
pub const PUBLIC: &str = "public, max-age=0";

/// N04's placeholder values for the dynamic segments.
pub const WS: &str = "__ws__";
pub const SID: &str = "__sid__";
pub const CUST: &str = "__cust__";

/// The file a prefetched segment is fetched from: `__next.<key>.txt`.
const SEGMENT_PREFIX: &str = "__next.";

/// What a request asks for, besides the page it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Payload {
    /// The path itself: a document, or an asset.
    Plain,
    /// The router's navigation payload: `<p>.txt`, `/index.txt` for `/`.
    Txt,
    /// A prefetched segment: `<p>/__next.<key>.txt`, by its raw file name.
    Segment(String),
}

/// Split a router payload URL into the page it belongs to and its suffix, so
/// N02's rules can run on the page. Next's own files (`/_next/**`) and a
/// name whose page would have a `.` in it are no payload.
pub fn split_payload(path: &str) -> (&str, Payload) {
    if path.starts_with("/_next/") {
        return (path, Payload::Plain);
    }
    let Some((dir, name)) = path.rsplit_once('/') else {
        return (path, Payload::Plain);
    };
    if name.starts_with(SEGMENT_PREFIX)
        && name.ends_with(".txt")
        && name.len() > SEGMENT_PREFIX.len() + ".txt".len()
    {
        let page = if dir.is_empty() { "/" } else { dir };
        return (page, Payload::Segment(name.to_owned()));
    }
    if path == "/index.txt" {
        return ("/", Payload::Txt);
    }
    if let Some(stem) = name.strip_suffix(".txt")
        && !stem.is_empty()
        && !stem.contains('.')
    {
        return (&path[..path.len() - ".txt".len()], Payload::Txt);
    }
    (path, Payload::Plain)
}

/// A rule's redirect for a payload URL: the same suffix on the new page, as
/// the client builds it (`/` → `/index.txt`, `/__next.<key>.txt`).
pub fn reattach(location: &str, payload: &Payload) -> String {
    let (path, query) = match location.find('?') {
        Some(i) => location.split_at(i),
        None => (location, ""),
    };
    match payload {
        Payload::Plain => location.to_owned(),
        Payload::Txt if path.ends_with('/') => format!("{path}index.txt{query}"),
        Payload::Txt => format!("{path}.txt{query}"),
        Payload::Segment(name) if path.ends_with('/') => format!("{path}{name}{query}"),
        Payload::Segment(name) => format!("{path}/{name}{query}"),
    }
}

/// One URL segment, percent-decoded, or `None` when no file may answer it:
/// empty (`//`), `.`-led (`.`, `..`, a dotfile), or decoding to a separator,
/// a backslash or a NUL.
fn decode_segment(raw: &str) -> Option<String> {
    let s = percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .ok()?;
    let ok = !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\\', '\0']);
    ok.then(|| s.into_owned())
}

/// A page path's segments, decoded (`/` has none).
fn segments(page: &str) -> Option<Vec<String>> {
    let rest = page.strip_prefix('/')?;
    if rest.is_empty() {
        return Some(Vec::new());
    }
    rest.split('/').map(decode_segment).collect()
}

/// The page with its ids replaced by N04's placeholders, or `None` when it
/// has no dynamic segment.
fn placeholders<'a>(segs: &[&'a str]) -> Option<Vec<&'a str>> {
    let mut out = Vec::with_capacity(segs.len());
    match segs {
        [ws, rest @ ..] if is_workspace_id(ws) => {
            out.push(WS);
            match rest {
                ["sessions", _, tail @ ..] => {
                    out.extend(["sessions", SID]);
                    out.extend_from_slice(tail);
                }
                _ => out.extend_from_slice(rest),
            }
        }
        ["customize", _, tail @ ..] => {
            out.extend(["customize", CUST]);
            out.extend_from_slice(tail);
        }
        [stub @ ("sessions" | "dev"), _, ..] => out.push(*stub),
        _ => return None,
    }
    Some(out)
}

/// Whether a page may be served at all (see the module doc).
fn routable(segs: &[&str]) -> bool {
    segs != ["404"] && !segs.iter().any(|s| s.starts_with('_'))
}

/// `normalizePagePath(<page>)` with the extension: `/` → `index.<ext>`, and
/// a page under `/index` keeps its own `index/` prefix.
fn page_file(segs: &[&str], ext: &str) -> String {
    match segs.first() {
        None => format!("index.{ext}"),
        Some(&"index") => format!("index/{}.{ext}", segs.join("/")),
        Some(_) => format!("{}.{ext}", segs.join("/")),
    }
}

/// The export's files that may answer, in order: as written, then with the
/// placeholders.
pub fn candidates(page: &str, payload: &Payload) -> Vec<String> {
    let Some(owned) = segments(page) else {
        return Vec::new();
    };
    let segs: Vec<&str> = owned.iter().map(String::as_str).collect();
    if let Payload::Plain = payload
        && segs.last().is_some_and(|s| s.contains('.'))
    {
        // An asset: only as written, and never a page's `.html`.
        return if segs.last().is_some_and(|s| s.ends_with(".html")) {
            Vec::new()
        } else {
            vec![segs.join("/")]
        };
    }
    if !routable(&segs) {
        return Vec::new();
    }
    let mut forms = vec![segs.clone()];
    forms.extend(placeholders(&segs));
    let name = match payload {
        Payload::Segment(raw) => match decode_segment(raw) {
            Some(name) => Some(name),
            None => return Vec::new(),
        },
        _ => None,
    };
    forms
        .iter()
        .map(|form| match (payload, &name) {
            (Payload::Segment(_), Some(name)) if form.is_empty() => name.clone(),
            (Payload::Segment(_), Some(name)) => format!("{}/{name}", form.join("/")),
            (Payload::Txt, _) => page_file(form, "txt"),
            _ => page_file(form, "html"),
        })
        .collect()
}

/// Whether a miss on this path is a document's (`404.html`) rather than an
/// asset's (a bare 404).
fn is_document(page: &str, payload: &Payload) -> bool {
    *payload == Payload::Plain && !page.rsplit('/').next().unwrap_or("").contains('.')
}

/// `Cache-Control` for a served file, by its name in the export.
pub fn cache_control(name: &str) -> &'static str {
    if name.starts_with("_next/static/") {
        IMMUTABLE
    } else if name.ends_with(".html") || name.ends_with(".txt") {
        NO_CACHE
    } else {
        PUBLIC
    }
}

/// `Content-Type` by extension: Next's `send` types (mime 1.6) with its
/// charset rule (text, JavaScript and JSON are UTF-8), lower-cased.
pub fn content_type(name: &str) -> &'static str {
    let file = name.rsplit('/').next().unwrap_or(name);
    let ext = file.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "xml" => "application/xml",
        _ => "application/octet-stream",
    }
}

fn is_read(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD)
}

/// Another method on a file: 405, as Next answers it for a static file.
fn method_not_allowed() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(header::ALLOW, "GET, HEAD")],
    )
        .into_response()
}

/// A file the export holds in memory.
struct MemFile {
    data: Bytes,
    /// `"<sha-256 hex>"`.
    etag: String,
    last_modified: Option<SystemTime>,
}

/// The export as a name → bytes map: what the `embed-ui` feature builds, and
/// what a test can build from a fixture.
#[derive(Default)]
pub struct MemoryUi {
    files: std::collections::HashMap<String, MemFile>,
}

impl MemoryUi {
    pub fn new() -> MemoryUi {
        MemoryUi::default()
    }

    /// Add a file by its name in the export (`_next/static/…`, `index.html`).
    pub fn insert(
        &mut self,
        name: impl Into<String>,
        data: impl Into<Bytes>,
        last_modified: Option<SystemTime>,
    ) {
        let data = data.into();
        let sha: [u8; 32] = Sha256::digest(&data).into();
        self.insert_hashed(name.into(), data, sha, last_modified);
    }

    fn insert_hashed(
        &mut self,
        name: String,
        data: Bytes,
        sha256: [u8; 32],
        last_modified: Option<SystemTime>,
    ) {
        let hex: String = sha256.iter().map(|b| format!("{b:02x}")).collect();
        let file = MemFile {
            data,
            etag: format!("\"{hex}\""),
            last_modified,
        };
        self.files.insert(name, file);
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The first candidate it has, answered.
    fn serve(
        &self,
        names: &[String],
        method: &Method,
        req: &HeaderMap,
    ) -> Option<(String, Response)> {
        let (name, file) = names
            .iter()
            .find_map(|n| self.files.get(n).map(|f| (n, f)))?;
        if !is_read(method) {
            return Some((name.clone(), method_not_allowed()));
        }
        let mut headers = HeaderMap::new();
        if let Ok(v) = HeaderValue::from_str(&file.etag) {
            headers.insert(header::ETAG, v);
        }
        if let Some(lm) = file.last_modified
            && let Ok(v) = HeaderValue::from_str(&httpdate::fmt_http_date(lm))
        {
            headers.insert(header::LAST_MODIFIED, v);
        }
        if fresh(req, &file.etag, file.last_modified) {
            return Some((
                name.clone(),
                (StatusCode::NOT_MODIFIED, headers).into_response(),
            ));
        }
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(file.data.len()));
        let body = if *method == Method::HEAD {
            Body::empty()
        } else {
            Body::from(file.data.clone())
        };
        let mut res = (StatusCode::OK, headers).into_response();
        *res.body_mut() = body;
        Some((name.clone(), res))
    }
}

/// Whether the client's copy is current (RFC 9110 § 13.2.2): `If-None-Match`
/// decides when present (the weak comparison a GET uses), else
/// `If-Modified-Since`, to the second.
fn fresh(req: &HeaderMap, etag: &str, last_modified: Option<SystemTime>) -> bool {
    if let Some(inm) = req.get(header::IF_NONE_MATCH) {
        let Ok(inm) = inm.to_str() else {
            return false;
        };
        return inm.trim() == "*"
            || inm.split(',').any(|tag| {
                let tag = tag.trim();
                tag.strip_prefix("W/").unwrap_or(tag) == etag
            });
    }
    let since = req
        .get(header::IF_MODIFIED_SINCE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| httpdate::parse_http_date(v).ok());
    match (since, last_modified) {
        (Some(since), Some(lm)) => secs(lm) <= secs(since),
        _ => false,
    }
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

enum Source {
    /// An export on disk: its absolute, normalized path.
    Dir(String),
    Memory(MemoryUi),
}

/// The UI this binary serves pages from.
pub struct StaticUi {
    source: Source,
}

impl StaticUi {
    /// `--ui-dir`: an export on disk, resolved against the cwd.
    pub fn from_dir(dir: &Path) -> anyhow::Result<StaticUi> {
        let raw = dir
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("--ui-dir: not UTF-8"))?;
        let root = node_path::resolve(&[raw]);
        anyhow::ensure!(root != "/", "--ui-dir: refusing to serve /");
        anyhow::ensure!(
            Path::new(&root).is_dir(),
            "--ui-dir {root}: not a directory"
        );
        Ok(StaticUi {
            source: Source::Dir(root),
        })
    }

    pub fn from_memory(files: MemoryUi) -> StaticUi {
        StaticUi {
            source: Source::Memory(files),
        }
    }

    /// For the startup log.
    pub fn describe(&self) -> String {
        match &self.source {
            Source::Dir(root) => root.clone(),
            Source::Memory(m) => format!("the binary ({} files)", m.len()),
        }
    }

    /// Answer a request N02's rules let through: its page and payload are
    /// [`split_payload`]'s.
    pub async fn serve(&self, req: Request, page: &str, payload: &Payload) -> Response {
        let names = candidates(page, payload);
        let head = *req.method() == Method::HEAD;
        let found = match &self.source {
            Source::Dir(root) => serve_from_dir(root, &names, req).await,
            Source::Memory(m) => m.serve(&names, req.method(), req.headers()),
        };
        match found {
            Some((name, mut res)) => {
                let status = res.status();
                let h = res.headers_mut();
                if status != StatusCode::METHOD_NOT_ALLOWED {
                    h.insert(
                        header::CACHE_CONTROL,
                        HeaderValue::from_static(cache_control(&name)),
                    );
                }
                if matches!(status, StatusCode::OK | StatusCode::PARTIAL_CONTENT) {
                    h.insert(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static(content_type(&name)),
                    );
                }
                res
            }
            None => self.not_found(is_document(page, payload), head).await,
        }
    }

    /// `404.html` with a 404 for a document, a bare 404 for the rest.
    async fn not_found(&self, document: bool, head: bool) -> Response {
        let page = if document {
            match &self.source {
                Source::Dir(root) => read_from_dir(root, "404.html").await,
                Source::Memory(m) => m.files.get("404.html").map(|f| f.data.clone()),
            }
        } else {
            None
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_CACHE));
        let Some(page) = page else {
            return (StatusCode::NOT_FOUND, headers).into_response();
        };
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(content_type("404.html")),
        );
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(page.len()));
        let mut res = (StatusCode::NOT_FOUND, headers).into_response();
        if !head {
            *res.body_mut() = Body::from(page);
        }
        res
    }
}

/// The first candidate the export on disk has, answered by `ServeFile`.
async fn serve_from_dir(root: &str, names: &[String], req: Request) -> Option<(String, Response)> {
    for name in names {
        let target = node_path::resolve(&[root, name]);
        // The candidates come from the URL: nothing may leave the export.
        if !target.starts_with(&format!("{root}/")) {
            continue;
        }
        match tokio::fs::metadata(&target).await {
            Ok(meta) if meta.is_file() => {}
            _ => continue,
        }
        if !is_read(req.method()) {
            return Some((name.clone(), method_not_allowed()));
        }
        let res = match ServeFile::new(&target).oneshot(req).await {
            Ok(res) => res.map(Body::new),
            Err(never) => match never {},
        };
        return Some((name.clone(), res));
    }
    None
}

/// A whole file of the export on disk (`404.html`).
async fn read_from_dir(root: &str, name: &str) -> Option<Bytes> {
    let target = node_path::resolve(&[root, name]);
    if !target.starts_with(&format!("{root}/")) {
        return None;
    }
    tokio::fs::read(&target).await.ok().map(Bytes::from)
}

/// The UI built into the binary (the `embed-ui` feature; build.rs names the
/// folder).
#[cfg(feature = "embed-ui")]
#[derive(rust_embed::RustEmbed)]
#[folder = "$CLAUDIUS_UI_EMBED_FOLDER"]
struct EmbeddedUi;

/// The UI built into the binary, or `None` without the `embed-ui` feature.
pub fn embedded() -> Option<StaticUi> {
    #[cfg(feature = "embed-ui")]
    {
        let mut files = MemoryUi::new();
        for name in EmbeddedUi::iter() {
            let Some(file) = EmbeddedUi::get(&name) else {
                continue;
            };
            let data = match file.data {
                std::borrow::Cow::Borrowed(b) => Bytes::from_static(b),
                std::borrow::Cow::Owned(v) => Bytes::from(v),
            };
            let last_modified = file
                .metadata
                .last_modified()
                .map(|s| UNIX_EPOCH + std::time::Duration::from_secs(s));
            files.insert_hashed(
                name.into_owned(),
                data,
                file.metadata.sha256_hash(),
                last_modified,
            );
        }
        Some(StaticUi::from_memory(files))
    }
    #[cfg(not(feature = "embed-ui"))]
    None
}

/// Where the release notes are fetched (`public/release-notes.json`, which
/// `scripts/release-notes.mjs` writes; `loadReleaseNotes` reads it).
pub const RELEASE_NOTES: &str = "/release-notes.json";

/// The repo's `public/release-notes.json` as this build found it (build.rs,
/// U14e3), byte for byte, or `None` when the tree had none.
pub fn bundled_release_notes() -> Option<&'static [u8]> {
    #[cfg(claudius_release_notes)]
    {
        Some(include_bytes!(env!("CLAUDIUS_RELEASE_NOTES_FILE")))
    }
    #[cfg(not(claudius_release_notes))]
    None
}

/// The file's mtime when it was built in, for `Last-Modified` (as rust-embed
/// records one for the `embed-ui` files).
fn bundled_release_notes_mtime() -> Option<SystemTime> {
    let secs = option_env!("CLAUDIUS_RELEASE_NOTES_MTIME")?.parse().ok()?;
    Some(UNIX_EPOCH + Duration::from_secs(secs))
}

/// A UI that holds one file, `release-notes.json`: what answers
/// [`RELEASE_NOTES`] when no static UI and no Next do ([`crate::pages`]), so
/// with the memory export's status and headers.
pub fn release_notes_ui(data: impl Into<Bytes>, last_modified: Option<SystemTime>) -> StaticUi {
    let mut files = MemoryUi::new();
    files.insert(RELEASE_NOTES.trim_start_matches('/'), data, last_modified);
    StaticUi::from_memory(files)
}

/// [`bundled_release_notes`] as a [`release_notes_ui`], hashed once per
/// process: every [`crate::AppState::new`] starts with it.
pub fn bundled_release_notes_ui() -> Option<Arc<StaticUi>> {
    static UI: OnceLock<Option<Arc<StaticUi>>> = OnceLock::new();
    UI.get_or_init(|| {
        let data = bundled_release_notes()?;
        let ui = release_notes_ui(Bytes::from_static(data), bundled_release_notes_mtime());
        Some(Arc::new(ui))
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn split(path: &str) -> (String, Payload) {
        let (page, payload) = split_payload(path);
        (page.to_owned(), payload)
    }

    fn seg(name: &str) -> Payload {
        Payload::Segment(name.to_owned())
    }

    #[test]
    fn payload_urls_split_into_their_page() {
        let cases = [
            ("/index.txt", "/", Payload::Txt),
            ("/wks_0123456789ab.txt", "/wks_0123456789ab", Payload::Txt),
            (
                "/wks_0123456789ab/git.txt",
                "/wks_0123456789ab/git",
                Payload::Txt,
            ),
            ("/robots.txt", "/robots", Payload::Txt),
            ("/__next._tree.txt", "/", seg("__next._tree.txt")),
            (
                "/wks_0123456789ab/git/__next.$d$workspaceId.git.__PAGE__.txt",
                "/wks_0123456789ab/git",
                seg("__next.$d$workspaceId.git.__PAGE__.txt"),
            ),
            // Not payloads: Next's own files, a page that would have a dot,
            // and the bare suffixes.
            (
                "/_next/static/chunks/a.txt",
                "/_next/static/chunks/a.txt",
                Payload::Plain,
            ),
            (
                "/_next/x/__next._tree.txt",
                "/_next/x/__next._tree.txt",
                Payload::Plain,
            ),
            ("/a.js.LICENSE.txt", "/a.js.LICENSE.txt", Payload::Plain),
            ("/.txt", "/.txt", Payload::Plain),
            ("/__next..txt", "/__next..txt", Payload::Plain),
            ("/__next.txt", "/__next", Payload::Txt),
            ("/git", "/git", Payload::Plain),
            ("/", "/", Payload::Plain),
            ("/icon.svg", "/icon.svg", Payload::Plain),
        ];
        for (path, page, payload) in cases {
            assert_eq!(split(path), (page.to_owned(), payload), "{path}");
        }
    }

    #[test]
    fn a_redirect_keeps_the_payload_suffix() {
        assert_eq!(
            reattach("/wks_0123456789ab?session=x", &Payload::Txt),
            "/wks_0123456789ab.txt?session=x"
        );
        assert_eq!(reattach("/", &Payload::Txt), "/index.txt");
        assert_eq!(reattach("/?_rsc=1", &Payload::Txt), "/index.txt?_rsc=1");
        assert_eq!(reattach("/customize", &Payload::Txt), "/customize.txt");
        let tree = seg("__next._tree.txt");
        assert_eq!(
            reattach("/wks_0123456789ab/git", &tree),
            "/wks_0123456789ab/git/__next._tree.txt"
        );
        assert_eq!(reattach("/?_rsc=1", &tree), "/__next._tree.txt?_rsc=1");
        assert_eq!(reattach("/welcome?a=1", &Payload::Plain), "/welcome?a=1");
    }

    #[test]
    fn pages_map_onto_the_placeholder_files() {
        let cases: Vec<(&str, Payload, Vec<&str>)> = vec![
            ("/", Payload::Plain, vec!["index.html"]),
            ("/", Payload::Txt, vec!["index.txt"]),
            ("/", seg("__next._tree.txt"), vec!["__next._tree.txt"]),
            ("/welcome", Payload::Plain, vec!["welcome.html"]),
            (
                "/wks_0123456789ab",
                Payload::Plain,
                vec!["wks_0123456789ab.html", "__ws__.html"],
            ),
            (
                "/wks_0123456789ab/git",
                Payload::Txt,
                vec!["wks_0123456789ab/git.txt", "__ws__/git.txt"],
            ),
            (
                "/wks_0123456789ab/git/file",
                Payload::Plain,
                vec!["wks_0123456789ab/git/file.html", "__ws__/git/file.html"],
            ),
            (
                "/wks_0123456789ab/git",
                seg("__next.$d$workspaceId.git.__PAGE__.txt"),
                vec![
                    "wks_0123456789ab/git/__next.$d$workspaceId.git.__PAGE__.txt",
                    "__ws__/git/__next.$d$workspaceId.git.__PAGE__.txt",
                ],
            ),
            (
                "/wks_0123456789ab/sessions",
                Payload::Plain,
                vec!["wks_0123456789ab/sessions.html", "__ws__/sessions.html"],
            ),
            (
                "/wks_0123456789ab/sessions/0f8b5a1e-1111-4222-8333-944445555666",
                Payload::Plain,
                vec![
                    "wks_0123456789ab/sessions/0f8b5a1e-1111-4222-8333-944445555666.html",
                    "__ws__/sessions/__sid__.html",
                ],
            ),
            (
                "/wks_0123456789ab/sessions/abc",
                seg("__next._tree.txt"),
                vec![
                    "wks_0123456789ab/sessions/abc/__next._tree.txt",
                    "__ws__/sessions/__sid__/__next._tree.txt",
                ],
            ),
            (
                "/customize/settings",
                Payload::Plain,
                vec!["customize/settings.html", "customize/__cust__.html"],
            ),
            (
                "/customize/cust_0a",
                Payload::Plain,
                vec!["customize/cust_0a.html", "customize/__cust__.html"],
            ),
            (
                "/customize/cust_0a/chat",
                Payload::Txt,
                vec!["customize/cust_0a/chat.txt", "customize/__cust__/chat.txt"],
            ),
            ("/customize", Payload::Plain, vec!["customize.html"]),
            (
                "/sessions/a/b",
                Payload::Plain,
                vec!["sessions/a/b.html", "sessions.html"],
            ),
            ("/dev/x", Payload::Txt, vec!["dev/x.txt", "dev.txt"]),
            ("/sessions", Payload::Plain, vec!["sessions.html"]),
            // Only the minted id shape is a workspace.
            ("/wks_0123/git", Payload::Plain, vec!["wks_0123/git.html"]),
            (
                "/settings/sessions/x",
                Payload::Plain,
                vec!["settings/sessions/x.html"],
            ),
            // `normalizePagePath`: a page named `index` isn't the root.
            ("/index", Payload::Plain, vec!["index/index.html"]),
            ("/index/a", Payload::Txt, vec!["index/index/a.txt"]),
            // Assets: as written, decoded.
            (
                "/_next/static/chunks/app/%5BworkspaceId%5D/git/page-0f.js",
                Payload::Plain,
                vec!["_next/static/chunks/app/[workspaceId]/git/page-0f.js"],
            ),
            ("/icon.svg", Payload::Plain, vec!["icon.svg"]),
            (
                "/wks_0123456789ab/x.png",
                Payload::Plain,
                vec!["wks_0123456789ab/x.png"],
            ),
            (
                "/wks_0123456789ab/git",
                seg("__next.%24d%24workspaceId.txt"),
                vec![
                    "wks_0123456789ab/git/__next.$d$workspaceId.txt",
                    "__ws__/git/__next.$d$workspaceId.txt",
                ],
            ),
        ];
        for (page, payload, want) in cases {
            assert_eq!(candidates(page, &payload), want, "{page} {payload:?}");
        }
    }

    #[test]
    fn unroutable_and_unsafe_paths_have_no_file() {
        for (page, payload) in [
            ("/welcome.html", Payload::Plain),
            ("/__ws__.html", Payload::Plain),
            ("/__ws__/git", Payload::Plain),
            ("/_not-found", Payload::Plain),
            ("/_not-found", Payload::Txt),
            ("/404", Payload::Plain),
            ("/404", Payload::Txt),
            ("/_next/static/chunks", Payload::Plain),
            ("/..", Payload::Plain),
            ("/../etc/passwd", Payload::Plain),
            ("/a/../../etc/passwd", Payload::Plain),
            ("/%2e%2e/etc/passwd", Payload::Plain),
            ("/%2E%2E/%2e%2e/etc/passwd", Payload::Plain),
            ("/a/%2e%2e%2fb", Payload::Plain),
            ("/..%2f..%2fetc%2fpasswd", Payload::Plain),
            ("/a%2fb.js", Payload::Plain),
            ("/a%5c..%5cb.js", Payload::Plain),
            ("/a\\..\\b.js", Payload::Plain),
            ("/a%00.js", Payload::Plain),
            ("//etc/passwd", Payload::Plain),
            ("/a//b", Payload::Plain),
            ("/.env", Payload::Plain),
            ("/.git/config", Payload::Plain),
            ("/x/.DS_Store", Payload::Plain),
            ("/%ff.js", Payload::Plain),
            ("etc/passwd", Payload::Plain),
            ("/wks_0123456789ab/git", seg("__next.%2f..%2f..%2fx.txt")),
            ("/wks_0123456789ab/..", Payload::Txt),
        ] {
            assert_eq!(
                candidates(page, &payload),
                Vec::<String>::new(),
                "{page} {payload:?}"
            );
        }
    }

    #[test]
    fn segments_decode_one_by_one() {
        assert_eq!(decode_segment("a%20b"), Some("a b".into()));
        assert_eq!(decode_segment("%24d%24id"), Some("$d$id".into()));
        assert_eq!(decode_segment("caf%C3%A9"), Some("café".into()));
        // A stray `%` stays, as `ServeDir`'s decoder leaves it.
        assert_eq!(decode_segment("100%"), Some("100%".into()));
        for bad in [
            "", ".", "..", ".x", "%2e", "%2E%2E", "a%2fb", "a%5Cb", "a\\b", "a%00b", "%c3%28",
        ] {
            assert_eq!(decode_segment(bad), None, "{bad}");
        }
        assert_eq!(segments("/"), Some(vec![]));
        assert_eq!(segments("/a/b"), Some(vec!["a".into(), "b".into()]));
        assert_eq!(segments("/a/"), None);
        assert_eq!(segments("a"), None);
    }

    #[test]
    fn cache_and_content_types_by_file() {
        assert_eq!(cache_control("_next/static/chunks/a.js"), IMMUTABLE);
        assert_eq!(
            cache_control("_next/static/fixture-build/_buildManifest.js"),
            IMMUTABLE
        );
        assert_eq!(cache_control("__ws__/git.html"), NO_CACHE);
        assert_eq!(cache_control("__ws__/git.txt"), NO_CACHE);
        assert_eq!(cache_control("__ws__/git/__next._tree.txt"), NO_CACHE);
        assert_eq!(cache_control("icon.svg"), PUBLIC);
        assert_eq!(cache_control("release-notes.json"), PUBLIC);
        assert_eq!(cache_control("_next/other.js"), PUBLIC);
        for (name, want) in [
            ("index.html", "text/html; charset=utf-8"),
            ("a/b.txt", "text/plain; charset=utf-8"),
            (
                "_next/static/chunks/a.js",
                "application/javascript; charset=utf-8",
            ),
            ("x.mjs", "application/javascript; charset=utf-8"),
            ("_next/static/css/a.css", "text/css; charset=utf-8"),
            ("release-notes.json", "application/json; charset=utf-8"),
            ("a.js.map", "application/json; charset=utf-8"),
            ("icon.svg", "image/svg+xml"),
            ("apple-icon.PNG", "image/png"),
            ("_next/static/media/a-s.p.woff2", "font/woff2"),
            ("favicon.ico", "image/x-icon"),
            ("LICENSE", "application/octet-stream"),
            ("a.v1/LICENSE", "application/octet-stream"),
        ] {
            assert_eq!(content_type(name), want, "{name}");
        }
    }

    #[test]
    fn a_miss_is_a_document_only_for_a_page() {
        assert!(is_document("/wks_0123456789ab/nope", &Payload::Plain));
        assert!(is_document("/", &Payload::Plain));
        assert!(!is_document("/_next/static/a.js", &Payload::Plain));
        assert!(!is_document("/wks_0123456789ab/nope", &Payload::Txt));
        assert!(!is_document("/a", &seg("__next._tree.txt")));
    }

    /// The sink's own check, past what [`candidates`] already refuses.
    #[tokio::test]
    async fn the_disk_sink_stays_inside_the_root() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/static-export");
        let get = || Request::builder().uri("/").body(Body::empty()).unwrap();
        for escape in [
            "../community_golden.json",
            "../../Cargo.toml",
            "_next/../../community_golden.json",
            "/etc/passwd",
            "..",
            "",
        ] {
            let names = [escape.to_owned()];
            assert!(
                serve_from_dir(root, &names, get()).await.is_none(),
                "{escape}"
            );
            assert!(read_from_dir(root, escape).await.is_none(), "{escape}");
        }
        // A sibling whose name starts with the root's is outside too: the
        // check is on `<root>/`. (`community_golden.json` from a root named
        // `community`.)
        let prefix_root = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/community");
        let names = ["../community_golden.json".to_owned()];
        assert!(serve_from_dir(prefix_root, &names, get()).await.is_none());
        assert!(
            read_from_dir(prefix_root, "../community_golden.json")
                .await
                .is_none()
        );
        // Inside, after the same `resolve`: served.
        let names = ["_next/../index.html".to_owned()];
        let (name, res) = serve_from_dir(root, &names, get()).await.unwrap();
        assert_eq!(
            (name.as_str(), res.status()),
            ("_next/../index.html", StatusCode::OK)
        );
        assert!(read_from_dir(root, "404.html").await.is_some());
        // A directory is no file.
        let names = ["_next".to_owned(), "index.html".to_owned()];
        let (name, _) = serve_from_dir(root, &names, get()).await.unwrap();
        assert_eq!(name, "index.html");
    }

    /// hyper drops a HEAD answer's body on the wire, so only an in-process
    /// caller sees one: none, with the GET's length.
    #[tokio::test]
    async fn a_head_answer_has_the_length_and_no_body() {
        let mut files = MemoryUi::new();
        files.insert("index.html", "<html></html>", None);
        files.insert("404.html", "not found", None);
        let ui = StaticUi::from_memory(files);
        for (path, status, len) in [
            ("/", StatusCode::OK, 13),
            ("/nope", StatusCode::NOT_FOUND, 9),
        ] {
            for method in [Method::GET, Method::HEAD] {
                let req = Request::builder()
                    .method(method.clone())
                    .uri(path)
                    .body(Body::empty())
                    .unwrap();
                let res = ui.serve(req, path, &Payload::Plain).await;
                assert_eq!(res.status(), status, "{method} {path}");
                assert_eq!(res.headers()[header::CONTENT_LENGTH], len.to_string());
                let body = axum::body::to_bytes(res.into_body(), usize::MAX)
                    .await
                    .unwrap();
                let want = if method == Method::HEAD { 0 } else { len };
                assert_eq!(body.len(), want, "{method} {path}");
            }
        }
    }

    #[test]
    fn freshness_prefers_the_etag() {
        let etag = "\"abc\"";
        let lm = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let h = |pairs: &[(header::HeaderName, &str)]| {
            let mut m = HeaderMap::new();
            for (k, v) in pairs {
                m.insert(k.clone(), HeaderValue::from_str(v).unwrap());
            }
            m
        };
        let date = httpdate::fmt_http_date(lm);
        let later = httpdate::fmt_http_date(lm + Duration::from_secs(1));
        let earlier = httpdate::fmt_http_date(lm - Duration::from_secs(1));
        assert!(!fresh(&h(&[]), etag, Some(lm)));
        assert!(fresh(
            &h(&[(header::IF_NONE_MATCH, "\"abc\"")]),
            etag,
            Some(lm)
        ));
        assert!(fresh(
            &h(&[(header::IF_NONE_MATCH, "W/\"abc\"")]),
            etag,
            Some(lm)
        ));
        assert!(fresh(
            &h(&[(header::IF_NONE_MATCH, "\"x\", \"abc\"")]),
            etag,
            Some(lm)
        ));
        assert!(fresh(&h(&[(header::IF_NONE_MATCH, "*")]), etag, None));
        assert!(!fresh(
            &h(&[(header::IF_NONE_MATCH, "\"x\"")]),
            etag,
            Some(lm)
        ));
        // A stale tag wins over a date that would match.
        assert!(!fresh(
            &h(&[
                (header::IF_NONE_MATCH, "\"x\""),
                (header::IF_MODIFIED_SINCE, &date)
            ]),
            etag,
            Some(lm)
        ));
        assert!(fresh(
            &h(&[(header::IF_MODIFIED_SINCE, &date)]),
            etag,
            Some(lm)
        ));
        assert!(fresh(
            &h(&[(header::IF_MODIFIED_SINCE, &later)]),
            etag,
            Some(lm)
        ));
        assert!(!fresh(
            &h(&[(header::IF_MODIFIED_SINCE, &earlier)]),
            etag,
            Some(lm)
        ));
        // Sub-second precision is lost on the wire.
        assert!(fresh(
            &h(&[(header::IF_MODIFIED_SINCE, &date)]),
            etag,
            Some(lm + Duration::from_millis(900))
        ));
        assert!(!fresh(
            &h(&[(header::IF_MODIFIED_SINCE, &date)]),
            etag,
            None
        ));
        assert!(!fresh(
            &h(&[(header::IF_MODIFIED_SINCE, "yesterday")]),
            etag,
            Some(lm)
        ));
    }
}
