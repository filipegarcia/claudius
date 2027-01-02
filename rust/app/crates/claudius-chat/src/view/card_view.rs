//! The tool cards on screen (U06): [`crate::cards`]' models drawn with the
//! classes of `ToolCall.tsx`, `TaskBlock.tsx`, `WorkflowBlock.tsx`,
//! `ProposeGoalBlock.tsx`, `JsonBlock.tsx` and `FilePreview.tsx`.
//!
//! A running call's timer reads the view's clock when the row renders;
//! the view ticks once a second while any card on the list shows one
//! (`useElapsedSeconds`' interval). Links ("Open", the path, the
//! AskUserQuestion pill) are [`CardAction`]s the host handles.
//!
//! `animate-pulse` (the running dot, a live ask's pill, a running chip, a
//! workflow's live summary) changes the finished picture and draws no
//! row again (GF836, [`motion::pulse`]). A `<pre>`
//! lays out as its [`PreBox`]: `white-space: pre` keeps each line whole and
//! the box scrolls sideways.
//!
//! Cursors follow the TS elements (U21p11h): a link (`<a href>`, `<Link>`)
//! and a `<summary className="cursor-pointer">` show the pointer; a
//! `<button>` with no `cursor-pointer` keeps the arrow, as Tailwind v4's
//! preflight leaves it (the headers' toggles, the Answer pill, Run in
//! background, Resume, the file preview's toggle and zoom, and the native
//! "Show more" fold).
//!
//! A card's `my-2` isn't on the card: CSS collapses it with what is next
//! to it, so the column it sits in puts the space ([`super::block_flow`],
//! U21p11j).
//!
//! The card texts that set a size and no line height (`text-[10px]`,
//! `text-[11px]`, `text-[9px]`) take the message column's
//! (`leading-7 2xl:leading-8`, `TranscriptView::reply_leading`) below a
//! header, as `rust/scripts/tool-cards-layout.test.mjs` measures (U21p11g).

use claudius_a11y::{A11yExt as _, Live, Messages as _, Pressable as _, Ring, Role as AxRole};
use claudius_gpui_theme::selectable::{dragged, selectable_line};
use claudius_gpui_theme::thin_scroll::{ThinScroll, thin_scroll, thin_scroll_y};
use claudius_gpui_theme::{fonts, inner_radius, motion};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Element, ElementId, FontFeatures, FontWeight,
    GlobalElementId, HighlightStyle, Hsla, InspectorElementId, InteractiveElement as _,
    IntoElement, LayoutId, ObjectFit, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled, StyledImage as _, StyledText, Window, div, px,
};

use super::block_flow::{self, Flow};
use super::html_frame;
use super::pre_wrap::PreWrapText;
use super::preview_view::{Loaded, picture_height, place, want};
use super::{
    Colors, TranscriptView, a, h, icon, kb, key_scroll, spinning_icon, step, text_px, tip,
};
use crate::cards::{
    CallBody, CallCard, CallMain, CallStatus, Card, Chip, ChipMark, ChipTone, Details, EditorLink,
    FilePreviewCard, FilesLink, FoundCard, FoundFiles, GoalCard, GoalState, JsonView, MdText,
    PreBox, PreFold, PreText, ResultTone, SubBlock, SubMessage, TaskCard, WorkflowCard,
};
use crate::find_highlight;
use crate::rows::{Fold, ToolRow};
use crate::text_a11y::{TextShape, list_text, titled_list_text};
use crate::tool_text::{JsonTokenType, PreviewType, elapsed_seconds, format_elapsed};

/// What a card asks its host to do (U12 / U04b open files, U08 the
/// question).
#[derive(Clone, Debug, PartialEq)]
pub enum CardAction {
    /// The path link: the Files browser.
    OpenFiles(FilesLink),
    /// "Open": the file in the user's editor.
    OpenInEditor(EditorLink),
    /// The AskUserQuestion pill: re-show the question.
    ReopenAsk { tool_use_id: String },
}

/// The plan preview's line height (`leading-7 2xl:leading-8`,
/// ToolCall.tsx:403), the replies' own: 28 px, and 32 px from a 1536 px
/// window.
pub const PLAN_LEADING: f32 = super::REPLY_LEADING;
pub const PLAN_LEADING_2XL: f32 = super::REPLY_LEADING_2XL;
/// `max-h-96 overflow-y-auto` on the plan preview and on the drafted
/// report (ToolCall.tsx:403, :413): past 24rem the box scrolls instead of
/// growing the card.
pub const PREVIEW_MAX_H: f32 = 384.;
/// The drafted report's `text-sm leading-6` (ToolCall.tsx:413).
pub const FEEDBACK_TEXT: f32 = 14.;
pub const FEEDBACK_LEADING: f32 = 24.;

/// The disconnected badge's `title` (TaskBlock.tsx).
const SUBAGENT_DISCONNECTED_TITLE: &str = "Lost the live connection to this session \u{2014} reconnecting. This subagent's progress will show again once the connection is back.";

fn sid(s: String) -> SharedString {
    SharedString::from(s)
}

