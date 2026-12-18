//! A prompt's footer (U27): `UserMessage.tsx:167-214`. Copy, the time,
//! "Restore files" (`RewindFilesButton`: a dry run, its preview, confirm,
//! the result) and "Rewind here" (`ChatSurface`'s `onRewind`: fork the
//! session at the message and open the fork).
//!
//! The buttons show while the row is hovered (`opacity-0
//! group-hover:opacity-100`; still clickable, as an invisible button is),
//! and a disabled one at 40% (`disabled:opacity-40`). Restore files needs
//! the session's id (`sessionId`); both skip a pure `!` echo and a prompt
//! still pending ([`crate::rows::UserRow::actions`]).
//!
//! The requests go over the source's transport
//! ([`crate::TranscriptSource::fetch`]); the dialog is a window-wide
//! overlay like the lightbox's (`fixed inset-0 z-50 bg-black/40`), which
//! Escape, the backdrop or its buttons close.

use std::rc::Rc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, A11yExtra, Pressable as _, Ring, Role as AxRole};
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_gpui_theme::fonts;
use claudius_gpui_theme::thin_scroll::thin_scroll_y;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnchoredPositionMode, AnyElement, App, ClickEvent, ClipboardItem, Context, Div, ElementId,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Task, Window, anchored, deferred, div, point, px,
};

use super::{Colors, RowAction, TranscriptView, a, h, icon, spinning_icon, step, tip};
use crate::message_actions::{
    self as acts, COPIED_MS, PREVIEW_NOTE, RewindPhase, RewindResult, UNKNOWN_NOTE,
};
use crate::rows::{Row, UserRow};
use crate::source::NO_TRANSPORT;

/// A Restore files flow: the prompt it's on, the record it rewinds to,
/// and where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Rewind {
    /// The bubble's uuid (the row).
    pub uuid: String,
    /// [`acts::forkable_uuid`] of it.
    pub target: String,
    pub phase: RewindPhase,
    seq: u64,
}

/// The prompts' actions in flight.
#[derive(Default)]
pub(super) struct Acts {
    /// `session.sessionId`: Restore files needs it, Rewind here no-ops
    /// without it.
    pub(super) session: Option<String>,
    /// "Copied" per bubble, each with its 1.5 s timer.
    copied: Vec<(String, Task<()>)>,
    /// `rewindingUuid`: the record a fork is on its way from.
    forking: Option<String>,
    rewind: Option<Rewind>,
    seq: u64,
}

impl Acts {
    /// Reads `sessionId`; whether it changed.
    pub(super) fn observe(&mut self, session: &Option<String>) -> bool {
        if self.session == *session {
            return false;
        }
        self.session = session.clone();
        true
    }
}

/// A footer button's click.
type Press = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A footer button: `flex items-center gap-1 text-[10px] text-muted
/// hover:text-foreground`, shown with the row's hover, 40% disabled.
///
/// A `<button>` named by its text, its `title` the description
/// (UserMessage.tsx:170-177, :200-212, RewindFilesButton.tsx:112-127): a tab
/// stop also while the row isn't hovered, as the TS's `opacity-0` button
/// is. The keyboard focus shows it with its ring (the TS leaves a focused
/// one invisible). `disabled` (`on` is `None`): no tab stop and no click,
/// as a disabled `<button>`.
#[allow(clippy::too_many_arguments)]
fn footer_button(
    id: String,
    selector: &'static str,
    icon_name: &str,
    spin_selector: Option<&'static str>,
    label: &'static str,
    title: &'static str,
    shown: bool,
    c: &Colors,
    on: Option<Press>,
) -> A11yExtra<Stateful<Div>> {
    let disabled = on.is_none();
    let opacity = match (disabled, shown) {
        (true, _) => 0.4,
        (false, true) => 1.0,
        (false, false) => 0.0,
    };
    let ring = Ring::from(c.accent);
    let lead = match spin_selector {
        Some(spin_sel) => Some(spinning_icon(
            icon_name,
            12.,
            h(c.muted),
            ElementId::Name(SharedString::from(format!("{id}-spin"))),
            spin_sel,
        )),
        None => icon(icon_name, 12., h(c.muted)).map(IntoElement::into_any_element),
    };
    div()
        .id(SharedString::from(id))
        .debug_selector(move || {
            if shown || disabled {
                selector.to_owned()
            } else {
                format!("{selector}-hidden")
            }
        })
        .when(disabled, |d| d.role(AxRole::Button).aria_label(label))
        .when(!disabled, |d| {
            d.pressable(AxRole::Button, label, ring)
                .focus_visible(move |s| ring.style(s).opacity(1.))
        })
        .aria_description(title)
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(px(10.))
        .line_height(px(14.))
        .text_color(h(c.muted))
        .opacity(opacity)
        .when(!disabled, |d| {
            d.cursor_pointer().hover(|s| s.text_color(h(c.foreground)))
        })
        .tooltip(tip(title.into()))
        .children(lead)
        .child(label)
        .when_some(on, |d, on| d.on_click(on))
        .a11y_disabled(disabled)
}

