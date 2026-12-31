//! [`ContextOverlayView`]: `ContextOverlay.tsx` on screen, in the
//! [`Overlay`] frame (760 wide): loading, the error, or the exceeded
//! banner (one paragraph of styled text, [`banner_spans`]), the header
//! line, the stacked bar and the sections, with the TS's `title` tooltips
//! (the bar's segments and free space, the custom agents' and skills' rows,
//! the "unused 7d" badge, the skills' plugin name).
//!
//! Not drawn: the free space's diagonal stripes (a flat fill), and the
//! `gridRows` mosaic (off in the TS too, `RENDER_GRID = false`) with its
//! cells' tooltips.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use claudius_gpui_theme::{ThemeName, fonts};
use claudius_theme::Rgba;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, FocusHandle, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, TextLayout, Window, div, px,
    relative,
};

use super::OverlayEvent;
use super::frame::{Overlay, caps};
use super::style::{Colors, a, h, icon, step, tagged, tooltip};
use crate::context::{
    BannerRun, ContextData, ContextModel, ContextRowKind, MCP_INSTRUCTIONS_NOTE, SKILLS_NOTE,
    SKILLS_NOTE_WEEKLY, TITLE, UNUSED_TITLE, WIDTH, classify_context_category, fmt_tokens,
    mcp_tool_label, paint,
};
use crate::data::OverlayData;
use crate::frame::FrameProps;

/// Tailwind's `sm` breakpoint: the categories in two columns from here.
const SM: f32 = 640.;

/// `opacity-80`, as a highlight's `fade_out` (the color's alpha × 0.8).
pub const DIM_FADE: f32 = 0.2;

/// The exceeded banner's paragraph as one `StyledText` takes it: the text,
/// a highlight per run (`font-medium` → weight 500, `opacity-80` →
/// [`DIM_FADE`]) and the `font-mono` runs' family. The size and the color
/// are the banner's, inherited.
#[derive(Clone, Debug, PartialEq)]
pub struct BannerSpans {
    pub text: String,
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
    pub families: Vec<(Range<usize>, SharedString)>,
}

/// [`BannerSpans`] of the banner's runs.
pub fn banner_spans(runs: &[BannerRun]) -> BannerSpans {
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut families = Vec::new();
    for r in runs {
        let range = text.len()..text.len() + r.text.len();
        text.push_str(&r.text);
        highlights.push((
            range.clone(),
            HighlightStyle {
                font_weight: r.medium.then_some(FontWeight::MEDIUM),
                fade_out: r.dim.then_some(DIM_FADE),
                ..Default::default()
            },
        ));
        if r.mono {
            families.push((range, SharedString::new_static(fonts::MONO)));
        }
    }
    BannerSpans {
        text,
        highlights,
        families,
    }
}

/// The exceeded banner's text, `text-red-100 light-theme:text-red-800`
/// (ContextOverlay.tsx:199, U12j1): the 800 step on the light themes, the
/// palettes [`Colors::dark`] leaves out.
pub fn exceeded_text(c: &Colors) -> Rgba {
    step(if c.dark { "red-100" } else { "red-800" })
}

pub struct ContextOverlayView {
    model: ContextModel,
    colors: Colors,
    focus: FocusHandle,
    /// The exceeded banner's text layout, from the last render.
    exceeded: Option<TextLayout>,
}

impl EventEmitter<OverlayEvent> for ContextOverlayView {}

