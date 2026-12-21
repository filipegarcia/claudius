//! IANA zones by name, for code that matches node's `Intl`: the system tz
//! database first (as jiff's default, and Node's own local zone), then
//! jiff's bundled copy for a name the system doesn't have.
//!
//! ICU always knows the tzdb's `backward` links (`US/Eastern`,
//! `Asia/Calcutta`, `EST5EDT`, ...). Ubuntu 23.04 and later ship them in
//! `tzdata-legacy`, which isn't installed by default, so the system
//! database alone answers "no such zone" there where the TS answers a time
//! (a cron with `tz: "US/Eastern"` would never fire).

use std::sync::LazyLock;

use jiff::tz::{TimeZone, TimeZoneDatabase};

/// The bundled tzdb (jiff's `tzdb-bundle-always`).
static BUNDLED: LazyLock<TimeZoneDatabase> = LazyLock::new(TimeZoneDatabase::bundled);

/// The zone or link `name`, ASCII case-insensitive as both databases look
/// names up.
pub fn get(name: &str) -> Option<TimeZone> {
    TimeZone::get(name).ok().or_else(|| BUNDLED.get(name).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fallback has the links CI's Ubuntu lacks, and they keep their
    /// zone's rules.
    #[test]
    fn the_bundled_copy_has_the_backward_links() {
        for (alias, canonical) in [
            ("US/Eastern", "America/New_York"),
            ("us/eastern", "America/New_York"),
            ("EST5EDT", "America/New_York"),
            ("Asia/Calcutta", "Asia/Kolkata"),
        ] {
            let a = BUNDLED.get(alias).expect(alias);
            let c = BUNDLED.get(canonical).expect(canonical);
            // Winter and summer (cron_golden's two `now`s).
            for ms in [1_768_572_000_000_i64, 1_793_513_700_000] {
                let t = jiff::Timestamp::from_millisecond(ms).unwrap();
                assert_eq!(a.to_offset(t), c.to_offset(t), "{alias} at {ms}");
            }
            assert!(get(alias).is_some(), "{alias}");
        }
        assert!(get("No/Such_Zone").is_none());
    }
}
