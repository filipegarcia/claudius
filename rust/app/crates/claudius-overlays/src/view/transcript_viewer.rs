//! [`TranscriptViewerOverlayView`]: modal overlay viewer over a session's
//! transcript (`components/sessions/TranscriptViewer.tsx`, U10b2), inside the
//! shared [`Overlay`] frame (880 wide, 82vh).
//!
//! Renders user bubbles, Claude replies (text, collapsible thinking & tool_use
//! blocks), compaction dividers (with collapsible summary), and system rows,
//! with filter, role tabs, Pretty / Raw toggle, Copy, and Export controls.

use std::rc::Rc;

use claudius_a11y::{A11yExt as _, ListRows, Pressable as _, Role, rows};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, ListAlignment, ListState, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    list, px,
};

use super::frame::Overlay;
use super::style::{Colors, a, h, icon, tagged};
use crate::frame::FrameProps;
use crate::transcript_viewer::{
    COMPACTION_LABEL, FILTER_PLACEHOLDER, MAX_HEIGHT_VH, RoleFilter, TITLE, TranscriptBlock,
    TranscriptRow, TranscriptViewerModel, WIDTH,
};

/// Accessible label of the filter input.
pub const FILTER_LABEL: &str = "Filter transcript";

/// Events emitted by [`TranscriptViewerOverlayView`] to its host (`Shell`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptViewerEvent {
    Close,
    Copy(String),
    Export { filename: String, content: String },
}

pub struct TranscriptViewerOverlayView {
    model: TranscriptViewerModel,
    colors: Colors,
    input: Entity<InputState>,
    /// The rows the filters leave.
    shown: Vec<usize>,
    /// Their place when there are too many to build them all in each draw
    /// (GF886).
    list: ListRows,
    raw: SharedString,
    _subs: Vec<Subscription>,
}

impl EventEmitter<TranscriptViewerEvent> for TranscriptViewerOverlayView {}

