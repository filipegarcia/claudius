//! An in-memory [`Priming`]: the demo app's (no disk, no prompts), the view
//! tests' and the screenshots'. It counts its calls, and a scan can be
//! held pending (the modal's "scanning" state).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::priming::{Priming, PrimingFuture, ScanResult, Status};

/// The demo user's home.
pub const DEMO_HOME: &str = "/Users/demo";

pub struct FixturePriming {
    platform: String,
    completed: Mutex<bool>,
    results: Vec<ScanResult>,
    pending: AtomicBool,
    scans: AtomicUsize,
    seen: AtomicUsize,
}

impl FixturePriming {
    pub fn new(platform: &str, completed: bool, results: Vec<ScanResult>) -> Arc<Self> {
        Arc::new(FixturePriming {
            platform: platform.to_owned(),
            completed: Mutex::new(completed),
            results,
            pending: AtomicBool::new(false),
            scans: AtomicUsize::new(0),
            seen: AtomicUsize::new(0),
        })
    }

    /// macOS, priming already done (no first-run modal), and a scan where
    /// Movies was refused.
    pub fn demo() -> Arc<Self> {
        Self::new("darwin", true, demo_results())
    }

    /// macOS on the first launch: the gate opens the modal.
    pub fn first_run() -> Arc<Self> {
        Self::new("darwin", false, demo_results())
    }

    /// Linux: no TCC, an empty scan.
    pub fn linux() -> Arc<Self> {
        Self::new("linux", false, Vec::new())
    }

    /// The next scans never answer (the modal stays "scanning").
    pub fn hold_scans(&self) {
        self.pending.store(true, Ordering::SeqCst);
    }

    /// How many scans ran.
    pub fn scans(&self) -> usize {
        self.scans.load(Ordering::SeqCst)
    }

    /// How many times priming was marked seen without a scan.
    pub fn seen(&self) -> usize {
        self.seen.load(Ordering::SeqCst)
    }

    /// Whether the marker says done.
    pub fn completed(&self) -> bool {
        *self.completed.lock().unwrap()
    }
}

/// Every folder read but Movies, which the user refused.
pub fn demo_results() -> Vec<ScanResult> {
    crate::priming::PROTECTED_FOLDERS
        .iter()
        .map(|(category, _)| {
            let path = format!("{DEMO_HOME}/{category}");
            if *category == "Movies" {
                ScanResult {
                    category: (*category).to_owned(),
                    error: Some(format!("EPERM: operation not permitted, scandir '{path}'")),
                    path,
                    ok: false,
                }
            } else {
                ScanResult {
                    category: (*category).to_owned(),
                    path,
                    ok: true,
                    error: None,
                }
            }
        })
        .collect()
}

impl Priming for FixturePriming {
    fn platform(&self) -> String {
        self.platform.clone()
    }

    fn status(&self) -> PrimingFuture<Status> {
        let status = Status {
            completed: self.completed(),
            platform: self.platform.clone(),
        };
        Box::pin(async move { status })
    }

    fn run_scan(&self) -> PrimingFuture<Vec<ScanResult>> {
        self.scans.fetch_add(1, Ordering::SeqCst);
        if self.pending.load(Ordering::SeqCst) {
            return Box::pin(futures::future::pending());
        }
        *self.completed.lock().unwrap() = true;
        let results = if self.platform == "darwin" {
            self.results.clone()
        } else {
            Vec::new()
        };
        Box::pin(async move { results })
    }

    fn mark_seen(&self) -> PrimingFuture<bool> {
        self.seen.fetch_add(1, Ordering::SeqCst);
        *self.completed.lock().unwrap() = true;
        Box::pin(async { true })
    }
}
