//! Deep links (U18b): `claudius://` URLs, as the desktop app takes them.
//!
//! Two halves of the TS, in one place:
//! - the main process (`electron/ipc/deep-links.ts`, wired in
//!   `electron/main.ts`): the OS hands the app a URL (macOS's `open-url`;
//!   on Windows and Linux the launch argv, or a second instance's argv), a
//!   queue holds it until the page can take it, and the window comes to
//!   the front;
//! - the renderer (`lib/client/useDeepLinks.ts`): parse the URL, check it,
//!   `router.push` its page.
//!
//! Natively, gpui's `Application::on_open_urls` (macOS's
//! `application:openURLs:`) is the `open-url` event: main.rs registers it
//! before `run`, so a URL that launches the app is kept too, and sends
//! every batch into a channel; the launch argv's `claudius://` arguments go
//! in first ([`launch_urls`]). [`Shell::set_deep_links`] reads the channel.
//!
//! The accepted shapes ([`parse`], `useDeepLinks.ts:27-55`):
//! - `claudius://workspace/<wks_ + 12 hex>[?session=<id>]` → `/<id>`, with
//!   `?session=<id>` when the query has a non-empty one;
//! - `claudius://session/<id>` → `/?session=<id>` (the active workspace's
//!   chat, R1).
//!
//! The scheme and the host match in any ASCII case; anything else is
//! logged as `[deep-links] unhandled url` and dropped. A deep link is
//! untrusted input (any web page can open one): its workspace id must be
//! the store's shape, and every session id the one every route checks
//! (`claudius_core::is_safe_id`, `/^[\w-]+$/`): the TS sends any id on to
//! the chat, which interpolates it into `/api/sessions/<id>/…` request
//! paths. Nothing here builds a filesystem path or a command.
//!
//! **Cold start.** The TS queues a URL until the window's first load
//! (`notifyRendererReady`); natively the queue waits for the workspace
//! list, since before it no URL resolves ([`crate::state::ShellState::is_listed`]):
//! the shell's first `/` lands on the active workspace, then the link
//! opens as a new history entry, as `router.push` after the first load.
//!
//! **Focus.** Each batch raises the app and the window (the TS's
//! `second-instance` restores and focuses it; on macOS the OS activates
//! the app on `open-url`).

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
use gpui_kit::{AnyWindowHandle, Application, Context, Task};

use crate::route::{self, encode_uri_component, form_decode};
use crate::shell::Shell;

/// `PROTOCOL`: the scheme the app registers.
pub const SCHEME: &str = "claudius";

/// A link the router takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeepLink {
    /// `claudius://workspace/<id>[?session=<session>]`.
    Workspace { id: String, session: Option<String> },
    /// `claudius://session/<id>`.
    Session { id: String },
}

impl DeepLink {
    /// The page `router.push` goes to (`useDeepLinks.ts:75-86`).
    pub fn href(&self) -> String {
        match self {
            DeepLink::Workspace { id, session } => match session {
                Some(s) => format!("/{id}?session={}", encode_uri_component(s)),
                None => format!("/{id}"),
            },
            DeepLink::Session { id } => format!("/?session={}", encode_uri_component(id)),
        }
    }
}

/// `parseDeepLink` and the router's checks: the link, or `None` for an
/// unhandled URL.
///
/// `/^claudius:\/\/(workspace|session)\/([^?#]+)(?:\?([^#]*))?/i`: the
/// host lower-cased, the segment as written (not percent-decoded: the TS
/// pushes it as is), and `new URLSearchParams(query).get("session")`.
pub fn parse(raw: &str) -> Option<DeepLink> {
    let rest = strip_prefix_ascii_ci(raw, "claudius://")?;
    let (host, rest) = ["workspace", "session"].into_iter().find_map(|host| {
        let after = strip_prefix_ascii_ci(rest, host)?;
        Some((host, after.strip_prefix('/')?))
    })?;
    // `([^?#]+)`: both checks below refuse an empty segment.
    let seg_end = rest.find(['?', '#']).unwrap_or(rest.len());
    let seg = &rest[..seg_end];
    let query = rest[seg_end..]
        .strip_prefix('?')
        .map(|q| q.split('#').next().unwrap_or(""))
        .unwrap_or("");
    match host {
        // `WORKSPACE_ID_RE.test(seg)`.
        "workspace" if route::is_workspace_id(seg) => {
            // `sessionParam ? …`: an empty one is none.
            let session = search_param(query, "session").filter(|s| !s.is_empty());
            if session
                .as_deref()
                .is_some_and(|s| !claudius_core::is_safe_id(s))
            {
                return None;
            }
            Some(DeepLink::Workspace {
                id: seg.to_owned(),
                session,
            })
        }
        "session" if claudius_core::is_safe_id(seg) => {
            Some(DeepLink::Session { id: seg.to_owned() })
        }
        _ => None,
    }
}

/// `s` without `prefix`, compared in ASCII case only (the regex's `i`
/// flag, without the `u` flag).
fn strip_prefix_ascii_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// `new URLSearchParams(query).get(name)`: the first pair named `name`
/// (a leading `?` is dropped; `+` is a space, then percent-decoding).
fn search_param(query: &str, name: &str) -> Option<String> {
    let query = query.strip_prefix('?').unwrap_or(query);
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (form_decode(k) == name).then(|| form_decode(v))
    })
}

