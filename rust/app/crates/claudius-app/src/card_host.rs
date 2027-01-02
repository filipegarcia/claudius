//! The transcript cards' host (U06a): what `MessageList` and `ChatSurface`
//! give the cards claudius-chat draws.
//!
//! - Where files link (`FileLinkProvider`): the route's workspace and its
//!   root, as `MessageList` computes `fileLink` from `useWorkspaces()`.
//! - The settings they read: `useMediaPreferences().showPreviews` and
//!   `useEditor().editor` from `localStorage` (`store.rs`), and
//!   `useWorkflowSizeGuideline(fileLink.cwd)` from the user settings, over
//!   the live chat's transport.
//! - Where their links go: a path opens the Files route, "Open" the
//!   editor's URL (only in the scheme the editor table gives that editor) or,
//!   for the system default, the file when it is a type to look at and its
//!   folder when it isn't (U18c4, GF458: [`open_in_editor`]), and
//!   an AskUserQuestion's pill ChatSurface's `onReopenAsk` (the prompt
//!   cards' `reopen_ask`).
//! - Where the replies' image cards get their pictures (U21p11f2b,
//!   [`image_loader_over`]): what the page's `<img src>` would ask for.

use std::sync::{Arc, OnceLock};

use claudius_chat::TranscriptView;
use claudius_chat::cards::{EditorLink, FileLink};
use claudius_chat::tool_text::effective_workflow_size;
use claudius_chat::view::{ActionHandler, CardAction, DraftHandler, Fetched, ImageLoader};
use claudius_client::DisplayBlock;
use claudius_client::effect::FetchOutcome;
use claudius_client::state::ChatState;
use claudius_client::task_status::find_tool_use_block;
use claudius_core::fetch::HttpsClient;
use claudius_transport::Transport;
use futures::channel::oneshot;
use gpui_kit::{App, AppContext as _, Context, Entity, Task, WeakEntity};
use serde_json::Value;

use crate::pane::{Pane, PaneId};
use crate::shell::Shell;
use crate::targets::settings_reply;

/// `useMediaPreferences`' key (`lib/client/useMediaPreferences.ts`).
pub const SHOW_PREVIEWS_KEY: &str = "claudius.showPreviews";

/// `useEditor`'s key (`lib/client/ide.ts`).
pub const EDITOR_KEY: &str = "claudius.editor";

/// `EDITORS`' ids (`lib/client/ide.ts`).
const EDITORS: [&str; 6] = ["vscode", "cursor", "windsurf", "zed", "jetbrains", "system"];

/// `readSnapshot` (`useMediaPreferences.ts`): `saved !== "false"`, and on
/// when nothing is saved.
pub fn show_previews(saved: Option<&str>) -> bool {
    saved != Some("false")
}

/// `readSnapshot` (`ide.ts`): a saved editor `EDITORS` knows, else
/// `vscode`.
pub fn editor(saved: Option<&str>) -> &'static str {
    saved
        .and_then(|s| EDITORS.iter().copied().find(|e| *e == s))
        .unwrap_or("vscode")
}

/// `useWorkflowSizeGuideline`'s `.then`: the effective size, or `None` to
/// keep the last one ([`settings_reply`]; `data.settings` nullish throws
/// at `.workflowSizeGuideline`, into the `.catch`).
pub fn workflow_size_answer(outcome: &FetchOutcome) -> Option<&'static str> {
    let data = settings_reply(outcome)?;
    let settings = claudius_agent::js::prop(Some(&data), "settings").filter(|s| !s.is_null())?;
    Some(effective_workflow_size(claudius_agent::js::prop(
        Some(settings),
        "workflowSizeGuideline",
    )))
}

/// `useProseMaxWidth`'s `.then` (CC 2.1.282): the prose cap in `ch`
/// (`Some(None)`: the setting is off), or `None` to keep the last one.
pub fn prose_cols_answer(outcome: &FetchOutcome) -> Option<Option<f32>> {
    let data = settings_reply(outcome)?;
    let settings = claudius_agent::js::prop(Some(&data), "settings").filter(|s| !s.is_null())?;
    Some(claudius_chat::markdown::prose_max_cols(
        claudius_agent::js::prop(Some(settings), "maxProseWidth"),
    ))
}

/// The input of the row's tool_use block (`AssistantMessage`'s
/// `onReopenAsk({ toolUseId: b.id, input: b.input })`).
pub fn ask_input(state: &ChatState, tool_use_id: &str) -> Option<Value> {
    match find_tool_use_block(tool_use_id, &[&state.messages])? {
        DisplayBlock::ToolUse { input, .. } => Some(input.clone()),
        _ => None,
    }
}

