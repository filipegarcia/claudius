//! `lib/server/loop-keepalive.ts`: whether a session's `/loop` wake-up or
//! session cron still needs its CLI process (CC 2.1.292 & CC 2.1.330 parity).
//! The timer lives in that process, so the idle reaper re-arms instead of
//! ending a session with an armed loop. Loops are never removed when they fire
//! (a wake-up is superseded, a cron flagged cancelled), so only one that will
//! still fire, or whose tick may still be running, counts.

use crate::cron::{self, Zone};
use crate::session_loops::{LoopKind, SessionLoop};

/// `LOOP_TICK_GRACE_MS`: how long after a tick's fire time the loop still
/// counts as armed (the tick's turn runs, then arms the next wake-up).
pub const LOOP_TICK_GRACE_MS: i64 = 30 * 60 * 1000;

/// CC 2.1.330 — default max age for recurring loops created without an
/// explicit `maxAgeMs` (tasks made before the 30-day release still end at 7 d).
pub const LOOP_DEFAULT_MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// CC 2.1.330 — recurring scheduled tasks and `/loop` run up to 30 days.
pub const LOOP_RECURRING_MAX_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// `LOOP_KEEPALIVE_MAX_MS`: upper bound on how long an unwatched one-shot
/// session cron keeps its session in memory (30 days since CC 2.1.330).
pub const LOOP_KEEPALIVE_MAX_MS: i64 = LOOP_RECURRING_MAX_AGE_MS;

/// `loopEndsAt(loop)` (CC 2.1.330): epoch ms at which a recurring cron ends;
/// `None` for wake-ups and one-shot crons.
pub fn loop_ends_at(
    kind: LoopKind,
    recurring: bool,
    started_at: i64,
    max_age_ms: Option<i64>,
) -> Option<i64> {
    if kind != LoopKind::Cron || !recurring {
        return None;
    }
    Some(started_at + max_age_ms.unwrap_or(LOOP_DEFAULT_MAX_AGE_MS))
}

/// `isLoopArmed(loop, now)`, a one-shot cron's first fire resolved in the
/// process's zone.
pub fn is_loop_armed(l: &SessionLoop, now: i64) -> bool {
    is_loop_armed_in(l, now, Zone::Local)
}

/// [`is_loop_armed`] with the cron resolved in `zone`.
pub fn is_loop_armed_in(l: &SessionLoop, now: i64, zone: Zone) -> bool {
    is_loop_armed_with_f64(l, now, zone, l.max_age_ms, l.inherited)
}

/// [`is_loop_armed_in`] with explicit CC 2.1.330 `max_age_ms` and `inherited`
/// fields.
pub fn is_loop_armed_with(
    l: &SessionLoop,
    now: i64,
    zone: Zone,
    max_age_ms: Option<i64>,
    inherited: bool,
) -> bool {
    is_loop_armed_with_f64(l, now, zone, max_age_ms.map(|ms| ms as f64), inherited)
}

fn is_loop_armed_with_f64(
    l: &SessionLoop,
    now: i64,
    zone: Zone,
    max_age_ms: Option<f64>,
    inherited: bool,
) -> bool {
    // CC 2.1.330 — a loop copied in from a fork's source session lives in
    // that source session, not this one, so it never keeps the fork alive.
    if l.cancelled || inherited {
        return false;
    }
    if l.kind == LoopKind::Wakeup {
        // A `stop: true` call carries no delay: nothing is pending.
        let Some(delay) = l.delay_seconds else {
            return false;
        };
        return l.started_at as f64 + delay * 1000.0 + LOOP_TICK_GRACE_MS as f64 > now as f64;
    }
    // CC 2.1.330 — a recurring cron stays armed until its own end
    // (`maxAgeMs`, else 7 days) plus its last tick's grace.
    if l.kind == LoopKind::Cron && l.recurring {
        let ends_at = l.started_at as f64 + max_age_ms.unwrap_or(LOOP_DEFAULT_MAX_AGE_MS as f64);
        return ends_at + LOOP_TICK_GRACE_MS as f64 > now as f64;
    }
    if now - l.started_at > LOOP_KEEPALIVE_MAX_MS {
        return false;
    }
    let Some(expr) = l.cron.as_deref().filter(|c| !c.is_empty()) else {
        return false;
    };
    cron::next_fire_ms_in(expr, l.started_at as f64, zone)
        .is_some_and(|first| first + LOOP_TICK_GRACE_MS > now)
}

/// `hasArmedLoop(loops, now)`.
pub fn has_armed_loop<'a>(loops: impl IntoIterator<Item = &'a SessionLoop>, now: i64) -> bool {
    has_armed_loop_in(loops, now, Zone::Local)
}