/// The launch argv's deep links (`process.argv`'s
/// `arg.startsWith("claudius://")`: Windows and Linux pass the URL there;
/// macOS sends it as an event instead).
pub fn launch_urls<I, S>(args: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    args.into_iter()
        .filter_map(|a| a.as_ref().to_str().map(str::to_owned))
        .filter(|a| a.starts_with("claudius://"))
        .collect()
}

/// Registers the OS's handlers on `app` (before `run`): the Dock's icon
/// shows the main window again, and of the URLs it opens each
/// batch goes into `urls`, for [`Shell::set_deep_links`].
pub fn forward_open_urls(app: Application, urls: UnboundedSender<Vec<String>>) -> Application {
    app.on_open_urls(move |batch| {
        let _ = urls.unbounded_send(batch);
    });
    // The Dock's icon (macOS).
    app.on_reopen(crate::main_window::show_main);
    #[cfg(target_os = "macos")]
    {
        crate::main_window::dock::watch();
        crate::at_work::dock_quit::watch();
    }
    app
}

/// The shell's deep links: the URLs waiting for the workspace list, the
/// window a link raises, and the channel's reader.
pub(crate) struct DeepLinksSlot {
    pending: Vec<String>,
    window: AnyWindowHandle,
    _listen: Option<Task<()>>,
}

impl DeepLinksSlot {
    pub(crate) fn new(window: AnyWindowHandle) -> Self {
        DeepLinksSlot {
            pending: Vec::new(),
            window,
            _listen: None,
        }
    }
}

impl Shell {
    /// Opens each batch of URLs the OS hands over (`on_open_urls`, the
    /// launch argv) as it comes.
    pub fn set_deep_links(
        &mut self,
        mut urls: UnboundedReceiver<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        // A launch's links now: the workspaces may be known already, and the
        // chat they would show isn't the link's.
        while let Ok(batch) = urls.try_recv() {
            self.open_deep_links(batch, cx);
        }
        self.deep_links._listen = Some(cx.spawn(async move |this, cx| {
            while let Some(batch) = urls.next().await {
                if this
                    .update(cx, |this, cx| this.open_deep_links(batch, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// `open-url` / `second-instance`: the window comes to the front, and
    /// each URL opens once the workspaces are listed (`enqueue`, `flush`).
    pub fn open_deep_links(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        if urls.is_empty() {
            return;
        }
        // `if (!url || typeof url !== "string") return;`
        self.deep_links
            .pending
            .extend(urls.into_iter().filter(|u| !u.is_empty()));
        // `restore()` + `focus()`; deferred, outside the update the batch
        // arrived in.
        let window = self.deep_links.window;
        cx.defer(move |cx| {
            cx.activate(true);
            crate::main_window::show(window, cx);
        });
        flush(self, cx);
    }

    /// The deep links waiting for the workspace list.
    pub fn pending_deep_links(&self) -> &[String] {
        &self.deep_links.pending
    }
}

/// Opens the waiting links once the workspaces are listed (called again
/// when they are).
pub(crate) fn flush(shell: &mut Shell, cx: &mut Context<Shell>) {
    if !shell.state.is_listed() || shell.deep_links.pending.is_empty() {
        return;
    }
    for url in std::mem::take(&mut shell.deep_links.pending) {
        match parse(&url) {
            Some(link) => open(shell, &link, cx),
            None => eprintln!("[deep-links] unhandled url: {url:?}"),
        }
    }
}

/// `router.push(link.href())`.
fn open(shell: &mut Shell, link: &DeepLink, cx: &mut Context<Shell>) {
    if let DeepLink::Session { .. } = link {
        // `/?session=` leaves the chat page for the root (R1), which sends
        // it back to the workspace: the chat mounts anew and boots from the
        // URL, as a row's `Navigate` does.
        shell.chat = None;
        shell.page_gone();
    }
    shell.open_url(&link.href(), cx);
    if let DeepLink::Workspace {
        id,
        session: Some(session),
    } = link
    {
        switch_mounted(shell, id, session, cx);
    }
}

/// [`open`] for a link to one of the app's own pages (GF60).
pub(crate) fn open_page(shell: &mut Shell, path: &str, cx: &mut Context<Shell>) {
    if path.starts_with("/?session=") {
        shell.chat = None;
        shell.page_gone();
    }
    shell.open_url(path, cx);
    if let Some((id, session)) = crate::internal_links::named_session(path) {
        switch_mounted(shell, &id, &session, cx);
    }
}

/// The same chat page with a new `?session=`: ChatSurface's URL watcher
/// switches the mounted chat to it, unless it's still booting (its boot
/// reads the URL) or already there. A new chat that hasn't started, or
/// didn't, is neither (GF392). For a link and a notification (GF316), whose
/// route alone moves no chat.
pub(crate) fn switch_mounted(
    shell: &mut Shell,
    workspace: &str,
    session: &str,
    cx: &mut Context<Shell>,
) {
    let Some(slot) = shell.chat.as_ref().filter(|c| c.workspace == workspace) else {
        return;
    };
    let snap = slot.chat.snapshot();
    match snap.shown_session() {
        // Its tab may be closed (GF326).
        Some(active) if active == session => {
            shell.update_state(cx, |s| s.select_tab(session));
        }
        None if !slot.sync.left(&snap) => {}
        _ => {
            slot.chat.switch_to(session);
        }
    }
}
