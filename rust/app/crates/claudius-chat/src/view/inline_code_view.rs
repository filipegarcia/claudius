//! A reply's inline-code file links on screen (U21p11): a gpui-base
//! markdown plugin that claims the inline code spans
//! [`InlineLinkBase::link`] links and draws each as `Markdown.tsx`'s
//! `InlineCode` `<Link>` (:51-63).
//!
//! - The parse (gpui-base's, often on a background task) claims an
//!   `InlineCode` node whose text links under the registration's base; any
//!   other span is left to gpui-base, which draws it as plain inline code.
//!   The base is part of the registration (its parser revision), so a new
//!   workspace or a `cd` parses the blocks again.
//! - The chip is gpui-base's own inline-code chip, built the way its inline
//!   flow builds one (`inline_flow.rs` `code_background`): the text in the
//!   mono font at 0.875 of the surrounding size, as wide as its glyphs plus
//!   4 px a side, as tall as their ascent and descent with the baseline at
//!   the ascent, and the `--panel-2` box centered on the capital height with
//!   half the descent added above and below, its corners the theme's small
//!   radius. On top of `INLINE_CODE_CLASS` the TS link adds
//!   `text-[var(--accent)] underline-offset-2 hover:underline`: the accent
//!   text, underlined while the pointer is over it, a pointing hand. The
//!   underline is the chip's own ([`underline`], U21p11b): GPUI's text
//!   underline sits where GPUI puts it (0.618 of the descent under the
//!   baseline, `underline_y_offset`) and takes no offset, so the chip draws
//!   the line where Chromium draws `underline-offset-2`.
//! - The `title` is the tooltip; a click opens the Files page at the line in
//!   the same window (the view's [`OpenLink`], `CardAction::OpenFiles`).
//! - Its accessibility node is the block plan's link
//!   ([`crate::markdown_a11y`]), named by its text and described by the
//!   title; the chip itself adds none.
//! - It is one atom in the line, with character selection and
//!   plain text copy, never broken across lines (the TS link holds no
//!   break opportunity either: no spaces).

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::{Arc, Mutex, PoisonError};

use claudius_a11y::A11yExt as _;
use claudius_gpui_theme::fonts;
use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    markdown_ast as mdast,
};
use gpui_kit::{
    App, Bounds, Font, Hsla, InteractiveElement as _, ParentElement as _, Pixels, SharedString,
    Size, StatefulInteractiveElement as _, Styled as _, TextRun, Window, canvas, div, fill, point,
    px,
};

use crate::inline_code::{InlineCodeLink, InlineLinkBase};

/// The custom node's name, and the tests' selector
/// (`inline-code-link:<text>`).
pub const LINK: &str = "inline-code-link";

/// Bumped when what the plugin parses changes; mixed with the base's hash
/// into the registration's parser revision.
const PARSER_REVISION: u64 = 0x21b1_1002;

/// gpui-base's inline code size, relative to the text around it
/// (`mark_highlight`'s `font_size_scale`).
const CODE_SCALE: f32 = 0.875;

/// gpui-base's inline code padding a side (`INLINE_CODE_PADDING`).
const CODE_PADDING: f32 = 4.;

/// The TS link's size, relative to the text around it (`text-[0.85em]`):
/// what its underline's thickness follows.
const LINK_SCALE: f32 = 0.85;

/// `underline-offset-2`: the underline's top under the baseline, in px.
const UNDERLINE_OFFSET: f32 = 2.;

/// The hover group of a link chip and its underline.
const GROUP: &str = "inline-code-link";

/// What a click on a link does: the view opens the Files page.
pub type OpenLink = Arc<dyn Fn(&InlineCodeLink, &mut Window, &mut App) + Send + Sync>;

/// The links of one view: the base the spans resolve against, what a click
/// does, and the theme's colors.
#[derive(Clone)]
pub struct InlineLinks {
    pub base: InlineLinkBase,
    pub open: OpenLink,
}

/// The parser revision of a registration whose plugin resolves against
/// `base`, `revision` the rest of the registration's.
pub(crate) fn parser_revision(base: &InlineLinkBase, revision: u64) -> u64 {
    let mut h = DefaultHasher::new();
    base.hash(&mut h);
    PARSER_REVISION ^ revision ^ h.finish()
}

