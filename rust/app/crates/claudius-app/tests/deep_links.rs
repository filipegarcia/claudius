//! The deep-link parser and router (U18b) against `useDeepLinks.ts`'s
//! `parseDeepLink` and its router checks, and `electron/ipc/deep-links.ts`'s
//! launch argv scan; plus the session-id check the native app adds (a
//! deep link is untrusted input).

use std::ffi::OsString;

use claudius_app::deep_links::{DeepLink, SCHEME, launch_urls, parse};

const WS: &str = "wks_0123456789ab";

fn href(url: &str) -> Option<String> {
    parse(url).map(|l| l.href())
}

#[test]
fn the_scheme_is_the_one_the_app_registers() {
    assert_eq!(SCHEME, "claudius");
}

#[test]
fn a_workspace_link_opens_its_chat() {
    assert_eq!(
        parse(&format!("claudius://workspace/{WS}")),
        Some(DeepLink::Workspace {
            id: WS.into(),
            session: None
        })
    );
    assert_eq!(
        href(&format!("claudius://workspace/{WS}")),
        Some(format!("/{WS}"))
    );
}

#[test]
fn a_workspace_link_carries_its_session() {
    assert_eq!(
        parse(&format!("claudius://workspace/{WS}?session=3f2a-b_C9")),
        Some(DeepLink::Workspace {
            id: WS.into(),
            session: Some("3f2a-b_C9".into())
        })
    );
    assert_eq!(
        href(&format!("claudius://workspace/{WS}?session=3f2a-b_C9")),
        Some(format!("/{WS}?session=3f2a-b_C9"))
    );
}

#[test]
fn the_session_param_is_read_as_url_search_params_does() {
    // The first `session`; other keys and later ones don't count.
    assert_eq!(
        href(&format!(
            "claudius://workspace/{WS}?x=1&session=s1&session=s2"
        )),
        Some(format!("/{WS}?session=s1"))
    );
    // Percent-decoded (and encoded again for the push).
    assert_eq!(
        href(&format!("claudius://workspace/{WS}?session=a%2Db")),
        Some(format!("/{WS}?session=a-b"))
    );
    // The key is decoded too.
    assert_eq!(
        href(&format!("claudius://workspace/{WS}?sess%69on=s1")),
        Some(format!("/{WS}?session=s1"))
    );
    // `new URLSearchParams("?session=s")` drops one leading `?`.
    assert_eq!(
        href(&format!("claudius://workspace/{WS}??session=s1")),
        Some(format!("/{WS}?session=s1"))
    );
    // A bare `session` has an empty value.
    assert_eq!(
        href(&format!("claudius://workspace/{WS}?session&a=b")),
        Some(format!("/{WS}"))
    );
}

#[test]
fn an_empty_session_param_is_no_session() {
    for q in ["?session=", "?", "?other=1", "#session=s1", ""] {
        assert_eq!(
            parse(&format!("claudius://workspace/{WS}{q}")),
            Some(DeepLink::Workspace {
                id: WS.into(),
                session: None
            }),
            "{q}"
        );
    }
}

#[test]
fn a_fragment_ends_the_segment_and_the_query() {
    assert_eq!(
        href(&format!(
            "claudius://workspace/{WS}?session=s1#frag&session=s2"
        )),
        Some(format!("/{WS}?session=s1"))
    );
    assert_eq!(href("claudius://session/s1#x"), Some("/?session=s1".into()));
    assert_eq!(
        href("claudius://session/s1?session=s2"),
        Some("/?session=s1".into())
    );
}

#[test]
fn a_session_link_opens_the_root_with_it() {
    assert_eq!(
        parse("claudius://session/8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70"),
        Some(DeepLink::Session {
            id: "8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70".into()
        })
    );
    assert_eq!(
        href("claudius://session/8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70"),
        Some("/?session=8c1f0b2e-5d4a-4f7e-9a61-2b3c4d5e6f70".into())
    );
}

#[test]
fn the_scheme_and_the_host_match_in_any_ascii_case() {
    assert_eq!(
        href(&format!("CLAUDIUS://WorkSpace/{WS}")),
        Some(format!("/{WS}"))
    );
    assert_eq!(href("Claudius://SESSION/Ab1"), Some("/?session=Ab1".into()));
    // The `i` flag without `u`: no Unicode case folding (U+0131, U+017F).
    assert_eq!(href("claudius://sess\u{131}on/s1"), None);
    assert_eq!(href("claudiu\u{17f}://session/s1"), None);
}

#[test]
fn the_workspace_id_must_be_the_stores_shape() {
    for id in [
        "wks_0123456789AB",
        "WKS_0123456789ab",
        "wks_0123456789a",
        "wks_0123456789abc",
        "wks_0123456789ag",
        "ws_0123456789abc",
        "wks_0123456789ab/git",
        "wks_0123456789ab%2Fgit",
        "..%2F..",
    ] {
        assert_eq!(parse(&format!("claudius://workspace/{id}")), None, "{id}");
    }
}

#[test]
fn other_urls_are_unhandled() {
    for url in [
        "",
        "claudius://",
        "claudius://session",
        "claudius://sessions1",
        "claudius://workspacewks_0123456789ab",
        "claudius://session/",
        "claudius://session?x=1",
        "claudius://session/?session=s1",
        "claudius://session/#s1",
        "claudius://workspace/",
        "claudius://workspace/?session=s1",
        "claudius://workspaces/wks_0123456789ab",
        "claudius://settings",
        "claudius://other/s1",
        "claudius:/session/s1",
        "claudius:session/s1",
        " claudius://session/s1",
        "xclaudius://session/s1",
        "https://example.com/session/s1",
        "file:///Users/me/project",
    ] {
        assert_eq!(parse(url), None, "{url:?}");
    }
}

/// Deliberate: every route checks a session id against `/^[\w-]+$/`, and
/// the chat interpolates it into `/api/sessions/<id>/…`: a link with any
/// other id is unhandled (the TS pushes it on).
#[test]
fn a_session_id_no_route_takes_is_unhandled() {
    for id in [
        "a/b",
        "..",
        "a%2Fb",
        "a%20b",
        "a.b",
        "a+b",
        "caf\u{e9}",
        "a\u{0}b",
        "s1%0A",
    ] {
        assert_eq!(parse(&format!("claudius://session/{id}")), None, "{id:?}");
    }
    for q in [
        "a%2F..%2Fb",
        "..",
        "a+b",
        "a%20b",
        "a/b",
        "%3F",
        "a%26session%3Db",
        "%E2%80%AE",
    ] {
        assert_eq!(
            parse(&format!("claudius://workspace/{WS}?session={q}")),
            None,
            "{q:?}"
        );
    }
}

#[test]
fn the_launch_argv_gives_its_claudius_urls() {
    let args = [
        "/Applications/Claudius.app/Contents/MacOS/claudius-app",
        "--flag",
        "claudius://session/s1",
        "CLAUDIUS://session/s2",
        "https://example.com",
        "claudius://workspace/wks_0123456789ab",
    ];
    assert_eq!(
        launch_urls(args),
        [
            "claudius://session/s1",
            "claudius://workspace/wks_0123456789ab"
        ]
    );
    assert!(launch_urls(Vec::<String>::new()).is_empty());
}

#[cfg(unix)]
#[test]
fn an_argument_that_is_not_utf8_is_skipped() {
    use std::os::unix::ffi::OsStringExt as _;
    let bad = OsString::from_vec(b"claudius://session/\xff".to_vec());
    assert_eq!(
        launch_urls([bad, OsString::from("claudius://session/s1")]),
        ["claudius://session/s1"]
    );
}