/// Where the Workflow card's Resume goes (`ComposerDraftProvider`, CC
/// 2.1.345): the box of `pane`, which takes the focus and sends nothing.
/// Once the card's click is over: the pane reads its transcript.
pub(crate) fn on_inject_draft(shell: WeakEntity<Shell>, pane: PaneId) -> DraftHandler {
    Box::new(move |draft, window, cx| {
        let (shell, draft) = (shell.clone(), draft.to_owned());
        window.defer(cx, move |window, cx| {
            let _ = shell.update(cx, |s, cx| {
                if let Some(c) = s.pane(pane, cx).and_then(|p| p.composer) {
                    c.update(cx, |c, cx| c.inject(&draft, window, cx));
                }
            });
        });
    })
}

/// The shell's part: the workflow size asked for and its answer.
#[derive(Default)]
pub(crate) struct CardHost {
    /// The cwd the user settings were asked for (the hook's `[cwd]`).
    asked: Option<String>,
    /// Counts the page's visits: an earlier one's answer is dropped.
    visit: u64,
    /// The last answer; `medium` (`DEFAULT_WORKFLOW_SIZE`) until one lands.
    workflow_size: Option<&'static str>,
    /// The same answer's `maxProseWidth`, in `ch`.
    prose_cols: Option<f32>,
    /// The chat transport the image loader fetches over, and the loader.
    images: Option<(Arc<dyn Transport>, ImageLoader)>,
}

/// How a reply's image card fetches its preview URL (U21p11f2b), as the
/// page's `<img src>` would: an origin-relative URL (`/api/local-image?…`,
/// `/api/workspaces/…/files?…&serve=1`) from the server over the chat's
/// `transport`, an `http(s)` one from the web. Anything else (a relative
/// path the page would resolve against its own route, which serves no
/// image) has none, nor has a response that isn't a 2xx.
pub fn image_loader_over(transport: Arc<dyn Transport>, rt: tokio::runtime::Handle) -> ImageLoader {
    Arc::new(move |url: &str| {
        let (tx, rx) = oneshot::channel();
        let (transport, url) = (transport.clone(), url.to_owned());
        rt.spawn(async move {
            let _ = tx.send(fetch_image(&*transport, &url).await);
        });
        rx
    })
}

/// The largest picture fetched from the web: what the message box takes as an attachment.
const WEB_PICTURE_BYTES: usize = 20 * 1024 * 1024;
/// How long one may take, from its request to its last byte.
const WEB_PICTURE_TIME: std::time::Duration = std::time::Duration::from_secs(60);
/// How many are fetched at once, as a browser's six to a host.
static WEB_PICTURES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(6);

/// A picture's 2xx answer. Its time starts with its turn.
async fn fetch_web_picture(
    web: &HttpsClient,
    req: &claudius_core::fetch::Request,
    time: std::time::Duration,
) -> Option<claudius_core::fetch::Response> {
    let _turn = WEB_PICTURES.acquire().await.ok()?;
    let res = tokio::time::timeout(time, web.fetch_within(req, WEB_PICTURE_BYTES)).await;
    res.ok()?
        .ok()
        .filter(|res| (200..300).contains(&res.status))
}

async fn fetch_image(transport: &dyn Transport, url: &str) -> Option<Fetched> {
    if url.starts_with('/') && !url.starts_with("//") {
        let res = transport
            .fetch(claudius_transport::Request::get(url))
            .await
            .ok()?;
        let content_type = res.headers.get("content-type");
        let content_type = content_type
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        return (200..300).contains(&res.status).then(|| Fetched {
            content_type,
            body: res.body.to_vec(),
        });
    }
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    static WEB: OnceLock<HttpsClient> = OnceLock::new();
    let req = claudius_core::fetch::Request {
        method: "GET".into(),
        url: url.to_owned(),
        headers: Vec::new(),
        body: None,
    };
    let web = WEB.get_or_init(HttpsClient::new);
    let res = fetch_web_picture(web, &req, WEB_PICTURE_TIME).await?;
    let body = res.body.ok()?;
    Some(Fetched {
        content_type: None,
        body,
    })
}

/// The image loader over the live chat's transport: a new one when the
/// chat (so its transport) changes, which fetches again what failed; the
/// last one while no chat is live (its server still answers).
fn image_loader(shell: &mut Shell) -> Option<ImageLoader> {
    if let Some((transport, rt)) = shell.live_chat().map(|c| c.transport()) {
        let images = &mut shell.cards.images;
        if !images
            .as_ref()
            .is_some_and(|(t, _)| Arc::ptr_eq(t, &transport))
        {
            let loader = image_loader_over(transport.clone(), rt);
            *images = Some((transport, loader));
        }
    }
    shell.cards.images.as_ref().map(|(_, l)| l.clone())
}

