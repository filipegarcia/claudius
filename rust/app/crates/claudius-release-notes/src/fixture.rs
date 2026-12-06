//! [`FixtureReleaseNotesData`]: the page's request answered from memory,
//! for the app over its fixture, the tests and the screenshots. The answer
//! is settable (notes, a failure, or never answering, for the loading
//! state), and every call is counted.
//!
//! The demo is a `release-notes.json` as `scripts/release-notes.mjs` writes
//! it ([`demo_file`]), read by the page's own [`parse_release_notes`]: 40
//! releases from `v0.3.327.0` down, 11 of them maintenance-only, so the
//! first page holds 25 of the 29 listed and "Show older releases" has 4
//! more.

use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use futures::future::{BoxFuture, FutureExt as _, Shared};
use serde_json::{Value, json};

use crate::data::{NotesResult, ReleaseNotesData};
use crate::notes::{ReleaseNote, parse_release_notes};

/// The demo build's version (`` `v${CLAUDIUS_VERSION}` ``): its newest
/// release.
pub const DEMO_CURRENT: &str = "v0.3.327.0";

/// How the answer comes back.
#[derive(Clone, Debug)]
pub enum Answer {
    Ready(NotesResult),
    /// Never: the request stays in flight.
    Pending,
    /// When the sender from [`FixtureReleaseNotesData::defer`] answers
    /// (every call made meanwhile shares it).
    Deferred(Shared<BoxFuture<'static, NotesResult>>),
}

struct Inner {
    answer: Answer,
    calls: usize,
}

/// The page's data from memory (cheap to clone: the clones share it).
#[derive(Clone)]
pub struct FixtureReleaseNotesData {
    inner: Arc<Mutex<Inner>>,
}

impl FixtureReleaseNotesData {
    /// Answers `answer` to every call.
    pub fn with(answer: Answer) -> Self {
        FixtureReleaseNotesData {
            inner: Arc::new(Mutex::new(Inner { answer, calls: 0 })),
        }
    }

    /// The demo history ([`demo_notes`]).
    pub fn demo() -> Self {
        Self::with(Answer::Ready(Ok(demo_notes())))
    }

    /// A file with no releases.
    pub fn empty() -> Self {
        Self::with(Answer::Ready(Ok(Vec::new())))
    }

    /// A build without the file (the in-process engine's 404).
    pub fn unavailable() -> Self {
        Self::with(Answer::Ready(Err("release notes: HTTP 404".into())))
    }

    pub fn set(&self, answer: Answer) {
        self.lock().answer = answer;
    }

    /// Answers the next calls when the returned sender sends (a dropped
    /// sender never answers).
    pub fn defer(&self) -> oneshot::Sender<NotesResult> {
        let (tx, rx) = oneshot::channel();
        let fut = async move {
            match rx.await {
                Ok(r) => r,
                Err(_) => futures::future::pending().await,
            }
        };
        self.set(Answer::Deferred(fut.boxed().shared()));
        tx
    }

    /// How many times the page asked.
    pub fn calls(&self) -> usize {
        self.lock().calls
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl ReleaseNotesData for FixtureReleaseNotesData {
    fn release_notes(&self) -> BoxFuture<'static, NotesResult> {
        let mut inner = self.lock();
        inner.calls += 1;
        match &inner.answer {
            Answer::Ready(r) => futures::future::ready(r.clone()).boxed(),
            Answer::Pending => futures::future::pending().boxed(),
            Answer::Deferred(f) => f.clone().boxed(),
        }
    }
}

/// User-facing subjects the demo's releases draw from.
const CHANGES: [&str; 24] = [
    "feat(chat): pin a message to the top of the transcript",
    "fix(composer): keep the draft when switching tabs",
    "feat(files): find in folder with regex and case toggles",
    "fix(git): stage a renamed file without losing its history",
    "perf(sessions): virtualize the sessions list",
    "feat(mcp): show each server's tools with their schemas",
    "fix(cost): count cache reads in the daily chart",
    "feat(skills): edit a skill's front matter in place",
    "refactor(settings): one form for user and project scopes",
    "fix(permissions): remember \"always allow\" across restarts",
    "feat(sessions): fork a session from any message (CC 2.1.300)",
    "fix(chat): stop the transcript jumping while a tool runs",
    "feat(hooks): test a hook against a sample event",
    "perf(chat): stream long tool output without blocking input",
    "fix(updater): retry the download after a network drop",
    "feat(usage): spend across every project, stacked by account",
    "fix(memory): save CLAUDE.md edits made outside the app",
    "feat(keybindings): rebind any shortcut from the cheatsheet",
    "fix(sdk-update): carry the new idleCompaction setting",
    "feat: dark and light themes follow the system",
    "fix(security): bump next for the middleware advisory",
    "perf(files): open large files in chunks",
    "feat(agents): run a subagent with its own model",
    "fix(workspaces): reopen the last tab of each workspace",
];

/// Internal subjects (hidden by the classifier).
const INTERNAL: [&str; 6] = [
    "chore: refresh SDK release analytics [skip ci]",
    "test(chat): cover the pinned message",
    "docs(cc-parity): cite the 2.1.325 notes",
    "fix(release): bound packaged-app teardown",
    "ci: cache the playwright browsers",
    "chore(deps): bump claude-agent-sdk",
];

/// The demo `release-notes.json`: `v0.3.327.0` down to `v0.3.288.0`, a
/// day apart, newest first, every fourth from the third a maintenance
/// release (plus the oldest).
pub fn demo_file() -> Value {
    const N: usize = 40;
    let mut releases = Vec::new();
    // 2026-11-18T20:56:25Z, then a day earlier per release.
    let newest_ms: i64 = 1_795_035_385_000;
    for i in 0..N {
        let sdk = 327 - i;
        let tag = format!("v0.3.{sdk}.0");
        let previous = format!("v0.3.{}.0", sdk - 1);
        let ms = newest_ms - (i as i64) * 86_400_000 - (i as i64 % 5) * 3_600_000;
        let date = chrono::DateTime::from_timestamp_millis(ms)
            .map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .unwrap_or_default();
        let maintenance = i % 4 == 2 || i == N - 1;
        let mut commits = Vec::new();
        let sha = |n: usize| {
            format!(
                "{:08x}",
                0x1a2b_3c4d_u32.wrapping_mul((i * 7 + n + 1) as u32)
            )
        };
        for k in 0..(1 + i % 3) {
            commits.push(json!({"sha": sha(k), "subject": INTERNAL[(i + k) % INTERNAL.len()]}));
        }
        if !maintenance {
            let n = 1 + (i * 5) % 4 + usize::from(i == 0) * 3;
            for k in 0..n {
                let subject = CHANGES[(i * 3 + k * 7) % CHANGES.len()];
                commits.push(json!({"sha": sha(10 + k), "subject": subject}));
            }
        }
        let half = commits.len() / 2;
        commits.rotate_left(half);
        releases.push(json!({"tag": tag, "previous": previous, "date": date, "commits": commits}));
    }
    json!({"version": 1, "head": DEMO_CURRENT, "releases": releases})
}

/// [`demo_file`] as the page reads it.
pub fn demo_notes() -> Vec<ReleaseNote> {
    parse_release_notes(&demo_file())
}
