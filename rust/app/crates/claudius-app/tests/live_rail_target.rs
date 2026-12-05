//! The rail's [`LiveRail`] target with no chat mounted (U09f): a rule the
//! live rail test (one world, a mounted chat) can't reach.

use claudius_app::rail::LiveRail;
use claudius_app::status::LiveStatus;
use claudius_panels::RailTarget;

/// `setGoal` without a session settles at once
/// (`if (!id) return { ok: false, error: "no active session" }`,
/// use-session.ts:7025-7026): with no chat mounted the promise is closed,
/// nothing waits on a resolution that can't come.
#[test]
fn set_goal_without_a_mounted_chat_settles_at_once() {
    let rail = LiveRail::new(LiveStatus::new(), None);
    let mut rx = rail.set_goal("Ship the rail".into());
    assert!(rx.try_recv().is_err(), "settled (closed), not pending");
    assert_eq!(rail.waiting(), 0);
}
