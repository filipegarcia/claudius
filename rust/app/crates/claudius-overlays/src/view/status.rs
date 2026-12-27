//! [`StatusOverlayView`]: `StatusOverlay.tsx` on screen, in the
//! [`Overlay`] frame (520 wide): one row per fact, the label upper-cased
//! in the 140 px column, rules between the rows. The host hands it the
//! session's facts on every render ([`StatusOverlayView::set_facts`]), as
//! ChatSurface re-renders it with `useSession()`'s state; the facts carry
//! the chat's workspace id, which picks the session's own MEMORY.md line
//! out of the fetched problems (CC 2.1.354).

use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{Pressable as _, Role};
use claudius_gpui_theme::{ThemeName, fonts};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div, px,
};

use super::frame::{Overlay, caps};
use super::style::{Colors, h, step, tagged};
use crate::data::OverlayData;
use crate::frame::FrameProps;
use crate::status::{
    ConfigFileProblems, DOCTOR_CONFIG_FILES_HREF, DOCTOR_LINK_LABEL, ModelCatalogRow, Row,
    SUBTITLE, StatusFacts, TITLE, Value, WIDTH, parse_doctor_files, parse_model_catalog,
    plan_mode_model, plan_mode_note, rows_with_extras,
};

/// What the overlay asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusEvent {
    Close,
    /// `"Open /doctor"` link (`href="/doctor?section=config-files"`).
    Navigate(String),
}

pub struct StatusOverlayView {
    facts: StatusFacts,
    data: Option<Arc<dyn OverlayData>>,
    problems: Option<ConfigFileProblems>,
    catalog: Option<(String, Vec<ModelCatalogRow>)>,
    catalog_key: Option<String>,
    _problems_task: Option<Task<()>>,
    _catalog_task: Option<Task<()>>,
    colors: Colors,
    focus: FocusHandle,
}

impl EventEmitter<StatusEvent> for StatusOverlayView {}

impl StatusOverlayView {
    /// The card over `facts`, holding the focus (so Escape reaches its
    /// frame), without live `/api/doctor/files` or `/api/sessions/:id/model`
    /// fetches.
    pub fn new(
        facts: StatusFacts,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_data(facts, None, theme, window, cx)
    }

    /// The card over `facts`, fetching `/api/doctor/files` and (when `model`
    /// has a plan-mode model) `/api/sessions/<id>/model` through `data`.
    pub fn with_data(
        facts: StatusFacts,
        data: Option<Arc<dyn OverlayData>>,
        theme: ThemeName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut view = StatusOverlayView {
            facts,
            data,
            problems: None,
            catalog: None,
            catalog_key: None,
            _problems_task: None,
            _catalog_task: None,
            colors: Colors::of(theme),
            focus,
        };
        view.start_problems_fetch(cx);
        view.sync_catalog_fetch(cx);
        view
    }

    pub fn facts(&self) -> &StatusFacts {
        &self.facts
    }

    pub fn problems(&self) -> Option<&ConfigFileProblems> {
        self.problems.as_ref()
    }

    pub fn plan_note(&self) -> Option<String> {
        let key = self.current_catalog_key();
        let models = self
            .catalog
            .as_ref()
            .filter(|(k, _)| key.as_deref() == Some(k.as_str()))
            .map(|(_, m)| m.as_slice());
        plan_mode_note(self.facts.model.as_deref(), models)
    }