impl ContextOverlayView {
    /// The overlay over `session_id`'s context: it fetches at once; without
    /// a session (or data) it stays loading, as the TS does.
    pub fn new(
        session_id: Option<String>,
        data: Option<Arc<dyn OverlayData>>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        if let (Some(sid), Some(data)) = (session_id, data) {
            let fut = data.context(&sid);
            cx.spawn(async move |this, cx| {
                let r = fut.await;
                this.update(cx, |v, cx| {
                    v.model.settle(r);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        ContextOverlayView {
            model: ContextModel::new(),
            colors: Colors::of(theme),
            focus: cx.focus_handle(),
            exceeded: None,
        }
    }

    /// There is nothing to load, and why.
    pub fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.model.settle(Err(error));
        cx.notify();
    }

    pub fn model(&self) -> &ContextModel {
        &self.model
    }

    /// The exceeded banner's paragraph as last laid out (`None` without
    /// the banner).
    pub fn exceeded_layout(&self) -> Option<TextLayout> {
        self.exceeded.clone()
    }

    pub fn focus(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn colors(&self) -> Colors {
        self.colors
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        let colors = Colors::of(theme);
        if colors != self.colors {
            self.colors = colors;
            cx.notify();
        }
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(OverlayEvent::Close);
    }

    fn row(&self, sel: impl Into<String>) -> gpui_kit::Div {
        let sel: String = sel.into();
        div()
            .debug_selector(move || sel)
            .flex()
            .items_baseline()
            .justify_between()
            .gap(px(8.))
            .rounded(px(6.))
            .bg(a(self.colors.panel_2, 40.))
            .px(px(8.))
            .py(px(4.))
    }

    fn name_cell(&self, text: String) -> gpui_kit::Div {
        div()
            .min_w_0()
            .truncate()
            .font_family(fonts::MONO)
            .child(text)
    }

    fn meta_cell(&self, text: String) -> gpui_kit::Div {
        div()
            .flex_none()
            .text_color(h(self.colors.muted))
            .child(text)
    }

    fn section(
        &self,
        sel: &'static str,
        title: String,
        note: Option<String>,
        rows: Vec<AnyElement>,
    ) -> AnyElement {
        let c = self.colors;
        div()
            .debug_selector(move || sel.into())
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(px(8.))
                    .text_size(px(10.))
                    .line_height(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(h(c.muted))
                    .child(caps(&title)),
            )
            .when_some(note, |d, n| {
                d.child(
                    div()
                        .mb(px(8.))
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(h(c.muted))
                        .child(n),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .children(rows),
            )
            .into_any_element()
    }

    /// The banner: the icon, then the paragraph as one `StyledText`, so it
    /// wraps as the TS's inline `<span>`s do.
    fn exceeded(&self, d: &ContextData) -> Option<(AnyElement, TextLayout)> {
        let spans = banner_spans(&d.exceeded_runs()?);
        let text = StyledText::new(spans.text)
            .with_highlights(spans.highlights)
            .with_font_family_overrides(spans.families);
        let layout = text.layout().clone();
        Some((
            div()
                .debug_selector(|| "context-overlay-exceeded".into())
                .flex()
                .items_start()
                .gap(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(a(step("red-500"), 40.))
                .bg(a(step("red-500"), 10.))
                .px(px(12.))
                .py(px(8.))
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(h(exceeded_text(&self.colors)))
                .children(
                    icon("AlertTriangle", 16., h(step("red-400")))
                        .map(|i| i.flex_none().mt(px(2.))),
                )
                .child(
                    div()
                        .debug_selector(|| "context-overlay-exceeded-text".into())
                        .flex_1()
                        .min_w_0()
                        .child(text),
                )
                .into_any_element(),
            layout,
        ))
    }

    fn bar(&self, d: &ContextData) -> AnyElement {
        let c = self.colors;
        let bar = d.bar();
        let segments = bar.segments.iter().enumerate().map(|(ix, s)| {
            let key = format!("context-bar-segment-{}", s.key);
            div()
                .id(("context-bar-segment", ix))
                .debug_selector(move || key)
                .h_full()
                .flex_none()
                .w(relative(s.share as f32))
                .bg(h(paint(&s.color, &s.name)))
                .tooltip(tooltip(s.title.clone()))
        });
        let free_title = bar.free_title.clone();
        let buffer_title = bar.buffer_title.clone();
        let buffer_share = bar.buffer_share;
        div()
            .debug_selector(|| "context-bar".into())
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel, 40.))
            .p(px(16.))
            .child(
                div()
                    .debug_selector(|| "context-bar-track".into())
                    .flex()
                    .h(px(48.))
                    .w_full()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .bg(a(c.panel_2, 40.))
                    .children(segments)
                    .when(bar.free, |d| {
                        d.child(
                            tagged("context-bar-free")
                                .h_full()
                                .flex_1()
                                .bg(gpui_kit::white().opacity(if c.dark { 0.02 } else { 0. }))
                                .tooltip(tooltip(free_title)),
                        )
                    })
                    .when(buffer_share > 0., |d| {
                        d.child(
                            tagged("context-bar-buffer")
                                .h_full()
                                .flex_none()
                                .w(relative(buffer_share as f32))
                                .border_l_1()
                                .border_color(h(c.border))
                                .bg(a(c.muted, 25.))
                                .when_some(buffer_title, |d, t| d.tooltip(tooltip(t))),
                        )
                    }),
            )
            .child(
                div()
                    .mt(px(8.))
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .text_size(px(10.))
                    .line_height(px(14.))
                    .text_color(h(c.muted))
                    .child(
                        div()
                            .debug_selector(|| "context-bar-used".into())
                            .flex()
                            .child(
                                div()
                                    .font_family(fonts::MONO)
                                    .text_color(h(c.foreground))
                                    .child(bar.used_pct),
                            )
                            .child(bar.used_line),
                    )
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .when_some(bar.buffer_line, |d, line| {
                                d.child(
                                    div()
                                        .debug_selector(|| "context-bar-buffer-label".into())
                                        .child(line),
                                )
                            })
                            .child(
                                div()
                                    .debug_selector(|| "context-bar-free-line".into())
                                    .child(bar.free_line),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The data's body, and the exceeded banner's text layout.
    fn data(&self, d: &ContextData, two: bool) -> (AnyElement, Option<TextLayout>) {
        let c = self.colors;
        let (used, rest) = d.header_used();
        let header = div()
            .mb(px(8.))
            .flex()
            .items_baseline()
            .justify_between()
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(h(c.muted))
            .child(
                div()
                    .debug_selector(|| "context-header".into())
                    .flex()
                    .items_baseline()
                    .child(
                        div()
                            .font_family(fonts::MONO)
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(h(c.foreground))
                            .child(used),
                    )
                    .child(rest),
            )
            .child(
                div()
                    .debug_selector(|| "context-raw-cap".into())
                    .child(d.raw_cap()),
            );
        let categories = d.categories.iter().map(|cat| {
            let kind = classify_context_category(cat);
            let swatch = if kind == ContextRowKind::Buffer {
                div()
                    .flex_none()
                    .size(px(8.))
                    .rounded(px(2.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(a(c.muted, 35.))
            } else {
                div()
                    .flex_none()
                    .size(px(8.))
                    .rounded(px(2.))
                    .bg(h(paint(&cat.css_color(), &cat.name)))
            };
            div()
                .debug_selector({
                    let key = format!(
                        "context-category-row-{}",
                        cat.id.clone().unwrap_or_else(|| cat.name.clone())
                    );
                    move || key
                })
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .bg(a(c.panel_2, 40.))
                .px(px(8.))
                .py(px(4.))
                .child(swatch)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(kind != ContextRowKind::Used, |d| d.text_color(h(c.muted)))
                        .child(cat.name.clone()),
                )
                .when_some(kind.badge_label(), |d, badge| {
                    d.child(
                        div()
                            .debug_selector(|| "context-category-kind".into())
                            .flex_none()
                            .rounded(px(4.))
                            .bg(h(c.panel_2))
                            .px(px(4.))
                            .text_size(px(9.))
                            .line_height(px(12.))
                            .text_color(h(c.muted))
                            .child(caps(badge)),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .font_family(fonts::MONO)
                        .text_color(h(c.muted))
                        .child(fmt_tokens(cat.tokens)),
                )
                .into_any_element()
        });
        let categories = div()
            .debug_selector(|| "context-categories".into())
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(px(8.))
                    .text_size(px(10.))
                    .line_height(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(h(c.muted))
                    .child("CATEGORIES"),
            )
            .child(
                div()
                    .grid()
                    .grid_cols(if two { 2 } else { 1 })
                    .gap(px(4.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .children(categories),
            )
            .into_any_element();
        let mut sections = vec![categories];
        if !d.memory_files.is_empty() {
            let rows = d
                .memory_files
                .iter()
                .map(|f| {
                    self.row("context-memory-row")
                        .child(self.name_cell(f.path.clone()))
                        .child(self.meta_cell(format!(
                            "{} \u{b7} {}",
                            f.kind,
                            fmt_tokens(f.tokens)
                        )))
                        .into_any_element()
                })
                .collect();
            sections.push(self.section(
                "context-memory",
                format!("Memory files ({})", d.memory_files.len()),
                None,
                rows,
            ));
        }
        if !d.mcp_tools.is_empty() {
            let rows = d
                .mcp_tools
                .iter()
                .map(|t| {
                    let state = mcp_tool_label(t, &d.categories);
                    self.row("context-mcp-tool-row")
                        .child(self.name_cell(format!("{}.{}", t.server_name, t.name)))
                        .child(self.meta_cell(format!("{state} \u{b7} {}", fmt_tokens(t.tokens))))
                        .into_any_element()
                })
                .collect();
            sections.push(self.section(
                "context-mcp-tools",
                format!("MCP tools ({})", d.mcp_tools.len()),
                None,
                rows,
            ));
        }
        if !d.mcp_instructions.is_empty() {
            let rows = d
                .sorted_mcp_instructions()
                .into_iter()
                .map(|m| {
                    self.row("mcp-instructions-row")
                        .child(self.name_cell(m.server_name))
                        .child(self.meta_cell(format!("~{}", fmt_tokens(m.tokens))))
                        .into_any_element()
                })
                .collect();
            sections.push(self.section(
                "mcp-instructions-list",
                format!("MCP server instructions ({})", d.mcp_instructions.len()),
                Some(MCP_INSTRUCTIONS_NOTE.into()),
                rows,
            ));
        }
        if !d.agents.is_empty() {
            let rows = d
                .sorted_agents()
                .into_iter()
                .enumerate()
                .map(|(ix, ag)| {
                    let plugin = ag
                        .plugin_id
                        .as_ref()
                        .map(|p| format!(" ({p})"))
                        .unwrap_or_default();
                    self.row(format!("agent-cost-row-{}", ag.agent_type))
                        .id(("agent-cost-row", ix))
                        // `title={a.path}`: none without a path (or an
                        // empty one).
                        .when_some(ag.path.filter(|p| !p.is_empty()), |d, p| {
                            d.tooltip(tooltip(p))
                        })
                        .child(self.name_cell(ag.agent_type))
                        .child(self.meta_cell(format!(
                            "{}{plugin} \u{b7} {}",
                            ag.source,
                            fmt_tokens(ag.tokens)
                        )))
                        .into_any_element()
                })
                .collect();
            sections.push(self.section(
                "agent-cost-list",
                format!("Custom agents ({})", d.agents.len()),
                None,
                rows,
            ));
        }
        if let Some((heading, rows)) = d.skills_section() {
            let mut note = SKILLS_NOTE.to_owned();
            if d.has_weekly() {
                note.push_str(SKILLS_NOTE_WEEKLY);
            }
            let rows = rows
                .into_iter()
                .enumerate()
                .map(|(ix, r)| {
                    let s = r.skill;
                    // `{s.pluginName && <span title={s.pluginId}> (…)</span>}`.
                    let plugin = s.plugin_name.as_ref().filter(|p| !p.is_empty()).map(|p| {
                        div()
                            .id(("skill-plugin-name", ix))
                            .debug_selector({
                                let sel = format!("skill-plugin-name-{}", s.name);
                                move || sel
                            })
                            .child(format!(" ({p})"))
                            .when_some(s.plugin_id.clone().filter(|i| !i.is_empty()), |d, i| {
                                d.tooltip(tooltip(i))
                            })
                    });
                    let meta = div()
                        .flex()
                        .flex_none()
                        .text_color(h(c.muted))
                        .child(s.source.clone())
                        .children(plugin)
                        .child(format!(" \u{b7} {}", fmt_tokens(s.tokens)));
                    self.row(format!("skill-cost-row-{}", s.name))
                        .id(("skill-cost-row", ix))
                        .when_some(s.path.clone().filter(|p| !p.is_empty()), |d, p| {
                            d.tooltip(tooltip(p))
                        })
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .items_center()
                                .gap(px(6.))
                                .child(self.name_cell(format!("/{}", s.name)))
                                .when(r.unused, |d| {
                                    d.child(
                                        div()
                                            .id(("skill-unused-badge", ix))
                                            .debug_selector(|| "skill-unused-badge".into())
                                            .flex_none()
                                            .rounded(px(4.))
                                            .bg(a(step("amber-500"), 15.))
                                            .px(px(4.))
                                            .text_size(px(9.))
                                            .line_height(px(12.))
                                            .text_color(h(step("amber-400")))
                                            .tooltip(tooltip(UNUSED_TITLE))
                                            .child("UNUSED 7D"),
                                    )
                                }),
                        )
                        .child(meta)
                        .into_any_element()
                })
                .collect();
            sections.push(self.section("skill-cost-list", heading, Some(note), rows));
        }
        if !d.deferred_builtin_tools.is_empty() {
            let rows = d
                .deferred_builtin_tools
                .iter()
                .map(|t| {
                    let state = if t.is_loaded { "loaded" } else { "deferred" };
                    self.row("context-deferred-row")
                        .child(self.name_cell(t.name.clone()))
                        .child(self.meta_cell(format!("{state} \u{b7} {}", fmt_tokens(t.tokens))))
                        .into_any_element()
                })
                .collect();
            sections.push(self.section(
                "context-deferred",
                "Deferred built-in tools".into(),
                None,
                rows,
            ));
        }
        let (banner, layout) = self.exceeded(d).unzip();
        let body = div()
            .debug_selector(|| "context-overlay-data".into())
            .flex()
            .flex_col()
            .gap(px(20.))
            .px(px(16.))
            .py(px(16.))
            .children(banner)
            .child(div().child(header).child(self.bar(d)))
            .children(sections)
            .into_any_element();
        (body, layout)
    }
}

/// `px-4 py-6 text-center text-sm`.
pub(crate) fn notice(sel: &'static str, text: SharedString, color: gpui_kit::Hsla) -> AnyElement {
    div()
        .debug_selector(move || sel.into())
        .flex()
        .justify_center()
        .px(px(16.))
        .py(px(24.))
        .text_size(px(14.))
        .line_height(px(20.))
        .text_color(color)
        .child(text)
        .into_any_element()
}

impl Render for ContextOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let two = f32::from(window.viewport_size().width) >= SM;
        let (data, layout) = match &self.model.data {
            Some(d) => {
                let (body, layout) = self.data(d, two);
                (Some(body), layout)
            }
            None => (None, None),
        };
        self.exceeded = layout;
        let m = &self.model;
        let body = tagged("context-overlay-content")
            .flex()
            .flex_col()
            .when(m.loading, |d| {
                d.child(notice(
                    "context-overlay-loading",
                    "Loading\u{2026}".into(),
                    h(c.muted),
                ))
            })
            .when_some(m.error.clone(), |d, e| {
                d.child(notice(
                    "context-overlay-error",
                    e.into(),
                    h(step("red-400")),
                ))
            })
            .children(data);
        let this = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            this.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new(
            "context-overlay",
            FrameProps::with_width(WIDTH),
            c,
            on_close,
        )
        .title(TITLE)
        .subtitle(m.subtitle())
        .track_focus(&self.focus)
        .child(body)
        .render(window, cx)
    }
}
