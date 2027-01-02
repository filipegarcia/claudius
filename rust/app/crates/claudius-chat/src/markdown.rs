//! Parsed markdown near the viewport: one `TextViewState` per text block,
//! kept in a small LRU ([`MarkdownCache`]). The list renders only the rows
//! in (and just around) the viewport, and each render touches its blocks'
//! states, so the least recently used ones are the rows scrolled away; they
//! are dropped past [`CAPACITY`] and parse again if they scroll back in.
//!
//! A block whose text grew (a streaming reply) gets only the new tail with
//! `push_str`, which gpui-base parses incrementally; the whole message is
//! never re-parsed per delta (U00a: that took CPU p95 from 3.7 to 9.9 ms).
//! Any other change (a fold expanding, an edit) replaces the text.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use claudius_agent::js;
use claudius_gpui_theme::picture::{Picture, picture_format};
use claudius_gpui_theme::{ThemeName, code, density, fonts, hsla};
use claudius_theme::{Theme as Tokens, color};
use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::text::{
    MarkdownExtensions, RangeHighlight, RenderedText, TextView, TextViewState, TextViewStyle,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, HighlightStyle, Image,
    ImageCacheError, ImageSource, IntoElement as _, Overflow, ParentElement as _, PictureFit,
    Pixels, RenderImage, SharedString, SharedUri, StyleRefinement, Styled as _, Window, div, px,
    relative,
};
use serde_json::Value;

use crate::find_highlight::{CompiledFind, range_highlight_bg};
use crate::inline_code::InlineLinkBase;
use crate::markdown_a11y::{self, Plan};
use crate::text_a11y::{self, TextShape};
use crate::view::inline_code_view::{self, InlineCodeLinks, InlineLinks};
use crate::view::math_view::{self, MathImages};
use crate::view::preview_view::data_url;

/// The note under a message that nests too deeply to format
/// (`Markdown.tsx:534`).
pub const TOO_DEEP_NOTE: &str =
    "Shown as plain text: this message nests lists or quotes too deeply to format.";

/// The note under a message that is too long/irregular to format quickly
/// (`Markdown.tsx`, CC 2.1.328).
pub const TOO_COSTLY_NOTE: &str =
    "Shown as plain text: this message is too long and irregular to format quickly.";

/// The note under a message the markdown parser failed on
/// (`Markdown.tsx:431`, `MarkdownErrorBoundary`; I45: markdown-rs panics on
/// some texts, which gpui-base then shows as they are).
pub const UNFORMATTABLE_NOTE: &str = "Shown as plain text: this message couldn't be formatted.";

/// Parsed blocks kept (the U00a spike's rows-in-view at 4K, twice over).
pub const CAPACITY: usize = 128;

/// How much text the parsed blocks kept may have together: a parsed block
/// takes many times its text (GP08).
pub const TEXT_BYTES: usize = 1 << 20;

#[derive(PartialEq, Eq)]
struct AppliedHighlights {
    rendered: RenderedText,
    ranges: Vec<(Range<usize>, bool)>,
    theme: ThemeName,
}

struct Entry {
    state: Entity<TextViewState>,
    text: Arc<str>,
    used: u64,
    pictures: DocumentPictures,
    highlights: Option<AppliedHighlights>,
    /// What it rendered before a full text was given to the background
    /// parser: until that lands, its height is not the text's.
    unparsed: Option<RenderedText>,
}

/// The longest text gpui-base parses at once (`MAX_SYNC_FULL_REPLACE_BYTES`).
const SYNC_PARSE_BYTES: usize = 4096;

impl Entry {
    fn wait_for_parse(&mut self, cx: &App) {
        self.unparsed =
            (self.text.len() > SYNC_PARSE_BYTES).then(|| self.state.read(cx).rendered_text());
    }

    fn is_unparsed(&self, cx: &App) -> bool {
        self.unparsed
            .as_ref()
            .is_some_and(|was| *was == self.state.read(cx).rendered_text())
    }
}

/// The pictures a markdown text carries in its `data:` URLs, decoded while
/// something holds this (GF1122); GPUI would keep them until the app quits.
#[derive(Clone, Default)]
pub struct DocumentPictures(Arc<Mutex<HashMap<SharedUri, Option<Picture>>>>);

impl DocumentPictures {
    fn lock(&self) -> MutexGuard<'_, HashMap<SharedUri, Option<Picture>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets go of them; the ones drawn again are decoded again.
    pub fn free(&self) {
        self.lock().clear();
    }

    /// What was drawn of them (for the tests).
    pub fn drawn(&self) -> Vec<Arc<RenderImage>> {
        let pictures = self.lock();
        pictures
            .values()
            .flatten()
            .filter_map(Picture::drawn)
            .collect()
    }

    /// For [`TextView::image_source`].
    pub fn source(&self, url: &SharedUri) -> ImageSource {
        if !url.starts_with("data:") {
            return url.clone().into();
        }
        let (pictures, url) = (self.clone(), url.clone());
        ImageSource::Custom(Arc::new(move |window, cx| {
            let known = pictures.lock().get(&url).cloned();
            let picture = known.unwrap_or_else(|| {
                let image = embedded_image(&url);
                let picture = image.map(|i| Picture::open(Arc::new(i), PictureFit::FULL, cx));
                pictures.lock().insert(url.clone(), picture.clone());
                picture
            });
            match picture {
                Some(picture) => picture.load(window, cx),
                None => Some(Err(ImageCacheError::Asset("not an image".into()))),
            }
        }))
    }
}

fn embedded_image(url: &str) -> Option<Image> {
    let data = data_url(url)?;
    let declared = data.content_type.as_deref().unwrap_or_default();
    let format = picture_format(&data.body, &[declared])?;
    Some(Image::from_bytes(format, data.body))
}

/// What the cache did, for the tests and the bench.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkdownStats {
    /// States alive now.
    pub live: usize,
    /// The bytes of their texts.
    pub text: usize,
    /// States created (each a full parse).
    pub created: usize,
    /// `push_str` appends.
    pub appended: usize,
    /// Full replacements of a live state's text.
    pub replaced: usize,
    /// States dropped to stay under capacity.
    pub evicted: usize,
}

pub struct MarkdownCache {
    entries: HashMap<String, Entry>,
    /// How tall the dropped blocks were drawn, for the frame a block that
    /// comes back waits for its parse.
    heights: HashMap<String, Pixels>,
    tick: u64,
    /// The tick at the last [`Self::evict`], and the one before: the blocks
    /// used since the latter are those on screen.
    frame: u64,
    drawn: u64,
    capacity: usize,
    text_bytes: usize,
    stats: MarkdownStats,
}