/// The plugin: claims the spans that link, draws them.
pub(crate) struct InlineCodeLinks {
    pub base: Arc<InlineLinkBase>,
    pub open: OpenLink,
    /// `--accent` and `--panel-2`.
    pub colors: (Hsla, Hsla),
}

/// The chip's box: where the text's baseline and the background sit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ChipBox {
    pub width: Pixels,
    pub height: Pixels,
    /// The text's baseline, from the top.
    pub baseline: Pixels,
    /// The background's top and height.
    pub bg_top: Pixels,
    pub bg_height: Pixels,
}

/// gpui-base's inline code geometry (`inline_flow.rs`): `text_width` the
/// shaped glyphs', `ascent` / `descent` / `cap` the shaped line's at
/// `size`, the code size.
pub(crate) fn chip_box(
    text_width: Pixels,
    ascent: Pixels,
    descent: Pixels,
    cap: Pixels,
    size: Pixels,
) -> ChipBox {
    let pad = size * 0.125 + descent / 2.;
    ChipBox {
        width: text_width + px(CODE_PADDING * 2.),
        height: ascent + descent,
        baseline: ascent,
        bg_top: ascent - cap - pad,
        bg_height: cap + pad * 2.,
    }
}

/// The link's underline (U21p11b), as headless Chromium draws the TS
/// link's `hover:underline underline-offset-2` (measured for Geist Mono
/// from 8 to 30 px by `rust/scripts/inline-code-underline-golden.mjs`):
/// `(top, thickness)` in window px for a glyph baseline at `baseline`
/// (window px) and a link `css_px` tall. The top is `text-underline-offset:
/// 2px` under the baseline rounded to a whole px; the thickness
/// `text-decoration-thickness: auto`'s tenth of the font size, floored to a
/// whole px and at least 1.
pub fn underline(baseline: Pixels, css_px: f32) -> (Pixels, Pixels) {
    let top = f32::from(baseline).round() + UNDERLINE_OFFSET;
    (px(top), px((css_px / 10.).floor().max(1.)))
}

/// Where GPUI puts the baseline of a line `line_height` tall shaped with
/// `ascent` and `descent` (gpui-pre's private `line_baseline`,
/// `text_system.rs`): the chip's text is one such line.
fn glyph_baseline(line_height: Pixels, ascent: Pixels, descent: Pixels) -> Pixels {
    (line_height + ascent.round() - descent.round()) / 2.
}