impl TranscriptViewerOverlayView {
    pub fn new(
        model: TranscriptViewerModel,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(FILTER_PLACEHOLDER));
        let sub = cx.subscribe(&input, |this: &mut Self, input, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let q = input.read(cx).value().to_string();
                this.model.set_query(q);
                this.filter(cx);
                cx.notify();
            }
        });
        let focus = input.focus_handle(cx);
        window.focus(&focus, cx);
        let mut this = Self {
            raw: model.raw_json().to_owned().into(),
            model,
            colors: Colors::of(theme),
            input,
            shown: Vec::new(),
            list: ListRows::new(ListState::new(0, ListAlignment::Top, px(600.))),
            _subs: vec![sub],
        };
        this.filter(cx);
        this
    }

    fn filter(&mut self, cx: &App) {
        let shown = self.model.filtered_rows();
        self.shown = shown.into_iter().map(|(i, _)| i).collect();
        self.list.reset(self.shown.len(), cx);
    }

    pub fn model(&self) -> &TranscriptViewerModel {
        &self.model
    }

    pub fn colors(&self) -> Colors {
        self.colors
    }

    pub fn focus(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        let colors = Colors::of(theme);
        if colors != self.colors {
            self.colors = colors;
            cx.notify();
        }
    }

    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |s, cx| s.set_value(query.to_owned(), window, cx));
        self.model.set_query(query);
        self.filter(cx);
        cx.notify();
    }

    pub fn set_role_filter(&mut self, filter: RoleFilter, cx: &mut Context<Self>) {
        self.model.set_role_filter(filter);
        self.filter(cx);
        cx.notify();
    }

    pub fn toggle_raw(&mut self, cx: &mut Context<Self>) {
        self.model.toggle_raw();
        cx.notify();
    }

    pub fn toggle_expanded(&mut self, key: &str, cx: &mut Context<Self>) {
        self.model.toggle_expanded(key);
        self.list.remeasure();
        cx.notify();
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.model.plain_text_export();
        self.model.set_copied(true);
        cx.emit(TranscriptViewerEvent::Copy(text));
        cx.notify();
    }

    pub fn export(&mut self, cx: &mut Context<Self>) {
        let filename = self.model.export_filename();
        let content = if self.model.raw_json().is_empty() {
            self.model.plain_text_export()
        } else {
            self.model.raw_json().to_owned()
        };
        cx.emit(TranscriptViewerEvent::Export { filename, content });
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(TranscriptViewerEvent::Close);
    }

    /// Item `ix` of the list, with the column's padding and gap.
    fn item(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let item = div()
            .px(px(16.))
            .pt(px(14.))
            .when(ix + 1 == self.shown.len(), |d| d.pb(px(14.)))
            .children(self.shown.get(ix).map(|i| self.render_row(*i, cx)));
        self.list.row(ix, item).into_any_element()
    }

    fn render_row(&self, idx: usize, cx: &mut Context<Self>) -> AnyElement {
        rows::count(1);
        let c = self.colors;
        match &self.model.rows()[idx] {
            TranscriptRow::Compaction {
                uuid,
                stats,
                summary,
            } => {
                let key = format!("compact:{idx}:{uuid}");
                let open = self.model.is_expanded(&key);
                let mut label = COMPACTION_LABEL.to_owned();
                if let Some(st) = stats {
                    label.push_str(" \u{00b7} ");
                    label.push_str(st);
                }
                div()
                    .debug_selector(|| "transcript-viewer-compaction".into())
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .py(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().h(px(1.)).bg(h(c.border)))
                            .child(div().text_size(px(11.)).text_color(h(c.muted)).child(label))
                            .when_some(summary.as_ref(), |d, _| {
                                let k = key.clone();
                                let btn_label = if open { "Hide summary" } else { "Show summary" };
                                let sel = format!("transcript-viewer-compact-toggle-{idx}");
                                let id: SharedString = sel.clone().into();
                                d.child(
                                    div()
                                        .id(id)
                                        .debug_selector(move || sel)
                                        .pressable(Role::Button, btn_label, c.foreground)
                                        .aria_expanded(open)
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(h(c.border))
                                        .text_size(px(10.))
                                        .text_color(h(c.muted))
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(h(c.foreground)))
                                        .child(btn_label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_expanded(&k, cx);
                                        }))
                                        .a11y(),
                                )
                            })
                            .child(div().flex_1().h(px(1.)).bg(h(c.border))),
                    )
                    .when(open, |d| {
                        d.children(summary.as_ref().map(|s| {
                            div()
                                .rounded(px(6.))
                                .border_1()
                                .border_color(h(c.border))
                                .bg(h(c.panel_2))
                                .px(px(10.))
                                .py(px(8.))
                                .text_size(px(11.))
                                .text_color(h(c.muted))
                                .child(s.clone())
                        }))
                    })
                    .into_any_element()
            }
            TranscriptRow::System { text, .. } => div()
                .debug_selector(|| "transcript-viewer-system".into())
                .text_size(px(11.))
                .text_color(a(c.muted, 70.))
                .child(text.clone())
                .into_any_element(),
            TranscriptRow::User { text, .. } => div()
                .debug_selector(|| "transcript-viewer-user".into())
                .w_full()
                .flex()
                .justify_end()
                .child(
                    div()
                        .max_w(px(620.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel_2))
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(13.))
                        .text_color(h(c.foreground))
                        .child(text.clone()),
                )
                .into_any_element(),
            TranscriptRow::Assistant { uuid, blocks } => {
                let mut block_els = Vec::with_capacity(blocks.len());
                for (bi, b) in blocks.iter().enumerate() {
                    match b {
                        TranscriptBlock::Text(t) => {
                            block_els.push(
                                div()
                                    .text_size(px(13.))
                                    .text_color(h(c.foreground))
                                    .child(t.clone())
                                    .into_any_element(),
                            );
                        }
                        TranscriptBlock::Thinking(t) => {
                            let key = format!("thinking:{idx}:{uuid}:{bi}");
                            let open = self.model.is_expanded(&key);
                            let k = key.clone();
                            let sel = format!("transcript-viewer-thinking-{idx}-{bi}");
                            let id: SharedString = sel.clone().into();
                            block_els.push(
                                div()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(h(c.border))
                                    .bg(a(c.panel, 60.))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .id(id)
                                            .debug_selector(move || sel)
                                            .pressable(Role::Button, "Thinking", c.foreground)
                                            .aria_expanded(open)
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .px(px(10.))
                                            .py(px(5.))
                                            .cursor_pointer()
                                            .text_size(px(11.))
                                            .text_color(h(c.muted))
                                            .hover(|s| s.text_color(h(c.foreground)))
                                            .children(icon(
                                                if open { "ChevronDown" } else { "ChevronRight" },
                                                12.,
                                                h(c.muted),
                                            ))
                                            .child("Thinking")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_expanded(&k, cx);
                                            }))
                                            .a11y(),
                                    )
                                    .when(open, |d| {
                                        d.child(
                                            div()
                                                .border_t_1()
                                                .border_color(h(c.border))
                                                .px(px(10.))
                                                .py(px(8.))
                                                .font_family(fonts::MONO)
                                                .text_size(px(11.))
                                                .text_color(h(c.muted))
                                                .child(t.clone()),
                                        )
                                    })
                                    .into_any_element(),
                            );
                        }
                        TranscriptBlock::ToolUse { name, input, .. } => {
                            let key = format!("tool:{idx}:{uuid}:{bi}");
                            let open = self.model.is_expanded(&key);
                            let k = key.clone();
                            let label: SharedString = name.clone().into();
                            let sel = format!("transcript-viewer-tool-{idx}-{bi}");
                            let id: SharedString = sel.clone().into();
                            block_els.push(
                                div()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(h(c.border))
                                    .bg(a(c.panel, 50.))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .id(id)
                                            .debug_selector(move || sel)
                                            .pressable(
                                                Role::Button,
                                                format!("Tool {name}"),
                                                c.foreground,
                                            )
                                            .aria_expanded(open)
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .px(px(10.))
                                            .py(px(5.))
                                            .cursor_pointer()
                                            .text_size(px(11.))
                                            .text_color(h(c.foreground))
                                            .children(icon("Wrench", 12., h(c.accent)))
                                            .child(label)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_expanded(&k, cx);
                                            }))
                                            .a11y(),
                                    )
                                    .when(open, |d| {
                                        d.child(
                                            div()
                                                .border_t_1()
                                                .border_color(h(c.border))
                                                .bg(h(c.panel_2))
                                                .px(px(10.))
                                                .py(px(8.))
                                                .font_family(fonts::MONO)
                                                .text_size(px(11.))
                                                .text_color(h(c.muted))
                                                .child(input.clone()),
                                        )
                                    })
                                    .into_any_element(),
                            );
                        }
                        TranscriptBlock::ToolResult { .. } => {}
                    }
                }
                div()
                    .debug_selector(|| "transcript-viewer-assistant".into())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(h(c.muted))
                            .child(div().size(px(6.)).rounded_full().bg(h(c.accent)))
                            .child("Claude"),
                    )
                    .children(block_els)
                    .into_any_element()
            }
        }
    }
}