impl Default for MarkdownCache {
    fn default() -> Self {
        Self::with_capacity(CAPACITY)
    }
}

/// How the cache brings a live state up to date with new text.
#[derive(Debug, PartialEq, Eq)]
pub enum Update<'a> {
    Same,
    Append(&'a str),
    Replace,
}

/// [`Update`] for a state holding `old`, now shown with `new`.
pub fn update<'a>(old: &Arc<str>, new: &'a Arc<str>) -> Update<'a> {
    if Arc::ptr_eq(old, new) || **old == **new {
        return Update::Same;
    }
    match new.strip_prefix(&**old) {
        Some(delta) if !old.is_empty() => Update::Append(delta),
        _ => Update::Replace,
    }
}

impl MarkdownCache {
    pub fn with_capacity(capacity: usize) -> Self {
        MarkdownCache {
            entries: HashMap::new(),
            heights: HashMap::new(),
            tick: 0,
            frame: 0,
            drawn: 0,
            capacity,
            text_bytes: TEXT_BYTES,
            stats: MarkdownStats::default(),
        }
    }

    pub fn stats(&self) -> MarkdownStats {
        MarkdownStats {
            live: self.entries.len(),
            text: self.text(),
            ..self.stats
        }
    }

    fn text(&self) -> usize {
        self.entries.values().map(|e| e.text.len()).sum()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    fn pictures(&self, key: &str) -> DocumentPictures {
        let entry = self.entries.get(key);
        entry.map(|e| e.pictures.clone()).unwrap_or_default()
    }

    /// Block `key`'s live state, if any (for the tests).
    pub fn state(&self, key: &str) -> Option<Entity<TextViewState>> {
        self.entries.get(key).map(|e| e.state.clone())
    }

    /// Brings `e`'s state up to date with `text`.
    fn bring<V: 'static>(
        e: &mut Entry,
        stats: &mut MarkdownStats,
        text: &Arc<str>,
        cx: &mut Context<V>,
    ) {
        match update(&e.text, text) {
            Update::Same => {}
            Update::Append(delta) => {
                e.state.update(cx, |s, cx| s.push_str(delta, cx));
                stats.appended += 1;
            }
            Update::Replace => {
                e.text = text.clone();
                e.wait_for_parse(cx);
                e.state.update(cx, |s, cx| s.set_text(text, cx));
                stats.replaced += 1;
            }
        }
        e.text = text.clone();
    }

    /// Whether block `key`'s text is still with the background parser.
    pub fn unparsed(&self, key: &str, cx: &App) -> bool {
        self.entries.get(key).is_some_and(|e| e.is_unparsed(cx))
    }

    /// How tall block `key` was when it was last drawn.
    fn drawn_height(&self, key: &str, cx: &App) -> Option<Pixels> {
        let drawn = self
            .entries
            .get(key)
            .map(|e| e.state.read(cx).bounds().size.height)
            .filter(|h| *h > px(0.));
        drawn.or_else(|| self.heights.get(key).copied())
    }

    /// Block `key` is drawn in `from`'s place: as tall, until it is parsed.
    fn takes_place_of(&mut self, key: &str, from: &str, cx: &App) {
        if let Some(h) = self.drawn_height(from, cx) {
            self.heights.insert(key.to_owned(), h);
        }
    }

