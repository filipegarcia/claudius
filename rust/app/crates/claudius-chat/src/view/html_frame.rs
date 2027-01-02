//! An HTML preview's frame (U06c, U21p11f3): `FilePreview.tsx`'s and
//! `MarkdownFilePreview`'s `<iframe src={htmlPreviewSrc} sandbox=…
//! className="h-[300px] w-full rounded border border-[var(--border)]
//! bg-white">`, as a white box with the page's web view
//! ([`claudius_webview::HtmlPane`]) over it and, under it, the frame's
//! title ("Preview of {name}"): what shows while the page is hidden
//! (scrolled part out, covered by a menu or dialog, loading, or with no web
//! view at all, as in the tests and the fixture).
//!
//! The pane makes its web view when it comes into view and drops it when
//! it leaves (`LazyPreview`), or when the card collapses; see
//! `claudius_webview::pane`. Its page is the workspace file through the
//! preview route, sandboxed (`claudius_webview::sandbox`).
//!
//! What the page asks for over `https:` doesn't load at first (GF459). A page
//! that asks for some gets a line under its frame saying so, with "Load remote
//! content", which loads this one preview again with it ([`RemoteGate`]). The
//! line sits outside the frame: the web view paints over anything on it.

use std::rc::Rc;

use crate::markdown_preview::{MarkdownPreview, PreviewSource};
use claudius_a11y::{A11yExt as _, Pressable as _, Role as AxRole};
use claudius_webview::{HtmlPane, PaneNotice, PaneSpec, PreviewServer, RemoteHandler};
use gpui_kit::{
    AnyElement, App, Div, Hsla, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, div, px, rgb, white,
};

use super::preview_view::{Store, lock};
use super::{Colors, TranscriptView, h, text_px};

/// The frame's height (`h-[300px]`).
pub const FRAME_H: f32 = 300.;

/// The title's colour on the white box, in every theme (Tailwind's
/// gray-500, as the box is always `bg-white`).
pub fn placeholder_color() -> Hsla {
    rgb(0x6b7280).into()
}

/// The pane's spec for a workspace file: the preview route over `server`,
/// and a link the page follows going where a click on a link in the
/// transcript goes (`click_link`: the app's link-target routing, so the
/// in-app browser or the OS, only through `safe_external_url`).
pub fn pane_spec(
    workspace_id: &str,
    rel_path: &str,
    file_name: &str,
    server: Option<PreviewServer>,
) -> PaneSpec {
    PaneSpec::new(workspace_id, rel_path, format!("Preview of {file_name}"))
        .server(server)
        .on_link(Some(Rc::new(|url: &str, cx: &mut App| {
            claudius_context_menu::click_link(url, cx)
        })))
}

/// A reply's HTML preview card's pane (Markdown.tsx's `MarkdownFilePreview`,
/// U21p11f3): the workspace page a local `.html` / `.htm` link resolved to,
/// only while the card is open (the TS mounts the `<iframe>` only then).
/// `None` while it is closed, and for a page outside the workspace (the card
/// shows the "only available for local workspace files" note instead).
pub fn reply_pane_spec(
    preview: &MarkdownPreview,
    server: Option<PreviewServer>,
) -> Option<PaneSpec> {
    let PreviewSource::Html(Some(_)) = &preview.source else {
        return None;
    };
    if !preview.header().expanded {
        return None;
    }
    let file = preview.files.as_ref()?;
    Some(pane_spec(
        &file.workspace_id,
        &file.rel_path,
        &preview.name,
        server,
    ))
}

/// The button under a preview whose page asks for remote content.
pub const LOAD_REMOTE: &str = "Load remote content";
/// The line beside it.
const REMOTE_BLOCKED: &str = "This page asks for content from the web.";

/// A preview's remote content: the page asked for some, or the user loaded it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Remote {
    Asked,
    Loaded,
}

/// One preview's part of the view's state ([`super::preview_view::PreviewStore`]),
/// by its frame's key: another card, of the same file too, asks again.
pub(super) struct RemoteGate {
    state: Option<Remote>,
    asked: RemoteHandler,
    load: RemoteHandler,
}

pub(super) fn remote_gate(
    store: &Store,
    view: &WeakEntity<TranscriptView>,
    key: &str,
) -> RemoteGate {
    let set = |to: Remote| -> RemoteHandler {
        let (store, view, key) = (store.clone(), view.clone(), key.to_owned());
        Rc::new(move |cx: &mut App| {
            {
                let mut s = lock(&store);
                // A page may tell late, after the user already loaded it.
                if matches!(s.remote.get(&key), Some(Remote::Loaded)) {
                    return;
                }
                if s.remote.insert(key.clone(), to) == Some(to) {
                    return;
                }
            }
            let _ = view.update(cx, |_, cx| cx.notify());
        })
    };
    lock(store).page_drawn = true;
    RemoteGate {
        state: lock(store).remote.get(key).copied(),
        asked: set(Remote::Asked),
        load: set(Remote::Loaded),
    }
}

/// The frame keyed by `key` (unique in the row: the web view lives in the
/// pane's element state), its `label` the placeholder drawn under the page,
/// and under it the "Load remote content" line while `gate` says the page
/// asked for some.
pub(super) fn html_frame(
    key: &str,
    spec: PaneSpec,
    gate: RemoteGate,
    label: AnyElement,
    c: &Colors,
) -> Div {
    let spec = spec.remote(gate.state == Some(Remote::Loaded), Some(gate.asked));
    let frame = div()
        .debug_selector(|| "html-preview-frame".into())
        .relative()
        .w_full()
        .h(px(FRAME_H))
        .rounded(px(4.))
        .border_1()
        .border_color(h(c.border))
        .bg(white())
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .child(label)
        .child(
            HtmlPane::new(SharedString::from(format!("html-pane:{key}")), spec)
                .absolute()
                .inset_0(),
        )
        .child(PaneNotice);
    let load = gate.load;
    let blocked = (gate.state == Some(Remote::Asked)).then(|| {
        text_px(div(), 11., 16.)
            .debug_selector(|| "html-preview-remote".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .pt(px(4.))
            .text_color(h(c.muted))
            .child(div().min_w_0().child(REMOTE_BLOCKED))
            .child(
                div()
                    .id(SharedString::from(format!("html-remote:{key}")))
                    .debug_selector(|| "html-preview-load-remote".into())
                    .pressable(AxRole::Button, LOAD_REMOTE, c.accent)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        load(cx);
                    })
                    .flex_none()
                    .rounded(px(4.))
                    .px(px(6.))
                    .py(px(2.))
                    .text_color(h(c.accent))
                    .hover({
                        let hover = h(c.panel_2);
                        move |s| s.bg(hover)
                    })
                    .child(LOAD_REMOTE)
                    .a11y(),
            )
    });
    div()
        .w_full()
        .flex()
        .flex_col()
        .child(frame)
        .children(blocked)
}
