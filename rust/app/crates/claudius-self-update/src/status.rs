//! `ClaudiusUpdaterStatus` (`lib/shared/electron.d.ts` L33-92, updater.ts's
//! `Status` L231-273): what the updater tells the UI. Serializes exactly as
//! the TS objects: `kind` first, then the variant's fields in the d.ts order.

use serde::{Deserialize, Serialize};

/// One updater state. The `kind` strings are the d.ts's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum UpdaterStatus {
    /// Nothing known yet: before the first check completes, and in builds
    /// with no feed to check. Never a claim of being up to date.
    Idle,
    Checking,
    /// A check completed and this build is the newest published one.
    UpToDate {
        version: String,
    },
    /// The check couldn't reach GitHub; transient and retryable. `message`
    /// is the raw error.
    Offline {
        message: String,
    },
    Available {
        version: String,
    },
    /// Integer percent (`Math.round` in the TS).
    Downloading {
        percent: u32,
    },
    /// Unpacking and staging the downloaded bundle.
    Installing {
        version: String,
    },
    Downloaded {
        version: String,
    },
    Error {
        message: String,
    },
    /// macOS: App Management denied the bundle swap.
    BlockedAppManagement {
        message: String,
    },
    /// The newest release exists but its update manifest is missing.
    FeedUnavailable {
        message: String,
    },
    /// An update exists but can't be installed in place: download it from
    /// `url` (the Releases page).
    ManualDownload {
        version: String,
        url: String,
    },
}

impl UpdaterStatus {
    /// The `kind` string.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Checking => "checking",
            Self::UpToDate { .. } => "up-to-date",
            Self::Offline { .. } => "offline",
            Self::Available { .. } => "available",
            Self::Downloading { .. } => "downloading",
            Self::Installing { .. } => "installing",
            Self::Downloaded { .. } => "downloaded",
            Self::Error { .. } => "error",
            Self::BlockedAppManagement { .. } => "blocked-app-management",
            Self::FeedUnavailable { .. } => "feed-unavailable",
            Self::ManualDownload { .. } => "manual-download",
        }
    }

    /// `JSON.stringify(status)`.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a status always serializes")
    }
}