/// A control's accessible name from its content, as the browser computes a
/// `<button>`'s from its text (U22e): the shown texts, space-separated,
/// skipping the absent and empty ones.
pub fn content_name<S: AsRef<str>>(parts: impl IntoIterator<Item = Option<S>>) -> String {
    let mut name = String::new();
    for part in parts.into_iter().flatten() {
        let part = part.as_ref().trim();
        if part.is_empty() {
            continue;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(part);
    }
    name
}

/// The Staged badge's `title` (ToolCall.tsx:319).
const STAGED_TITLE: &str = "Held for review — the file was not written to disk";

/// The background badge's `title` (ToolCall.tsx:329).
const DETACHED_TITLE: &str =
    "Moved to the background so your message could go first — the result arrives in a later turn";

/// The same badge on a skill that was moved (ToolCall.tsx).
const SKILL_MOVED_TITLE: &str =
    "Moved to the background — the skill keeps running and reports back when it finishes";

/// A running call's elapsed time's `title` (ToolCall.tsx:341).
const ELAPSED_TITLE: &str = "Time since this tool call started";

/// `animate-pulse` on `el`, in a box a test finds by `selector`; `id` keys
/// the animation's start. Reduced motion holds it at full opacity.
pub(super) fn pulsing<E>(el: E, id: String, selector: &'static str) -> Div
where
    E: IntoElement + 'static,
{
    div()
        .debug_selector(move || selector.into())
        .child(motion::pulse(el, sid(id)))
}

/// A `<pre>`'s scroll box (`overflow-auto scroll-thin`, `max-h-*`: ToolCall.tsx:437,
/// :455, TaskBlock.tsx:231, :263, WorkflowBlock.tsx:268, :293,
/// JsonBlock.tsx:44) around `text`
/// (its highlights the JSON's colors and the find bar's, U36c2o):
/// Chromium's breaks and `tab-size: 8` stops (U36c2i). `white-space: pre`
/// text ([`PreWrapText::no_wrap`]) keeps each line whole and the box
/// scrolls sideways: in a row flex the text's box takes its longest line's
/// width, not the box's (`{selector}-text`). `pre-wrap` text wraps at its
/// break opportunities, and a run with none that doesn't fit stays whole,
/// so the box scrolls sideways too (U06f; `{selector}-wrap` is its box).
///
/// `id` is the box's element id and `d` the box (its margin goes on the
/// frame, with `place`). The thin scrollbars' strips are `{selector}-scrollbar`
/// and `{selector}-scrollbar-x`.
fn pre_scroll(
    id: SharedString,
    d: Div,
    b: PreBox,
    text: PreWrapText,
    selector: &'static str,
    ring: impl Into<Ring>,
) -> ThinScroll {
    let d = d.max_h(px(b.max_h));
    let d = if b.wrap {
        // Not stretched (`items_start`): the text reports its widest line.
        d.flex().flex_col().items_start().child(
            div()
                .debug_selector(move || format!("{selector}-wrap"))
                .flex_none()
                .child(text),
        )
    } else {
        // Not stretched to the box's height either: GPUI scrolls by its
        // children's boxes, and a text box as tall as the `max-h` box
        // left a tall `<pre>` with nothing to scroll down.
        d.flex().items_start().child(
            div()
                .debug_selector(move || format!("{selector}-text"))
                .flex_none()
                .child(text.no_wrap()),
        )
    };
    key_scroll(
        thin_scroll(id, d).bar_selector(format!("{selector}-scrollbar")),
        ring,
    )
}

/// A section label (`text-[10px] uppercase tracking-wide text-muted`):
/// 10px text that sets no line height, so on the column's (`leading`,
/// U21p11g), as every card text below a header that sets only a size.
fn label(c: &Colors, text: &str, leading: f32) -> Div {
    let selector = format!("card-label:{text}");
    text_px(div(), 10., leading)
        .debug_selector(move || selector)
        .mb(px(4.))
        .text_color(h(c.muted))
        .child(text.to_uppercase())
}

/// A text-xs header passes its unitless 16/12 leading to smaller text.
/// Keep the fractional height through flex layout, including bordered pills.
fn header_text(size: f32) -> Div {
    let mut label = text_px(div(), size, size * 4. / 3.);
    label.text_style().fractional_line_height = Some(true);
    label
}

/// `STATUS_CHIP`'s border, background and text.
fn chip_colors(c: &Colors, tone: ChipTone) -> (Hsla, Hsla, Hsla) {
    let tint = |name: &str, text: &str| (a(step(name), 30.), a(step(name), 10.), h(step(text)));
    match tone {
        ChipTone::Pending => (h(c.border), h(c.panel_2), h(c.muted)),
        ChipTone::Sky => tint("sky-400", "sky-300"),
        ChipTone::Emerald => tint("emerald-400", "emerald-300"),
        ChipTone::Red => tint("red-400", "red-300"),
        ChipTone::Amber => tint("amber-400", "amber-300"),
    }
}

/// `key` is the card's, for the running dot's pulse.
fn chip(c: &Colors, chip: &Chip, key: &str) -> Div {
    let (border, bg, fg) = chip_colors(c, chip.tone);
    let dot = |dim: bool| {
        div()
            .size(px(6.))
            .rounded_full()
            .bg(fg)
            .when(dim, |d| d.opacity(0.4))
    };
    header_text(10.)
        .debug_selector(|| "status-chip".into())
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .px(px(6.))
        .py(px(2.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when(chip.dim, |d| d.opacity(0.6))
        .map(|d| match chip.mark {
            ChipMark::Pulse { dim: true } => d.child(dot(true)),
            ChipMark::Pulse { dim: false } => {
                d.child(pulsing(dot(false), format!("pulse-{key}"), "chip-pulse"))
            }
            ChipMark::Dot => d.child(dot(false)),
            ChipMark::Check => d.children(icon("CheckCircle2", 12., fg)),
            ChipMark::Alert => d.children(icon("AlertCircle", 12., fg)),
            ChipMark::None => d,
        })
        .child(chip.label.clone())
}

/// A tinted badge (`rounded-md border … px-1.5 py-0.5 text-[10px]`).
fn badge(name: &str, text_step: &str) -> Div {
    header_text(10.)
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(px(6.))
        .border_1()
        .border_color(a(step(name), 30.))
        .bg(a(step(name), 10.))
        .px(px(6.))
        .py(px(2.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(h(step(text_step)))
}

/// The accent-tinted pill (the agent type, the workflow name).
fn accent_pill(c: &Colors, text: impl IntoElement) -> Div {
    header_text(10.)
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .rounded(px(6.))
        .border_1()
        .border_color(a(c.accent, 30.))
        .bg(a(c.accent, 10.))
        .px(px(6.))
        .py(px(2.))
        .font_family(fonts::MONO)
        .text_color(h(c.accent))
        .child(text)
}

/// Geist's ascent and descent per em (`hhea`: 1005 and 295 of 1000 units),
/// as Chromium rounds them per size: what places an inline box's baseline.
fn geist_ascent_descent(size: f32) -> (f32, f32) {
    ((size * 1.005).round(), (size * 0.295).round())
}

/// The found list's "Show N more" `<li>` (ToolCall.tsx:565-575, U21p11e):
/// the `<li>` sets no font of its own, so its line is a strut of the
/// column's text (`--chat-text`, `chat_text` px) on the column's line height
/// (`leading`), and the 10px button, an inline-block that takes the same
/// line height, sits on the strut's baseline. Chromium puts each box's
/// baseline its rounded ascent below its top, plus half the leading left
/// over, floored; the line spans both. Returns the space above the button
/// and below it: 2px and 0 for the 14px text on 28px lines, as
/// `rust/scripts/search-found-layout.test.mjs` measures.
pub fn found_toggle_strut(chat_text: f32, leading: f32) -> (f32, f32) {
    let above = |size: f32| {
        let (ascent, descent) = geist_ascent_descent(size);
        ((leading - ascent - descent) / 2.).floor() + ascent
    };
    let (strut, button) = (above(chat_text), above(10.));
    ((strut - button).max(0.), (button - strut).max(0.))
}

/// `tabular-nums`: OpenType tabular figures.
fn tabular_nums() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

fn chevron(open: bool, size: f32, color: Hsla) -> Option<gpui_kit::component::Icon> {
    icon(
        if open { "ChevronDown" } else { "ChevronRight" },
        size,
        color,
    )
}

/// `JsonBlock`'s `TOKEN_CLASS`.
fn token_color(c: &Colors, t: JsonTokenType) -> Hsla {
    match t {
        JsonTokenType::Key => h(step("sky-300")),
        JsonTokenType::String => h(step("emerald-300")),
        JsonTokenType::Number => h(step("amber-300")),
        JsonTokenType::Boolean => h(step("purple-300")),
        JsonTokenType::Null => h(c.muted),
        JsonTokenType::Punct => a(c.foreground, 80.),
    }
}

/// A tool card's picture (`max-h` 320 px, never scaled up), or the file's
/// name where the browser draws its broken image: it couldn't be had, or its
/// bytes don't decode.
fn file_picture(loaded: Loaded, file_name: &str, c: &Colors) -> AnyElement {
    let muted = h(c.muted);
    let name = file_name.to_owned();
    let broken = move || {
        text_px(div(), 11., 16.)
            .debug_selector(|| "file-preview-broken".into())
            .p(px(8.))
            .text_color(muted)
            .child(name.clone())
            .into_any_element()
    };
    match loaded {
        Loaded::Ready(image, intrinsic) => {
            let (width, height) = picture_height(intrinsic, px(320.));
            image
                .img()
                .w(px(width))
                .h(px(height))
                .max_w_full()
                .rounded(inner_radius(px(4.), px(1.)))
                .object_fit(ObjectFit::Contain)
                .with_fallback(broken)
                .into_any_element()
        }
        Loaded::Loading(size) => place(size, px(320.)),
        Loaded::Resting(..) => div().into_any_element(),
        Loaded::Failed => broken(),
    }
}

impl TranscriptView {
    /// Runs (and records) a card's link.
    pub fn act(&mut self, action: CardAction, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = &self.on_action {
            f(&action, window, cx);
        }
        self.actions.push(action);
    }

    /// The running timer's label at the view's clock.
    pub fn elapsed_label(&self, since: Option<f64>) -> Option<String> {
        elapsed_seconds(since, true, self.clock_ms()).map(format_elapsed)
    }

    pub(super) fn tool_card(
        &mut self,
        t: &ToolRow,
        row_uuid: &str,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match &t.card {
            Card::Call(call) => self.call(call, Some(&t.id), row_uuid, row_occ, c, cx),
            Card::Task(task) => self.task(task, row_uuid, row_occ, c, cx),
            Card::Workflow(w) => self.workflow(w, row_uuid, row_occ, c, cx),
            Card::Goal(g) => goal(self, g, row_uuid, row_occ, c, cx),
        }
    }

    /// The "Show more (N KB)" / "Show less" under a folded `<pre>`.
    fn more(
        &self,
        key: &str,
        fold: PreFold,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let text = match fold {
            PreFold::Whole => return None,
            PreFold::Folded { hidden_bytes } => format!("Show more ({})", kb(hidden_bytes)),
            PreFold::Expanded => "Show less".to_owned(),
        };
        let k = key.to_owned();
        let expanded = fold == PreFold::Expanded;
        Some(
            div()
                .flex()
                .child(
                    text_px(div(), 11., 16.)
                        .id(sid(format!("more-{key}")))
                        .debug_selector(|| "card-more".into())
                        // The native fold (U00a): a button named by its text,
                        // `expanded` while the whole text shows.
                        .pressable(AxRole::Button, text.clone(), c.accent)
                        .disclosure(expanded)
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle(k.clone(), cx)))
                        .mt(px(4.))
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel_2))
                        .text_color(h(c.muted))
                        .hover(|s| s.text_color(h(c.foreground)))
                        .child({
                            let label = text.clone();
                            div()
                                .debug_selector(move || format!("card-more-label:{label}"))
                                .child(text)
                        })
                        .a11y(),
                )
                .into_any_element(),
        )
    }

    /// A `<pre>`: a scroll box laid out as `b`, then its fold button. The
    /// box holds its text's node (U22f4). `size` / `line`: its text, 12 /
    /// 16px for ToolCall's `text-xs`, 11px on the column's line height for
    /// the other cards' `text-[11px]` (U21p11g).
    #[allow(clippy::too_many_arguments)]
    fn pre(
        &mut self,
        p: &PreText,
        b: PreBox,
        size: f32,
        line: f32,
        color: Hsla,
        selector: &'static str,
        row_uuid: &str,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let scroll = text_px(div(), size, line)
            .debug_selector(move || selector.into())
            .rounded(px(4.))
            .bg(h(c.panel_2))
            .p(px(8.))
            .font_family(fonts::MONO)
            .text_color(color);
        let highlights = self.find_pre_wrap_highlights(row_uuid, &p.text, row_occ);
        let text = self
            .pre_wrap_text(&format!("pre:{}", p.key), &p.text)
            .with_highlights(highlights);
        let scroll = pre_scroll(
            sid(format!("pre-{}", p.key)),
            scroll,
            b,
            text,
            selector,
            c.accent,
        );
        div()
            .flex()
            .flex_col()
            .child(self.text_a11y(&format!("pre:{}", p.key), &p.text, TextShape::Pre, scroll))
            .children(self.more(&p.key, p.fold, c, cx))
    }

    /// [`label`] with its static text (U22f4): the DOM's text (CSS
    /// uppercases it), under `key`.
    fn section_label(&mut self, key: &str, c: &Colors, text: &str) -> AnyElement {
        let leading = self.reply_leading();
        self.text_a11y(
            &format!("{key}/label"),
            text,
            TextShape::Text,
            label(c, text, leading),
        )
    }

    /// A `<details>`'s summary line, `▸` / `▾` as the browser draws it.
    fn summary<T>(&self, d: &Details<T>, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let key = d.key.clone();
        let open = d.body.is_some();
        // `text-[10px]` on the column's line height (U21p11g).
        text_px(div(), 10., self.reply_leading())
            .id(sid(format!("details-{}", d.key)))
            .debug_selector(move || format!("details:{}", d.summary))
            // A `<summary>` (TaskBlock.tsx:227-228, 257-258,
            // WorkflowBlock.tsx:261-290): a disclosure triangle named by its
            // text (the DOM's case; CSS uppercases it), `expanded` while its
            // `<details>` is open.
            .pressable(AxRole::DisclosureTriangle, d.summary, c.accent)
            .disclosure(open)
            .flex()
            .gap(px(4.))
            .cursor_pointer()
            .text_color(h(c.muted))
            .child(if open { "▾" } else { "▸" })
            .child(d.summary.to_uppercase())
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)))
            .a11y()
            .into_any_element()
    }

    /// Markdown inside a card, folded as message text.
    #[allow(clippy::too_many_arguments)]
    fn md_section(
        &mut self,
        m: &MdText,
        text_size: f32,
        row_uuid: &str,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (cache_key, shown) = match &m.fold {
            Fold::Folded { shown, .. } => (format!("fold:{}", m.key), shown.clone()),
            _ => (m.key.clone(), m.text.clone()),
        };
        let md = if m.plain {
            self.plain_markdown(
                &cache_key,
                (&m.text, &shown),
                text_size,
                row_uuid,
                row_occ,
                c,
                cx,
            )
        } else {
            self.markdown(
                cache_key,
                &shown,
                text_size,
                (m.math, m.execute),
                row_uuid,
                row_occ,
                cx,
            )
        };
        let fold = match m.fold {
            Fold::Whole => PreFold::Whole,
            Fold::Folded { hidden_bytes, .. } => PreFold::Folded { hidden_bytes },
            Fold::Expanded => PreFold::Expanded,
        };
        div()
            .flex()
            .flex_col()
            .child(md)
            .children(self.more(&format!("fold:{}", m.key), fold, c, cx))
            .into_any_element()
    }

    /// `JsonBlock`: the colored dump, behind "N lines — click to expand"
    /// past 12 lines. The `<pre>` holds its text's node (U22f4).
    #[allow(clippy::too_many_arguments)]
    fn json(
        &mut self,
        j: &JsonView,
        b: PreBox,
        row_uuid: &str,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let foldable = j.lines > crate::cards::JSON_COLLAPSED_LINES;
        let key = j.key.clone();
        // `text-[10px]` / `text-[11px]` on the column's line height
        // (U21p11g): the fold's `<summary>` and each line of the dump.
        let leading = self.reply_leading();
        let mut out = div().flex().flex_col();
        if foldable {
            out = out.child(
                text_px(div(), 10., leading)
                    .id(sid(format!("json-fold-{}", j.key)))
                    .debug_selector(|| "json-block-fold".into())
                    // JsonBlock.tsx:58-60: the `<summary>`, `expanded` while
                    // the dump shows.
                    .pressable(
                        AxRole::DisclosureTriangle,
                        format!("{} lines — click to expand", j.lines),
                        c.accent,
                    )
                    .disclosure(!j.collapsed)
                    .cursor_pointer()
                    .text_color(h(c.muted))
                    .child(format!("{} lines — click to expand", j.lines))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)))
                    .a11y(),
            );
        }
        if let Some(tokens) = &j.tokens {
            let mut text = String::new();
            let mut runs = Vec::new();
            for (t, kind) in tokens.iter() {
                let start = text.len();
                text.push_str(t);
                runs.push((
                    start..text.len(),
                    HighlightStyle {
                        color: Some(token_color(c, *kind)),
                        ..Default::default()
                    },
                ));
            }
            let a11y_key = format!("json:{}", j.key);
            let plan = self.text_plan(&a11y_key, &text, TextShape::Pre);
            let scroll = text_px(div(), 11., leading)
                .debug_selector(|| "json-block".into())
                .rounded(px(4.))
                .bg(h(c.panel_2))
                .p(px(8.))
                .font_family(fonts::MONO)
                .text_color(a(c.foreground, 80.));
            let found = self.find_pre_wrap_highlights(row_uuid, &text, row_occ);
            let text = self
                .pre_wrap_text(&format!("json:{}", j.key), &text)
                .with_highlights(find_highlight::overlay(&runs, &found));
            let pre = pre_scroll(
                sid(format!("json-{}", j.key)),
                scroll,
                b,
                text,
                "json-block",
                c.accent,
            )
            .frame(|f| f.when(foldable, |f| f.mt(px(4.))));
            out = out
                .child(self.a11y_block(&a11y_key, pre.into_any_element(), plan))
                .children(self.more(&format!("{}/more", j.key), j.more, c, cx));
        }
        out.into_any_element()
    }

    /// `ToolCall`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn call(
        &mut self,
        t: &CallCard,
        tool_use_id: Option<&str>,
        row_uuid: &str,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = t.key.clone();
        let name = t.name.clone();
        // ToolCall.tsx:240-261: the toggle is a button named by its text
        // (the tool, "— Plan", "— <action>"); the native one also says
        // whether the card is open.
        let toggle_name = content_name([
            Some(t.title.clone()),
            t.plan_suffix.then(|| "— Plan".to_owned()),
            t.schedule_action.as_ref().map(|act| format!("— {act}")),
        ]);
        let title_styled = self.pill_find_styled_text(
            &format!("card:{}/title", t.key),
            row_uuid,
            "",
            &t.title,
            row_occ,
        );
        let toggle = div()
            .id(sid(format!("toggle-{}", t.key)))
            .debug_selector(move || format!("tool-toggle:{name}"))
            .pressable(AxRole::Button, toggle_name, c.accent)
            .disclosure(t.open)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)))
            .flex()
            .items_center()
            .gap(px(8.))
            .py(px(6.))
            .pl(px(12.))
            .min_w_0()
            .map(|d| {
                if t.path.is_some() {
                    d.flex_none()
                } else {
                    d.flex_1()
                }
            })
            .children(chevron(t.open, 14., h(c.foreground)))
            .children(icon(t.icon, 14., h(c.accent)))
            .child(
                div()
                    .font_family(fonts::MONO)
                    .whitespace_nowrap()
                    .child(title_styled),
            )
            .when(t.plan_suffix, |d| {
                d.child(header_text(10.).text_color(h(c.muted)).child("— Plan"))
            })
            .when_some(t.schedule_action.clone(), |d, act| {
                d.child(
                    header_text(10.)
                        .text_color(h(c.muted))
                        .child(format!("— {act}")),
                )
            })
            .a11y();
        let path = t.path.as_ref().map(|p| {
            // One text to the selection, cut in its middle.
            let head = StyledText::new(p.head.clone());
            let mut tail = selectable_line(sid(format!("path-text-{}", t.key)), p.tail.clone());
            if !p.head.is_empty() {
                tail = tail.after(p.head.clone(), head.layout().clone());
            }
            let row = header_text(10.)
                .id(sid(format!("path-{}", t.key)))
                .debug_selector(|| "tool-call-path".into())
                .flex()
                .flex_1()
                .min_w_0()
                .font_family(fonts::MONO)
                .text_color(h(c.muted))
                .when(!p.head.is_empty(), |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(head),
                    )
                })
                .child(div().flex_none().whitespace_nowrap().child(tail))
                .tooltip(tip(p.full.clone()));
            match &p.files {
                // ToolCall.tsx:263-273: a link named by the path it shows.
                Some(link) => {
                    let link = link.clone();
                    row.pressable(AxRole::Link, p.full.clone(), c.accent)
                        .cursor_pointer()
                        .hover(|s| s.text_color(h(c.accent)))
                        .on_click(cx.listener(move |this, ev, window, cx| {
                            if !dragged(ev, window, cx) {
                                this.act(CardAction::OpenFiles(link.clone()), window, cx)
                            }
                        }))
                        .a11y()
                        .into_any_element()
                }
                // ToolCall.tsx:277-282: a `<span>` of the path's text (U22f4).
                None => {
                    let shown = format!("{}{}", p.head, p.tail);
                    self.text_a11y(&format!("{}/path", t.key), &shown, TextShape::Text, row)
                }
            }
        });
        let answer = t.answer.map(|pill| {
            let id = tool_use_id.unwrap_or_default().to_owned();
            let pulse_key = format!("pulse-answer-{}", t.key);
            let (border, bg, fg) = if pill.live {
                (a(c.accent, 50.), a(c.accent, 15.), h(c.accent))
            } else {
                (h(c.border), h(c.panel_2), h(c.muted))
            };
            let pill_el = header_text(10.)
                .id(sid(format!("answer-{}", t.key)))
                .debug_selector(|| "tool-call-answer-pill".into())
                // ToolCall.tsx:285-300: a button named by its text, its
                // `title` the description.
                .pressable(AxRole::Button, pill.label(), c.accent)
                .aria_description(pill.title())
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .px(px(8.))
                .py(px(2.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .children(icon("MessageCircleQuestion", 12., fg))
                .child(pill.label())
                .tooltip(tip(pill.title().into()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.act(
                        CardAction::ReopenAsk {
                            tool_use_id: id.clone(),
                        },
                        window,
                        cx,
                    )
                }))
                .a11y();
            // A live ask's pill pulses (`animate-pulse`); a historic one is still.
            if pill.live {
                pulsing(pill_el, pulse_key, "tool-call-answer-pulse").into_any_element()
            } else {
                pill_el.into_any_element()
            }
        });
        let status = self.call_status(t, c, cx);
        let header = text_px(div(), 12., 16.)
            .flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .pr(px(12.))
            .text_color(h(c.foreground))
            .hover(|s| s.bg(h(c.panel_2)))
            .child(toggle)
            .children(path)
            .children(answer)
            .child(status);
        let name = t.name.clone();
        let mut card = div()
            .id(sid(format!("card-{}", t.key)))
            // A group named by the tool it shows (U22e).
            .role(AxRole::Group)
            .aria_label(t.title.clone())
            .debug_selector(move || format!("tool-call:{name}"))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .flex()
            .flex_col()
            .when(t.dim(), |d| d.opacity(0.6))
            .child(header);
        if let Some(p) = &t.preview {
            card = card.child(self.preview(p, c, cx));
        }
        // ToolCall.tsx:527-575: under the row, outside the expander like the
        // file preview above.
        if let Some(files) = t.found.as_ref().and_then(|f| f.files.as_ref()) {
            let scope = tool_use_id.unwrap_or(&t.key);
            card = card.child(self.found_files(files, scope, c, cx));
        }
        if let Some(body) = &t.body {
            card = card.child(self.call_body(&t.key, body, t.status, row_uuid, row_occ, c, cx));
        }
        card.a11y().into_any_element()
    }

    /// The header's right-hand cluster: badges, then the status. Each
    /// text is static text (ToolCall.tsx:302-380, U22f4), described by its
    /// badge's `title` (U22f4c), which is its tooltip too.
    fn call_status(&mut self, t: &CallCard, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let mut d = div().flex().items_center().gap(px(4.)).text_color(muted);
        let k = |part: &str| format!("{}/status:{part}", t.key);
        if let Some(n) = t.resource_count {
            let count = n.to_string();
            let title = format!("{n} file{} returned", if n == 1 { "" } else { "s" });
            d = d.child(
                header_text(10.)
                    .id("tool-call-resource-links-badge")
                    .debug_selector(|| "tool-call-resource-links-badge".into())
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children(icon("Paperclip", 12., muted))
                    .child(self.titled_a11y(&k("files"), &count, &title, count.clone()))
                    .tooltip(tip(title)),
            );
        }
        if t.staged {
            d = d.child(
                badge("amber-500", "amber-300")
                    .id("tool-call-staged-badge")
                    .debug_selector(|| "tool-call-staged-badge".into())
                    .children(icon("Clock", 12., h(step("amber-300"))))
                    .child(self.titled_a11y(&k("staged"), "Staged", STAGED_TITLE, "Staged"))
                    .tooltip(tip(STAGED_TITLE.into())),
            );
        }
        let moved_to_bg = t.tool_use_id.as_deref().is_some_and(|id| {
            self.skill_bg_phase(id) == crate::message_actions::SkillBgPhase::Moved
        });
        if t.detached
            || t.skill_backgrounded
            || (moved_to_bg && !matches!(t.status, CallStatus::Running { .. }))
        {
            let title = if t.detached {
                DETACHED_TITLE
            } else {
                SKILL_MOVED_TITLE
            };
            d = d.child(
                badge("sky-500", "sky-300")
                    .id("tool-call-detached-badge")
                    .debug_selector(|| "tool-call-detached-badge".into())
                    .children(icon("Clock", 12., h(step("sky-300"))))
                    .child(self.titled_a11y(
                        &k("detached"),
                        "Continuing in background",
                        title,
                        "Continuing in background",
                    ))
                    .tooltip(tip(title.into())),
            );
        }
        match t.status {
            CallStatus::Running { since, .. } => {
                if let Some(desc) = &t.progress_description {
                    let desc_text = desc.clone();
                    d = d.child(
                        header_text(10.)
                            .debug_selector(|| "tool-call-progress-description".into())
                            .max_w(px(220.))
                            .truncate()
                            .text_color(muted)
                            .child(desc_text),
                    );
                }
                if t.can_run_in_background
                    && self.acts.session.is_some()
                    && let Some(tool_use_id) = t.tool_use_id.clone()
                {
                    use crate::message_actions::SkillBgPhase;
                    let phase = self.skill_bg_phase(&tool_use_id);
                    match phase {
                        SkillBgPhase::Moved => {
                            d = d.child(
                                header_text(10.)
                                    .id(sid(format!("bg-moved-{tool_use_id}")))
                                    .role(AxRole::Label)
                                    .a11y_live(Live::Polite, "Moving to background…")
                                    .debug_selector(|| "tool-call-run-in-background-moved".into())
                                    .text_color(h(step("sky-300")))
                                    .child("Moving to background…"),
                            );
                        }
                        SkillBgPhase::Refused => {
                            let label = "This skill can't move to the background";
                            let title = "Claude Code kept this skill in the conversation. Skills stay put on third-party providers or with `background: false` in their frontmatter, and one that already finished has nothing to move.";
                            d = d.child(
                                header_text(10.)
                                    .id(sid(format!("bg-refused-{tool_use_id}")))
                                    .role(AxRole::Label)
                                    .a11y_live(Live::Polite, label)
                                    .aria_description(title)
                                    .debug_selector(|| "tool-call-run-in-background-refused".into())
                                    .text_color(h(step("amber-400")))
                                    .child(label)
                                    .tooltip(tip(title.into())),
                            );
                        }
                        SkillBgPhase::Idle | SkillBgPhase::Moving | SkillBgPhase::Failed => {
                            let moving = phase == SkillBgPhase::Moving;
                            let mut label = "Run in background";
                            if phase == SkillBgPhase::Failed {
                                label = "Try again";
                                let said = "Couldn't reach the session";
                                d = d.child(
                                    header_text(10.)
                                        .id(sid(format!("bg-failed-{tool_use_id}")))
                                        .role(AxRole::Label)
                                        .a11y_live(Live::Polite, said)
                                        .debug_selector(|| {
                                            "tool-call-run-in-background-failed".into()
                                        })
                                        .text_color(h(step("amber-400")))
                                        .child(said),
                                );
                            }
                            let id_click = tool_use_id.clone();
                            d = d.child(
                                header_text(10.)
                                    .id(sid(format!("bg-btn-{tool_use_id}")))
                                    .debug_selector(|| "tool-call-run-in-background".into())
                                    .pressable(AxRole::Button, label, c.accent)
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(h(c.border))
                                    .bg(h(c.panel_2))
                                    .px(px(8.))
                                    .py(px(2.))
                                    .text_color(muted)
                                    .when(moving, |el| el.opacity(0.6))
                                    .hover(|s| s.bg(h(c.panel)).text_color(h(c.foreground)))
                                    .children(if moving {
                                        Some(spinning_icon(
                                            "Loader2",
                                            12.,
                                            muted,
                                            sid(format!("bg-spin-{tool_use_id}")),
                                            "run-in-background-spin",
                                        ))
                                    } else {
                                        icon("MoveDownRight", 12., muted)
                                            .map(IntoElement::into_any_element)
                                    })
                                    .child(label)
                                    .tooltip(tip(
                                        "Let this skill keep running in the background while Claude carries on"
                                            .into(),
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.run_skill_in_background(id_click.clone(), cx);
                                    }))
                                    .a11y(),
                            );
                        }
                    }
                }
                if let Some(label) = self.elapsed_label(since) {
                    let sel = label.clone();
                    let text =
                        self.titled_a11y(&k("elapsed"), &label, ELAPSED_TITLE, label.clone());
                    d = d.child(
                        header_text(10.)
                            .id("tool-call-elapsed")
                            .debug_selector(move || format!("tool-call-elapsed:{sel}"))
                            .text_color(muted)
                            .child(text)
                            .tooltip(tip(ELAPSED_TITLE.into())),
                    );
                }
                let dot = div()
                    .debug_selector(|| "tool-call-running".into())
                    .size(px(8.))
                    .rounded_full()
                    .bg(h(c.accent));
                d = d.child(if t.status.pulses() {
                    pulsing(dot, format!("pulse-{}", t.key), "tool-call-pulse")
                } else {
                    // CC 2.1.302: still and dimmed while reconnecting.
                    dot.opacity(0.4)
                });
            }
            CallStatus::Ok => {
                // ToolCall.tsx:454-461 (CC 2.1.336): the count, before the
                // check, described by what it counts.
                if let Some(f) = &t.found {
                    let label = f.label.clone();
                    d = d.child(
                        header_text(10.)
                            .id(sid(format!("found-count-{}", t.key)))
                            .debug_selector(|| "tool-call-found-count".into())
                            // `tabular-nums`.
                            .font_features(tabular_nums())
                            .text_color(muted)
                            .child(
                                div()
                                    .debug_selector(move || {
                                        format!("tool-call-found-count:{label}")
                                    })
                                    .child(self.titled_a11y(
                                        &k("found"),
                                        &f.label,
                                        f.title,
                                        f.label.clone(),
                                    )),
                            )
                            .tooltip(tip(f.title.into())),
                    );
                    // SDK 0.3.354 (ToolCall.tsx:465-473): a new message cut
                    // the search short, noted after the count in 10px
                    // amber-400 (`text-[10px] text-amber-400`).
                    if let Some(note) = f.stopped {
                        let scope = t.tool_use_id.clone().unwrap_or_else(|| t.key.clone());
                        d = d.child(
                            header_text(10.)
                                .id(sid(format!("found-stopped-{}", t.key)))
                                .debug_selector(|| "tool-call-found-stopped".into())
                                .text_color(h(step("amber-400")))
                                .child(
                                    div()
                                        .debug_selector(move || {
                                            format!("tool-call-found-stopped:{scope}")
                                        })
                                        .child(self.titled_a11y(
                                            &k("found-stopped"),
                                            note,
                                            FoundCard::STOPPED_TITLE,
                                            note,
                                        )),
                                )
                                .tooltip(tip(FoundCard::STOPPED_TITLE.into())),
                        );
                    }
                }
                if let Some(outcome) = &t.fetch_outcome {
                    use claudius_client::shared::WebFetchOutcomeKind;
                    let (color, title) = match outcome.kind {
                        WebFetchOutcomeKind::Redirect => (
                            h(step("amber-400")),
                            "The site answered with a redirect that wasn't followed — the page wasn't fetched",
                        ),
                        WebFetchOutcomeKind::HttpError => (
                            h(step("red-400")),
                            "The site answered with an HTTP error — the page wasn't fetched",
                        ),
                        WebFetchOutcomeKind::NotFetched => {
                            (h(step("amber-400")), "The page wasn't fetched")
                        }
                    };
                    let label = outcome.label.clone();
                    d = d.child(
                        header_text(10.)
                            .id(sid(format!("fetch-outcome-{}", t.key)))
                            .debug_selector(|| "tool-call-fetch-outcome".into())
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_color(color)
                            .children(icon("AlertCircle", 14., color))
                            .child(self.titled_a11y(&k("fetch"), &label, title, label.clone()))
                            .tooltip(tip(title.into())),
                    );
                } else {
                    d = d.child(
                        div()
                            .debug_selector(|| "tool-call-ok".into())
                            .children(icon("CheckCircle2", 14., h(step("emerald-500")))),
                    );
                }
            }
            CallStatus::Error => {
                d = d.child(
                    div()
                        .debug_selector(|| "tool-call-error".into())
                        .children(icon("AlertCircle", 14., h(step("red-500")))),
                );
            }
            CallStatus::Interrupted(reason) => {
                let amber = h(step("amber-400"));
                d = d.child(
                    header_text(10.)
                        .id("tool-call-interrupted")
                        .debug_selector(|| "tool-call-interrupted".into())
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_color(amber)
                        .children(icon("CircleStop", 14., amber))
                        .child(self.titled_a11y(
                            &k("interrupted"),
                            reason.label(),
                            reason.title(),
                            reason.label(),
                        ))
                        .tooltip(tip(reason.title().into())),
                );
            }
            CallStatus::NotRun { rejected } => {
                let (text, title) = CallStatus::not_run_text(rejected);
                let reason = CallStatus::not_run_reason(rejected);
                d = d.child(
                    header_text(10.)
                        .id("tool-call-not-run")
                        .debug_selector(|| "tool-call-not-run".into())
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_color(muted)
                        .children(icon("MinusCircle", 14., muted))
                        .child(
                            div()
                                .debug_selector(move || {
                                    format!("tool-call-not-run:{reason}:{text}")
                                })
                                .child(self.titled_a11y(&k("not-run"), text, title, text)),
                        )
                        .tooltip(tip(title.into())),
                );
            }
        }
        d
    }

    /// `key`: the card's.
    #[allow(clippy::too_many_arguments)]
    fn call_body(
        &mut self,
        key: &str,
        body: &CallBody,
        status: CallStatus,
        row_uuid: &str,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut d = div()
            .debug_selector(|| "tool-call-body".into())
            .border_t_1()
            .border_color(h(c.border))
            .flex()
            .flex_col();
        let section = || div().px(px(12.)).py(px(8.)).flex().flex_col();
        // The body sets no line height: its `text-[10px]` texts (the
        // labels, the note, the "Open" link) are on the column's (U21p11g).
        let leading = self.reply_leading();
        d = d.child(match &body.main {
            // ToolCall.tsx:398-406 (CC 2.1.300): the plan preview follows
            // Settings → Chat size, `text-[length:var(--chat-text)]
            // leading-7 2xl:leading-8`, as the messages around it.
            // `max-h-96 overflow-y-auto scroll-thin` (:403).
            CallMain::Plan(md) => section()
                .child(self.section_label(&format!("{key}/plan"), c, "plan"))
                .child(key_scroll(
                    thin_scroll_y(
                        sid(format!("plan-preview:{}", md.key)),
                        text_px(div(), self.chat_text, self.reply_leading())
                            .debug_selector(|| "tool-call-plan-preview".into())
                            .max_h(px(PREVIEW_MAX_H))
                            .rounded(px(4.))
                            .bg(h(c.panel_2))
                            .px(px(12.))
                            .py(px(8.))
                            .child(div().debug_selector(|| "tool-call-plan-text".into()).child(
                                self.md_section(md, self.chat_text, row_uuid, row_occ, c, cx),
                            )),
                    )
                    .bar_selector("tool-call-plan-scrollbar"),
                    c.accent,
                )),
            // ToolCall.tsx:413: the drafted report stays `text-sm
            // leading-6` at every chat size.
            CallMain::Feedback(md) => section()
                .child(self.section_label(&format!("{key}/feedback"), c, "drafted report"))
                .child(key_scroll(
                    thin_scroll_y(
                        sid(format!("feedback-draft:{}", md.key)),
                        text_px(div(), FEEDBACK_TEXT, FEEDBACK_LEADING)
                            .debug_selector(|| "tool-call-feedback-draft".into())
                            .max_h(px(PREVIEW_MAX_H))
                            .rounded(px(4.))
                            .bg(h(c.panel_2))
                            .px(px(12.))
                            .py(px(8.))
                            .child(
                                div()
                                    .debug_selector(|| "tool-call-feedback-text".into())
                                    .child(self.md_section(
                                        md,
                                        FEEDBACK_TEXT,
                                        row_uuid,
                                        row_occ,
                                        c,
                                        cx,
                                    )),
                            ),
                    )
                    .bar_selector("tool-call-feedback-scrollbar"),
                    c.accent,
                ))
                .child(
                    self.text_a11y(
                        &format!("{key}/feedback-note"),
                        "Review and send this report from /feedback.",
                        TextShape::Text,
                        text_px(div(), 10., leading)
                            .debug_selector(|| "tool-call-feedback-note".into())
                            .mt(px(4.))
                            .flex()
                            .gap(px(4.))
                            .text_color(h(c.muted))
                            .child("Review and send this report from")
                            .child(div().font_family(fonts::MONO).child("/feedback"))
                            .child("."),
                    ),
                ),
            CallMain::Input {
                editor,
                text_fields,
                has_rest_json,
                json,
            } => {
                // ToolCall.tsx:611-622: a flex row, so the "Open" link (an
                // `inline-flex` box on the same line height) makes it 6px
                // taller.
                let head = text_px(div(), 10., leading)
                    .debug_selector(|| "tool-call-input-head".into())
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(h(c.muted))
                    .child(
                        self.text_a11y(
                            &format!("{key}/input/label"),
                            "input",
                            TextShape::Text,
                            div()
                                .debug_selector(|| "tool-call-input-label".into())
                                .child("INPUT"),
                        ),
                    )
                    .when_some(editor.clone(), |d, link| {
                        let title = link.title();
                        d.child(
                            text_px(div(), 10., leading)
                                .id("tool-call-open")
                                .debug_selector(|| "tool-call-open".into())
                                // ToolCall.tsx:428-434: a link named "Open",
                                // its `title` the description.
                                .pressable(AxRole::Link, "Open", c.accent)
                                .aria_description(title.clone())
                                .ml_auto()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(h(c.border))
                                .bg(h(c.panel_2))
                                .px(px(6.))
                                .py(px(2.))
                                .text_color(h(c.foreground))
                                .cursor_pointer()
                                .hover(|s| s.bg(h(c.panel)))
                                .children(icon("ExternalLink", 12., h(c.foreground)))
                                .child("Open")
                                .tooltip(tip(title))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.act(CardAction::OpenInEditor(link.clone()), window, cx)
                                }))
                                .a11y(),
                        )
                    });
                let mut sec = section().child(head);
                for (idx, field) in text_fields.iter().enumerate() {
                    let scroll_key = format!("{key}/text:{idx}");
                    let handle = self
                        .nested_scrolls
                        .entry(scroll_key.clone())
                        .or_default()
                        .clone();
                    let styled = self.find_styled_text(row_uuid, &field.text, row_occ);
                    let box_el = thin_scroll_y(
                        sid(format!("call-text-{scroll_key}")),
                        div()
                            .max_h(px(240.))
                            .p(px(8.))
                            .rounded(px(4.))
                            .bg(h(c.panel_2))
                            .font_family(fonts::MONO)
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(h(c.foreground))
                            .whitespace_normal()
                            .child(styled),
                    )
                    .handle(handle);
                    // ToolCall.tsx's field: its label `<div>`, then its
                    // `<pre>`, each text read in that order (U22f4).
                    let label_sel = format!("tool-call-field-label:{}", field.label);
                    let field_label = self.text_a11y(
                        &format!("{scroll_key}/label"),
                        &field.label,
                        TextShape::Text,
                        text_px(div(), 10., leading)
                            .debug_selector(move || label_sel)
                            .mb(px(4.))
                            .font_family(fonts::MONO)
                            .text_color(h(c.muted))
                            .child(field.label.clone()),
                    );
                    let field_text = self.text_a11y(
                        &format!("pre:{scroll_key}"),
                        &field.text,
                        TextShape::Pre,
                        box_el,
                    );
                    sec = sec.child(
                        div()
                            .debug_selector(|| "tool-call-input-text".into())
                            .mb(px(8.))
                            .flex()
                            .flex_col()
                            .child(field_label)
                            .child(field_text),
                    );
                }
                if *has_rest_json {
                    sec = sec.child(self.pre(
                        json,
                        PreBox::CALL_INPUT,
                        12.,
                        16.,
                        h(c.foreground),
                        "tool-call-input",
                        row_uuid,
                        row_occ,
                        c,
                        cx,
                    ));
                }
                sec
            }
        });
        if let Some(r) = &body.result {
            let not_run = matches!(status, CallStatus::NotRun { .. });
            let color = match r.tone {
                ResultTone::Plain => h(c.foreground),
                ResultTone::Error => h(step("red-400")),
                ResultTone::Muted => h(c.muted),
            };
            let selector = if r.tone == ResultTone::Error {
                "tool-call-result-error"
            } else {
                "tool-call-result"
            };
            let _ = not_run;
            let name = r.label;
            let result_label = self.text_a11y(
                &format!("{key}/result/label"),
                r.label,
                TextShape::Text,
                label(c, r.label, leading)
                    .debug_selector(move || format!("tool-call-result-label:{name}")),
            );
            d = d.child(
                div()
                    .px(px(12.))
                    .pb(px(8.))
                    .flex()
                    .flex_col()
                    .child(result_label)
                    .child(self.pre(
                        &r.text,
                        PreBox::CALL_RESULT,
                        12.,
                        16.,
                        color,
                        selector,
                        row_uuid,
                        row_occ,
                        c,
                        cx,
                    )),
            );
        }
        if !body.links.is_empty() {
            let mut list = div().flex().flex_col().gap(px(2.));
            for (i, l) in body.links.iter().enumerate() {
                list = list.child(
                    text_px(div(), 12., 16.)
                        .id(sid(format!("link-{i}-{}", l.uri)))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_family(fonts::MONO)
                        .text_color(h(c.muted))
                        .children(icon("Paperclip", 12., h(c.muted)))
                        .child(l.label.clone())
                        .tooltip(tip(l.title.clone())),
                );
            }
            // ToolCall.tsx:466-480: the label, then an `<ul>` (U22f4), each
            // `<li>` described by its `title` (U22f4c).
            let items = titled_list_text(
                body.links
                    .iter()
                    .map(|l| ([l.label.as_str()], Some(l.title.as_str()))),
            );
            d = d.child(
                div()
                    .debug_selector(|| "tool-call-resource-links".into())
                    .px(px(12.))
                    .pb(px(8.))
                    .child(self.section_label(&format!("{key}/files"), c, "files returned"))
                    .child(self.text_a11y(
                        &format!("{key}/files/list"),
                        &items,
                        TextShape::List { ordered: false },
                        list,
                    )),
            );
        }
        d
    }

    /// The found files' `<ul>` (ToolCall.tsx:530-575, CC 2.1.336): each
    /// file a Files link, or muted text outside the workspace; then "and N
    /// more not listed" and the "Show N more" / "Show fewer" toggle. The
    /// selectors are the TS `data-testid`s scoped by `scope` (the call's
    /// tool_use id): `tool-call-found-files:{scope}`, and
    /// `tool-call-found-file:{scope}:{i}` / `…-file-plain:{scope}:{i}`,
    /// `…-unlisted:{scope}`, `…-more:{scope}` inside it.
    fn found_files(
        &mut self,
        f: &FoundFiles,
        scope: &str,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // `space-y-0.5 border-t px-3 py-1.5`.
        let mut list = div()
            .id(sid(format!("found-files-{}", f.key)))
            .debug_selector({
                let scope = scope.to_owned();
                move || format!("tool-call-found-files:{scope}")
            })
            .role(AxRole::List)
            .aria_label(f.label.clone())
            .flex()
            .flex_col()
            .gap(px(2.))
            .border_t_1()
            .border_color(h(c.border))
            .px(px(12.))
            .py(px(6.));
        for (i, file) in f.items.iter().enumerate() {
            let title = file.title();
            // `TruncatedPath`: the directory end-ellipsed, the name whole.
            let path = |d: Div| {
                d.flex()
                    .min_w_0()
                    .when(!file.head.is_empty(), |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(file.head.clone()),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .child(file.tail.clone()),
                    )
            };
            let inner = match &file.files {
                // :541-549: a link named by the path it shows, its `title`
                // the description.
                Some(link) => {
                    let link = link.clone();
                    let sel = format!("tool-call-found-file:{scope}:{i}");
                    path(div())
                        .id(sid(format!("found-file-{i}")))
                        .debug_selector(move || sel)
                        .pressable(AxRole::Link, file.text(), c.accent)
                        .aria_description(title.clone())
                        .text_color(a(c.foreground, 85.))
                        .cursor_pointer()
                        .hover(|s| s.text_color(h(c.accent)).underline())
                        .tooltip(tip(title))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.act(CardAction::OpenFiles(link.clone()), window, cx)
                        }))
                        .a11y()
                        .into_any_element()
                }
                // :551-553: a `<span title={f}>` of the path's text (U22f4c).
                None => {
                    let sel = format!("tool-call-found-file-plain:{scope}:{i}");
                    let el = path(div())
                        .id(sid(format!("found-file-{i}")))
                        .debug_selector(move || sel)
                        .text_color(h(c.muted))
                        .tooltip(tip(title.clone()));
                    let text = file.text();
                    self.titled_a11y(&format!("{}/{i}", f.key), &text, &title, el)
                }
            };
            // `<li className="flex min-w-0 items-center font-mono text-xs">`.
            list = list.child(
                text_px(div(), 12., 16.)
                    .id(sid(format!("found-item-{i}")))
                    .role(AxRole::ListItem)
                    .flex()
                    .min_w_0()
                    .items_center()
                    .font_family(fonts::MONO)
                    .child(inner)
                    .a11y(),
            );
        }
        let leading = self.reply_leading();
        if let Some(text) = &f.unlisted {
            // :559-564: `text-[10px]`, the reply's line height.
            let sel = format!("tool-call-found-unlisted:{scope}");
            let el = text_px(div(), 10., leading)
                .debug_selector(move || sel)
                .text_color(h(c.muted))
                .child(text.clone());
            list = list.child(
                div()
                    .id("found-unlisted")
                    .role(AxRole::ListItem)
                    .child(self.text_a11y(
                        &format!("{}/unlisted", f.key),
                        text,
                        TextShape::Text,
                        el,
                    ))
                    .a11y(),
            );
        }
        if let Some(more) = f.more {
            // :565-575: a button named by its text, inline in a line of
            // the column's text.
            let label = more.label();
            let key = f.key.clone();
            let sel = format!("tool-call-found-more:{scope}");
            let (above, below) = found_toggle_strut(self.chat_text, leading);
            list = list.child(
                div()
                    .id("found-more-item")
                    .role(AxRole::ListItem)
                    .flex()
                    .pt(px(above))
                    .pb(px(below))
                    .child(
                        text_px(div(), 10., leading)
                            .id("found-more")
                            .debug_selector(move || sel)
                            .pressable(AxRole::Button, label.clone(), c.accent)
                            .text_color(h(c.muted))
                            // No `cursor-pointer`: Tailwind v4's preflight
                            // leaves a `<button>` the arrow.
                            .hover(|s| s.text_color(h(c.foreground)).underline())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)),
                            )
                            .child(label)
                            .a11y(),
                    )
                    .a11y(),
            );
        }
        list.a11y().into_any_element()
    }

    /// `FilePreview`.
    fn preview(&mut self, p: &FilePreviewCard, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let key = p.key.clone();
        // FilePreview.tsx:48-67: `text-[11px]` and its `text-[10px]` spans
        // set no line height, so the row is the column's line plus `py-1`
        // (U21p11g).
        let leading = self.reply_leading();
        let head = text_px(div(), 11., leading)
            .id(sid(format!("preview-{}", p.key)))
            .debug_selector(|| "file-preview-toggle".into())
            // FilePreview.tsx:48-67: a button named by its text (the file
            // and "preview" / "render" / "html preview"); the native one
            // also says whether it is open.
            .pressable(
                AxRole::Button,
                content_name([Some(p.file_name.as_str()), Some(p.label())]),
                c.accent,
            )
            .disclosure(p.open)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(4.))
            .rounded_t(inner_radius(px(6.), px(1.)))
            .when(!p.open, |d| d.rounded_b(inner_radius(px(6.), px(1.))))
            .hover(|s| s.bg(h(c.panel_2)))
            .children(chevron(p.open, 12., h(c.muted)))
            .children(icon(
                if p.kind == PreviewType::Image {
                    "ImageIcon"
                } else {
                    "Globe"
                },
                12.,
                h(c.accent),
            ))
            .child(
                text_px(div(), 10., leading)
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(fonts::MONO)
                    .text_color(h(c.muted))
                    .child(p.file_name.clone()),
            )
            .child(
                text_px(div(), 10., leading)
                    .ml_auto()
                    .flex_none()
                    .text_color(h(c.muted))
                    .child(p.label().to_uppercase()),
            )
            .a11y();
        let body = p.open.then(|| {
            let inner = match p.kind {
                PreviewType::Image => {
                    // `imageSrc` (FilePreview.tsx:41), through the server in
                    // every mode (GF285): the file is on its disk, and its
                    // route takes only regular files up to 10 MB.
                    let url = p.image_url();
                    let loaded = want(
                        &self.previews,
                        self.image_loader.as_ref(),
                        &cx.entity().downgrade(),
                        &url,
                        &p.key,
                        cx,
                    );
                    let picture = file_picture(loaded, &p.file_name, c);
                    let zoom_key = p.key.clone();
                    let zoom_name = p.file_name.clone();
                    div().flex().justify_center().p(px(8.)).child(
                        div()
                            .id(sid(format!("preview-zoom-{}", p.key)))
                            .debug_selector(|| "file-preview-zoom".into())
                            // FilePreview.tsx:75-87: a button named by its
                            // image's `alt`, its `title` the description; the
                            // image covers it so the ring sits outside
                            // (`focus-visible:ring-2`, :79).
                            .pressable(
                                AxRole::Button,
                                p.file_name.clone(),
                                Ring::from(c.accent).outer(),
                            )
                            .aria_description("Click to zoom")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_file_preview_lightbox(
                                    zoom_key.clone(),
                                    zoom_name.clone(),
                                    url.clone(),
                                    cx,
                                );
                                this.focus_lightbox(window, cx);
                            }))
                            .relative()
                            .max_w_full()
                            .overflow_hidden()
                            .rounded(px(4.))
                            .border_1()
                            .border_color(h(c.border))
                            // FilePreview.tsx:78.
                            .tooltip(tip("Click to zoom".to_owned()))
                            .child(
                                // FilePreview.tsx:82-86: `<img alt={fileName}>`.
                                div()
                                    .id(sid(format!("preview-image-{}", p.key)))
                                    .debug_selector(|| "file-preview-image".into())
                                    .role(AxRole::Image)
                                    .aria_label(p.file_name.clone())
                                    .max_w_full()
                                    .child(picture)
                                    .a11y(),
                            )
                            // `hover:brightness-110`, as a light veil.
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .rounded(inner_radius(px(4.), px(1.)))
                                    .hover(|d| d.bg(gpui_kit::white().opacity(0.1))),
                            )
                            .a11y(),
                    )
                }
                // The `<iframe>` (FilePreview.tsx:90-98): the page in the
                // sandboxed web view pane (U06c), made while the frame is
                // in view; under it the frame's `title` (U22f4), which
                // shows while the page is hidden.
                PreviewType::Html => {
                    let text = format!("Preview of {}", p.file_name);
                    let label = self.text_a11y(
                        &format!("{}/html", p.key),
                        &text,
                        TextShape::Text,
                        text_px(div(), 11., 16.)
                            .italic()
                            .text_color(html_frame::placeholder_color())
                            .child(text.clone()),
                    );
                    let spec = self.html_pane_spec(&p.workspace_id, &p.rel_path, &p.file_name);
                    let view = cx.entity().downgrade();
                    let gate = html_frame::remote_gate(&self.previews, &view, &p.key);
                    div()
                        .p(px(8.))
                        .child(html_frame::html_frame(&p.key, spec, gate, label, c))
                }
            };
            inner.border_t_1().border_color(h(c.border))
        });
        div()
            .debug_selector(|| "file-preview".into())
            .mx(px(12.))
            .mb(px(8.))
            .overflow_hidden()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 60.))
            .flex()
            .flex_col()
            .child(head)
            .children(body)
            .into_any_element()
    }

    /// `TaskBlock`.
    fn task(
        &mut self,
        t: &TaskCard,
        row_uuid: &str,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = t.key.clone();
        let muted = h(c.muted);
        // The counts are `hidden sm:inline`.
        let sm = self.is_sm;
        // TaskBlock.tsx:151-210: a button named by its text; the native
        // one also says whether the card is open.
        let header_name = content_name([
            Some(t.agent.clone()),
            t.title.as_ref().map(|title| match &t.activity {
                Some(act) => format!("— {title} · {act}"),
                None => format!("— {title}"),
            }),
            t.retrying.as_ref().map(|(text, _)| text.clone()),
            t.disconnected.then(|| "disconnected".to_owned()),
            Some(t.chip.label.clone()),
            t.stats.clone().filter(|_| sm),
        ]);
        let agent_styled = self.pill_find_styled_text(
            &format!("card:{}/title", t.key),
            row_uuid,
            "",
            &t.agent,
            row_occ,
        );
        let header = text_px(div(), 12., 16.)
            .id(sid(format!("task-{}", t.key)))
            .debug_selector(|| "task-toggle".into())
            .pressable(AxRole::Button, header_name, c.accent)
            .disclosure(t.open)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)))
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .hover(|s| s.bg(a(c.panel_2, 40.)))
            .children(chevron(t.open, 14., muted))
            .children(icon("Bot", 14., h(c.accent)))
            .child(accent_pill(c, agent_styled).flex_shrink(1.))
            .when_some(t.title.clone(), |d, title| {
                d.child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(muted)
                        .child(match &t.activity {
                            Some(act) => format!("— {title} · {act}"),
                            None => format!("— {title}"),
                        }),
                )
            })
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .whitespace_nowrap()
                    .when_some(t.retrying.clone(), |d, (text, title)| {
                        d.child(
                            badge("amber-500", "amber-300")
                                .id("subagent-retry-badge")
                                .debug_selector(|| "subagent-retry-badge".into())
                                .child(text)
                                .tooltip(tip(title)),
                        )
                    })
                    .when(t.disconnected, |d| {
                        d.child(
                            badge("amber-500", "amber-300")
                                .id("subagent-disconnected-badge")
                                .debug_selector(|| "subagent-disconnected-badge".into())
                                .tooltip(tip(SUBAGENT_DISCONNECTED_TITLE.into()))
                                .children(icon("WifiOff", 12., h(step("amber-300"))))
                                .child("disconnected"),
                        )
                    })
                    .child(chip(c, &t.chip, &t.key))
                    .when_some(t.stats.clone().filter(|_| sm), |d, s| {
                        d.child(header_text(10.).text_color(muted).child(s))
                    }),
            )
            .a11y();
        // TaskBlock.tsx:224-296: the body's texts set a size and no line
        // height, so each line is the column's (U21p11g).
        let leading = self.reply_leading();
        let body = t.body.as_ref().map(|body| {
            let mut d = div()
                .debug_selector(|| "task-body".into())
                .border_t_1()
                .border_color(a(c.accent, 20.))
                .px(px(12.))
                .py(px(8.))
                .flex()
                .flex_col();
            if let Some(p) = &body.prompt {
                d = d.child(div().mb(px(8.)).child(self.summary(p, c, cx)).when_some(
                    p.body.as_ref(),
                    |el, text| {
                        el.child(div().mt(px(4.)).child(self.pre(
                            text,
                            PreBox::TASK_PROMPT,
                            11.,
                            leading,
                            h(c.foreground),
                            "task-prompt",
                            row_uuid,
                            row_occ,
                            c,
                            cx,
                        )))
                    },
                ));
            }
            // TaskBlock.tsx:236-248: the error and the empty trail's note
            // are static text (U22f4).
            if let Some(err) = &body.error {
                let text = self.text_a11y(
                    &format!("{}/error", t.key),
                    err,
                    TextShape::Text,
                    err.clone(),
                );
                d = d.child(
                    text_px(div(), 11., leading)
                        .debug_selector(|| "task-error".into())
                        .mb(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(step("red-500"), 30.))
                        .bg(a(step("red-500"), 10.))
                        .px(px(8.))
                        .py(px(4.))
                        .text_color(h(step("red-300")))
                        .child(text),
                );
            }
            if let Some(note) = body.empty_note {
                d = d.child(
                    text_px(div(), 11., leading)
                        .debug_selector(|| "task-empty".into())
                        .italic()
                        .text_color(muted)
                        .child(self.text_a11y(
                            &format!("{}/empty", t.key),
                            note,
                            TextShape::Text,
                            note,
                        )),
                );
            } else {
                let mut list = div().flex().flex_col().gap(px(8.));
                for m in &body.inner {
                    list = list.child(self.sub_message(m, row_uuid, row_occ, c, cx));
                }
                d = d.child(list);
            }
            if let Some(r) = &body.returned {
                d = d.child(
                    div()
                        .mt(px(8.))
                        .debug_selector(|| "task-returned-to-parent".into())
                        .child(self.summary(r, c, cx))
                        .when_some(r.body.as_ref(), |el, ret| {
                            let color = if ret.error {
                                h(step("red-300"))
                            } else {
                                h(c.foreground)
                            };
                            let mut col = div().mt(px(4.)).flex().flex_col().child(self.pre(
                                &ret.text,
                                PreBox::TASK_RETURNED,
                                11.,
                                leading,
                                color,
                                "task-returned",
                                row_uuid,
                                row_occ,
                                c,
                                cx,
                            ));
                            // TaskBlock.tsx:271-279: each note a `<p>` (U22f4).
                            for (i, note) in ret.provenance.iter().enumerate() {
                                col = col.child(
                                    self.text_a11y(
                                        &format!("{}/provenance:{i}", t.key),
                                        note,
                                        TextShape::Para,
                                        text_px(div(), 10., leading)
                                            .debug_selector(|| "task-handback-provenance".into())
                                            .mt(px(4.))
                                            .italic()
                                            .text_color(muted)
                                            .child(note.clone()),
                                    ),
                                );
                            }
                            el.child(col)
                        }),
                );
            }
            d
        });
        let card = div()
            .id(sid(format!("card-{}", t.key)))
            // A group named by its agent (the pill "is the title",
            // TaskBlock.tsx:161-162).
            .role(AxRole::Group)
            .aria_label(t.agent.clone())
            .debug_selector(|| "task-block".into())
            .rounded(px(8.))
            .border_1()
            .border_color(a(c.accent, 30.))
            .bg(a(c.accent, 5.))
            .flex()
            .flex_col()
            .min_w_0()
            .overflow_x_hidden()
            .child(header)
            .children(body)
            .a11y()
            .into_any_element();
        if let Some(token) = self.centering_task_token(&t.tool_use_id) {
            let view = cx.entity().downgrade();
            BoundsProbe {
                child: card,
                on_bounds: Some(Box::new(move |bounds, _, cx| {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.center_task_bounds(token, bounds, cx);
                        });
                    });
                })),
            }
            .into_any_element()
        } else {
            card
        }
    }

    /// `SubMessage`.
    fn sub_message(
        &mut self,
        m: &SubMessage,
        row_uuid: &str,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = h(c.muted);
        // `text-[11px]` / `text-[10px]`: the column's line height (U21p11g).
        let leading = self.reply_leading();
        match m {
            // TaskBlock.tsx:311-314: the label and the text, static text
            // (U22f4).
            SubMessage::User { uuid, text } => {
                let styled = self.find_styled_text(row_uuid, text, row_occ);
                text_px(div(), 11., leading)
                    .debug_selector(|| "subagent-prompt".into())
                    .rounded(px(6.))
                    .bg(a(c.panel_2, 60.))
                    .px(px(8.))
                    .py(px(4.))
                    .child(
                        self.text_a11y(
                            &format!("sub:{uuid}/label"),
                            "→ subagent",
                            TextShape::Text,
                            text_px(div(), 10., leading)
                                .debug_selector(|| "subagent-prompt-label".into())
                                .mb(px(2.))
                                .text_color(muted)
                                .child("→ SUBAGENT"),
                        ),
                    )
                    .child(
                        self.text_a11y(
                            &format!("sub:{uuid}/text"),
                            text,
                            TextShape::Text,
                            div()
                                .debug_selector(|| "subagent-prompt-text".into())
                                .font_family(fonts::MONO)
                                .child(styled),
                        ),
                    )
                    .into_any_element()
            }
            SubMessage::Assistant { uuid, blocks } => {
                // `space-y-1.5` under the label's `mb-0.5`, the blocks'
                // margins collapsed (U21p11j); a trailing block's stays in
                // the message, above its `py-1`.
                let kinds: Vec<Flow> = blocks
                    .iter()
                    .map(|b| match b {
                        SubBlock::Text(_) => Flow::Text,
                        SubBlock::Thinking { .. } | SubBlock::Tool(_) => Flow::Block,
                    })
                    .collect();
                let (gaps, trailing) = block_flow::gaps(&kinds, 6., 2.);
                let mut col = div()
                    .debug_selector(|| "subagent-message-column".into())
                    .flex()
                    .flex_col()
                    .mt(px(gaps.first().copied().unwrap_or(2.)))
                    .mb(px(trailing));
                for (i, b) in blocks.iter().enumerate() {
                    if i > 0 {
                        col = col.child(
                            div()
                                .debug_selector(move || format!("trail-gap:{i}"))
                                .flex_none()
                                .h(px(gaps[i])),
                        );
                    }
                    col = col.child(match b {
                        SubBlock::Text(md) => div()
                            .text_size(px(12.))
                            .line_height(px(20.))
                            .child(self.md_section(md, 12., row_uuid, row_occ, c, cx))
                            .into_any_element(),
                        SubBlock::Thinking {
                            key,
                            label,
                            open,
                            body,
                        } => super::thinking(
                            self,
                            row_uuid,
                            key.clone(),
                            label,
                            *open,
                            body,
                            row_occ,
                            c,
                            cx,
                        ),
                        SubBlock::Tool(call) => self.call(call, None, row_uuid, row_occ, c, cx),
                    });
                }
                text_px(div(), 11., leading)
                    .debug_selector(|| "subagent-message".into())
                    .rounded(px(6.))
                    .bg(a(c.panel, 40.))
                    .px(px(8.))
                    .py(px(4.))
                    .child(
                        text_px(div(), 10., leading)
                            .debug_selector(|| "subagent-message-label".into())
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(muted)
                            .child(div().size(px(4.)).rounded_full().bg(h(c.accent)))
                            // TaskBlock.tsx:319-322 (U22f4).
                            .child(self.text_a11y(
                                &format!("sub:{uuid}/label"),
                                "Subagent",
                                TextShape::Text,
                                "Subagent",
                            )),
                    )
                    .child(col)
                    .into_any_element()
            }
        }
    }

    /// `WorkflowBlock`.
    fn workflow(
        &mut self,
        w: &WorkflowCard,
        row_uuid: &str,
        row_occ: &mut usize,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = w.key.clone();
        let muted = h(c.muted);
        // The counts are `hidden sm:inline`.
        let sm = self.is_sm;
        // WorkflowBlock.tsx:133-170: a button named by its text; the native
        // one also says whether the card is open.
        let header_name = content_name([
            Some("Workflow".to_owned()),
            Some(w.name.clone()),
            w.phases_label.clone().filter(|_| sm),
            w.size.clone().filter(|_| sm),
            Some(w.chip.label.clone()),
            w.stats.clone().filter(|_| sm),
        ]);
        let name_styled = self.pill_find_styled_text(
            &format!("card:{}/title", w.key),
            row_uuid,
            "",
            &w.name,
            row_occ,
        );
        let toggle = text_px(div(), 12., 16.)
            .id(sid(format!("workflow-{}", w.key)))
            .debug_selector(|| "workflow-toggle".into())
            .pressable(AxRole::Button, header_name, c.accent)
            .disclosure(w.open)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .hover(|s| s.bg(a(c.panel_2, 40.)))
            .children(chevron(w.open, 14., muted))
            .children(icon("Workflow", 14., h(c.accent)))
            .child(div().flex_none().text_color(muted).child("Workflow"))
            .child(accent_pill(c, name_styled).flex_shrink(1.))
            .when_some(w.phases_label.clone().filter(|_| sm), |d, l| {
                d.child(header_text(10.).flex_none().text_color(muted).child(l))
            })
            .when_some(w.size.clone().filter(|_| sm), |d, s| {
                d.child(
                    text_px(div(), 9., 12.)
                        .id("workflow-size")
                        .debug_selector(|| "workflow-size".into())
                        .flex_none()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(h(c.border))
                        .px(px(4.))
                        .text_color(muted)
                        .child(s.to_uppercase())
                        .tooltip(tip("Dynamic-workflow size guideline — change it in Settings → Model & behavior".into())),
                )
            })
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .whitespace_nowrap()
                    .child(chip(c, &w.chip, &w.key))
                    .when_some(w.stats.clone().filter(|_| sm), |d, s| {
                        d.child(header_text(10.).text_color(muted).child(s))
                    }),
            )
            .a11y();
        // The header row and the body set no line height (U21p11g): the
        // Resume `<button>` (preflight's `font: inherit`) and the body's
        // `text-[11px]` / `text-[10px]` / `text-[9px]` texts take the
        // column's, so Resume makes the header 6px taller than the toggle.
        let leading = self.reply_leading();
        let resume_btn = w.resume_draft.as_ref().map(|draft| {
            let draft_click = draft.clone();
            let aria = match &w.run_id {
                Some(id) => format!("Resume workflow run {id}"),
                None => "Resume workflow".into(),
            };
            let accent = h(c.accent);
            text_px(div(), 10., leading)
                .id(sid(format!("workflow-resume-{}", w.key)))
                .debug_selector(|| "workflow-resume".into())
                .pressable(AxRole::Button, aria, c.accent)
                .mr(px(8.))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(a(c.accent, 40.))
                .bg(a(c.accent, 10.))
                .px(px(6.))
                .py(px(2.))
                .text_color(accent)
                .hover(|s| s.bg(a(c.accent, 20.)))
                .children(icon("RotateCcw", 12., accent))
                .child("Resume")
                .tooltip(tip(
                    "Ask Claude to resume this run — agents that already finished replay from cache"
                        .into(),
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.inject_draft(draft_click.clone(), window, cx);
                }))
                .a11y()
        });
        let header = div()
            .flex()
            .min_w_0()
            .items_center()
            .child(toggle)
            .children(resume_btn);
        // WorkflowBlock.tsx:189-298: the body's texts (U22f4).
        let k = |part: &str| format!("{}/{part}", w.key);
        let body = w.body.as_ref().map(|b| {
            let mut d = text_px(div(), 11., leading)
                .debug_selector(|| "workflow-body".into())
                .border_t_1()
                .border_color(a(c.accent, 20.))
                .px(px(12.))
                .py(px(8.))
                .flex()
                .flex_col()
                .gap(px(8.));
            if let Some(desc) = &b.description {
                d = d.child(self.text_a11y(
                    &k("description"),
                    desc,
                    TextShape::Para,
                    div()
                        .debug_selector(|| "workflow-description".into())
                        .text_color(muted)
                        .child(desc.clone()),
                ));
            }
            if let Some((summary, pulse)) = &b.live_summary {
                d = d.child(
                    div()
                        .debug_selector(|| "workflow-live-summary".into())
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .bg(a(c.panel_2, 60.))
                        .px(px(8.))
                        .py(px(4.))
                        .child({
                            let dot = div()
                                .mt(px(4.))
                                .flex_none()
                                .size(px(6.))
                                .rounded_full()
                                .bg(h(c.accent));
                            // `!disconnected && "animate-pulse"`: while
                            // reconnecting the dot holds still, undimmed.
                            if *pulse {
                                pulsing(
                                    dot,
                                    format!("pulse-summary-{}", w.key),
                                    "workflow-live-pulse",
                                )
                                    .flex_none()
                                    .into_any_element()
                            } else {
                                dot.into_any_element()
                            }
                        })
                        .child(self.text_a11y(
                            &k("summary"),
                            summary,
                            TextShape::Text,
                            div().text_color(a(c.foreground, 80.)).child(summary.clone()),
                        )),
                );
            }
            if b.preparing {
                d = d.child(self.text_a11y(
                    &k("preparing"),
                    "Preparing workflow…",
                    TextShape::Para,
                    div().italic().text_color(muted).child("Preparing workflow…"),
                ));
            }
            if !b.phases.is_empty() {
                let mut ol = div().flex().flex_col().gap(px(4.));
                for (n, title, detail) in &b.phases {
                    let phase_sel = format!("workflow-phase:{n}");
                    ol = ol.child(
                        div()
                            .debug_selector(move || phase_sel)
                            .flex()
                            .gap(px(8.))
                            .child(
                                text_px(div(), 9., 12.)
                                    .mt(px(2.))
                                    .flex_none()
                                    .size(px(16.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(h(c.border))
                                    .bg(h(c.panel_2))
                                    .font_family(fonts::MONO)
                                    .text_color(muted)
                                    .child(n.to_string()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(a(c.foreground, 90.))
                                            .child(title.clone()),
                                    )
                                    .when_some(detail.clone(), |d, t| {
                                        d.child(div().text_color(muted).child(format!("\u{a0}— {t}")))
                                    }),
                            ),
                    );
                }
                // The `<ol>`: each item its number, title and detail.
                let items = list_text(b.phases.iter().map(|(n, title, detail)| {
                    [Some(n.to_string()), Some(title.clone()), detail.as_ref().map(|t| format!("\u{a0}— {t}"))]
                        .into_iter()
                        .flatten()
                }));
                let note = "Declared phases. Per-agent progress runs out-of-band — watch the rolling status above.";
                d = d.child(
                    div()
                        .child(self.section_label(&k("phases"), c, "Phases"))
                        .child(self.text_a11y(
                            &k("phases/list"),
                            &items,
                            TextShape::List { ordered: true },
                            ol,
                        ))
                        .child(self.text_a11y(
                            &k("phases/note"),
                            note,
                            TextShape::Para,
                            text_px(div(), 9., leading)
                                .debug_selector(|| "workflow-phases-note".into())
                                .mt(px(4.))
                                .text_color(a(c.muted, 70.))
                                .child(note),
                        )),
                );
            }
            if let Some(err) = &b.error {
                d = d.child(
                    div()
                        .debug_selector(|| "workflow-error".into())
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(step("red-500"), 30.))
                        .bg(a(step("red-500"), 10.))
                        .px(px(8.))
                        .py(px(4.))
                        .text_color(h(step("red-300")))
                        .child(self.text_a11y(&k("error"), err, TextShape::Text, err.clone())),
                );
            }
            if let Some(result) = &b.result {
                d = d.child(
                    div().child(self.section_label(&k("result"), c, "Result")).child(
                        text_px(div(), 11., 20.)
                            .rounded(px(4.))
                            .bg(h(c.panel_2))
                            .px(px(8.))
                            .py(px(6.))
                            .child(self.text_a11y(
                                &k("result/text"),
                                result,
                                TextShape::Text,
                                result.clone(),
                            )),
                    ),
                );
            }
            if b.run_id.is_some() || b.transcript_dir.is_some() {
                d = d.child(
                    text_px(div(), 10., leading)
                        .debug_selector(|| "workflow-run".into())
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .font_family(fonts::MONO)
                        .text_color(muted)
                        .when_some(b.run_id.clone(), |d, id| {
                            let text = format!("run: {id}");
                            d.child(self.text_a11y(
                                &k("run"),
                                &text,
                                TextShape::Text,
                                div()
                                    .id("workflow-run-id")
                                    .debug_selector(|| "workflow-run-id".into())
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(text.clone())
                                    .tooltip(tip(id)),
                            ))
                        })
                        .when_some(b.transcript_dir.clone(), |d, dir| {
                            let text = format!("transcripts: {dir}");
                            d.child(self.text_a11y(
                                &k("transcripts"),
                                &text,
                                TextShape::Text,
                                div()
                                    .id("workflow-transcripts")
                                    .debug_selector(|| "workflow-transcripts".into())
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(text.clone())
                                    .tooltip(tip(dir)),
                            ))
                        }),
                );
            }
            if let Some(args) = &b.args {
                d = d.child(
                    div().child(self.summary(args, c, cx)).when_some(args.body.as_ref(), |el, j| {
                        el.child(div().mt(px(4.)).child(self.json(
                            j,
                            PreBox::WORKFLOW_ARGS,
                            row_uuid,
                            row_occ,
                            c,
                            cx,
                        )))
                    }),
                );
            }
            if let Some(raw) = &b.raw {
                d = d.child(
                    div().child(self.summary(raw, c, cx)).when_some(raw.body.as_ref(), |el, j| {
                        el.child(div().mt(px(4.)).child(self.json(
                            j,
                            PreBox::JSON,
                            row_uuid,
                            row_occ,
                            c,
                            cx,
                        )))
                    }),
                );
            }
            if let Some(script) = &b.script {
                d = d.child(
                    div().child(self.summary(script, c, cx)).when_some(script.body.as_ref(), |el, p| {
                        el.child(div().mt(px(4.)).child(self.pre(
                            p,
                            PreBox::WORKFLOW_SCRIPT,
                            11.,
                            leading,
                            h(c.foreground),
                            "workflow-script",
                            row_uuid,
                            row_occ,
                            c,
                            cx,
                        )))
                    }),
                );
            }
            d
        });
        div()
            .id(sid(format!("card-{}", w.key)))
            // A group named as its header starts: "Workflow <name>".
            .role(AxRole::Group)
            .aria_label(format!("Workflow {}", w.name))
            .debug_selector(|| "workflow-block".into())
            .rounded(px(8.))
            .border_1()
            .border_color(a(c.accent, 30.))
            .bg(a(c.accent, 5.))
            .flex()
            .flex_col()
            .min_w_0()
            .overflow_x_hidden()
            .child(header)
            .children(body)
            .a11y()
            .into_any_element()
    }
}