impl MarkdownPlugin for InlineCodeLinks {
    fn name(&self) -> &str {
        LINK
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let mdast::Node::InlineCode(code) = node else {
            return None;
        };
        let link = self.base.link(&code.value)?;
        // The span as written; a span re-read from an unclaimed `$…$` has
        // positions in that literal, not in the source.
        let source = cx
            .node_source(node)
            .filter(|src| src.starts_with('`') && src.contains(code.value.as_str()))
            .map_or_else(|| format!("`{}`", code.value), str::to_owned);
        Some(
            MarkdownNode::new(LINK, link)
                .text(code.value.clone())
                .markdown(source),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let link = node.data::<InlineCodeLink>()?.clone();
        let (accent, panel_2) = self.colors;
        let size = context.font_size() * CODE_SCALE;
        let style = context.text_style();
        let font = Font {
            family: fonts::MONO.into(),
            ..style.font()
        };
        let text = SharedString::from(link.text.clone());
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            color: accent,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(text.clone(), size, &[run], None);
        let text = gpui_kit::StyledText::new(text).with_highlights(
            node.range_backgrounds().iter().map(|(range, color)| {
                (
                    range.clone(),
                    gpui_kit::HighlightStyle {
                        background_color: Some(*color),
                        ..Default::default()
                    },
                )
            }),
        );
        let font_id = window.text_system().resolve_font(&font);
        let cap = window.text_system().cap_height(font_id, size);
        let b = chip_box(shaped.width(), shaped.ascent, shaped.descent, cap, size);
        let baseline = glyph_baseline(b.height, shaped.ascent, shaped.descent);
        let (text_width, css_px) = (shaped.width(), f32::from(context.font_size()) * LINK_SCALE);
        let radius = gpui_kit::base::Theme::global(cx).tokens.radius.sm;
        let open = self.open.clone();
        let title = link.title.clone();
        let selector = format!("{LINK}:{}", link.text);
        let el = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .relative()
            .flex_none()
            .w(b.width)
            .h(b.height)
            .cursor_pointer()
            .text_color(accent)
            .group(GROUP)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(b.bg_top)
                    .w(b.width)
                    .h(b.bg_height)
                    .rounded(radius)
                    .bg(panel_2),
            )
            .child(
                div()
                    .absolute()
                    .left(px(CODE_PADDING))
                    .top_0()
                    .h(b.height)
                    .line_height(b.height)
                    .whitespace_nowrap()
                    .font(font)
                    .text_size(size)
                    .child(text),
            )
            // `hover:underline`: drawn as the chip paints, where its
            // baseline lands in the window (U21p11b).
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .invisible()
                    .group_hover(GROUP, |s| s.visible())
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds: Bounds<Pixels>, _, window, _| {
                                let (top, thickness) =
                                    underline(bounds.origin.y + baseline, css_px);
                                window.paint_quad(fill(
                                    Bounds {
                                        origin: point(bounds.origin.x + px(CODE_PADDING), top),
                                        size: Size {
                                            width: text_width,
                                            height: thickness,
                                        },
                                    },
                                    accent,
                                ));
                            },
                        )
                        .size_full(),
                    ),
            )
            .tooltip(super::tip(title))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                if gpui_kit::base::TextSelection::selected_text(window, cx).is_empty() {
                    open(&link, window, cx);
                }
            })
            // No node of its own (the plan's link is the reader's); the
            // probe sees it drawn.
            .a11y();
        Some(
            InlineElement::new(el)
                .with_baseline(b.baseline)
                .with_selection_line(shaped, px(CODE_PADDING)),
        )
    }
}

/// The custom node's name, and the tests' selector
/// (`markdown-local-link-outside:<text>`).
pub const OUTSIDE: &str = "markdown-local-link-outside";

/// Claims the links to files outside the workspace (`MarkdownLink`'s plain
/// `<span>`, GF277): the link's text in the prose's own look, its `title`
/// saying where it points and that it isn't linked. Like the inline-code
/// link it is one atom in the line.
pub(crate) struct OutsideLinks {
    pub base: Arc<InlineLinkBase>,
    /// `--panel-2`, behind a text that is inline code.
    pub code_bg: Hsla,
    /// The definitions of the text parsed last.
    pub defs: Mutex<Definitions>,
}

/// A text and where its link definitions point, by identifier. gpui-base
/// parses a text with a definition whole, so the text has all of them.
#[derive(Default)]
pub(crate) struct Definitions {
    source: String,
    urls: HashMap<String, String>,
}

impl OutsideLinks {
    /// Where the definition of `identifier` in `source` points.
    fn defined(&self, source: &str, identifier: &str) -> Option<String> {
        let mut defs = self.defs.lock().unwrap_or_else(PoisonError::into_inner);
        if defs.source != source {
            let mut urls = HashMap::new();
            if let Some(root) = crate::markdown_a11y::parse(source) {
                crate::markdown_a11y::definitions(&root, &mut urls);
            }
            *defs = Definitions {
                source: source.to_owned(),
                urls,
            };
        }
        defs.urls.get(identifier).cloned()
    }
}

struct OutsideLink {
    title: String,
    code: bool,
}

impl MarkdownPlugin for OutsideLinks {
    fn name(&self) -> &str {
        OUTSIDE
    }

