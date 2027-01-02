//! [`SkillsOverlayView`]: `SkillsOverlay.tsx` on screen, in the [`Overlay`]
//! frame (680 wide): the skills (each with its on/off toggle, source and
//! token cost), the agents and the slash commands, in three columns (one
//! under 768px, `md:grid-cols-3`). Each toggle has the TS's `title`
//! tooltip (on, off, or no workspace yet), disabled or not.

use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{Live, Message, Messages as _, Pressable as _, Role};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::OverlayEvent;
use super::frame::{Overlay, caps};
use super::style::{Colors, a, h, icon, step, tagged, tooltip};
use crate::data::OverlayData;
use crate::frame::FrameProps;
use crate::skills::{NONE, SUBTITLE, SkillsModel, TITLE, TOGGLE_NOTE, WIDTH, column_heading};

/// Tailwind's `md` breakpoint.
const MD: f32 = 768.;

pub struct SkillsOverlayView {
    model: SkillsModel,
    data: Option<Arc<dyn OverlayData>>,
    colors: Colors,
    focus: FocusHandle,
}

impl EventEmitter<OverlayEvent> for SkillsOverlayView {}

impl SkillsOverlayView {
    /// The overlay over the session's lists: it fetches the context (with a
    /// session) and the overrides (with a cwd) at once.
    pub fn new(
        model: SkillsModel,
        session_id: Option<String>,
        data: Option<Arc<dyn OverlayData>>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(d) = &data {
            if let Some(sid) = session_id.filter(|s| !s.is_empty()) {
                let fut = d.context(&sid);
                cx.spawn(async move |this, cx| {
                    let r = fut.await;
                    this.update(cx, |v, cx| {
                        v.model.context_settled(r);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            if let Some(cwd) = model.cwd.clone() {
                let fut = d.skill_overrides(&cwd);
                cx.spawn(async move |this, cx| {
                    // A rejected fetch is only caught.
                    if let Ok(reply) = fut.await {
                        this.update(cx, |v, cx| {
                            v.model.overrides_loaded(reply);
                            cx.notify();
                        })
                        .ok();
                    }
                })
                .detach();
            }
        }
        SkillsOverlayView {
            model,
            data,
            colors: Colors::of(theme),
            focus: cx.focus_handle(),
        }
    }

    pub fn model(&self) -> &SkillsModel {
        &self.model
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

    /// A skill's toggle (`toggle(name)`).
    pub fn toggle(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let Some(t) = self.model.toggle(name) else {
            return;
        };
        cx.notify();
        let fut = data.set_skill_override(&t.cwd, &t.name, t.value);
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |v, cx| {
                v.model.toggle_settled(reply);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn heading(&self, icon_name: &str, tone: &str, text: String) -> AnyElement {
        let c = self.colors;
        div()
            .mb(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(10.))
            .line_height(px(14.))
            .text_color(h(c.muted))
            .children(icon(icon_name, 12., h(step(tone))))
            .child(caps(&text))
            .into_any_element()
    }

    fn none(&self) -> AnyElement {
        div()
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(h(self.colors.muted))
            .child(NONE)
            .into_any_element()
    }

    fn item_box(&self) -> gpui_kit::Div {
        let c = self.colors;
        div()
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            .px(px(8.))
            .py(px(4.))
            .text_size(px(11.))
            .line_height(px(16.))
    }

    fn column(
        &self,
        sel: &'static str,
        icon_name: &str,
        tone: &str,
        title: &str,
        items: &[String],
    ) -> AnyElement {
        let rows: Vec<AnyElement> = if items.is_empty() {
            vec![self.none()]
        } else {
            items
                .iter()
                .map(|s| {
                    self.item_box()
                        .font_family(fonts::MONO)
                        .truncate()
                        .child(s.clone())
                        .into_any_element()
                })
                .collect()
        };
        div()
            .debug_selector(move || sel.into())
            .min_w_0()
            .child(self.heading(icon_name, tone, column_heading(title, items.len())))
            .child(div().flex().flex_col().gap(px(2.)).children(rows))
            .into_any_element()
    }

    fn skills_column(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.colors;
        let m = &self.model;
        let rows: Vec<AnyElement> = if m.skills.is_empty() {
            vec![self.none()]
        } else {
            m.rows()
                .into_iter()
                .map(|r| {
                    let name = r.name.clone();
                    // SkillsOverlay.tsx:144-160: an icon button named by its
                    // `title`, its on / off state the switch's; `disabled`
                    // takes it out of the Tab order.
                    let toggle = tagged(format!("skills-overlay-toggle-{}", r.name))
                        .flex_none()
                        .tooltip(tooltip(r.title.clone()))
                        .when(r.disabled, |d| d.opacity(0.5))
                        .when(!r.disabled, |d| d.cursor_pointer())
                        .toggle(!r.off)
                        .children(if r.off {
                            icon("Circle", 12., h(c.muted))
                        } else {
                            icon("CircleDot", 12., h(step("emerald-400")))
                        })
                        .clickable_or_disabled(
                            r.disabled,
                            Role::Switch,
                            r.title.clone(),
                            c.accent,
                            cx.listener(move |this, _, _, cx| this.toggle(&name, cx)),
                        );
                    self.item_box()
                        .debug_selector({
                            let s = format!("skills-overlay-skill-row-{}", r.name);
                            move || s
                        })
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(toggle)
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(fonts::MONO)
                                .when(r.off, |d| d.text_color(h(c.muted)).line_through())
                                .child(r.name.clone()),
                        )
                        .when_some(r.meta, |d, meta| {
                            d.child(
                                div()
                                    .ml_auto()
                                    .flex_none()
                                    .pl(px(8.))
                                    .text_size(px(10.))
                                    .text_color(h(c.muted))
                                    .child(meta),
                            )
                        })
                        .into_any_element()
                })
                .collect()
        };
        div()
            .debug_selector(|| "skills-overlay-skills".into())
            .min_w_0()
            .child(self.heading("Wand2", "violet-400", m.skills_heading()))
            .when(m.shows_note(), |d| {
                d.child(
                    div()
                        .mb(px(6.))
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(h(c.muted))
                        .child(TOGGLE_NOTE),
                )
            })
            .when_some(m.toggle_error.clone(), |d, error| {
                d.child(
                    tagged("skills-overlay-toggle-error")
                        .mb(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(step("red-500"), 30.))
                        .bg(a(step("red-500"), 10.))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .text_color(h(step("red-300")))
                        .child(error.clone())
                        .a11y_message(Message::Alert, Live::Assertive, error),
                )
            })
            .child(
                div()
                    .debug_selector(|| "skills-overlay-skill-list".into())
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(rows),
            )
            .into_any_element()
    }
}

impl Render for SkillsOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let three = f32::from(window.viewport_size().width) >= MD;
        let skills = self.skills_column(cx);
        let agents = self.column(
            "skills-overlay-agents",
            "Bot",
            "emerald-400",
            "Agents",
            &self.model.agents,
        );
        let commands = self.column(
            "skills-overlay-commands",
            "Cpu",
            "sky-400",
            "Slash commands",
            &self.model.slash_commands,
        );
        let body = div()
            .debug_selector(|| "skills-overlay-body".into())
            .grid()
            .grid_cols(if three { 3 } else { 1 })
            .gap(px(16.))
            .px(px(16.))
            .py(px(16.))
            .child(skills)
            .child(agents)
            .child(commands);
        let this = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            this.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new("skills-overlay", FrameProps::with_width(WIDTH), c, on_close)
            .title(TITLE)
            .subtitle(SUBTITLE)
            .track_focus(&self.focus)
            .child(body)
            .render(window, cx)
    }
}