    /// Brings block `key`'s live state up to date with `text` ahead of its
    /// render, as [`Self::get`] would at that render; whether it had one.
    /// No state is created and its age is left alone, so only the blocks
    /// rendered lately are fed and the eviction order stays the renders'.
    ///
    /// A stream delta's row is fed as the view takes the delta (U05s), so
    /// gpui-base's background parse of the delta runs before the next
    /// frame instead of starting during it: the frame shows the delta
    /// already parsed (one draw a delta, not one with the old text and
    /// another once the parse lands), and two frames in a row lay out the
    /// growing block afresh, so GPUI's frame-to-frame line cache still
    /// holds its unchanged lines (a frame that reuses gpui-base's retained
    /// layout doesn't touch them, and the next fresh layout of the block
    /// then shapes every line again).
    pub fn feed<V: 'static>(&mut self, key: &str, text: &Arc<str>, cx: &mut Context<V>) -> bool {
        match self.entries.get_mut(key) {
            Some(e) => {
                Self::bring(e, &mut self.stats, text, cx);
                true
            }
            None => false,
        }
    }

    /// The state for block `key` showing `text`, created or brought up to
    /// date.
    pub fn get<V: 'static>(
        &mut self,
        key: &str,
        text: &Arc<str>,
        cx: &mut Context<V>,
    ) -> Entity<TextViewState> {
        self.tick += 1;
        let tick = self.tick;
        if let Some(e) = self.entries.get_mut(key) {
            e.used = tick;
            Self::bring(e, &mut self.stats, text, cx);
            return e.state.clone();
        }
        let state = cx.new(|cx| TextViewState::markdown(text, cx));
        self.stats.created += 1;
        let mut entry = Entry {
            state: state.clone(),
            text: text.clone(),
            used: tick,
            pictures: DocumentPictures::default(),
            highlights: None,
            unparsed: None,
        };
        entry.wait_for_parse(cx);
        self.entries.insert(key.to_owned(), entry);
        state
    }

    /// Synchronizes inline find highlights on block `key`'s `TextViewState`
    /// (U21p9). Only calls `set_range_highlights` / `clear_range_highlights`
    /// when the rendered snapshot, ranges, or theme actually changed so
    /// steady-state renders never trigger spurious `cx.notify()` loops.
    pub fn sync_highlights<V: 'static>(
        &mut self,
        key: &str,
        theme: ThemeName,
        find: Option<(&CompiledFind, &str, &mut usize)>,
        cx: &mut Context<V>,
    ) {
        let Some(e) = self.entries.get_mut(key) else {
            return;
        };
        let Some((compiled, row_uuid, row_occ)) = find else {
            if e.highlights.take().is_some() {
                e.state.update(cx, |s, cx| s.clear_range_highlights(cx));
            }
            return;
        };
        let rendered = e.state.read(cx).rendered_text();
        let ranges = compiled.match_ranges(row_uuid, rendered.as_str(), row_occ);
        if ranges.is_empty() {
            if e.highlights.take().is_some() {
                e.state.update(cx, |s, cx| s.clear_range_highlights(cx));
            }
            return;
        }
        let sig = AppliedHighlights {
            rendered,
            ranges,
            theme,
        };
        if e.highlights.as_ref() != Some(&sig) {
            let hl: Vec<RangeHighlight> = sig
                .ranges
                .iter()
                .map(|(r, is_current)| {
                    RangeHighlight::new(r.clone(), range_highlight_bg(theme, *is_current))
                })
                .collect();
            let _ = e.state.update(cx, |s, cx| s.set_range_highlights(hl, cx));
            e.highlights = Some(sig);
        }
    }

    /// Clears inline find highlights from every cached `TextViewState` (e.g.
    /// when the find bar closes on Escape).
    pub fn clear_highlights<V: 'static>(&mut self, cx: &mut Context<V>) {
        for e in self.entries.values_mut() {
            if e.highlights.take().is_some() {
                e.state.update(cx, |s, cx| s.clear_range_highlights(cx));
            }
        }
    }

    /// Inline find highlights currently applied to block `key`, if any.
    pub fn highlights(&self, key: &str) -> Option<&[(Range<usize>, bool)]> {
        self.entries
            .get(key)
            .and_then(|e| e.highlights.as_ref())
            .map(|h| h.ranges.as_slice())
    }

    /// Lets go of every block's decoded pictures; a block drawn again
    /// decodes its own.
    fn free_pictures(&mut self) {
        for e in self.entries.values() {
            e.pictures.free();
        }
    }

    /// Drops the least recently used states past capacity, and those off
    /// screen past [`TEXT_BYTES`]. Called once a frame, after the rows
    /// rendered, so this frame's never go.
    pub fn evict(&mut self, cx: &App) {
        // (A frame may draw no text, or from its last picture.)
        if self.tick > self.frame {
            self.drawn = std::mem::replace(&mut self.frame, self.tick);
        }
        let over = self.entries.len().saturating_sub(self.capacity);
        self.drop_oldest(over, self.text_bytes, cx);
    }

    /// Drops every state that isn't on screen.
    fn rest(&mut self, cx: &App) {
        self.drop_oldest(0, 0, cx);
    }

    /// Drops the `over` least recently used states, then those off screen
    /// until the rest have at most `bytes` of text.
    fn drop_oldest(&mut self, over: usize, bytes: usize, cx: &App) {
        let mut text = self.text();
        if over == 0 && text <= bytes {
            return;
        }
        let mut by_age: Vec<(u64, String)> = self
            .entries
            .iter()
            .map(|(k, e)| (e.used, k.clone()))
            .collect();
        by_age.sort_unstable();
        for (i, (used, key)) in by_age.into_iter().enumerate() {
            if i >= over && (text <= bytes || used > self.drawn) {
                break;
            }
            let Some(e) = self.entries.remove(&key) else {
                continue;
            };
            self.stats.evicted += 1;
            text -= e.text.len();
            if e.text.len() > SYNC_PARSE_BYTES {
                let h = e.state.read(cx).bounds().size.height;
                if h > px(0.) {
                    self.heights.insert(key, h);
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.heights.clear();
    }
}

/// The chat's `TextViewStyle` at `text_px`: Shiki's github-dark-default
/// code block on every palette at `0.86em`, inline code on `--panel-2`,
/// and dark-mode highlighting only on a dark theme.
pub fn md_style(theme: ThemeName, text_px: f32) -> TextViewStyle {
    let p = Tokens::of(theme).palette;
    let block_bg = color::parse(code::CODE_BLOCK_BACKGROUND).expect("a color");
    let block_fg = color::parse(code::FOREGROUND).expect("a color");
    let mut code_block = fonts::code_style()
        .bg(hsla(block_bg))
        .text_color(hsla(block_fg))
        .border_color(hsla(p.border))
        .rounded(px(8.))
        .text_size(px(text_px * density::CODE_EM as f32))
        .line_height(relative(1.5));
    // `overflow-auto` (`CodeBlock.tsx`), `overflow-x-auto` (`Markdown.tsx`).
    let mut table = StyleRefinement::default();
    for wide in [&mut code_block, &mut table] {
        wide.overflow.x = Some(Overflow::Scroll);
    }
    TextViewStyle {
        code_block,
        table,
        inline_code: HighlightStyle {
            background_color: Some(hsla(p.panel_2)),
            ..Default::default()
        },
        is_dark: theme.is_dark(),
        ..Default::default()
    }
}

/// Draws a code block's header and what goes under it around the block
/// (`TextView::code_block_frame`).
pub type CodeFrame =
    Box<dyn Fn(&CodeBlock, AnyElement, &mut Window, &mut App) -> AnyElement + Send + Sync>;

/// `proseMaxWidthCss` (`lib/client/prose-width.ts`, CC 2.1.282): the cap on
/// prose in `ch` from the raw `maxProseWidth` setting, or `None` for no cap:
/// not a number (a numeric string counts), not finite, zero or below. At
/// least 40.
pub fn prose_max_cols(value: Option<&Value>) -> Option<f32> {
    let n = match value? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) if !js::trim(s).is_empty() => js::to_number(s),
        _ => return None,
    };
    if !n.is_finite() || n <= 0.0 {
        return None;
    }
    Some((n + 0.5).floor().max(40.0) as f32)
}

/// The chat's `<Markdown>` blocks for any host view: cached parsed states
/// ([`MarkdownCache`]), the chat's [`md_style`], link context menus, and
/// RaTeX math plugins when `math` is enabled (`<Markdown math>`).
pub struct MarkdownBlocks {
    cache: MarkdownCache,
    ext: MarkdownExtensions,
    /// Registrations with the math plugins, per text size (U05b).
    /// The plugins take their colors from the global theme as they draw.
    math_ext: Vec<(u32, MarkdownExtensions)>,
    math_images: Arc<MathImages>,
    style: Option<(ThemeName, u32, TextViewStyle)>,
    /// The inline-code file links (U21p11), while the host has a workspace.
    links: Option<LinkedExt>,
    /// `--prose-max-width`, in `ch` ([`prose_max_cols`]).
    prose_cols: Option<f32>,
}

/// The registrations with the inline-code links plugin for one
/// workspace's [`InlineLinks`] (U21p11): per row folder (U21p11a: each row
/// resolves against its own `agentCwd`, so the rows of one frame take
/// turns), per theme (its colors) and, with math, per text size. All
/// parse alike for one base: a new theme or size only swaps the
/// renderers.
struct LinkedExt {
    links: InlineLinks,
    exts: Vec<(LinkedKey, MarkdownExtensions)>,
}

/// A [`LinkedExt`] registration's key: the row folder, the theme and the
/// math text size.
type LinkedKey = (Option<String>, ThemeName, Option<u32>);

