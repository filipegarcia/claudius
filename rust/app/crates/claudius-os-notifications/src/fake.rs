//! A [`Desktop`] that records what it is told (the tests and the shell's
//! tests): no toast reaches the OS, the real dock is never touched.

use std::sync::{Arc, Mutex};

use crate::deliver::{Desktop, Toast};

/// One platform call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Call {
    Post(Toast),
    Badge(String),
}

/// The recording platform (clones share the record).
#[derive(Clone, Default)]
pub struct RecordingDesktop {
    calls: Arc<Mutex<Vec<Call>>>,
}

impl RecordingDesktop {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every call so far, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    /// The toasts posted so far.
    pub fn toasts(&self) -> Vec<Toast> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Post(t) => Some(t),
                Call::Badge(_) => None,
            })
            .collect()
    }

    /// The badge labels set so far.
    pub fn badges(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Badge(l) => Some(l),
                Call::Post(_) => None,
            })
            .collect()
    }

    pub fn clear(&self) {
        self.calls.lock().unwrap().clear();
    }
}

impl Desktop for RecordingDesktop {
    fn post(&self, toast: &Toast) {
        self.calls.lock().unwrap().push(Call::Post(toast.clone()));
    }

    fn set_badge(&self, label: &str) {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Badge(label.to_owned()));
    }
}