    fn parse(&self, node: &mdast::Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let (url, children) = match node {
            mdast::Node::Link(link) => (link.url.clone(), &link.children),
            mdast::Node::LinkReference(link) => {
                (self.defined(cx.source(), &link.identifier)?, &link.children)
            }
            _ => return None,
        };
        let (title, text) = self.base.outside_link(&url, children)?;
        let code = matches!(children.as_slice(), [mdast::Node::InlineCode(_)]);
        let source = cx
            .node_source(node)
            .filter(|src| src.starts_with(['[', '<']) || *src == text)
            .map_or_else(|| format!("[{text}]({url})"), str::to_owned);
        Some(
            MarkdownNode::new(OUTSIDE, OutsideLink { title, code })
                .text(text)
                .markdown(source),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<InlineElement> {
        let OutsideLink { title, code } = node.data::<OutsideLink>()?;
        let style = context.text_style();
        let (font, size, pad) = if *code {
            let font = Font {
                family: fonts::MONO.into(),
                ..style.font()
            };
            (font, context.font_size() * CODE_SCALE, px(CODE_PADDING))
        } else {
            (style.font(), context.font_size(), px(0.))
        };
        let text = SharedString::from(node.as_text().to_owned());
        let run = TextRun {
            len: text.len(),
            font: font.clone(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(text.clone(), size, &[run], None);
        let font_id = window.text_system().resolve_font(&font);
        let cap = window.text_system().cap_height(font_id, size);
        let b = chip_box(shaped.width(), shaped.ascent, shaped.descent, cap, size);
        let marks = node.range_backgrounds().iter().map(|(range, color)| {
            (
                range.clone(),
                gpui_kit::HighlightStyle {
                    background_color: Some(*color),
                    ..Default::default()
                },
            )
        });
        let radius = gpui_kit::base::Theme::global(cx).tokens.radius.sm;
        let selector = format!("{OUTSIDE}:{text}");
        let width = shaped.width() + pad * 2.;
        let el = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .relative()
            .flex_none()
            .w(width)
            .h(b.height)
            .children(code.then(|| {
                div()
                    .absolute()
                    .left_0()
                    .top(b.bg_top)
                    .w(width)
                    .h(b.bg_height)
                    .rounded(radius)
                    .bg(self.code_bg)
            }))
            .child(
                div()
                    .absolute()
                    .left(pad)
                    .top_0()
                    .h(b.height)
                    .line_height(b.height)
                    .whitespace_nowrap()
                    .font(font)
                    .text_size(size)
                    .text_color(style.color)
                    .child(gpui_kit::StyledText::new(text).with_highlights(marks)),
            )
            .tooltip(super::tip(title.clone()))
            .a11y();
        Some(
            InlineElement::new(el)
                .with_baseline(b.baseline)
                .with_selection_line(shaped, pad),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chip_is_gpui_bases_inline_code_box() {
        // 14 px text: 12.25 px code; a mono face's metrics at that size.
        let b = chip_box(px(70.), px(11.), px(3.), px(8.75), px(12.25));
        assert_eq!(b.width, px(78.));
        assert_eq!((b.height, b.baseline), (px(14.), px(11.)));
        // 12.25 / 8 + 3 / 2 = 3.03125 above the capitals and below the baseline.
        assert_eq!(b.bg_top, px(11. - 8.75 - 3.03125));
        assert_eq!(b.bg_height, px(8.75 + 2. * 3.03125));
    }

    #[test]
    fn the_underline_is_chromiums_offset_two() {
        // 2 px under the baseline rounded to a whole px, 1 px thick under
        // 20 px.
        assert_eq!(underline(px(52.25), 11.9), (px(54.), px(1.)));
        assert_eq!(underline(px(52.5), 11.9), (px(55.), px(1.)));
        assert_eq!(underline(px(52.75), 12.25), (px(55.), px(1.)));
        assert_eq!(underline(px(60.), 19.9), (px(62.), px(1.)));
        assert_eq!(underline(px(60.), 20.), (px(62.), px(2.)));
        assert_eq!(underline(px(60.), 8.), (px(62.), px(1.)));
        // GPUI's baseline: half the line past the rounded metrics.
        assert_eq!(glyph_baseline(px(14.5), px(11.25), px(3.25)), px(11.25));
    }

    #[test]
    fn the_revision_follows_the_base() {
        let base = |cwd: &str| InlineLinkBase {
            workspace_id: "ws1".into(),
            cwd: cwd.into(),
            agent_cwd: None,
        };
        assert_eq!(
            parser_revision(&base("/a"), 1),
            parser_revision(&base("/a"), 1)
        );
        assert_ne!(
            parser_revision(&base("/a"), 1),
            parser_revision(&base("/b"), 1)
        );
        assert_ne!(
            parser_revision(&base("/a"), 1),
            parser_revision(&base("/a"), 2)
        );
    }
}