/// Whether two bases are the same workspace, maybe in another folder.
fn same_workspace(a: &InlineLinkBase, b: &InlineLinkBase) -> bool {
    a.workspace_id == b.workspace_id && a.cwd == b.cwd
}

impl Default for MarkdownBlocks {
    fn default() -> Self {
        Self::with_capacity(CAPACITY)
    }
}

impl MarkdownBlocks {
    /// A block cache keeping at most `capacity` live states after [`Self::evict`].
    pub fn with_capacity(capacity: usize) -> Self {
        MarkdownBlocks {
            cache: MarkdownCache::with_capacity(capacity),
            // `Markdown.tsx` renders no raw HTML (no `rehype-raw`).
            ext: MarkdownExtensions::default().raw_html(false),
            math_ext: Vec::new(),
            math_images: Arc::default(),
            style: None,
            links: None,
            prose_cols: None,
        }
    }

    /// Caps paragraphs, headings, lists and quotes at `cols` `ch`; tables and
    /// code blocks keep the full width.
    pub fn set_prose_max_cols(&mut self, cols: Option<f32>) {
        if self.prose_cols != cols {
            self.prose_cols = cols;
            self.style = None;
        }
    }

    /// The prose cap in pixels at `text_px`, for the text drawn without the
    /// markdown view.
    pub fn prose_max_px(&self, text_px: f32, cx: &App) -> Option<Pixels> {
        let cols = self.prose_cols?;
        let text = cx.text_system();
        let font = text.resolve_font(&gpui_kit::font(fonts::SANS));
        Some(text.ch_advance(font, px(text_px)).ok()? * cols)
    }

    /// Draws the inline code that reads as a file of `links`' workspace as a
    /// link to the Files page (U21p11, `InlineCode`), or none with `None`
    /// (no workspace: `useFileLink()` is null). A new base parses the blocks
    /// again as they draw; the same base keeps them. Another folder of the
    /// same workspace (the next row's, U21p11a) keeps the registrations made
    /// for the others, so rows in different folders draw without making
    /// them again.
    pub fn set_inline_links(&mut self, links: Option<InlineLinks>) {
        match (&mut self.links, links) {
            (Some(cur), Some(new)) if cur.links.base == new.base => {}
            (Some(cur), Some(new)) if same_workspace(&cur.links.base, &new.base) => {
                cur.links = new;
            }
            (None, None) => {}
            (_, links) => {
                self.links = links.map(|links| LinkedExt {
                    links,
                    exts: Vec::new(),
                })
            }
        }
    }

    /// The links' base (for the tests).
    pub fn inline_links(&self) -> Option<&InlineLinkBase> {
        self.links.as_ref().map(|l| &l.links.base)
    }

    /// The math plugins registered with `ext` at `text_px` (U05b).
    fn with_math(&self, ext: MarkdownExtensions, text_px: f32) -> MarkdownExtensions {
        let look = math_view::MathLook { text_px };
        ext.plugin(math_view::InlineMath {
            look: look.clone(),
            images: self.math_images.clone(),
        })
        .plugin(math_view::BlockMath {
            look,
            images: self.math_images.clone(),
        })
    }

    /// The registration with the inline-code links plugin (U21p11), and the
    /// math plugins at `math`'s text size; `None` without links.
    fn linked_ext(&mut self, theme: ThemeName, math: Option<f32>) -> Option<MarkdownExtensions> {
        let linked = self.links.as_ref()?;
        let key = (
            linked.links.base.agent_cwd.clone(),
            theme,
            math.map(f32::to_bits),
        );
        if let Some((_, ext)) = linked.exts.iter().find(|(k, _)| *k == key) {
            return Some(ext.clone());
        }
        let p = Tokens::of(theme).palette;
        let base = Arc::new(linked.links.base.clone());
        let outside = inline_code_view::OutsideLinks {
            base: base.clone(),
            code_bg: hsla(p.panel_2),
            defs: Default::default(),
        };
        let plugin = InlineCodeLinks {
            base,
            open: linked.links.open.clone(),
            colors: (hsla(p.accent), hsla(p.panel_2)),
        };
        let base = MarkdownExtensions::default().raw_html(false);
        let ext = match math {
            Some(text_px) => self
                .with_math(
                    base.parser_revision(inline_code_view::parser_revision(
                        &linked.links.base,
                        math_view::PARSER_REVISION,
                    )),
                    text_px,
                )
                .plugin(plugin)
                .plugin(outside),
            None => base
                .parser_revision(inline_code_view::parser_revision(&linked.links.base, 0))
                .plugin(plugin)
                .plugin(outside),
        };
        if let Some(linked) = self.links.as_mut() {
            linked.exts.push((key, ext.clone()));
        }
        Some(ext)
    }

    fn style(&mut self, theme: ThemeName, text_px: f32) -> TextViewStyle {
        let key = (theme, text_px.to_bits());
        if let Some((t, s, style)) = &self.style
            && (*t, *s) == key
        {
            return style.clone();
        }
        let style = TextViewStyle {
            prose_max_cols: self.prose_cols,
            ..md_style(theme, text_px)
        };
        self.style = Some((key.0, key.1, style.clone()));
        style
    }

    /// The registration with the math plugins at `text_px` (U05b). The
    /// parser revision is fixed, so a new size swaps the renderers without
    /// parsing again; a new theme needs no new registration (the plugins
    /// read the global theme's colors as they draw).
    fn math_ext(&mut self, text_px: f32) -> MarkdownExtensions {
        if let Some((_, ext)) = self
            .math_ext
            .iter()
            .find(|(px, _)| *px == text_px.to_bits())
        {
            return ext.clone();
        }
        let ext = self.with_math(
            MarkdownExtensions::default()
                .raw_html(false)
                .parser_revision(math_view::PARSER_REVISION),
            text_px,
        );
        self.math_ext.push((text_px.to_bits(), ext.clone()));
        ext
    }

