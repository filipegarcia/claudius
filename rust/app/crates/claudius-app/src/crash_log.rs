//! A panic leaves a line in a log (GF853): the app has no terminal, so what
//! stderr says is lost with the process.
//!
//! `~/.claude/.claudius/native-app/panic.log` (under `CLAUDE_CONFIG_DIR` when
//! set), its owner's only: the time, the app's version, the source line and the
//! message. The log stays on this computer, and nothing of the chats goes in:
//! only the message's first line, with what it quotes and the paths it names
//! taken out, and no backtrace, thread, argument or environment. Caught panics
//! count too, so a run writes at most [`MAX_ENTRIES`], and a log past
//! [`MAX_BYTES`] becomes `panic.log.1`, replacing the one before.

use std::io::Write as _;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The most entries one run writes.
pub const MAX_ENTRIES: usize = 50;
/// The size past which a log is set aside.
pub const MAX_BYTES: u64 = 64 * 1024;
/// The most characters of a message.
const MAX_MESSAGE: usize = 300;

/// The log's path.
pub fn default_path() -> PathBuf {
    crate::store::default_path().with_file_name("panic.log")
}

/// Writes each panic from here on to `path`, then lets the hook there was
/// (stderr's) run. `home` is the user's home folder.
pub fn install(path: PathBuf, home: Option<String>, version: &'static str) {
    let before = std::panic::take_hook();
    let written = AtomicUsize::new(0);
    std::panic::set_hook(Box::new(move |info| {
        if written.fetch_add(1, Ordering::Relaxed) < MAX_ENTRIES {
            // Nothing to do about a log that can't be written.
            let _ = append(&path, &entry(info, home.as_deref(), version));
        }
        before(info);
    }));
}

fn entry(info: &PanicHookInfo<'_>, home: Option<&str>, version: &str) -> String {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("(no message)");
    let at = info.location().map_or_else(
        || "?".to_owned(),
        |l| format!("{}:{}", source(l.file(), home), l.line()),
    );
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    format!("{now} {version} {at}: {}\n", without_private(message))
}

/// A source file's path, with a build's own home folder as `~`.
fn source(file: &str, home: Option<&str>) -> String {
    match home
        .filter(|h| !h.is_empty())
        .and_then(|h| file.strip_prefix(h))
    {
        Some(rest) => format!("~{rest}"),
        None => file.to_owned(),
    }
}

/// `message`'s first line without what it quotes (a slice out of bounds quotes
/// the whole string) and without paths. The quoted text can hold quotes of its
/// own, so all from the first one to the last goes.
pub fn without_private(message: &str) -> String {
    let mut last = ' ';
    let first = message.char_indices().find_map(|(i, c)| {
        // An apostrophe inside a word quotes nothing.
        let quote = matches!(c, '"' | '`') || (c == '\'' && !last.is_alphanumeric());
        last = c;
        quote.then_some(i)
    });
    let kept = match first {
        None => message.to_owned(),
        Some(i) => {
            let end = message.rfind(['"', '`', '\'']).filter(|e| *e > i);
            let after = end.map_or("", |e| &message[e + 1..]);
            format!("{}\u{2026}{after}", &message[..i])
        }
    };
    let line = kept.lines().next().unwrap_or_default();
    let words: Vec<&str> = line
        .split_whitespace()
        .map(|w| {
            // `std::fmt` has no slash; `and/or` loses nothing worth keeping.
            if w.contains(['/', '\\']) { "<path>" } else { w }
        })
        .collect();
    words.join(" ").chars().take(MAX_MESSAGE).collect()
}

fn append(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        std::fs::rename(path, path.with_extension("log.1"))?;
    }
    let mut open = std::fs::OpenOptions::new();
    open.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    open.open(path)?.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_message_quotes_and_the_paths_it_names_stay_out() {
        for (message, want) in [
            (
                "byte index 3 is not a char boundary; it is inside 'é' (bytes 2..4) of `run `ls` now`[...]",
                "byte index 3 is not a char boundary; it is inside \u{2026}[...]",
            ),
            (
                "called `Result::unwrap()` on an `Err` value: Error { m: \"a \\\"b\\\" c\", n: 2 }",
                "called \u{2026}, n: 2 }",
            ),
            // One that never ends takes the rest with it.
            ("bad \"my prompt\nwith lines", "bad \u{2026}"),
            (
                "can't open /Users/someone/work/a.txt now",
                "can't open <path> now",
            ),
            (
                "assertion `left == right` failed\n  left: 1\n right: 2",
                "assertion \u{2026} failed",
            ),
        ] {
            assert_eq!(without_private(message), want);
        }
        assert_eq!(without_private(&"é".repeat(5000)).chars().count(), 300);
    }

    #[test]
    fn a_source_path_has_no_home_folder() {
        assert_eq!(source("/home/me/x/a.rs", Some("/home/me")), "~/x/a.rs");
        assert_eq!(source("crates/a.rs", Some("/home/me")), "crates/a.rs");
        assert_eq!(source("crates/a.rs", Some("")), "crates/a.rs");
    }

    #[test]
    fn a_full_log_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/panic.log");
        append(&path, "one\n").unwrap();
        append(&path, "two\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
        std::fs::write(&path, vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        append(&path, "three\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "three\n");
        let aside = std::fs::metadata(dir.path().join("new/panic.log.1")).unwrap();
        assert_eq!(aside.len(), MAX_BYTES + 1);
    }
}