/// `ProposeGoalBlock`.
fn goal(
    view: &mut TranscriptView,
    g: &GoalCard,
    row_uuid: &str,
    row_occ: &mut usize,
    c: &Colors,
    cx: &mut Context<TranscriptView>,
) -> AnyElement {
    let key = g.key.clone();
    let muted = h(c.muted);
    let (border, bg, fg) = match g.state {
        GoalState::Error => (
            a(step("red-400"), 30.),
            a(step("red-400"), 10.),
            h(step("red-300")),
        ),
        GoalState::Proposing => (
            a(step("sky-400"), 30.),
            a(step("sky-400"), 10.),
            h(step("sky-300")),
        ),
        GoalState::AwaitingApproval => (
            a(step("amber-400"), 30.),
            a(step("amber-400"), 10.),
            h(step("amber-200")),
        ),
        GoalState::GoalSet => (
            a(step("emerald-400"), 30.),
            a(step("emerald-400"), 10.),
            h(step("emerald-300")),
        ),
    };
    // ProposeGoalBlock.tsx:85-115: a button named by its text; the native
    // one also says whether the card is open.
    let header_name = content_name([
        Some("Proposed goal"),
        g.condition.as_deref(),
        Some(g.state.label()),
    ]);
    let header = text_px(div(), 12., 16.)
        .id(sid(format!("goal-{}", g.key)))
        .debug_selector(|| "propose-goal-toggle".into())
        .pressable(AxRole::Button, header_name, c.accent)
        .disclosure(g.open)
        .on_click(cx.listener(move |this, _, _, cx| this.toggle(key.clone(), cx)))
        .flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(6.))
        .hover(|s| s.bg(a(c.panel_2, 40.)))
        .children(chevron(g.open, 14., muted))
        .children(icon("Target", 14., h(c.accent)))
        .child(div().flex_none().text_color(muted).child("Proposed goal"))
        .when_some(g.condition.as_deref(), |d, cond| {
            let styled = view.find_styled_text(row_uuid, cond, row_occ);
            d.child(
                header_text(11.)
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(a(c.foreground, 80.))
                    .child(styled),
            )
        })
        .child(
            div().ml_auto().flex_none().child(
                header_text(10.)
                    .debug_selector(|| "goal-chip".into())
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .px(px(6.))
                    .py(px(2.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .when(g.state == GoalState::GoalSet, |d| {
                        d.children(icon("CheckCircle2", 12., fg))
                    })
                    .child(g.state.label()),
            ),
        )
        .a11y();
    // ProposeGoalBlock.tsx:115-139: the body's texts (U22f4), on the
    // column's line height (U21p11g).
    let k = |part: &str| format!("{}/{part}", g.key);
    let leading = view.reply_leading();
    let body = g.body.as_ref().map(|b| {
        text_px(div(), 11., leading)
            .debug_selector(|| "propose-goal-body".into())
            .border_t_1()
            .border_color(a(c.accent, 20.))
            .px(px(12.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .child(view.section_label(&k("condition"), c, "Completion condition"))
                    .child(match &b.condition {
                        Some(cond) => {
                            let styled = view.find_styled_text(row_uuid, cond, row_occ);
                            view.text_a11y(
                                &k("condition/text"),
                                cond,
                                TextShape::Text,
                                text_px(div(), 11., 20.)
                                    .debug_selector(|| "goal-condition".into())
                                    .rounded(px(4.))
                                    .bg(h(c.panel_2))
                                    .px(px(8.))
                                    .py(px(6.))
                                    .text_color(a(c.foreground, 90.))
                                    .child(styled),
                            )
                        }
                        None => view.text_a11y(
                            &k("condition/text"),
                            "Proposing a goal…",
                            TextShape::Para,
                            div()
                                .debug_selector(|| "goal-proposing".into())
                                .italic()
                                .text_color(muted)
                                .child("Proposing a goal…"),
                        ),
                    }),
            )
            .child(
                view.text_a11y(
                    &k("note"),
                    b.note,
                    TextShape::Para,
                    text_px(div(), 10., leading)
                        .debug_selector(|| "goal-note".into())
                        .text_color(a(c.muted, 80.))
                        .child(b.note),
                ),
            )
    });
    div()
        .id(sid(format!("card-{}", g.key)))
        // A group named as its header starts.
        .role(AxRole::Group)
        .aria_label("Proposed goal")
        .debug_selector(|| "propose-goal-block".into())
        .rounded(px(8.))
        .border_1()
        .border_color(a(c.accent, 30.))
        .bg(a(c.accent, 5.))
        .flex()
        .flex_col()
        .child(header)
        .children(body)
        .a11y()
        .into_any_element()
}

type BoundsCallback = Box<dyn FnOnce(Bounds<Pixels>, &mut Window, &mut App)>;

/// Transparent element wrapper that reports its child's laid-out window
/// bounds during prepaint (U28a1: centering an opened Task card inside a
/// variable-height row).
struct BoundsProbe {
    child: AnyElement,
    on_bounds: Option<BoundsCallback>,
}

impl IntoElement for BoundsProbe {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for BoundsProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
        if let Some(on_bounds) = self.on_bounds.take() {
            on_bounds(bounds, window, cx);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
