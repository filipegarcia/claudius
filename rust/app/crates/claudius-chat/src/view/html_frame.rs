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

use std::rc::Rc;

use crate::markdown_preview::{MarkdownPreview, PreviewSource};
use claudius_webview::{HtmlPane, PaneSpec, PreviewServer};
use gpui_kit::{
    AnyElement, App, Div, Hsla, InteractiveElement as _, ParentElement as _, SharedString,
    Styled as _, div, px, rgb, white,
};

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

/// The frame keyed by `key` (unique in the row: the web view lives in the
/// pane's element state), its `label` the placeholder drawn under the page.
pub fn html_frame(key: &str, spec: PaneSpec, label: AnyElement, border: Hsla) -> Div {
    div()
        .debug_selector(|| "html-preview-frame".into())
        .relative()
        .w_full()
        .h(px(FRAME_H))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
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
}