impl Render for TranscriptViewerOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let active_role = self.model.role_filter();
        let show_raw = self.model.show_raw();
        let copied = self.model.copied();

        let role_buttons = RoleFilter::ALL.into_iter().map(|rf| {
            let selected = rf == active_role;
            let sel = format!("transcript-viewer-role-{}", rf.id());
            let id: SharedString = sel.clone().into();
            div()
                .id(id)
                .debug_selector(move || sel)
                .pressable(Role::Button, rf.label(), c.foreground)
                .aria_selected(selected)
                .px(px(8.))
                .py(px(3.))
                .rounded(px(4.))
                .border_1()
                .cursor_pointer()
                .text_size(px(11.))
                .when(selected, |d| {
                    d.border_color(a(c.accent, 50.))
                        .bg(a(c.accent, 15.))
                        .text_color(h(c.accent))
                })
                .when(!selected, |d| {
                    d.border_color(h(c.border))
                        .bg(h(c.panel_2))
                        .text_color(h(c.muted))
                        .hover(|s| s.text_color(h(c.foreground)))
                })
                .child(rf.label())
                .on_click(cx.listener(move |this, _, _, cx| this.set_role_filter(rf, cx)))
                .a11y()
        });

        let raw_label = if show_raw { "Pretty" } else { "Raw" };
        let raw_btn = div()
            .id("transcript-viewer-raw")
            .debug_selector(|| "transcript-viewer-raw".into())
            .pressable(Role::Button, raw_label, c.foreground)
            .aria_selected(show_raw)
            .px(px(8.))
            .py(px(3.))
            .rounded(px(4.))
            .border_1()
            .border_color(h(c.border))
            .bg(if show_raw { h(c.panel) } else { h(c.panel_2) })
            .text_size(px(11.))
            .text_color(h(c.foreground))
            .cursor_pointer()
            .child(raw_label)
            .on_click(cx.listener(|this, _, _, cx| this.toggle_raw(cx)))
            .a11y();

        let copy_label = if copied { "Copied" } else { "Copy" };
        let copy_btn = div()
            .id("transcript-viewer-copy")
            .debug_selector(|| "transcript-viewer-copy".into())
            .pressable(Role::Button, "Copy transcript", c.foreground)
            .px(px(8.))
            .py(px(3.))
            .rounded(px(4.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel_2))
            .text_size(px(11.))
            .text_color(if copied { h(c.accent) } else { h(c.foreground) })
            .cursor_pointer()
            .child(copy_label)
            .on_click(cx.listener(|this, _, _, cx| this.copy(cx)))
            .a11y();

        let export_btn = div()
            .id("transcript-viewer-export")
            .debug_selector(|| "transcript-viewer-export".into())
            .pressable(Role::Button, "Export transcript", c.foreground)
            .px(px(8.))
            .py(px(3.))
            .rounded(px(4.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel_2))
            .text_size(px(11.))
            .text_color(h(c.foreground))
            .cursor_pointer()
            .child("Export")
            .on_click(cx.listener(|this, _, _, cx| this.export(cx)))
            .a11y();

        let toolbar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(h(c.border))
            .px(px(14.))
            .py(px(8.))
            .child(
                div()
                    .debug_selector(|| "transcript-viewer-filter".into())
                    .flex_1()
                    .min_w(px(180.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .px(px(8.))
                    .py(px(3.))
                    .children(icon("Search", 13., h(c.muted)).map(|i| i.flex_none()))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.input)
                                .appearance(false)
                                .text_size(px(12.))
                                .aria_label(FILTER_LABEL),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(role_buttons),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(raw_btn)
                    .child(copy_btn)
                    .child(export_btn),
            );

        let long = !show_raw && self.shown.len() > rows::ALL;
        let body_content: AnyElement = if long {
            self.list.follow_focus(window, cx);
            list(self.list.state().clone(), cx.processor(Self::item))
                .size_full()
                .into_any_element()
        } else if show_raw {
            div()
                .debug_selector(|| "transcript-viewer-raw-body".into())
                .font_family(fonts::MONO)
                .text_size(px(11.))
                .text_color(h(c.muted))
                .child(self.raw.clone())
                .into_any_element()
        } else if self.shown.is_empty() {
            div()
                .debug_selector(|| "transcript-viewer-empty".into())
                .py(px(28.))
                .text_center()
                .text_size(px(12.))
                .text_color(h(c.muted))
                .child(if self.model.rows().is_empty() {
                    "No messages in this transcript."
                } else {
                    "No matching messages."
                })
                .into_any_element()
        } else {
            let rendered: Vec<AnyElement> =
                self.shown.iter().map(|i| self.render_row(*i, cx)).collect();
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .children(rendered)
                .into_any_element()
        };

        let body = tagged("transcript-viewer-body").min_h_0();
        let body = if long {
            // It fills the panel, whose height is at most the window's.
            body.h(window.viewport_size().height)
        } else {
            body.flex_1().overflow_y_scroll().px(px(16.)).py(px(14.))
        };
        let body = body.child(body_content).a11y().keyboard_scroll(c.accent);

        let this = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            this.update(cx, |v, cx| v.close(cx)).ok();
        });
        let mut props = FrameProps::with_width(WIDTH);
        props.max_height_vh = MAX_HEIGHT_VH;

        Overlay::new("transcript-viewer", props, c, on_close)
            .title(TITLE)
            .subtitle(self.model.subtitle())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(toolbar)
                    .child(body),
            )
            .render(window, cx)
    }
}