    /// Block `key` showing `text` (already through the pre-passes).
    /// `math`: `<Markdown math>`. A text with no `$$` and no `math` fence
    /// keeps the plain registration, so it parses once.
    pub fn element<V: 'static>(
        &mut self,
        key: &str,
        text: &Arc<str>,
        math: bool,
        theme: ThemeName,
        text_px: f32,
        cx: &mut Context<V>,
    ) -> AnyElement {
        self.element_with_find(key, text, math, theme, text_px, None, cx)
    }

    /// Like [`Self::element`], also synchronizing inline find highlights
    /// (`HL_ALL` / `HL_CURRENT`, U21p9) on the block's `TextViewState`.
    #[allow(clippy::too_many_arguments)]
    pub fn element_with_find<V: 'static>(
        &mut self,
        key: &str,
        text: &Arc<str>,
        math: bool,
        theme: ThemeName,
        text_px: f32,
        find: Option<(&CompiledFind, &str, &mut usize)>,
        cx: &mut Context<V>,
    ) -> AnyElement {
        self.element_with_find_and_link(
            key,
            text,
            math,
            theme,
            text_px,
            find,
            claudius_context_menu::on_link_click,
            cx,
        )
    }

    /// Like [`Self::element_with_find`], with a custom link-click handler
    /// (used by `TranscriptView` to route workspace file links to the Files
    /// view at `path:line` / `#LN`, CC 2.1.332 / 2.1.335 / 2.1.337).
    #[allow(clippy::too_many_arguments)]
    pub fn element_with_find_and_link<V: 'static>(
        &mut self,
        key: &str,
        text: &Arc<str>,
        math: bool,
        theme: ThemeName,
        text_px: f32,
        find: Option<(&CompiledFind, &str, &mut usize)>,
        on_link_click: impl Fn(&SharedString, &ClickEvent, &mut Window, &mut App)
        + Send
        + Sync
        + 'static,
        cx: &mut Context<V>,
    ) -> AnyElement {
        self.element_with_plugins(
            key,
            text,
            math,
            theme,
            text_px,
            find,
            on_link_click,
            |ext| ext,
            None,
            cx,
        )
    }

    /// Like [`Self::element_with_find_and_link`], with this block's own
    /// plugins added to the registration (`TranscriptView`'s image cards,
    /// U21p11f2b, which keep their state per block). The plugins must parse
    /// alike on every draw of a block (renderer-only changes don't parse
    /// it again).
    #[allow(clippy::too_many_arguments)]
    pub fn element_with_plugins<V: 'static>(
        &mut self,
        key: &str,
        text: &Arc<str>,
        math: bool,
        theme: ThemeName,
        text_px: f32,
        find: Option<(&CompiledFind, &str, &mut usize)>,
        on_link_click: impl Fn(&SharedString, &ClickEvent, &mut Window, &mut App)
        + Send
        + Sync
        + 'static,
        plugins: impl FnOnce(MarkdownExtensions) -> MarkdownExtensions,
        frame: Option<CodeFrame>,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let math = math && (text.contains("$$") || text.contains("math"));
        let ext = match self.linked_ext(theme, math.then_some(text_px)) {
            Some(ext) => ext,
            None if math => self.math_ext(text_px),
            None => self.ext.clone(),
        };
        let ext = plugins(ext);
        let state = self.cache.get(key, text, cx);
        self.cache.sync_highlights(key, theme, find, cx);
        // Not parsed yet, it is empty: it keeps the place it had, so what is
        // under it doesn't jump up for a frame.
        let hold = self
            .cache
            .unparsed(key, cx)
            .then(|| self.cache.heights.get(key).copied())
            .flatten();
        let pictures = self.cache.pictures(key);
        let view = TextView::new(&state)
            .selectable(true)
            .image_source(move |url| pictures.source(url))
            .on_link_click(on_link_click)
            .style(self.style(theme, text_px))
            .markdown_extensions(ext)
            .w_full()
            .map(|view| match frame {
                Some(frame) => view.code_block_frame(frame),
                None => view,
            });
        match hold {
            Some(h) => div().w_full().min_h(h).child(view).into_any_element(),
            None => view.into_any_element(),
        }
    }

    /// Whether block `key`'s text is still with the background parser (over
    /// 4 KB, just created or replaced): the row that shows it has no height
    /// of its own yet, and is measured again (GF622).
    pub fn unparsed(&self, key: &str, cx: &App) -> bool {
        self.cache.unparsed(key, cx)
    }

    /// "Show more" / "Show less": block `key` is drawn next where `from` is.
    pub fn takes_place_of(&mut self, key: &str, from: &str, cx: &App) {
        self.cache.takes_place_of(key, from, cx);
    }

    /// Clears inline find highlights from all cached markdown blocks (U21p9).
    pub fn clear_highlights<V: 'static>(&mut self, cx: &mut Context<V>) {
        self.cache.clear_highlights(cx);
    }

    /// Inline find highlights currently applied to block `key`, if any (U21p9).
    pub fn highlights(&self, key: &str) -> Option<&[(Range<usize>, bool)]> {
        self.cache.highlights(key)
    }

    /// Brings block `key`'s live state up to date with `text` ahead of its
    /// render ([`MarkdownCache::feed`]).
    pub fn feed<V: 'static>(&mut self, key: &str, text: &Arc<str>, cx: &mut Context<V>) -> bool {
        self.cache.feed(key, text, cx)
    }

    /// Drops the states past the cache's size, least recently drawn first
    /// (once a frame, after the rows drew).
    pub fn evict(&mut self, cx: &App) {
        self.cache.evict(cx);
    }

    /// Block `key`'s pictures (for the tests).
    pub fn pictures(&self, key: &str) -> DocumentPictures {
        self.cache.pictures(key)
    }

    /// The view isn't shown: lets go of the decoded pictures, and of all but
    /// the last screen's blocks and formulas.
    pub fn rest(&mut self, cx: &App) {
        self.cache.free_pictures();
        self.cache.rest(cx);
        self.math_images.rest();
    }

    /// Another limit for the kept blocks' text (the tests; [`TEXT_BYTES`]).
    pub fn set_text_bytes(&mut self, bytes: usize) {
        self.cache.text_bytes = bytes;
    }

    /// Clears all live parsed states, and the formulas drawn of them.
    pub fn clear(&mut self) {
        self.cache.clear();
        self.math_images.clear();
    }

    /// What the cache did (for tests and benchmarks).
    pub fn stats(&self) -> MarkdownStats {
        self.cache.stats()
    }

    /// Block `key`'s live state, if any (for tests).
    pub fn state(&self, key: &str) -> Option<Entity<TextViewState>> {
        self.cache.state(key)
    }

    /// Whether block `key`'s live state shows text the markdown parser
    /// failed on (I45: markdown-rs panicked; gpui-base then shows the text
    /// as it is), so the host adds [`UNFORMATTABLE_NOTE`] under it, as
    /// `MarkdownErrorBoundary` falls back. Read after [`Self::element`].
    pub fn parse_failed(&self, key: &str, cx: &App) -> bool {
        self.cache
            .state(key)
            .is_some_and(|s| s.read(cx).parse_failed())
    }

    /// The rasterized math formula cache (for tests).
    pub fn math_images(&self) -> &MathImages {
        &self.math_images
    }
}

