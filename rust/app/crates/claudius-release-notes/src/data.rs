//! What the page reads, as the [`ReleaseNotesData`] trait: one method,
//! `loadReleaseNotes()` (lib/client/whats-new.ts).
//!
//! | Method | Request | TS |
//! |---|---|---|
//! | [`ReleaseNotesData::release_notes`] | `GET /release-notes.json` | `loadReleaseNotes` |
//!
//! The notes are a static file: the Rust server serves it from the static UI
//! (`static_ui.rs`, `public, max-age=0`, `application/json`) or proxies it
//! to Next; the in-process engine has neither and answers 404, which is
//! the TS's "this build shipped without notes".
//!
//! Like the TS's module-level promise, [`TransportReleaseNotesData`] asks
//! once and every later call shares the answer; a failure is forgotten, so
//! the next call asks again. The error text is never shown (the page says
//! the build has no notes), but it is the TS's: `release notes: HTTP
//! <status>`, the rejected fetch's message, or `JSON.parse`'s.

use std::sync::{Arc, Mutex};

use claudius_agent::js;
use claudius_transport::{Request, Response, Transport, TransportError};
use futures::future::{BoxFuture, FutureExt as _, Shared};
use serde_json::Value;

use crate::notes::{RELEASE_NOTES_URL, ReleaseNote, parse_release_notes};

/// The notes, or why they couldn't be read.
pub type NotesResult = Result<Vec<ReleaseNote>, String>;

/// The page's request (see the module docs).
pub trait ReleaseNotesData: Send + Sync + 'static {
    /// `loadReleaseNotes()`: the bundled history, newest first.
    fn release_notes(&self) -> BoxFuture<'static, NotesResult>;
}

/// `fetch(RELEASE_NOTES_URL)`: a plain GET.
pub fn request() -> Request {
    Request::get(RELEASE_NOTES_URL)
}

/// `err.message` of a rejected fetch (`TypeError: Failed to fetch` is the
/// error's text; its message drops the name).
pub fn rejection_message(e: &TransportError) -> String {
    let text = e.page_text();
    text.strip_prefix("TypeError: ").unwrap_or(text).to_owned()
}

/// `await res.json()`: the value, or `JSON.parse`'s message (V8's).
pub fn parse_json(res: &Response) -> Result<Value, String> {
    let text = res.text();
    js::json_parse(text.strip_prefix('\u{feff}').unwrap_or(&text))
}

/// `loadReleaseNotes`' read of the answer: a non-ok status throws
/// `release notes: HTTP <status>`, else the body parsed and shaped.
pub fn read(res: &Response) -> NotesResult {
    if !res.ok() {
        return Err(format!("release notes: HTTP {}", res.status));
    }
    Ok(parse_release_notes(&parse_json(res)?))
}

type SharedNotes = Shared<BoxFuture<'static, NotesResult>>;

/// [`ReleaseNotesData`] through a [`Transport`]. The request runs on `rt`
/// (the engine's runtime); the caller may poll the answer anywhere.
pub struct TransportReleaseNotesData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
    /// `notesPromise`: the request in flight or answered, until it fails.
    cache: Arc<Mutex<Option<SharedNotes>>>,
}

impl TransportReleaseNotesData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportReleaseNotesData {
            transport,
            rt,
            cache: Arc::new(Mutex::new(None)),
        }
    }

    fn fetch(&self) -> BoxFuture<'static, NotesResult> {
        let t = self.transport.clone();
        let task = self.rt.spawn(async move { t.fetch(request()).await });
        async move {
            let res = task
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| rejection_message(&e))?;
            read(&res)
        }
        .boxed()
    }
}

impl ReleaseNotesData for TransportReleaseNotesData {
    fn release_notes(&self) -> BoxFuture<'static, NotesResult> {
        let shared = {
            let mut slot = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            match slot.as_ref() {
                Some(s) => s.clone(),
                None => {
                    let s = self.fetch().shared();
                    *slot = Some(s.clone());
                    s
                }
            }
        };
        let cache = self.cache.clone();
        async move {
            let r = shared.clone().await;
            if r.is_err() {
                // `if (notesPromise === p) notesPromise = null`.
                let mut slot = cache.lock().unwrap_or_else(|e| e.into_inner());
                if slot.as_ref().is_some_and(|s| s.ptr_eq(&shared)) {
                    *slot = None;
                }
            }
            r
        }
        .boxed()
    }
}
