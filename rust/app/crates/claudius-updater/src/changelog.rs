//! The update modal's "What's new" list (U30): `useReleaseChangelog`
//! (components/updater/UpdateModal.tsx L109-139), the commits between the
//! running build and the offered one, grouped by the engine's
//! `GET /api/updater/changelog?from=&to=` (claudius-server's `updater.rs`,
//! over claudius-core's `buildReleaseChangelog`).
//!
//! - [`ChangelogData`] is the one request: live over a
//!   `claudius_transport::Transport` ([`TransportChangelogData`]) or the
//!   tests' and the demo's [`FixtureChangelogData`].
//! - [`ChangelogState`] is what the modal shows: loading, the list, or
//!   "Couldn't load the changelog". Any failure (a non-2xx status, a
//!   rejected fetch, a body that isn't a changelog) is `unavailable`, as
//!   the TS's one `.catch`.
//! - [`target`] is the version the list is for: the offered one, unless it
//!   is the running build's (no list then).
//!
//! The cache keyed by target (the TS's module-level `changelogCache`) and
//! the retry of a failure on the next mount are the banner's
//! ([`crate::banner_view::UpdaterBanner`]): it outlives the modal, as the
//! module outlives the component.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use claudius_release_notes::notes::{ChangelogEntry, ChangelogGroup};
use claudius_transport::{Request, Response, Transport};
use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _};
use serde::Deserialize;

/// The engine's route.
pub const CHANGELOG_PATH: &str = "/api/updater/changelog";

/// A `ReleaseChangelog` (lib/shared/release-changelog.ts) as the route
/// answers it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseChangelog {
    pub from: String,
    pub to: String,
    /// Every commit in the range, the hidden (internal) ones too.
    pub total: i64,
    pub groups: Vec<ChangelogGroup>,
    pub compare_url: String,
}

impl ReleaseChangelog {
    /// `shown`: the entries the groups list.
    pub fn shown(&self) -> usize {
        self.groups.iter().map(|g| g.entries.len()).sum()
    }

    /// `hidden = changelog.total - shown`.
    pub fn hidden(&self) -> i64 {
        self.total - self.shown() as i64
    }
}

/// The changelog, or why it couldn't be read (never shown: the modal says
/// it couldn't load it).
pub type ChangelogResult = Result<ReleaseChangelog, String>;

/// The modal's one request (see the module docs).
pub trait ChangelogData: Send + Sync + 'static {
    /// `fetch(`/api/updater/changelog?${qs}`)` with `qs` =
    /// `new URLSearchParams({ from, to })`.
    fn changelog(&self, from: &str, to: &str) -> BoxFuture<'static, ChangelogResult>;
}

/// What the modal shows for its target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangelogState {
    Loading,
    Ready(ReleaseChangelog),
    Unavailable,
}

/// `version && version !== CLAUDIUS_VERSION ? version : null`.
pub fn target<'a>(version: Option<&'a str>, current: &str) -> Option<&'a str> {
    version.filter(|v| !v.is_empty() && *v != current)
}

/// `URLSearchParams.toString()`: `application/x-www-form-urlencoded`.
pub fn search_params(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| {
        let mut o = String::new();
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                    o.push(char::from(b))
                }
                b' ' => o.push('+'),
                _ => o.push_str(&format!("%{b:02X}")),
            }
        }
        o
    };
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// The request for `from...to`.
pub fn request(from: &str, to: &str) -> Request {
    Request::get(format!(
        "{CHANGELOG_PATH}?{}",
        search_params(&[("from", from), ("to", to)])
    ))
}

/// The hook's read of the answer: a non-ok status throws
/// `String(res.status)`, else the body is the changelog.
pub fn read(res: &Response) -> ChangelogResult {
    if !res.ok() {
        return Err(res.status.to_string());
    }
    let text = res.text();
    serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text)).map_err(|e| e.to_string())
}