/// Where the worktrees of forks are (`fork_worktrees_root`).
const FORKS: &str = "/.claude/.claudius/fork-worktrees/";

/// The id the server knows the folder of `pane`'s chat by, for a worktree
/// fork outside of the workspace (GF513). Any other chat's is the
/// workspace's: it may be spelled otherwise here, as the CLI says it.
pub(crate) fn chat_folder(pane: &Pane, root: &str) -> Option<(String, String)> {
    let chat = |s: &ChatState| Some((s.session_id.clone(), s.cwd.as_str()?.to_owned()));
    let (id, cwd) = pane.read(chat)??;
    let id = id.or_else(|| pane.tab.clone())?;
    let root = root.trim_end_matches('/');
    let inside = cwd.trim_end_matches('/') == root || cwd.starts_with(&format!("{root}/"));
    (!inside && cwd.contains(FORKS)).then(|| (format!("chat_{id}"), cwd))
}

/// Where the files of `pane`'s chat link, in the workspace of `link`. The TS
/// links those of a worktree fork to the main checkout.
fn in_chat_folder(pane: &Pane, link: FileLink) -> FileLink {
    match chat_folder(pane, &link.cwd) {
        Some((workspace_id, cwd)) => FileLink { workspace_id, cwd },
        None => link,
    }
}

/// The page of `href`: a file of a chat's own folder is shown in the
/// workspace `ws`, from there.
fn page_of(href: &str, ws: Option<&str>) -> String {
    let chat = href.strip_prefix('/').filter(|h| h.starts_with("chat_"));
    match (chat.and_then(|h| h.split_once("/files?")), ws) {
        (Some((chat, query)), Some(ws)) => format!("/{ws}/files?{query}&root={chat}"),
        _ => href.to_owned(),
    }
}

/// The route's workspace as the cards' file link.
fn file_link(shell: &Shell) -> Option<FileLink> {
    link_of(shell, shell.state().route().workspace()?)
}

fn link_of(shell: &Shell, id: &str) -> Option<FileLink> {
    shell
        .state()
        .workspaces()
        .iter()
        .find(|w| w.id == id)
        .map(|w| FileLink {
            workspace_id: w.id.clone(),
            cwd: w.root_path.clone(),
        })
}

/// Hands the bound transcript view its file link, settings and image
/// loader, and asks for the workflow size when the workspace root changed.
pub(crate) fn sync(
    shell: &mut Shell,
    pane: PaneId,
    view: &Entity<TranscriptView>,
    cx: &mut Context<Shell>,
) {
    let mut link = file_link(shell);
    if let Some(l) = &link {
        ask_workflow_size(shell, &l.cwd, cx);
    }
    if let Some(pane) = shell.pane(pane, cx) {
        link = link.map(|l| in_chat_folder(&pane, l));
    }
    let (show, editor, size) = settings(shell);
    let prose_cols = shell.cards.prose_cols;
    // Settings → Chat size: the rows and the plan preview (U21c2).
    let chat_size = shell.chat_size();
    let images = image_loader(shell);
    view.update(cx, |v, cx| {
        v.set_file_link(link, cx);
        v.set_card_settings(show, editor, size, cx);
        v.set_chat_size(chat_size, cx);
        v.set_prose_max_cols(prose_cols, cx);
        v.set_image_loader(images, cx);
    });
}

/// What the cards read of the settings.
pub(crate) fn settings(shell: &Shell) -> (bool, &'static str, &'static str) {
    (
        show_previews(shell.store.get(SHOW_PREVIEWS_KEY)),
        editor(shell.store.get(EDITOR_KEY)),
        shell.cards.workflow_size.unwrap_or("medium"),
    )
}

/// A pop-out's transcript: where its files link, and the settings the cards
/// read. Its images and prose width are its own chat's.
pub(crate) fn sync_window(shell: &Shell, pane: &Pane, cx: &mut Context<Shell>) {
    let Some(view) = &pane.view else { return };
    let link = pane.workspace.as_deref().and_then(|id| link_of(shell, id));
    let link = link.map(|l| in_chat_folder(pane, l));
    let (show, editor, size) = settings(shell);
    let chat_size = shell.chat_size();
    view.update(cx, |v, cx| {
        v.set_file_link(link, cx);
        v.set_card_settings(show, editor, size, cx);
        v.set_chat_size(chat_size, cx);
    });
}

