//! The app on another computer's server: the title bar names it (GF455), one
//! notice says that its version differs, and its community is the server's
//! (GF456).

use std::sync::Arc;

use claudius_app::engine::{Backend, EngineOptions};
use claudius_app::fixture::FixtureShellData;
use claudius_app::remote::{About, Remote};
use claudius_app::shell::{Appearance, Shell};
use claudius_gpui_theme::ThemeName;
use claudius_ui_driver::Drive as _;
use futures::FutureExt as _;
use gpui::{px, size};

const ORIGIN: &str = "http://box.example:3000";

fn answering(about: Option<About>) -> Remote {
    Remote::with_answer(ORIGIN, async move { about }.boxed())
}

fn of_version(version: &str) -> Remote {
    answering(Some(About {
        version: Some(version.into()),
        chat_server: None,
    }))
}

#[test]
fn another_version_gets_one_notice_and_the_bar_names_the_server() {
    let mut app = claudius_ui_driver::app();
    app.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    let (shell, cx) =
        claudius_ui_driver::open(&mut app, size(px(1200.), px(800.)), |window, cx| {
            let data = Arc::new(FixtureShellData::builtin());
            Shell::new(data, Appearance::Fixed(ThemeName::Dark), window, cx)
        });
    let here = cx.bounds("titlebar-title");
    assert!(!cx.drawn("remote-version-notice"));

    let ours = claudius_core::community::package_version();
    let set = |cx: &mut gpui::VisualTestContext, remote: Remote| {
        cx.update(|_, cx| shell.update(cx, |s, cx| s.set_remote(&remote, cx)));
        cx.settle();
    };
    set(cx, of_version(ours));
    assert!(!cx.drawn("remote-version-notice"), "the same version");
    assert_eq!(cx.bounds("titlebar-title"), here);
    assert_eq!(
        cx.read(|cx| shell.read(cx).window_label()),
        format!("Claudius \u{b7} {ORIGIN}")
    );
    set(cx, answering(None));
    assert!(!cx.drawn("remote-version-notice"), "no answer says nothing");

    set(cx, of_version("0.3.1"));
    let notice = cx.read(|cx| shell.read(cx).remote_notice().unwrap().to_owned());
    assert!(notice.contains(ORIGIN) && notice.contains("0.3.1") && notice.contains(ours));
    cx.click("remote-version-dismiss");
    assert!(!cx.drawn("remote-version-notice"));
    set(cx, of_version("0.3.1"));
    assert!(!cx.drawn("remote-version-notice"), "said once");
    set(cx, of_version("0.3.2"));
    assert!(cx.drawn("remote-version-notice"), "another pair");
}

/// What a server says, over the real route.
#[test]
fn the_community_is_the_server_s() {
    let backend = Backend::in_process(EngineOptions::default()).unwrap();
    let here = || "http://here.example".to_owned();
    let says = |chat: Option<&str>| {
        answering(Some(About {
            version: None,
            chat_server: chat.map(str::to_owned),
        }))
        .chat_server(&backend, here())
    };
    assert_eq!(says(Some("http://chat.example")), "http://chat.example");
    assert_eq!(says(Some("")), "", "off there");
    assert_eq!(says(None), here(), "an older one doesn't say");
    assert_eq!(answering(None).chat_server(&backend, here()), "");

    let asked = Remote::ask(ORIGIN, &backend);
    assert_eq!(
        asked.chat_server(&backend, here()),
        claudius_core::community::chat_server_url()
    );
}
