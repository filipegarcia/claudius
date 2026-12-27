//! `claudius-app --smoke [SECONDS]` (U21c2w2c): the launch check CI's Linux
//! job runs under `xvfb-run`. The app opens its main window over the bundled
//! fixture (no engine and no CLI, no single-instance lock, an in-memory
//! local store, so nothing under `~/.claude` is read or written), waits
//! until the platform has drawn and presented its first frame, and exits 0.
//! If no frame comes within the timeout ([`DEFAULT_TIMEOUT`], or `SECONDS`)
//! it exits 1, and if the window doesn't open, 1 too: a window that never
//! draws is the failure this looks for.
//!
//! macOS refuses it before anything opens (exit 2, [`SUPPORTED`]): there is
//! no virtual display there, and the window would land on the user's
//! screen.
//!
//! "First frame" is two of the platform's frame requests: GPUI runs a
//! window's next-frame callbacks at the start of a frame request, before
//! that frame's draw (gpui-pre `window.rs`, the `on_request_frame`
//! handler). The first callback marks the window dirty, so that frame draws
//! and presents; the second runs at the start of the next request, after
//! the present.

use std::cell::RefCell;
use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{App, Window};

/// The argument that asks for it, first on the command line.
pub const FLAG: &str = "--smoke";

/// How long it waits for the first frame without `SECONDS`.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Whether this platform runs it: not macOS.
pub const SUPPORTED: bool = !cfg!(target_os = "macos");

/// A `--smoke` run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Smoke {
    /// How long it waits for the first frame.
    pub timeout: Duration,
}

/// How it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The first frame was drawn and presented.
    Drawn,
    /// No frame within the timeout.
    TimedOut,
}

impl Outcome {
    /// The process's exit code: 0 for a drawn frame, else 1.
    pub fn exit_code(self) -> i32 {
        match self {
            Outcome::Drawn => 0,
            Outcome::TimedOut => 1,
        }
    }

    /// What it prints on stderr.
    pub fn message(self, timeout: Duration) -> String {
        match self {
            Outcome::Drawn => "claudius-app: smoke: first frame drawn".to_owned(),
            Outcome::TimedOut => format!(
                "claudius-app: smoke: no frame within {} s",
                timeout.as_secs_f32()
            ),
        }
    }
}

/// The smoke run `args` (the command line after the program) ask for:
/// `None` without [`FLAG`] first; else its timeout, the optional
/// `SECONDS` after the flag (a positive whole number). An error names a
/// bad `SECONDS` or anything else after it.
pub fn parse(args: &[OsString]) -> Result<Option<Smoke>, String> {
    let Some(first) = args.first() else {
        return Ok(None);
    };
    if first != FLAG {
        return Ok(None);
    }
    let timeout = match args.get(1) {
        None => DEFAULT_TIMEOUT,
        Some(s) => match s.to_str().and_then(|s| s.parse::<u64>().ok()) {
            Some(n) if n > 0 => Duration::from_secs(n),
            _ => {
                return Err(format!(
                    "{FLAG} {}: SECONDS must be a positive whole number",
                    s.to_string_lossy()
                ));
            }
        },
    };
    if let Some(extra) = args.get(2) {
        return Err(format!(
            "{FLAG}: unexpected argument {}",
            extra.to_string_lossy()
        ));
    }
    Ok(Some(Smoke { timeout }))
}

/// The caller's `done`, until the first outcome takes it.
type Done = Rc<RefCell<Option<Box<dyn FnOnce(Outcome, &mut App)>>>>;

fn finish(done: &Done, outcome: Outcome, cx: &mut App) {
    let done = done.borrow_mut().take();
    if let Some(done) = done {
        done(outcome, cx);
    }
}

/// Watches `window` for its first drawn frame (see the module docs) and
/// calls `done` once: with [`Outcome::Drawn`] after it, or with
/// [`Outcome::TimedOut`] when `smoke`'s timeout passes first.
pub fn arm(
    window: &mut Window,
    cx: &mut App,
    smoke: Smoke,
    done: impl FnOnce(Outcome, &mut App) + 'static,
) {
    let done: Done = Rc::new(RefCell::new(Some(Box::new(done))));
    let drawn = done.clone();
    window.on_next_frame(move |window, _| {
        window.refresh();
        window.on_next_frame(move |_, cx| finish(&drawn, Outcome::Drawn, cx));
    });
    let timer = cx.background_executor().timer(smoke.timeout);
    cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| finish(&done, Outcome::TimedOut, cx));
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<OsString> {
        a.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_a_first_smoke_flag_asks_for_it() {
        assert_eq!(parse(&args(&[])), Ok(None));
        assert_eq!(parse(&args(&["--version"])), Ok(None));
        assert_eq!(parse(&args(&["claudius://session/x", "--smoke"])), Ok(None));
        assert_eq!(
            parse(&args(&["--smoke"])),
            Ok(Some(Smoke {
                timeout: DEFAULT_TIMEOUT
            }))
        );
        assert_eq!(
            parse(&args(&["--smoke", "5"])),
            Ok(Some(Smoke {
                timeout: Duration::from_secs(5)
            }))
        );
        for bad in ["0", "-1", "1.5", "soon", ""] {
            assert_eq!(
                parse(&args(&["--smoke", bad])),
                Err(format!(
                    "--smoke {bad}: SECONDS must be a positive whole number"
                )),
                "{bad:?}"
            );
        }
        assert_eq!(
            parse(&args(&["--smoke", "5", "x"])),
            Err("--smoke: unexpected argument x".to_owned())
        );
    }

    #[test]
    fn a_drawn_frame_exits_zero_and_a_timeout_one() {
        assert_eq!(Outcome::Drawn.exit_code(), 0);
        assert_eq!(Outcome::TimedOut.exit_code(), 1);
        assert_eq!(
            Outcome::TimedOut.message(Duration::from_secs(30)),
            "claudius-app: smoke: no frame within 30 s"
        );
        assert_eq!(cfg!(target_os = "macos"), !SUPPORTED);
    }
}