impl TranscriptView {
    /// The session the rows' actions act on (`session.sessionId`).
    pub fn chat_session_id(&self) -> Option<&str> {
        self.acts.session.as_deref()
    }

    /// Whether `uuid`'s Copy says "Copied".
    pub fn copied(&self, uuid: &str) -> bool {
        self.acts.copied.iter().any(|(u, _)| u == uuid)
    }

    /// The record a fork is on its way from.
    pub fn forking(&self) -> Option<&str> {
        self.acts.forking.as_deref()
    }

    /// The Restore files flow, if one is open or loading.
    pub fn rewind(&self) -> Option<&Rewind> {
        self.acts.rewind.as_ref()
    }

    /// Copy: the prompt's text to the clipboard, "Copied" for 1.5 s.
    pub fn copy_message(&mut self, uuid: &str, cx: &mut Context<Self>) {
        let text = self.transcript.rows.iter().find_map(|r| match r {
            Row::User(u) if u.uuid == uuid => u.copy.clone(),
            _ => None,
        });
        let Some(text) = text else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        let key = uuid.to_owned();
        let done = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(COPIED_MS))
                .await;
            let _ = this.update(cx, |v, cx| {
                v.acts.copied.retain(|(u, _)| *u != key);
                cx.notify();
            });
        });
        self.acts.copied.retain(|(u, _)| u != uuid);
        self.acts.copied.push((uuid.to_owned(), done));
        cx.notify();
    }

    /// A request over the source (a fixture's fails as an offline fetch).
    fn post(
        &self,
        req: FetchRequest,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, FetchOutcome, &mut Context<Self>) + 'static,
    ) {
        let rx = self.source.fetch(req);
        cx.spawn(async move |this, cx| {
            let outcome = match rx {
                Some(rx) => rx
                    .await
                    .unwrap_or_else(|_| FetchOutcome::Failed(NO_TRANSPORT.into())),
                None => FetchOutcome::Failed(NO_TRANSPORT.into()),
            };
            let _ = this.update(cx, |v, cx| then(v, outcome, cx));
        })
        .detach();
    }

    /// Rewind here: `onRewind(forkableUuid(uuid))`. With no session
    /// there's nothing to fork; else the fork's id opens it
    /// ([`RowAction::Navigate`]) and a failure is the chat's toast.
    pub fn fork_at(&mut self, uuid: &str, cx: &mut Context<Self>) {
        if !self.row_actions_enabled {
            return;
        }
        let Some(session) = self.acts.session.clone() else {
            return;
        };
        let target = acts::forkable_uuid(uuid).to_owned();
        self.acts.forking = Some(target.clone());
        cx.notify();
        self.post(
            acts::fork_request(&session, &target),
            cx,
            |v, outcome, cx| {
                match acts::fork_reply(&outcome) {
                    Ok(Some(id)) => {
                        v.row_action(RowAction::Navigate(acts::fork_href(&id)), None, cx)
                    }
                    Ok(None) => {}
                    Err(e) => {
                        v.row_action(RowAction::Toast(acts::fork_failed_message(&e)), None, cx)
                    }
                }
                v.acts.forking = None;
                cx.notify();
            },
        );
    }

    /// Restore files: the dry run (`startPreview`).
    pub fn restore_files(&mut self, uuid: &str, cx: &mut Context<Self>) {
        if !self.row_actions_enabled {
            return;
        }
        let Some(session) = self.acts.session.clone() else {
            return;
        };
        self.acts.seq += 1;
        let seq = self.acts.seq;
        let target = acts::forkable_uuid(uuid).to_owned();
        self.acts.rewind = Some(Rewind {
            uuid: uuid.to_owned(),
            target: target.clone(),
            phase: RewindPhase::Loading,
            seq,
        });
        cx.notify();
        let req = acts::rewind_request(&session, &target, true);
        self.post(req, cx, move |v, outcome, cx| {
            v.rewind_settled(seq, acts::preview_phase(acts::rewind_reply(&outcome)), cx)
        });
    }

    /// The preview's "Restore files" (`confirm`).
    pub fn confirm_restore(&mut self, cx: &mut Context<Self>) {
        let (Some(session), Some(r)) = (self.acts.session.clone(), self.acts.rewind.as_mut())
        else {
            return;
        };
        if !matches!(r.phase, RewindPhase::Preview(_)) {
            return;
        }
        self.acts.seq += 1;
        let seq = self.acts.seq;
        r.seq = seq;
        r.phase = RewindPhase::Loading;
        let req = acts::rewind_request(&session, &r.target, false);
        cx.notify();
        self.post(req, cx, move |v, outcome, cx| {
            v.rewind_settled(seq, acts::done_phase(acts::rewind_reply(&outcome)), cx)
        });
    }

    fn rewind_settled(&mut self, seq: u64, phase: RewindPhase, cx: &mut Context<Self>) {
        if let Some(r) = self.acts.rewind.as_mut().filter(|r| r.seq == seq) {
            r.phase = phase;
            cx.notify();
        }
    }

    /// Cancel, Close, Done, Escape or the backdrop (`setPhase(idle)`).
    pub fn close_restore(&mut self, cx: &mut Context<Self>) {
        if self.acts.rewind.take().is_some() {
            cx.notify();
        }
    }

    /// Whether `key` in `window` closes an open dialog (Escape, CC 2.1.326).
    pub(super) fn restore_closes_on(&self, key: &str, window: &Window) -> bool {
        self.acts
            .rewind
            .as_ref()
            .is_some_and(|r| r.phase.dialog_open())
            && super::lightbox::closes_on(key, self.window, window.window_handle())
    }

    /// The flow's prompt left the rows (its component unmounted).
    pub(super) fn drop_gone_actions(&mut self) {
        let rows = &self.transcript.rows;
        let shown = |uuid: &str| {
            rows.iter()
                .any(|r| matches!(r, Row::User(u) if u.uuid == uuid))
        };
        if self.acts.rewind.as_ref().is_some_and(|r| !shown(&r.uuid)) {
            self.acts.rewind = None;
        }
    }

    /// The footer: Copy, the time, Restore files, Rewind here.
    pub(super) fn footer(
        &mut self,
        u: &UserRow,
        c: &Colors,
        kind: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let row_key = format!("m:{}", u.uuid);
        let hovered = self.hovered.as_deref() == Some(row_key.as_str());
        let mut el = div()
            .debug_selector(|| "user-footer".into())
            .mt(px(4.))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(12.))
            .text_color(h(c.muted));
        if u.copy.is_some() {
            let copied = self.copied(&u.uuid);
            let uuid = u.uuid.clone();
            el = el.child(footer_button(
                format!("copy-{kind}-{}", u.uuid),
                "user-copy",
                if copied { "Check" } else { "Copy" },
                None,
                if copied { "Copied" } else { "Copy" },
                "Copy message",
                hovered,
                c,
                Some(Box::new(cx.listener(move |this, _, _, cx| {
                    // `e.stopPropagation()`: not the bubble's jump.
                    cx.stop_propagation();
                    this.copy_message(&uuid, cx);
                }))),
            ));
        }
        if let Some(stamp) = self.stamp(u.created_at) {
            el = el.child(self.stamp_el(&row_key, stamp, "user-stamp"));
        }
        if u.actions && self.row_actions_enabled && self.acts.session.is_some() {
            let loading = self
                .acts
                .rewind
                .as_ref()
                .is_some_and(|r| r.uuid == u.uuid && r.phase == RewindPhase::Loading);
            let uuid = u.uuid.clone();
            el = el.child(footer_button(
                format!("restore-{kind}-{}", u.uuid),
                "restore-files-button",
                if loading { "Loader2" } else { "History" },
                loading.then_some("restore-files-spinner"),
                "Restore files",
                "Restore files to their state at this message",
                hovered,
                c,
                (!loading).then(|| -> Press {
                    Box::new(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.dialog_focus, cx);
                        this.restore_files(&uuid, cx);
                    }))
                }),
            ));
        }
        if u.actions {
            let rewinding = self.acts.forking.as_deref() == Some(acts::forkable_uuid(&u.uuid));
            let uuid = u.uuid.clone();
            el = el.child(footer_button(
                format!("fork-{kind}-{}", u.uuid),
                "user-message-rewind",
                "Undo2",
                None,
                if rewinding {
                    "Forking…"
                } else {
                    "Rewind here"
                },
                "Fork session at this message",
                hovered,
                c,
                (!rewinding).then(|| -> Press {
                    Box::new(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.fork_at(&uuid, cx);
                    }))
                }),
            ));
        }
        el
    }

    /// The open dialog over the window.
    pub(super) fn restore_view(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let phase = self.acts.rewind.as_ref().map(|r| r.phase.clone())?;
        if !phase.dialog_open() {
            return None;
        }
        let c = Colors::of(self.theme);
        let this = cx.entity().downgrade();
        let close: Rc<dyn Fn(&mut App)> = Rc::new(move |cx: &mut App| {
            let _ = this.update(cx, |v, cx| v.close_restore(cx));
        });
        let body = match phase {
            RewindPhase::Preview(r) if r.files_changed.is_empty() => div()
                .debug_selector(|| "restore-files-unknown".into())
                .child(title("Code changes unknown", h(c.foreground)))
                .child(note(UNKNOWN_NOTE, &c))
                .child(div().flex().justify_end().child(plain_button(
                    "restore-close",
                    "Close",
                    &c,
                    close.clone(),
                ))),
            RewindPhase::Preview(r) => {
                let this = cx.entity().downgrade();
                div()
                    .debug_selector(|| "restore-files-preview".into())
                    .child(title("Restore files to this message?", h(c.foreground)))
                    .child(
                        note(PREVIEW_NOTE, &c)
                            .debug_selector(|| "restore-files-preview-note".into()),
                    )
                    .child(file_stat(&r, &c))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(plain_button("restore-cancel", "Cancel", &c, close.clone()))
                            .child(accent_button(
                                "restore-confirm",
                                "Restore files",
                                &c,
                                Rc::new(move |cx: &mut App| {
                                    let _ = this.update(cx, |v, cx| v.confirm_restore(cx));
                                }),
                            )),
                    )
            }
            RewindPhase::Done(r) => div()
                .debug_selector(|| "restore-files-done".into())
                .child(title(acts::done_title(&r), h(c.foreground)))
                .children(acts::done_note(&r).map(|n| note(n, &c)))
                .children(acts::skipped_warning(&r).map(|w| {
                    div()
                        .debug_selector(|| "rewind-skipped-links-warning".into())
                        .mb(px(12.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(a(step("amber-500"), 30.))
                        .bg(a(step("amber-500"), 10.))
                        .px(px(8.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(h(step("amber-300")))
                        .child(w)
                }))
                .child(div().flex().justify_end().child(accent_button(
                    "restore-done",
                    "Done",
                    &c,
                    close.clone(),
                ))),
            RewindPhase::Error(message) => div()
                .debug_selector(|| "restore-files-error".into())
                .child(title("Couldn\u{2019}t restore files", h(step("red-400"))))
                .child(note(message, &c))
                .child(div().flex().justify_end().child(plain_button(
                    "restore-close",
                    "Close",
                    &c,
                    close.clone(),
                ))),
            RewindPhase::Loading => return None,
        };
        let vp = window.viewport_size();
        let backdrop_close = close.clone();
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(point(px(0.), px(0.)))
                    .child(
                        div()
                            .id("restore-files-backdrop")
                            .debug_selector(|| "restore-files-backdrop".into())
                            .track_focus(&self.dialog_focus)
                            .occlude()
                            .w(vp.width)
                            .h(vp.height)
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(gpui_kit::black().opacity(0.4))
                            .p(px(16.))
                            // The backdrop's click and the dialog's
                            // swallow are a `<div onClick>` each
                            // (RewindFilesButton.tsx:131-142): no controls.
                            .on_click(move |_, _, cx| backdrop_close(cx))
                            .child(
                                div()
                                    .id("restore-files-dialog")
                                    .debug_selector(|| "restore-files-dialog".into())
                                    // `role="dialog" aria-modal="true"`
                                    // (:139-140; it has no name).
                                    .role(AxRole::Dialog)
                                    .w_full()
                                    .max_w(px(448.))
                                    .rounded(px(8.))
                                    .border_1()
                                    .border_color(h(c.border))
                                    .bg(h(c.panel))
                                    .p(px(16.))
                                    .shadow_xl()
                                    .text_color(h(c.foreground))
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .child(body)
                                    .a11y_modal(true),
                            ),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

/// `h2.mb-1.text-sm.font-semibold`.
fn title(text: &'static str, color: gpui_kit::Hsla) -> Div {
    div()
        .mb(px(4.))
        .text_size(px(14.))
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(text)
}

/// `p.mb-3.text-xs.text-muted` (`break-words`).
fn note(text: impl Into<SharedString>, c: &Colors) -> Div {
    div()
        .mb(px(12.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(h(c.muted))
        .whitespace_normal()
        .child(text.into())
}

/// `FileStat`: the count, `+insertions` / `-deletions` when they're
/// numbers, and the files (`max-h-48 overflow-y-auto`, each truncated).
fn file_stat(r: &RewindResult, c: &Colors) -> Div {
    let n = |x: f64| claudius_agent::js::number_to_string(x);
    let stat = div()
        .mb(px(8.))
        .flex()
        .gap(px(12.))
        .font_family(fonts::MONO)
        .text_size(px(12.))
        .line_height(px(16.))
        .child(acts::files_label(r.files_changed.len()))
        .children(
            r.insertions
                .map(|i| div().text_color(h(c.accent)).child(format!("+{}", n(i)))),
        )
        .children(r.deletions.map(|d| {
            div()
                .text_color(h(step("red-400")))
                .child(format!("-{}", n(d)))
        }));
    let files = (!r.files_changed.is_empty()).then(|| {
        let body = div()
            .max_h(px(192. - 2.))
            .p(px(8.))
            .font_family(fonts::MONO)
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(h(c.muted))
            .children(r.files_changed.iter().enumerate().map(|(i, f)| {
                // `title={f}`.
                div()
                    .id(("restore-file", i))
                    .truncate()
                    .tooltip(tip(f.clone()))
                    .child(f.clone())
            }));
        thin_scroll_y("restore-files-list", body)
            .frame(|f| {
                f.debug_selector(|| "restore-files-list".into())
                    .mb(px(12.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .overflow_hidden()
            })
            .bar_selector("restore-files-list-scrollbar")
    });
    div().child(stat).children(files)
}

/// `rounded-md border px-3 py-1.5 text-xs hover:bg-panel-2`: a `<button>`
/// named by its text (RewindFilesButton.tsx:205-210, :234-239, :293-298).
fn plain_button(
    id: &'static str,
    label: &'static str,
    c: &Colors,
    on: Rc<dyn Fn(&mut App)>,
) -> A11yExtra<Stateful<Div>> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .pressable(AxRole::Button, label, c.accent)
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .cursor_pointer()
        .hover(|s| s.bg(h(c.panel_2)))
        .child(label)
        .on_click(move |_, _, cx| on(cx))
        .a11y()
}

/// `rounded-md bg-accent px-3 py-1.5 text-xs font-medium text-white
/// hover:opacity-90`: a `<button>` named by its text
/// (RewindFilesButton.tsx:240-245, :276-281). Its fill is the accent, so
/// its ring is the foreground (as the composer's Send).
fn accent_button(
    id: &'static str,
    label: &'static str,
    c: &Colors,
    on: Rc<dyn Fn(&mut App)>,
) -> A11yExtra<Stateful<Div>> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .pressable(AxRole::Button, label, c.foreground)
        .rounded(px(6.))
        .bg(h(c.accent))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(h(step("white")))
        .cursor_pointer()
        .hover(|s| s.opacity(0.9))
        .child(label)
        .on_click(move |_, _, cx| on(cx))
        .a11y()
}
