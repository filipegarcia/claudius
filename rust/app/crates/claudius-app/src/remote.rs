//! The app on another computer's server (`CLAUDIUS_APP_REMOTE`): which one,
//! shown in the title bar, and what it says about itself: its version, and
//! the chat server its Community page uses (GF454 to GF456).

use std::time::{Duration, Instant};

use claudius_a11y::{A11yExt as _, Live, Message, Messages as _, Pressable as _, Role};
use claudius_server::community::{CHAT_SERVER_HEADER, VERSION_HEADER};
use claudius_transport::{Request, Response};
use futures::FutureExt as _;
use futures::future::{BoxFuture, Shared};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use crate::engine::Backend;
use crate::settings::tint;
use crate::shell::Shell;
use crate::ui::Colors;

pub const ENV: &str = "CLAUDIUS_APP_REMOTE";

/// The notice the user closed, so it comes once for each pair of versions.
const DISMISSED_KEY: &str = "claudius.remote.versionNotice";

/// How long the start waits for the server's own answer, counted from the
/// request.
const ANSWER: Duration = Duration::from_millis(1500);

/// The server [`ENV`] names, if it names one.
pub fn from_env() -> Option<String> {
    origin(&std::env::var(ENV).ok()?)
}

/// `raw` as an origin (`http://host:port`), so that two ways to write one
/// server are one. What isn't an address stays as it is: the start refuses it.
pub fn origin(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(raw).ok().map(|u| u.origin());
    Some(match parsed {
        Some(o) if o.is_tuple() => o.ascii_serialization(),
        _ => raw.to_owned(),
    })
}

/// A short name for `origin` in file names: a socket's path may have about
/// 100 bytes (FNV-1a, which stays the same between builds).
pub fn file_key(origin: &str) -> String {
    let hash = origin.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// What a server says about itself. Nothing: it is older than these headers,
/// or the web version's own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub version: Option<String>,
    pub chat_server: Option<String>,
}

/// `None`: it didn't answer, or refused.
pub fn read_about(res: &Response) -> Option<About> {
    let header = |name| {
        res.headers
            .get(name)
            .map(|v| String::from_utf8_lossy(v.as_ref()).into_owned())
    };
    res.ok().then(|| About {
        version: header(VERSION_HEADER).filter(|v| !v.is_empty()),
        chat_server: header(CHAT_SERVER_HEADER),
    })
}

type Answer = Shared<BoxFuture<'static, Option<About>>>;

/// The server in use.
#[derive(Clone)]
pub struct Remote {
    pub origin: String,
    about: Answer,
    until: Instant,
}

impl Remote {
    /// Asks the server at `origin`, off this thread.
    pub fn ask(origin: &str, backend: &Backend) -> Remote {
        let front = backend.transport(Default::default());
        let task = backend.handle().spawn(async move {
            let res = front.fetch(Request::get("/api/community/admin/check"));
            read_about(&res.await.ok()?)
        });
        Remote::with_answer(origin, async move { task.await.ok().flatten() }.boxed())
    }

    /// One whose answer is `about` (tests).
    pub fn with_answer(origin: &str, about: BoxFuture<'static, Option<About>>) -> Remote {
        Remote {
            origin: origin.to_owned(),
            about: about.shared(),
            until: Instant::now() + ANSWER,
        }
    }

    /// The chat server its Community page uses, which the page needs when it
    /// is made. A server that doesn't say uses `here`, as before; with no
    /// answer in time the community stays off rather than joining another.
    pub fn chat_server(&self, backend: &Backend, here: String) -> String {
        let left = self.until.saturating_duration_since(Instant::now());
        let about = self.about.clone();
        let answer = backend
            .handle()
            .block_on(async move { tokio::time::timeout(left, about).await });
        match answer {
            Ok(Some(about)) => about.chat_server.unwrap_or(here),
            _ => String::new(),
        }
    }
}

