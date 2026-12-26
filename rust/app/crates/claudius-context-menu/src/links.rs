//! The two doors to the OS's URL handler (U18c4).
//!
//! `cx.open_url` hands a URL to whatever app the OS has registered for its
//! scheme: a browser for `https:`, but a `file:` URL launches the file, and
//! a custom scheme (`vscode:`, `smb:`, `x-apple.…:`) starts its handler. So
//! nothing calls it directly (`tests/no_raw_open.rs` fails on a raw call);
//! every URL goes through one of these:
//!
//! - [`open_external`] for a URL from content: a link in model output or a
//!   preview, a server's authorize URL, a forge's PR link, "Open Link in
//!   Browser". Only `http:`, `https:` and `mailto:` get through
//!   ([`safe_external_url`], the TS's `isSafeExternalUrl`); anything else is
//!   refused and logged, as `electron/main.ts`'s window-open handler denies
//!   it.
//! - [`open_app_url`] for a URL the app builds itself in a scheme it fixes
//!   (an editor deep link, the assets page's temp file, a constant page):
//!   the caller names the schemes it builds, and a URL in any other scheme
//!   is refused.

use gpui_kit::App;

/// The schemes a URL from content may hand to the OS.
pub const SAFE_EXTERNAL_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// `isSafeExternalUrl(url)` (`electron/ipc/link-target.ts`): `url` parses
/// as a URL (WHATWG, so leading spaces or control characters, tabs and
/// newlines, and an upper-case scheme can't disguise it) whose scheme is
/// `http`, `https` or `mailto`. A parse failure is `false`.
pub fn safe_external_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| SAFE_EXTERNAL_SCHEMES.contains(&u.scheme()))
}

/// Whether `url` parses as a URL whose scheme is one of `schemes` (lower
/// case; the parser lower-cases the URL's).
pub fn has_scheme(url: &str, schemes: &[&str]) -> bool {
    url::Url::parse(url).is_ok_and(|u| schemes.contains(&u.scheme()))
}

/// Opens a URL from content in the OS's handler, when
/// [`safe_external_url`] allows it; whether it did. The URL goes to the OS
/// as given, as `shell.openExternal(url)` gets it.
pub fn open_external(url: &str, cx: &mut App) -> bool {
    if !safe_external_url(url) {
        eprintln!("[links] refused to open a non-http(s)/mailto link: {url}");
        return false;
    }
    cx.open_url(url);
    true
}

/// Opens a URL the app built itself, when its scheme is one of the
/// `schemes` the caller builds (e.g. `&["https"]` for a constant page, the
/// editor's own scheme for a deep link); whether it did.
pub fn open_app_url(url: &str, schemes: &[&str], cx: &mut App) -> bool {
    if !has_scheme(url, schemes) {
        eprintln!("[links] refused to open {url}: not a {schemes:?} URL");
        return false;
    }
    cx.open_url(url);
    true
}

#[cfg(test)]
mod tests {
    use super::{has_scheme, safe_external_url};

    #[test]
    fn http_https_and_mailto_are_safe() {
        for url in [
            "http://example.com",
            "https://example.com/docs?a=1#frag",
            "mailto:someone@example.com",
            "mailto:",
            "http://localhost:3000/",
        ] {
            assert!(safe_external_url(url), "{url}");
        }
    }

    #[test]
    fn upper_and_mixed_case_schemes_are_the_same_schemes() {
        assert!(safe_external_url("HTTPS://EXAMPLE.COM/"));
        assert!(safe_external_url("HtTp://example.com"));
        assert!(safe_external_url("MAILTO:a@b.test"));
        assert!(!safe_external_url("FILE:///etc/passwd"));
        assert!(!safe_external_url("JaVaScRiPt:alert(1)"));
        assert!(!safe_external_url("VSCODE://file/tmp/a.rs"));
    }

    #[test]
    fn leading_whitespace_and_embedded_tabs_cannot_hide_the_scheme() {
        // WHATWG: leading / trailing C0 controls and spaces go, and tabs and
        // newlines anywhere, before the scheme is read (as `new URL` does).
        assert!(safe_external_url("  https://example.com"));
        assert!(safe_external_url("\n\thttps://example.com"));
        assert!(!safe_external_url("  javascript:alert(1)"));
        assert!(!safe_external_url("\u{1}javascript:alert(1)"));
        assert!(!safe_external_url("java\tscript:alert(1)"));
        assert!(!safe_external_url(" file:///Applications/Calculator.app"));
        assert!(!safe_external_url("fi\nle:///etc/passwd"));
    }

    #[test]
    fn file_javascript_data_and_custom_schemes_are_refused() {
        for url in [
            "file:///etc/passwd",
            "file:///Users/me/Downloads/run.command",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "smb://evil.example/share",
            "afp://evil.example/share",
            "vscode://file/tmp/a.ts:12",
            "cursor://file/tmp/a.ts",
            "zed://file/tmp/a.ts",
            "jetbrains://idea/navigate/reference?path=a",
            "claudius://session/abc",
            "x-apple.systempreferences:com.apple.preference.security",
            "ftp://example.com/file",
            "ssh://host",
            "tel:+15555550100",
            "blob:https://example.com/uuid",
        ] {
            assert!(!safe_external_url(url), "{url}");
        }
    }

    #[test]
    fn what_does_not_parse_is_refused() {
        for url in [
            "",
            "   ",
            "not a url",
            "example.com",
            "/relative/path",
            "//example.com",
            "http://",
            "https://[",
        ] {
            assert!(!safe_external_url(url), "{url:?}");
        }
    }

    #[test]
    fn an_app_url_must_be_in_one_of_its_callers_schemes() {
        assert!(has_scheme("vscode://file//a/b.rs:3", &["vscode"]));
        assert!(has_scheme("VSCODE://file//a/b.rs", &["vscode"]));
        assert!(has_scheme("file:///tmp/claudius-assets/ab.pdf", &["file"]));
        assert!(has_scheme("https://github.com/x", &["https"]));
        assert!(!has_scheme("https://github.com/x", &["vscode"]));
        assert!(!has_scheme("file:///tmp/x", &["vscode", "https"]));
        assert!(!has_scheme("javascript:alert(1)", &["file"]));
        assert!(!has_scheme("not a url", &["file"]));
        assert!(!has_scheme("vscode://x", &[]));
    }
}
