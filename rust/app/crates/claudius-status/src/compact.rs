//! The status line's Compact button (U09h): `StatusLine.tsx:602` and the
//! page's `startCompaction` (ChatSurface.tsx:2150), with its `compacting`
//! latch (`compactStartCountRef`, `compactSawPendingRef`, the completion
//! effect at :2164 and the two-minute safety net at :2179).
//!
//! The send itself is the page's: `handleSend("/compact")`, the composer's
//! own path for a typed `/compact` (`StatusLineView::set_on_compact`).

/// The button's tooltip (StatusLine.tsx:606).
pub const COMPACT_TITLE: &str =
    "Compact this session \u{2014} summarize prior turns to free up context";

/// What `startCompaction` sends (`handleSend("/compact")`).
pub const COMPACT_TEXT: &str = "/compact";

/// The safety net: a compaction still running after this is let go
/// (`setTimeout(() => setCompacting(false), 120_000)`).
pub const COMPACTING_TIMEOUT_MS: u64 = 120_000;

/// The post-compact settle's cap: the banner comes back after this even
/// if no fresh reading landed (`setTimeout(() => setCtxSettling(false),
/// 4_000)`, ChatSurface.tsx:2193).
pub const SETTLE_CAP_MS: u64 = 4_000;

/// `disabled={!ready || pending === true}` (StatusLine.tsx:605).
pub fn compact_disabled(ready: bool, pending: bool) -> bool {
    !ready || pending
}

/// `compactBoundaryCount`: the session's `compact_boundary` entries
/// (ChatSurface.tsx:2129).
pub fn compact_boundaries(entries: &[claudius_client::types::SystemEntry]) -> usize {
    entries
        .iter()
        .filter(|e| e.kind == claudius_client::types::SystemEntryKind::CompactBoundary)
        .count()
}

/// What the completion effect reads off the session: `pending`, the
/// `compact_boundary` count, and `lastTurnCompletedAt` (stamped on each
/// true→false edge of `pending`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TurnFacts {
    pub pending: bool,
    pub boundaries: usize,
    pub completed_at: Option<f64>,
}

/// `compacting`, with what the completion effect compares against.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Compaction {
    /// While compacting: the facts at the start and whether a turn has
    /// run since (`compactSawPendingRef`).
    running: Option<(TurnFacts, bool)>,
}

impl Compaction {
    /// `compacting`.
    pub fn compacting(&self) -> bool {
        self.running.is_some()
    }

    /// `startCompaction`: nothing while one runs or mid-turn (`if
    /// (compacting || session.pending) return`); else it starts from the
    /// session as it is now, and the caller sends `/compact`.
    pub fn start(&mut self, now: TurnFacts) -> bool {
        if self.running.is_some() || now.pending {
            return false;
        }
        self.running = Some((now, false));
        true
    }

    /// The completion effect, on each change: done once a new boundary
    /// lands, or (an error, a no-op) once a turn that ran has ended. A
    /// turn whose start and end both landed between two reads (the
    /// snapshot the line reads is the latest, where React renders each
    /// event) still moved `lastTurnCompletedAt`: that counts as having
    /// seen it run. `true` when it just finished.
    pub fn observe(&mut self, now: TurnFacts) -> bool {
        let Some((start, saw_pending)) = self.running.as_mut() else {
            return false;
        };
        if now.pending || now.completed_at != start.completed_at {
            *saw_pending = true;
        }
        let with_boundary = now.boundaries > start.boundaries;
        let without_boundary = *saw_pending && !now.pending;
        if with_boundary || without_boundary {
            self.running = None;
            return true;
        }
        false
    }

    /// The safety net fired.
    pub fn time_out(&mut self) {
        self.running = None;
    }
}