/// [`has_armed_loop`] with crons resolved in `zone`.
pub fn has_armed_loop_in<'a>(
    loops: impl IntoIterator<Item = &'a SessionLoop>,
    now: i64,
    zone: Zone,
) -> bool {
    loops.into_iter().any(|l| is_loop_armed_in(l, now, zone))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cron_loop(started_at: i64, recurring: bool) -> SessionLoop {
        SessionLoop {
            kind: LoopKind::Cron,
            id: "c1".into(),
            tool_use_id: "tu1".into(),
            cron: Some("0 * * * *".into()),
            human_schedule: None,
            delay_seconds: None,
            prompt: "ping".into(),
            reason: None,
            recurring,
            durable: false,
            started_at,
            next_fire_at: None,
            max_age_ms: None,
            noop: false,
            noop_streak: 0,
            cancelled: false,
            inherited: false,
        }
    }

    #[test]
    fn recurring_loop_uses_max_age_or_7d_default_plus_grace() {
        let start = 1_700_000_000_000i64;
        let l = cron_loop(start, true);
        // Without max_age_ms: 7 days + grace.
        assert!(is_loop_armed_with(
            &l,
            start + LOOP_DEFAULT_MAX_AGE_MS + LOOP_TICK_GRACE_MS - 1,
            Zone::Fixed(0),
            None,
            false
        ));
        assert!(!is_loop_armed_with(
            &l,
            start + LOOP_DEFAULT_MAX_AGE_MS + LOOP_TICK_GRACE_MS,
            Zone::Fixed(0),
            None,
            false
        ));
        // With 30-day max_age_ms: stays armed past 7 days up to 30 days + grace.
        assert!(is_loop_armed_with(
            &l,
            start + LOOP_RECURRING_MAX_AGE_MS + LOOP_TICK_GRACE_MS - 1,
            Zone::Fixed(0),
            Some(LOOP_RECURRING_MAX_AGE_MS),
            false
        ));
        assert!(!is_loop_armed_with(
            &l,
            start + LOOP_RECURRING_MAX_AGE_MS + LOOP_TICK_GRACE_MS,
            Zone::Fixed(0),
            Some(LOOP_RECURRING_MAX_AGE_MS),
            false
        ));
        // Inherited fork loop never pins the process.
        assert!(!is_loop_armed_with(
            &l,
            start + 1_000,
            Zone::Fixed(0),
            Some(LOOP_RECURRING_MAX_AGE_MS),
            true
        ));
    }

    #[test]
    fn loop_ends_at_only_for_recurring_crons() {
        let start = 1_700_000_000_000i64;
        assert_eq!(
            loop_ends_at(LoopKind::Cron, true, start, None),
            Some(start + LOOP_DEFAULT_MAX_AGE_MS)
        );
        assert_eq!(
            loop_ends_at(LoopKind::Cron, true, start, Some(LOOP_RECURRING_MAX_AGE_MS)),
            Some(start + LOOP_RECURRING_MAX_AGE_MS)
        );
        assert_eq!(loop_ends_at(LoopKind::Cron, false, start, None), None);
        assert_eq!(loop_ends_at(LoopKind::Wakeup, true, start, None), None);
    }

    #[test]
    fn is_loop_armed_reads_max_age_ms_from_session_loop() {
        let start = 1_700_000_000_000i64;
        // Absent `max_age_ms`: 7-day default + grace.
        let default_loop = cron_loop(start, true);
        assert!(is_loop_armed_in(
            &default_loop,
            start + LOOP_DEFAULT_MAX_AGE_MS + LOOP_TICK_GRACE_MS - 1,
            Zone::Fixed(0),
        ));
        assert!(!is_loop_armed_in(
            &default_loop,
            start + LOOP_DEFAULT_MAX_AGE_MS + LOOP_TICK_GRACE_MS,
            Zone::Fixed(0),
        ));

        // 30-day `max_age_ms` on `SessionLoop`: stays armed past 7 days up to 30 days + grace.
        let mut long_loop = cron_loop(start, true);
        long_loop.max_age_ms = Some(LOOP_RECURRING_MAX_AGE_MS as f64);
        assert!(is_loop_armed_in(
            &long_loop,
            start + LOOP_RECURRING_MAX_AGE_MS + LOOP_TICK_GRACE_MS - 1,
            Zone::Fixed(0),
        ));
        assert!(!is_loop_armed_in(
            &long_loop,
            start + LOOP_RECURRING_MAX_AGE_MS + LOOP_TICK_GRACE_MS,
            Zone::Fixed(0),
        ));

        // Short custom `max_age_ms` (1 day): expires after 1 day + grace.
        let day = 24 * 60 * 60 * 1000i64;
        let mut short_loop = cron_loop(start, true);
        short_loop.max_age_ms = Some(day as f64);
        assert!(has_armed_loop_in(
            &[short_loop.clone()],
            start + day + LOOP_TICK_GRACE_MS - 1,
            Zone::Fixed(0),
        ));
        assert!(!has_armed_loop_in(
            &[short_loop],
            start + day + LOOP_TICK_GRACE_MS,
            Zone::Fixed(0),
        ));
    }
}