/// What the notice says for a server of version `theirs`, if anything.
pub fn version_notice(origin: &str, ours: &str, theirs: Option<&str>) -> Option<String> {
    match theirs {
        Some(v) if v == ours => None,
        Some(v) => Some(format!(
            "The server at {origin} runs Claudius {v}, this app is {ours}. Some things may not work until both have the same version."
        )),
        None => Some(format!(
            "The server at {origin} doesn’t say which version it runs, this app is {ours}. If it is older, some things may not work."
        )),
    }
}

/// The shell's part: the server, and the notice while it shows.
#[derive(Default)]
pub(crate) struct RemoteSlot {
    origin: Option<SharedString>,
    notice: Option<String>,
}

impl RemoteSlot {
    /// The title bar's text.
    pub(crate) fn title(&self) -> SharedString {
        match &self.origin {
            Some(origin) => format!("Claudius · {origin}").into(),
            None => "Claudius".into(),
        }
    }
}

impl Shell {
    /// The app talks to `remote`'s server.
    pub fn set_remote(&mut self, remote: &Remote, cx: &mut Context<Self>) {
        self.remote.origin = Some(remote.origin.clone().into());
        let (origin, about) = (remote.origin.clone(), remote.about.clone());
        cx.spawn(async move |this, cx| {
            let Some(about) = about.await else { return };
            let ours = claudius_core::community::package_version();
            let notice = version_notice(&origin, ours, about.version.as_deref());
            this.update(cx, |this, cx| {
                this.remote.notice =
                    notice.filter(|n| this.store.get(DISMISSED_KEY) != Some(n.as_str()));
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The title bar's text.
    pub fn window_label(&self) -> String {
        self.remote.title().to_string()
    }

    /// What the notice about the server's version says, while it shows.
    pub fn remote_notice(&self) -> Option<&str> {
        self.remote.notice.as_deref()
    }

    fn dismiss_remote_notice(&mut self, cx: &mut Context<Self>) {
        if let Some(notice) = self.remote.notice.take() {
            self.store.set(DISMISSED_KEY, &notice);
            cx.notify();
        }
    }
}

/// The notice, under the title bar.
pub(crate) fn notice_element(
    shell: &Shell,
    c: &Colors,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let text: SharedString = shell.remote.notice.clone()?.into();
    Some(
        div()
            .debug_selector(|| "remote-version-notice".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(12.))
            .py(px(6.))
            .border_b_1()
            .border_color(tint("amber-500", 0.4))
            .bg(tint("amber-500", 0.1))
            .text_size(px(12.))
            .text_color(c.foreground)
            .child(
                div()
                    .id("remote-version-text")
                    .flex_1()
                    .min_w_0()
                    .child(text.clone())
                    .a11y_message(Message::Status, Live::Polite, text),
            )
            .child(
                div()
                    .id("remote-version-dismiss")
                    .debug_selector(|| "remote-version-dismiss".into())
                    .flex_none()
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(c.border)
                    .cursor_pointer()
                    .child("Dismiss")
                    .pressable(Role::Button, "Dismiss", c.accent)
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_remote_notice(cx)))
                    .a11y(),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_server_has_one_name() {
        let o = |s: &str| origin(s).unwrap();
        assert_eq!(o(" http://Box:3000/ "), "http://box:3000");
        assert_eq!(o("http://box:80/x?y"), "http://box");
        assert_eq!(o("http://me:pw@box:3000"), "http://box:3000");
        assert_eq!(o("nonsense"), "nonsense");
        assert_eq!(origin("  "), None);
        assert_eq!(
            file_key(&o("http://box:3000/")),
            file_key("http://box:3000")
        );
        assert_ne!(file_key("http://box:3000"), file_key("http://box:3001"));
        // Files on disk go by it.
        assert_eq!(file_key(""), "cbf29ce484222325");
        assert_eq!(file_key("a"), "af63dc4c8601ec8c");
    }

    #[test]
    fn only_another_version_is_worth_a_notice() {
        let notice = |theirs| version_notice("http://box:3000", "0.3.358", theirs);
        assert_eq!(notice(Some("0.3.358")), None);
        let other = notice(Some("0.3.320")).unwrap();
        assert!(
            other.contains("0.3.320") && other.contains("0.3.358"),
            "{other}"
        );
        assert!(notice(None).is_some());
    }
}
