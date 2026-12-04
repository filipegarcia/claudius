//! The AskUserQuestion HTML preview on screen (U08b): `PreviewPane`'s
//! light "document" box (AskUserQuestionPrompt.tsx:770), drawn by the rich
//! text view over [`crate::preview_html::sanitize`]'s output.
//!
//! The box keeps the TS's fixed light canvas in both themes (white, text
//! `#1a1a1a`), so the text view gets an explicit light style rather than the
//! theme's: the theme's code, table and link colors are the dark ones under
//! a dark theme. Code blocks aren't highlighted (the TS's `innerHTML` isn't
//! either). Links are re-checked as they're drawn ([`safe_link`]) and open
//! through the platform (the text view's default click), never in the app.

use std::ops::Range;
use std::sync::{Arc, LazyLock};

use gpui_kit::base::text::{CodeBlock, Link, TextView, TextViewState, TextViewStyle};
use gpui_kit::{
    AnyElement, App, AppContext as _, Entity, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, StyleRefinement, Styled as _, div, px, rgb,
};

use super::style::{Colors, h};
use crate::preview_html::{safe_link, sanitize};

/// The canvas's text color (`text-[#1a1a1a]`).
pub const CANVAS_TEXT: u32 = 0x1a1a1a;
/// The link color on the canvas (a browser's blue, Tailwind's blue-600).
pub const CANVAS_LINK: u32 = 0x2563eb;

type Highlighter = dyn Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync;

/// No syntax colors, shared so the text view keeps its (empty) highlights
/// between frames.
fn no_highlights() -> Arc<Highlighter> {
    static NONE: LazyLock<Arc<Highlighter>> = LazyLock::new(|| Arc::new(|_| Vec::new()));
    NONE.clone()
}

/// The text view's style on the light canvas, whatever the app's theme.
pub fn canvas_style() -> TextViewStyle {
    TextViewStyle::default()
        .with_foreground(rgb(CANVAS_TEXT).into())
        .with_link(rgb(CANVAS_LINK).into())
        // A table's frame falls back to the theme's surface (dark under a
        // dark theme).
        .with_table(StyleRefinement::default().bg(rgb(0xffffff)))
        .with_dark(false)
}

/// The link the text view draws for `link`: its normalized URL when it is
/// one the preview may open ([`safe_link`]), else `None` (plain text, not
/// clickable). [`sanitize`] already dropped every other link; this holds
/// at the draw too.
pub fn preview_link(link: &Link) -> Option<Link> {
    safe_link(&link.url).map(|url| link.clone().url(url))
}

/// One option's preview, parsed: the raw HTML it holds and the text view's
/// state over its sanitized form.
pub struct HtmlPreview {
    raw: String,
    state: Entity<TextViewState>,
}

impl HtmlPreview {
    /// Points `slot` at `raw`: re-sanitized and re-parsed only when the raw
    /// preview changed (the TS memoizes the content the same way).
    pub fn sync(slot: &mut Option<HtmlPreview>, raw: &str, cx: &mut App) {
        match slot {
            Some(p) if p.raw == raw => {}
            Some(p) => {
                let clean = sanitize(raw);
                p.raw = raw.to_owned();
                p.state.update(cx, |s, cx| s.set_text(&clean, cx));
            }
            None => {
                let clean = sanitize(raw);
                let state = cx.new(|cx| TextViewState::html(&clean, cx));
                *slot = Some(HtmlPreview {
                    raw: raw.to_owned(),
                    state,
                });
            }
        }
    }

    pub fn state(&self) -> &Entity<TextViewState> {
        &self.state
    }

    /// The light box with the rendered preview.
    pub fn element(&self, c: &Colors) -> AnyElement {
        div()
            .debug_selector(|| "ask-preview-html".into())
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(rgb(0xffffff))
            .p(px(12.))
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(rgb(CANVAS_TEXT))
            .child(
                TextView::new(&self.state)
                    .style(canvas_style())
                    .shared_code_block_highlighter(no_highlights())
                    .link(|link, _| preview_link(link))
                    .w_full(),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_links_are_drawn_as_links() {
        let drawn = preview_link(&Link::new(" https://Example.com/a b").title("t"));
        assert_eq!(
            drawn,
            Some(Link::new("https://example.com/a%20b").title("t"))
        );
        for bad in [
            "javascript:alert(1)",
            "/settings",
            "#x",
            "file:///etc/passwd",
        ] {
            assert_eq!(preview_link(&Link::new(bad)), None, "{bad}");
        }
    }

    #[test]
    fn the_canvas_style_is_light_whatever_the_theme() {
        let s = canvas_style();
        assert!(!s.is_dark());
        assert_eq!(s.foreground(), rgb(CANVAS_TEXT).into());
        assert_eq!(s.link(), rgb(CANVAS_LINK).into());
        assert_eq!(s.table().background, Some(rgb(0xffffff).into()));
    }
}