/// How a block's text is shown, which decides its accessibility nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Markdown; `math`: `<Markdown math>`.
    Markdown { math: bool },
    /// Plain text with the too-deep note under it
    /// (`PlainMarkdownFallback`).
    TooDeep,
    /// Plain text with the too-costly note under it
    /// (`PlainMarkdownFallback`, CC 2.1.328).
    TooCostly,
    /// Text the markdown parser failed on, as it is, with
    /// [`UNFORMATTABLE_NOTE`] under it (`MarkdownErrorBoundary`, I45).
    Unformattable,
    /// Text drawn without markdown, as the TS's DOM `shape` (U22f4).
    Plain(TextShape),
}

struct A11yEntry {
    text: Arc<str>,
    shown: Shown,
    plan: Arc<Plan>,
    /// The row folder its links were resolved against (U21p11a).
    agent_cwd: Option<String>,
    used: u64,
    /// A markdown block's open part, while it can grow without being
    /// parsed whole (U22f2).
    open: Option<Open>,
}

/// Where a markdown block's open part starts ([`markdown_a11y::Split`]):
/// when the block grows, its text from `at` on is parsed again (after
/// `path`'s opening lines, U22f2b) and the plan keeps its first `closed`
/// top-level nodes (U22f2).
#[derive(Clone, Debug)]
struct Open {
    at: usize,
    closed: usize,
    /// The lists and quotes it starts inside of (U22f2b).
    path: markdown_a11y::Path,
}

/// What the accessibility cache did, for the tests and the bench.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct A11yStats {
    /// Plans alive now.
    pub live: usize,
    /// Plans built (each a parse of the block's whole text, for markdown).
    pub built: usize,
    /// Renders that found their block's plan current.
    pub reused: usize,
    /// Plans of a grown markdown block brought up to date by parsing again
    /// only its open part (U22f2).
    pub extended: usize,
    /// Bytes of markdown parsed, whole texts and open parts (U22f2: what a
    /// delta costs): what markdown-rs was handed ([`markdown_a11y::Split`]'s
    /// `parsed`, U22f2c), an open fence's opening line only and an open
    /// part with its opening lines.
    pub parsed: usize,
    /// AccessKit nodes encoded into plans, whole builds and what deltas
    /// replace (U22f2d: a delta in a long list or quote encodes its open
    /// item or child, not the closed ones before it).
    pub encoded: usize,
}

/// The accessibility nodes of the text blocks near the viewport (U22f): one
/// [`Plan`] per block, built again only when the block's text changed, so a
/// row that is drawn again (a hover, a tick, another row's delta) parses
/// nothing. A markdown block that grew (a streaming reply's delta) parses
/// again only its open part, its last top-level block on, and keeps the
/// closed blocks' nodes (U22f2, [`markdown_a11y::Split`]): the plan is the
/// one a whole build makes, for the cost of the open block. Kept like the
/// parsed states: the least recently used are dropped past the capacity.
/// The text drawn without markdown (U22f4, [`Shown::Plain`]) is kept here
/// too, one plan per text.
///
/// The view asks only while an assistive technology is connected
/// (`Window::is_a11y_active`), so a transcript nobody reads with one builds
/// nothing.
pub struct A11yCache {
    entries: HashMap<String, A11yEntry>,
    tick: u64,
    capacity: usize,
    built: usize,
    reused: usize,
    extended: usize,
    parsed: usize,
    encoded: usize,
    /// The inline-code file links' base (U21p11): its markdown plans hold
    /// the links the view draws.
    links: Option<InlineLinkBase>,
}

impl Default for A11yCache {
    fn default() -> Self {
        A11yCache {
            entries: HashMap::new(),
            tick: 0,
            capacity: CAPACITY,
            built: 0,
            reused: 0,
            extended: 0,
            parsed: 0,
            encoded: 0,
            links: None,
        }
    }
}

impl A11yCache {
    pub fn stats(&self) -> A11yStats {
        A11yStats {
            live: self.entries.len(),
            built: self.built,
            reused: self.reused,
            extended: self.extended,
            parsed: self.parsed,
            encoded: self.encoded,
        }
    }

    /// Block `key`'s plan, if it is alive (for the tests).
    pub fn plan(&self, key: &str) -> Option<Arc<Plan>> {
        self.entries.get(key).map(|e| e.plan.clone())
    }

    /// The inline-code file links' base the markdown plans follow (U21p11,
    /// [`MarkdownBlocks::set_inline_links`]'s). A new workspace (or none)
    /// drops the markdown plans, built again as they are read; another
    /// folder of the same one (the next row's, U21p11a) keeps them, and a
    /// plan built under another folder is built again when read.
    pub fn set_links(&mut self, links: Option<&InlineLinkBase>) {
        if self.links.as_ref() == links {
            return;
        }
        let kept = matches!((&self.links, links), (Some(a), Some(b)) if same_workspace(a, b));
        self.links = links.cloned();
        if !kept {
            self.entries
                .retain(|_, e| !matches!(e.shown, Shown::Markdown { .. }));
        }
    }

    /// The row folder the links resolve against now (U21p11a).
    fn agent_cwd(&self) -> Option<&str> {
        self.links.as_ref().and_then(|l| l.agent_cwd.as_deref())
    }