/// The chat went off screen (the page unmounted): the next one reads the
/// user settings again, a change made on the Settings page included.
pub(crate) fn left_chat(shell: &mut Shell) {
    if shell.cards.asked.take().is_some() {
        shell.cards.visit += 1;
    }
}

/// `useWorkflowSizeGuideline(cwd)`'s effect and `useProseMaxWidth`'s (both
/// read the user settings), over the live chat's transport. One request
/// per root (the hook asks once per mounted block) and visit to the chat;
/// a later root's answer wins, as its abort would.
fn ask_workflow_size(shell: &mut Shell, cwd: &str, cx: &mut Context<Shell>) {
    if shell.cards.asked.as_deref() == Some(cwd) {
        return;
    }
    let Some(chat) = shell.live_chat() else {
        return;
    };
    let Some(url) = claudius_status::picker::settings_url(Some(cwd)) else {
        return;
    };
    let rx = chat.fetch(claudius_status::target::get(url));
    shell.cards.asked = Some(cwd.to_owned());
    let (cwd, visit) = (cwd.to_owned(), shell.cards.visit);
    cx.spawn(async move |this, cx| {
        let Ok(outcome) = rx.await else { return };
        let (Some(size), Some(cols)) =
            (workflow_size_answer(&outcome), prose_cols_answer(&outcome))
        else {
            return;
        };
        let _ = this.update(cx, |s, cx| {
            let last = (s.cards.workflow_size, s.cards.prose_cols);
            if s.cards.visit == visit
                && s.cards.asked.as_deref() == Some(cwd.as_str())
                && last != (Some(size), cols)
            {
                s.cards.workflow_size = Some(size);
                s.cards.prose_cols = cols;
                cx.notify();
            }
        });
    })
    .detach();
}

/// Where the card links of a tab in `pane` go. The shell's part runs after
/// the view's click (`defer`), outside the view's update.
pub(crate) fn on_action(shell: WeakEntity<Shell>, pane: PaneId, tab: String) -> ActionHandler {
    Box::new(move |action, _window, cx| match action {
        CardAction::OpenInEditor(link) => {
            let opened = open_in_editor(link, cx);
            let shell = shell.clone();
            cx.spawn(async move |cx| {
                if let Err(why) = opened.await {
                    eprintln!("[cards] {why}");
                    let _ = shell.update(cx, |s, cx| s.pane_toast(pane, why, None, cx));
                }
            })
            .detach();
        }
        CardAction::OpenFiles(link) => {
            let (shell, href) = (shell.clone(), link.href.clone());
            cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| {
                    let ws = s.pane(pane, cx).and_then(|p| s.pane_workspace(&p));
                    s.open_page(pane, &page_of(&href, ws.as_deref()), cx)
                });
            });
        }
        CardAction::ReopenAsk { tool_use_id } => {
            let (shell, tab, id) = (shell.clone(), tab.clone(), tool_use_id.clone());
            cx.defer(move |cx| {
                let _ = shell.update(cx, |s, cx| reopen_ask(s, pane, &tab, &id, cx));
            });
        }
    })
}

/// A card's "Open" (`<a href={buildEditorUrl(…)}>`, ToolCall.tsx). The path
/// is the model's tool input, so what the OS gets is decided here:
///
/// - An editor's deep link goes only in the scheme the editor table gives
///   that editor (`editor_scheme`: `vscode:` for VS Code; U18c4), with the
///   `#` and `?` that `buildEditorUrl` leaves in a path escaped, so the
///   editor gets the file the card names.
/// - The system default gets the file itself, not that URL: opened when it is
///   of a type the assets' "Open" opens, else shown in its folder
///   ([`crate::assets::local_open_plan`]).
///
/// The error says why nothing opened. The file is looked at off the UI
/// thread: on a network folder that can take long (GF877).
pub(crate) fn open_in_editor(link: &EditorLink, cx: &mut App) -> Task<Result<(), String>> {
    let scheme = claudius_chat::tool_text::editor_scheme(&link.editor);
    if scheme == "file" {
        let path = link.path.clone();
        let plan = cx.background_spawn(async move { crate::assets::local_open_plan(&path) });
        return cx.spawn(async move |cx| {
            let (path, mode) = plan.await?;
            cx.update(|cx| crate::assets::hand_to_system(&path, mode, cx));
            Ok(())
        });
    }
    // JetBrains' link holds the path in its query, already escaped.
    let url = if scheme == "jetbrains" {
        link.url.clone()
    } else {
        link.url.replace('#', "%23").replace('?', "%3F")
    };
    Task::ready(
        if claudius_context_menu::open_app_url(&url, &[scheme], cx) {
            Ok(())
        } else {
            Err(format!("Can't open {} in the editor.", link.path))
        },
    )
}

