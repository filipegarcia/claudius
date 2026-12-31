//! The open-file limit, raised as Node raises its own (GF889).
//!
//! A program started from the Finder gets a soft limit of 256 on macOS, and
//! a few dozen chats with their CLIs and streams can use that up. Node's
//! start-up (`PlatformInit` in `src/node.cc`) raises the soft limit to the
//! hard one, or by a binary search up to 2^20 when that is unlimited. The
//! children inherit it, as Node's do.

/// Node's `max` when there is no hard limit.
#[cfg(unix)]
const HIGHEST: libc::rlim_t = 1 << 20;

/// Raise the soft limit; `(before, after)`, or `None` where there's no such
/// limit. Call it before anything else runs.
#[cfg(unix)]
pub fn raise() -> Option<(u64, u64)> {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the struct we pass.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) } != 0 {
        return None;
    }
    let (before, hard) = (lim.rlim_cur, lim.rlim_max);
    let after = highest(before, hard, |soft| {
        let lim = libc::rlimit {
            rlim_cur: soft,
            rlim_max: hard,
        };
        // SAFETY: `setrlimit` reads the struct we pass.
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lim) == 0 }
    });
    #[allow(clippy::useless_conversion)] // not `u64` on every platform
    Some((before.into(), after.into()))
}

#[cfg(not(unix))]
pub fn raise() -> Option<(u64, u64)> {
    None
}

/// The highest soft limit `set` accepts, from `soft` up; it's the last one
/// `set` accepted.
#[cfg(unix)]
fn highest(
    soft: libc::rlim_t,
    hard: libc::rlim_t,
    mut set: impl FnMut(libc::rlim_t) -> bool,
) -> libc::rlim_t {
    if soft >= hard {
        return soft;
    }
    if hard != libc::RLIM_INFINITY && set(hard) {
        return hard;
    }
    let (mut min, mut max) = (soft, HIGHEST.min(hard));
    while min.saturating_add(1) < max {
        let next = min + (max - min) / 2;
        if set(next) {
            min = next;
        } else {
            max = next;
        }
    }
    min
}

#[cfg(all(test, unix))]
mod tests {
    use super::highest;

    #[test]
    fn the_soft_limit_goes_as_high_as_it_is_let() {
        let inf = libc::RLIM_INFINITY;
        for (soft, hard, kernel, want) in [
            // A hard limit: that one, or what the kernel takes of it.
            (256, 4096, inf, 4096),
            (4096, 4096, inf, 4096),
            (256, 100_000, 10_240, 10_240),
            // None: as Node, one below 2^20.
            (256, inf, inf, (1 << 20) - 1),
            (256, inf, 10_240, 10_240),
            // Never lower.
            (inf, inf, inf, inf),
            (2_000_000, inf, inf, 2_000_000),
            (256, inf, 100, 256),
        ] {
            let mut last = soft;
            let got = highest(soft, hard, |n| {
                assert!(n > soft && n <= hard, "tried {n} from {soft}");
                let ok = n <= kernel;
                if ok {
                    last = n;
                }
                ok
            });
            assert_eq!(got, want, "{soft} of {hard}, kernel {kernel}");
            assert_eq!(last, want, "the last one set");
        }
    }
}