/// [`ChangelogData`] through a [`Transport`]. The request runs on `rt` (the
/// engine's runtime); the caller may poll the answer anywhere.
pub struct TransportChangelogData {
    transport: Arc<dyn Transport>,
    rt: tokio::runtime::Handle,
}

impl TransportChangelogData {
    pub fn new(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> Self {
        TransportChangelogData { transport, rt }
    }
}

impl ChangelogData for TransportChangelogData {
    fn changelog(&self, from: &str, to: &str) -> BoxFuture<'static, ChangelogResult> {
        let t = self.transport.clone();
        let req = request(from, to);
        let task = self.rt.spawn(async move { t.fetch(req).await });
        async move {
            let res = task
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.page_text().to_owned())?;
            read(&res)
        }
        .boxed()
    }
}

/// The demo's and the tests' [`ChangelogData`]: one answer for every call
/// (or a held one, [`FixtureChangelogData::defer`]), and the calls it got.
pub struct FixtureChangelogData {
    answer: Mutex<ChangelogResult>,
    deferred: Mutex<VecDeque<oneshot::Receiver<ChangelogResult>>>,
    calls: Mutex<Vec<(String, String)>>,
}

impl FixtureChangelogData {
    /// Answers `answer` to every call.
    pub fn with(answer: ChangelogResult) -> Self {
        FixtureChangelogData {
            answer: Mutex::new(answer),
            deferred: Mutex::new(VecDeque::new()),
            calls: Mutex::new(Vec::new()),
        }
    }

    /// The demo changelog ([`demo`]) for whatever range is asked.
    pub fn demo() -> Self {
        Self::with(Ok(demo("0.3.352.0", "0.3.360.0")))
    }

    /// Every call fails (the modal's "Couldn't load the changelog").
    pub fn unavailable() -> Self {
        Self::with(Err("502".into()))
    }

    /// The answer from now on.
    pub fn set(&self, answer: ChangelogResult) {
        *self.answer.lock().unwrap_or_else(|e| e.into_inner()) = answer;
    }

    /// The next call waits for what is sent here (a dropped sender fails
    /// it).
    pub fn defer(&self) -> oneshot::Sender<ChangelogResult> {
        let (tx, rx) = oneshot::channel();
        self.deferred
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(rx);
        tx
    }

    /// The `(from, to)` of each call, in order.
    pub fn calls(&self) -> Vec<(String, String)> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl ChangelogData for FixtureChangelogData {
    fn changelog(&self, from: &str, to: &str) -> BoxFuture<'static, ChangelogResult> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((from.to_owned(), to.to_owned()));
        let held = self
            .deferred
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front();
        match held {
            Some(rx) => async move { rx.await.unwrap_or_else(|_| Err("cancelled".into())) }.boxed(),
            None => {
                let answer = self
                    .answer
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                futures::future::ready(answer).boxed()
            }
        }
    }
}

/// A changelog for `from...to`: three user-facing entries in two groups,
/// and two internal commits.
pub fn demo(from: &str, to: &str) -> ReleaseChangelog {
    let entry = |scope: Option<&str>, text: &str, sha: &str| ChangelogEntry {
        scope: scope.map(str::to_owned),
        text: text.to_owned(),
        sha: sha.to_owned(),
    };
    ReleaseChangelog {
        from: format!("v{from}"),
        to: format!("v{to}"),
        total: 5,
        groups: vec![
            ChangelogGroup {
                key: "feat".into(),
                title: "New".into(),
                entries: vec![
                    entry(
                        Some("chat"),
                        "Pin a message to the top of the transcript",
                        "1a2b3c4d",
                    ),
                    entry(None, "Workspaces remember their last page", "5e6f7a8b"),
                ],
            },
            ChangelogGroup {
                key: "fix".into(),
                title: "Fixes".into(),
                entries: vec![entry(
                    Some("updater"),
                    "The banner keeps the version while downloading",
                    "9c0d1e2f",
                )],
            },
        ],
        compare_url: format!("https://github.com/filipegarcia/claudius/compare/v{from}...v{to}"),
    }
}