/// ChatSurface's `onReopenAsk`: the live ask's own row scrolls the inline
/// ask into view (`scrollIntoView({ block: "center" })`; it is the
/// transcript's last item, T07b2b, so the transcript goes to its end);
/// another resurrects the question, or toasts when its input has none.
fn reopen_ask(
    shell: &mut Shell,
    pane: PaneId,
    tab: &str,
    tool_use_id: &str,
    cx: &mut Context<Shell>,
) {
    let Some(pane) = shell
        .pane(pane, cx)
        .filter(|p| p.tab.as_deref() == Some(tab))
    else {
        return;
    };
    let input = pane.read(|st| ask_input(st, tool_use_id)).flatten();
    let (Some(input), Some(prompts)) = (input, pane.prompts) else {
        return;
    };
    if prompts.reopen_ask(tool_use_id, &input, cx)
        && let Some(view) = pane.view
    {
        view.update(cx, |v, cx| v.jump_to_latest(cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A web picture that takes too long is given up, and its place is free again.
    #[tokio::test]
    async fn a_slow_web_picture_ends() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::Write as _;
            let mut open = Vec::new();
            for conn in listener.incoming() {
                let mut conn = conn.unwrap();
                let _ = conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\na");
                open.push(conn);
            }
        });
        let req = claudius_core::fetch::Request {
            method: "GET".into(),
            url: format!("http://127.0.0.1:{port}/a.png"),
            headers: Vec::new(),
            body: None,
        };
        let web = HttpsClient::new();
        let time = std::time::Duration::from_millis(100);
        for _ in 0..8 {
            assert!(fetch_web_picture(&web, &req, time).await.is_none());
        }
        assert_eq!(WEB_PICTURES.available_permits(), 6);
    }

    fn reply(status: u16, body: &str) -> FetchOutcome {
        FetchOutcome::Response {
            status,
            body: body.to_owned(),
        }
    }

    #[test]
    fn show_previews_is_off_only_for_the_string_false() {
        assert!(show_previews(None));
        assert!(!show_previews(Some("false")));
        for saved in ["true", "", "0", "False", "no"] {
            assert!(show_previews(Some(saved)), "{saved}");
        }
    }

    #[test]
    fn the_editor_is_a_known_id_else_vscode() {
        for id in EDITORS {
            assert_eq!(editor(Some(id)), id);
        }
        for saved in [None, Some(""), Some("Zed"), Some("emacs")] {
            assert_eq!(editor(saved), "vscode", "{saved:?}");
        }
    }

    #[test]
    fn workflow_size_answer_reads_the_user_setting() {
        for (body, size) in [
            (r#"{"settings":{"workflowSizeGuideline":"large"}}"#, "large"),
            (r#"{"settings":{"workflowSizeGuideline":"small"}}"#, "small"),
            (
                r#"{"settings":{"workflowSizeGuideline":"unrestricted"}}"#,
                "unrestricted",
            ),
            // `effectiveWorkflowSize`: anything else is the default.
            (r#"{"settings":{}}"#, "medium"),
            (r#"{"settings":{"workflowSizeGuideline":"huge"}}"#, "medium"),
            (r#"{"settings":{"workflowSizeGuideline":3}}"#, "medium"),
            // `"x".workflowSizeGuideline` is undefined, no throw.
            (r#"{"settings":"x"}"#, "medium"),
        ] {
            assert_eq!(
                workflow_size_answer(&reply(200, body)),
                Some(size),
                "{body}"
            );
        }
        // `res.json()` skips a BOM.
        let bom = "\u{feff}{\"settings\":{\"workflowSizeGuideline\":\"large\"}}";
        assert_eq!(workflow_size_answer(&reply(200, bom)), Some("large"));
    }

    #[test]
    fn workflow_size_answer_keeps_the_last_one_when_the_hook_would() {
        // `if (!res.ok) return`, and the `.catch`: a failed fetch, a body
        // that isn't JSON, `null.settings`, and a nullish `settings`.
        for outcome in [
            reply(404, r#"{"settings":{"workflowSizeGuideline":"large"}}"#),
            reply(200, "not json"),
            reply(200, "null"),
            reply(200, "{}"),
            reply(200, "5"),
            reply(200, r#"{"settings":null}"#),
            FetchOutcome::Failed("offline".into()),
        ] {
            assert_eq!(workflow_size_answer(&outcome), None, "{outcome:?}");
        }
    }
}