    /// The session's facts now (a re-render with the hook's state).
    pub fn set_facts(&mut self, facts: StatusFacts, cx: &mut Context<Self>) {
        if facts != self.facts {
            self.facts = facts;
            self.sync_catalog_fetch(cx);
            cx.notify();
        }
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

    pub fn focus(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(StatusEvent::Close);
    }

    pub fn open_doctor(&mut self, cx: &mut Context<Self>) {
        cx.emit(StatusEvent::Navigate(DOCTOR_CONFIG_FILES_HREF.to_owned()));
    }

    fn current_catalog_key(&self) -> Option<String> {
        let sid = self.facts.session_id.as_deref()?;
        let model = self.facts.model.as_deref()?;
        plan_mode_model(Some(model))?;
        Some(format!("{sid}:{model}"))
    }

    fn start_problems_fetch(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.data.clone() else {
            return;
        };
        let fut = data.doctor_files();
        self._problems_task = Some(cx.spawn(async move |this, cx| {
            let fetched = fut.await;
            let parsed = fetched.ok().and_then(|r| parse_doctor_files(&r));
            let _ = this.update(cx, |v, cx| {
                if let Some(p) = parsed {
                    v.problems = Some(p);
                    cx.notify();
                }
            });
        }));
    }

    fn sync_catalog_fetch(&mut self, cx: &mut Context<Self>) {
        let key = self.current_catalog_key();
        if key == self.catalog_key {
            return;
        }
        self.catalog_key = key.clone();
        self._catalog_task = None;
        let (Some(key), Some(sid), Some(data)) =
            (key, self.facts.session_id.clone(), self.data.clone())
        else {
            return;
        };
        let fut = data.session_models(&sid);
        self._catalog_task = Some(cx.spawn(async move |this, cx| {
            let fetched = fut.await;
            let parsed = fetched.ok().and_then(|r| parse_model_catalog(&r));
            let _ = this.update(cx, |v, cx| {
                if v.catalog_key.as_deref() == Some(key.as_str())
                    && let Some(models) = parsed
                {
                    v.catalog = Some((key, models));
                    cx.notify();
                }
            });
        }));
    }

    fn row(&self, i: usize, row: Row, cx: &Context<Self>) -> AnyElement {
        let c = self.colors;
        let code = |text: String| {
            div()
                .font_family(fonts::MONO)
                .child(SharedString::from(text))
                .into_any_element()
        };
        let value = match row.value {
            Value::Text(t) => div().child(SharedString::from(t)).into_any_element(),
            Value::Code(t) => code(t),
            Value::Muted(t) => div()
                .text_color(h(c.muted))
                .child(SharedString::from(t))
                .into_any_element(),
            Value::Account { label, note } => {
                let mut d = div()
                    .debug_selector(|| "status-account".into())
                    .flex()
                    .flex_wrap()
                    .child(SharedString::from(label));
                if let Some(n) = note {
                    d = d.child(
                        div()
                            .ml(px(4.))
                            .text_color(h(c.muted))
                            .child(SharedString::from(n)),
                    );
                }
                d.into_any_element()
            }
            Value::Model {
                model,
                plan_note,
                plan_active,
            } => div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .child(
                    div()
                        .font_family(fonts::MONO)
                        .child(SharedString::from(model)),
                )
                .child(
                    div()
                        .debug_selector(|| "status-plan-mode-model".into())
                        .text_color(if plan_active { h(c.accent) } else { h(c.muted) })
                        .child(SharedString::from(format!(" \u{b7} {plan_note}"))),
                )
                .into_any_element(),
            Value::Problems {
                count,
                notices,
                memory,
            } => {
                if count == 0 {
                    div()
                        .debug_selector(|| "status-problems".into())
                        .text_color(h(c.muted))
                        .child("No problems")
                        .into_any_element()
                } else {
                    let weak = cx.entity().downgrade();
                    let noun = if count == 1 { "problem" } else { "problems" };
                    let link = tagged("status-problems-link")
                        .pressable(Role::Link, DOCTOR_LINK_LABEL, c.accent)
                        .cursor_pointer()
                        .text_color(h(c.accent))
                        .child(DOCTOR_LINK_LABEL)
                        .on_click(move |_, _, cx| {
                            weak.update(cx, |v, cx| v.open_doctor(cx)).ok();
                        });
                    let mut col = div()
                        .debug_selector(|| "status-problems".into())
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_baseline()
                                .child(
                                    div()
                                        .text_color(h(step("amber-400")))
                                        .child(SharedString::from(format!("{count} {noun}"))),
                                )
                                .child(div().text_color(h(c.muted)).child(" \u{b7} "))
                                .child(link),
                        );
                    for (ni, notice) in notices.into_iter().enumerate() {
                        col = col.child(
                            div()
                                .debug_selector(move || {
                                    if ni == 0 {
                                        "status-notice".into()
                                    } else {
                                        format!("status-notice-{ni}")
                                    }
                                })
                                .mt(px(4.))
                                .text_color(h(c.muted))
                                .child(SharedString::from(notice)),
                        );
                    }
                    // CC 2.1.354: this project's MEMORY.md over its load
                    // limit, `mt-1 block text-[var(--muted)]` after the
                    // telemetry notices (StatusOverlay.tsx:236-240).
                    for (mi, reason) in memory.into_iter().enumerate() {
                        col = col.child(
                            div()
                                .debug_selector(move || {
                                    if mi == 0 {
                                        "status-memory-limit".into()
                                    } else {
                                        format!("status-memory-limit-{mi}")
                                    }
                                })
                                .mt(px(4.))
                                .text_color(h(c.muted))
                                .child(SharedString::from(reason)),
                        );
                    }
                    col.into_any_element()
                }
            }
        };
        let label = row.label;
        // `divide-y divide-[var(--border)]`: a rule over every row but the
        // first.
        tagged(SharedString::from(format!("status-row-{i}")))
            .flex()
            .gap(px(12.))
            .px(px(16.))
            .py(px(8.))
            .when(i > 0, |d| d.border_t_1().border_color(h(c.border)))
            .child(
                div()
                    .w(px(140.))
                    .flex_none()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(h(c.muted))
                    .child(caps(label)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(value),
            )
            .into_any_element()
    }
}

impl Render for StatusOverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let key = self.current_catalog_key();
        let catalog = self
            .catalog
            .as_ref()
            .filter(|(k, _)| key.as_deref() == Some(k.as_str()))
            .map(|(_, m)| m.as_slice());
        let list: Vec<AnyElement> = rows_with_extras(&self.facts, self.problems.as_ref(), catalog)
            .into_iter()
            .enumerate()
            .map(|(i, r)| self.row(i, r, cx))
            .collect();
        let this = cx.entity().downgrade();
        let on_close = Rc::new(move |_: &mut Window, cx: &mut App| {
            this.update(cx, |v, cx| v.close(cx)).ok();
        });
        Overlay::new("status-overlay", FrameProps::with_width(WIDTH), c, on_close)
            .title(TITLE)
            .subtitle(SUBTITLE)
            .track_focus(&self.focus)
            .child(
                tagged("status-list")
                    .flex()
                    .flex_col()
                    .text_size(px(14.))
                    .children(list),
            )
            .render(window, cx)
    }
}