    /// The plan for block `key` showing `text`, built when the block is new
    /// or its text or the way it is shown changed; a markdown block that
    /// grew is extended instead, by parsing again only its open part.
    pub fn get(&mut self, key: &str, text: &Arc<str>, shown: Shown) -> Arc<Plan> {
        self.tick += 1;
        let tick = self.tick;
        let agent_cwd = self.links.as_ref().and_then(|l| l.agent_cwd.as_deref());
        if let Some(e) = self.entries.get_mut(key) {
            e.used = tick;
            // A markdown plan holds the links of the folder it was built
            // under (U21p11a).
            let same_links =
                !matches!(shown, Shown::Markdown { .. }) || e.agent_cwd.as_deref() == agent_cwd;
            if e.shown == shown && same_links {
                match update(&e.text, text) {
                    Update::Same => {
                        self.reused += 1;
                        return e.plan.clone();
                    }
                    Update::Append(_) => {
                        if let Shown::Markdown { math } = shown
                            && Self::extend(
                                e,
                                text,
                                math,
                                self.links.as_ref(),
                                (&mut self.parsed, &mut self.encoded),
                            )
                        {
                            self.extended += 1;
                            return e.plan.clone();
                        }
                    }
                    Update::Replace => {}
                }
            }
        }
        let (nodes, open) = match shown {
            Shown::Markdown { math } => {
                let split = markdown_a11y::split_linked(text, math, self.links.as_ref());
                self.parsed += split.parsed;
                let open = (!split.whole).then_some(Open {
                    at: split.open,
                    closed: split.closed,
                    path: split.path,
                });
                (split.nodes, open)
            }
            Shown::TooDeep => (markdown_a11y::plain(text, Some(TOO_DEEP_NOTE)), None),
            Shown::TooCostly => (markdown_a11y::plain(text, Some(TOO_COSTLY_NOTE)), None),
            Shown::Unformattable => (markdown_a11y::plain(text, Some(UNFORMATTABLE_NOTE)), None),
            Shown::Plain(shape) => (text_a11y::text_nodes(text, shape), None),
        };
        let plan = Arc::new(markdown_a11y::encode(&nodes));
        self.built += 1;
        self.encoded += plan.len();
        let agent_cwd = self.agent_cwd().map(str::to_owned);
        self.entries.insert(
            key.to_owned(),
            A11yEntry {
                text: text.clone(),
                shown,
                plan: plan.clone(),
                agent_cwd,
                used: tick,
                open,
            },
        );
        plan
    }

    /// Brings `e`'s plan up to `text`, `e.text` grown, by parsing again its
    /// open part from `open.at` (U22f2), inside the lists and quotes it
    /// starts in (U22f2b): the plan drops the open part's nodes and takes
    /// the new ones, its closed blocks' are left as they are, and so are
    /// those containers' closed items and children (U22f2d). `false` when
    /// it has no open part, or the grown text has to be parsed whole (the
    /// open part now holds a definition).
    /// `links`: the inline-code links' base (U21p11). `counts` add the
    /// bytes parsed (U22f2c) and the nodes encoded (U22f2d).
    fn extend(
        e: &mut A11yEntry,
        text: &Arc<str>,
        math: bool,
        links: Option<&InlineLinkBase>,
        counts: (&mut usize, &mut usize),
    ) -> bool {
        let (parsed, encoded) = counts;
        let Some(open) = e.open.take() else {
            return false;
        };
        let Some(tail) = text.get(open.at..) else {
            return false;
        };
        let split = markdown_a11y::split_open(tail, open.path, math, links);
        *parsed += split.parsed;
        if split.whole {
            return false;
        }
        // In the app the last frame's elements are dropped by now and the
        // plan is changed in place; a plan still shared is copied first.
        let plan = Arc::make_mut(&mut e.plan);
        let mut new = node_count(&split.nodes);
        match &split.splice {
            // Grown inside its lists and quotes: their closed items and
            // children are left as they are (U22f2d).
            Some(levels) => {
                if !plan.splice(open.closed, levels, &split.nodes) {
                    return false;
                }
                new += levels.iter().map(|l| node_count(&l.after)).sum::<usize>();
            }
            None => {
                plan.truncate(open.closed);
                plan.extend(&split.nodes);
            }
        }
        *encoded += new;
        e.open = Some(Open {
            at: open.at + split.open,
            closed: open.closed + split.closed,
            path: split.path,
        });
        e.text = text.clone();
        true
    }

    /// [`Self::get`] for a text the caller holds as a `&str` (U22f4): it
    /// is copied only when the block's plan is built.
    pub fn get_str(&mut self, key: &str, text: &str, shown: Shown) -> Arc<Plan> {
        let held = match self.entries.get(key) {
            Some(e) if *e.text == *text => e.text.clone(),
            _ => Arc::from(text),
        };
        self.get(key, &held, shown)
    }

