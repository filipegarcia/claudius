//! `lib/shared/errno-hint.ts` (CC 2.1.326, main's `1267537b`): plain words
//! for the errno codes a failed settings or memory-file write reports. Two
//! callers share it so both read the same: the Memory page's failed save
//! ([`crate::claudemd::format_claude_md_write_error`], `CODE (hint)`) and
//! the permissions / `/add-dir` save message
//! ([`crate::settings_load_error::settings_save_failed_message`],
//! `hint (CODE)`). The two sentences around the hint differ, so only the
//! table is shared.

/// `errnoHint(code)`: the hint for an errno code, `None` for one it doesn't
/// name. The TS looks it up with `Object.hasOwn`, so names on
/// `Object.prototype` (`toString`, `__proto__`) aren't hints, and the match
/// is case-sensitive.
pub fn errno_hint(code: &str) -> Option<&'static str> {
    Some(match code {
        "EACCES" => "permission denied",
        "EPERM" => "operation not permitted",
        "EROFS" => "read-only file system",
        "ENOSPC" => "no space left on device",
        "EISDIR" => "is a directory",
        "ENOTDIR" => "not a directory",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_six_codes_and_nothing_else() {
        for (code, hint) in [
            ("EACCES", "permission denied"),
            ("EPERM", "operation not permitted"),
            ("EROFS", "read-only file system"),
            ("ENOSPC", "no space left on device"),
            ("EISDIR", "is a directory"),
            ("ENOTDIR", "not a directory"),
        ] {
            assert_eq!(errno_hint(code), Some(hint));
        }
        for code in [
            "ENOENT",
            "EEXIST",
            "ELOOP",
            "eacces",
            " EACCES",
            "toString",
            "__proto__",
            "",
        ] {
            assert_eq!(errno_hint(code), None, "{code}");
        }
    }
}
