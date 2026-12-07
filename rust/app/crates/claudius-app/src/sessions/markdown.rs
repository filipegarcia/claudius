//! The one-session page's `<Markdown>` blocks (`TranscriptViewer.tsx:173`
//! for a prompt, `:203` for a reply) drawn as the chat draws its own
//! (`UserMessage.tsx:317`, `AssistantMessage.tsx:146` render the same
//! component): gpui-component's `TextView`, its parsed states in
//! claudius-chat's [`MarkdownCache`] (the blocks near the viewport only),
//! and the chat's code-block style (`TranscriptView::md_style`: Shiki's
//! github-dark-default block on every palette, the code at `0.86em`, the
//! inline code on `--panel-2`).
//!
//! claudius-chat keeps that element private, so this is its copy, the
//! smallest one claudius-app can make from the crate's public parts. It
//! has no math registration (claudius-chat's plugins are private too): a
//! reply's `$$…$$` formula shows its TeX source until U11d moves both
//! pages onto one public element.

use std::sync::Arc;

use claudius_chat::markdown::{MarkdownCache, MarkdownStats};
use claudius_gpui_theme::{ThemeName, code, density, fonts, hsla};
use claudius_theme::{Theme as Tokens, color};
use gpui_kit::component::text::{MarkdownExtensions, TextView, TextViewState, TextViewStyle};
use gpui_kit::{
    AnyElement, Context, Entity, HighlightStyle, IntoElement as _, Styled as _, px, relative,
};

/// The page's markdown states.
pub struct PageMarkdown {
    cache: MarkdownCache,
    ext: MarkdownExtensions,
}

impl Default for PageMarkdown {
    fn default() -> Self {
        PageMarkdown {
            cache: MarkdownCache::default(),
            // `Markdown.tsx` renders no raw HTML (no `rehype-raw`).
            ext: MarkdownExtensions::default().raw_html(false),
        }
    }
}

/// The chat's `TextViewStyle` at `text_px` (`TranscriptView::md_style`).
pub fn style(theme: ThemeName, text_px: f32) -> TextViewStyle {
    let p = Tokens::of(theme).palette;
    let block_bg = color::parse(code::CODE_BLOCK_BACKGROUND).expect("a color");
    let block_fg = color::parse(code::FOREGROUND).expect("a color");
    let code_block = fonts::code_style()
        .bg(hsla(block_bg))
        .text_color(hsla(block_fg))
        .border_color(hsla(p.border))
        .rounded(px(8.))
        .text_size(px(text_px * density::CODE_EM as f32))
        .line_height(relative(1.5));
    TextViewStyle {
        code_block,
        inline_code: HighlightStyle {
            background_color: Some(hsla(p.panel_2)),
            ..Default::default()
        },
        is_dark: theme.is_dark(),
        ..Default::default()
    }
}

impl PageMarkdown {
    /// Block `key` showing `text` (already through the pre-passes).
    pub fn element<V: 'static>(
        &mut self,
        key: &str,
        text: &Arc<str>,
        theme: ThemeName,
        text_px: f32,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let state = self.cache.get(key, text, cx);
        TextView::new(&state)
            .selectable(true)
            .style(style(theme, text_px))
            .markdown_extensions(self.ext.clone())
            .w_full()
            .into_any_element()
    }

    /// Drops the states past the cache's size, least recently drawn first
    /// (once a frame, after the rows drew).
    pub fn evict(&mut self) {
        self.cache.evict();
    }

    /// A new page: no state carries over.
    pub fn clear(&mut self) {
        self.cache.clear();
    }

    /// What the cache did (the tests).
    pub fn stats(&self) -> MarkdownStats {
        self.cache.stats()
    }

    /// Block `key`'s parsed state, while it has one (the tests).
    pub fn state(&self, key: &str) -> Option<Entity<TextViewState>> {
        self.cache.state(key)
    }
}