    /// Drops the least recently used plans past capacity (once a frame,
    /// after the rows rendered).
    pub fn evict(&mut self) {
        let over = self.entries.len().saturating_sub(self.capacity);
        if over == 0 {
            return;
        }
        let mut by_age: Vec<(u64, String)> = self
            .entries
            .iter()
            .map(|(k, e)| (e.used, k.clone()))
            .collect();
        by_age.sort_unstable();
        for (_, key) in by_age.into_iter().take(over) {
            self.entries.remove(&key);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// How many AccessKit nodes [`markdown_a11y::encode`] makes of `nodes`: a
/// formula is none (the view's math plugin draws its own).
fn node_count(nodes: &[markdown_a11y::A11yNode]) -> usize {
    nodes
        .iter()
        .filter(|n| !matches!(n.kind, markdown_a11y::Kind::Math { .. }))
        .map(|n| 1 + node_count(&n.children))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grown_text_appends_only_its_tail() {
        let old: Arc<str> = Arc::from("Hello");
        let new: Arc<str> = Arc::from("Hello, world");
        assert_eq!(update(&old, &new), Update::Append(", world"));
    }

    #[test]
    fn the_same_text_is_left_alone_even_in_a_new_allocation() {
        let old: Arc<str> = Arc::from("same");
        assert_eq!(update(&old, &old.clone()), Update::Same);
        assert_eq!(update(&old, &Arc::from("same")), Update::Same);
    }

    #[test]
    fn any_other_change_replaces_and_so_does_growing_from_empty() {
        let old: Arc<str> = Arc::from("Hello");
        assert_eq!(update(&old, &Arc::from("Help")), Update::Replace);
        assert_eq!(update(&Arc::from(""), &Arc::from("x")), Update::Replace);
    }

    #[test]
    fn a_blocks_nodes_are_built_once_per_text_and_way_of_showing() {
        let mut cache = A11yCache::default();
        let hello: Arc<str> = Arc::from("# Hello");
        let first = cache.get("t:a:0", &hello, Shown::Markdown { math: true });
        assert_eq!(
            cache.stats(),
            A11yStats {
                live: 1,
                built: 1,
                parsed: 7,
                encoded: 1,
                ..Default::default()
            }
        );
        // The same text, in the same allocation or another: the same plan.
        let again = cache.get("t:a:0", &hello, Shown::Markdown { math: true });
        let equal = cache.get(
            "t:a:0",
            &Arc::from("# Hello"),
            Shown::Markdown { math: true },
        );
        assert!(Arc::ptr_eq(&first, &again) && Arc::ptr_eq(&first, &equal));
        assert_eq!(
            cache.stats(),
            A11yStats {
                live: 1,
                built: 1,
                reused: 2,
                parsed: 7,
                encoded: 1,
                ..Default::default()
            }
        );
        // A grown text (a delta) parses again its open part: here all of
        // it, the heading being its last block.
        let grown = cache.get(
            "t:a:0",
            &Arc::from("# Hello\n\nworld"),
            Shown::Markdown { math: true },
        );
        assert_eq!(grown.len(), first.len() + 2);
        assert_eq!(
            cache.stats(),
            A11yStats {
                live: 1,
                built: 1,
                reused: 2,
                extended: 1,
                parsed: 7 + 14,
                // The heading again, the paragraph and its text.
                encoded: 1 + 3,
            }
        );
        // Now the paragraph is the open part: the heading is parsed no
        // more.
        for (text, parsed) in [
            ("# Hello\n\nworld\nagain", "world\nagain".len()),
            ("# Hello\n\nworld\nagain, more", "world\nagain, more".len()),
        ] {
            let before = cache.stats().parsed;
            let plan = cache.get("t:a:0", &Arc::from(text), Shown::Markdown { math: true });
            let want = markdown_a11y::blocks(text, true);
            assert_eq!(*plan, markdown_a11y::encode(&want), "{text:?}");
            assert_eq!(cache.stats().parsed - before, parsed, "{text:?}");
        }
        assert_eq!(cache.stats().extended, 3);
        // Any other change builds again, and so does the same text shown
        // another way: without math (the formula is its source again), or
        // plain under the too-deep note.
        let formula: Arc<str> = Arc::from("$$\nx\n$$");
        let math = cache.get("t:a:0", &formula, Shown::Markdown { math: true });
        assert!(math.is_empty());
        let code = cache.get("t:a:0", &formula, Shown::Markdown { math: false });
        assert_eq!(code.len(), 2);
        assert_eq!(cache.stats().built, 3);
        let noted = cache.get("t:a:0", &formula, Shown::TooDeep);
        assert_eq!(noted.len(), 4);
        assert_eq!(noted.nodes()[2].value(), Some(TOO_DEEP_NOTE));
        // The too-deep text grown is built again: only markdown extends.
        let grown_note: Arc<str> = Arc::from("$$\nx\n$$ more");
        cache.get("t:a:0", &grown_note, Shown::TooDeep);
        // Another block has its own plan.
        cache.get("t:a:1", &hello, Shown::Markdown { math: true });
        assert_eq!(
            cache.stats(),
            A11yStats {
                live: 2,
                built: 6,
                reused: 2,
                extended: 3,
                parsed: 7 + 14 + 11 + 17 + 7 + 7 + 7,
                encoded: 1 + 3 + 2 + 2 + 2 + 4 + 4 + 1,
            }
        );
        assert!(cache.plan("t:a:1").is_some() && cache.plan("t:b:0").is_none());
    }

    fn base(agent_cwd: Option<&str>) -> InlineLinkBase {
        InlineLinkBase {
            workspace_id: "ws1".into(),
            cwd: "/repo".into(),
            agent_cwd: agent_cwd.map(str::to_owned),
        }
    }

    /// U21p11a: the rows of one frame resolve against their own folders,
    /// taking turns at the links' base. A plan built under one folder is
    /// kept while another row's draws, read again as it was, and built again
    /// only when its own row's folder moved.
    #[test]
    fn rows_in_other_folders_keep_their_plans() {
        let text: Arc<str> = Arc::from("See `index.ts:3`.");
        let md = Shown::Markdown { math: false };
        let mut cache = A11yCache::default();
        cache.set_links(Some(&base(None)));
        let root = cache.get("t:a:0", &text, md);
        assert_eq!(
            root.links()[0].1.as_ref(),
            "/ws1/files?path=index.ts&line=3"
        );
        cache.set_links(Some(&base(Some("/repo/web"))));
        assert!(cache.plan("t:a:0").is_some());
        let web = cache.get("t:b:0", &text, md);
        assert_eq!(
            web.links()[0].1.as_ref(),
            "/ws1/files?path=web%2Findex.ts&line=3"
        );
        cache.set_links(Some(&base(None)));
        assert!(Arc::ptr_eq(&root, &cache.get("t:a:0", &text, md)));
        assert_eq!(cache.stats().built, 2);
        // Row `a`'s folder moved: its plan is built again under it.
        cache.set_links(Some(&base(Some("/repo/web"))));
        let moved = cache.get("t:a:0", &text, md);
        assert_eq!(
            moved.links()[0].1.as_ref(),
            "/ws1/files?path=web%2Findex.ts&line=3"
        );
        assert_eq!(cache.stats().built, 3);
    }

    /// U21p11a: the registrations made for one folder stay while another
    /// folder's row draws; another workspace drops them.
    #[test]
    fn the_link_registrations_are_kept_per_folder() {
        let links = |agent_cwd: Option<&str>| InlineLinks {
            base: base(agent_cwd),
            open: Arc::new(|_, _, _| {}),
        };
        let mut md = MarkdownBlocks::default();
        let count = |md: &MarkdownBlocks| md.links.as_ref().map_or(0, |l| l.exts.len());
        md.set_inline_links(Some(links(None)));
        md.linked_ext(ThemeName::Light, None).unwrap();
        md.set_inline_links(Some(links(Some("/repo/web"))));
        md.linked_ext(ThemeName::Light, None).unwrap();
        assert_eq!(count(&md), 2);
        assert_eq!(md.inline_links(), Some(&base(Some("/repo/web"))));
        // Back to the first folder: its registration, none made.
        md.set_inline_links(Some(links(None)));
        md.linked_ext(ThemeName::Light, None).unwrap();
        assert_eq!(count(&md), 2);
        assert_eq!(md.inline_links(), Some(&base(None)));
        md.set_inline_links(Some(InlineLinks {
            base: InlineLinkBase {
                cwd: "/other".into(),
                ..base(None)
            },
            open: Arc::new(|_, _, _| {}),
        }));
        assert_eq!(count(&md), 0);
    }

    #[test]
    fn the_least_recently_used_plans_go_past_capacity() {
        let mut cache = A11yCache {
            capacity: 2,
            ..Default::default()
        };
        let text: Arc<str> = Arc::from("x");
        for key in ["c", "b", "a"] {
            cache.get(key, &text, Shown::TooDeep);
        }
        // `c` is used again, so `b` is the oldest (not `a`, the first by
        // name).
        cache.get("c", &text, Shown::TooDeep);
        cache.evict();
        assert!(cache.plan("a").is_some() && cache.plan("c").is_some());
        assert!(cache.plan("b").is_none());
        assert_eq!(cache.stats().live, 2);
        cache.evict();
        assert_eq!(cache.stats().live, 2);
        cache.clear();
        assert_eq!(cache.stats().live, 0);
    }
}
