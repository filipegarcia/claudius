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
//! ([`crate::TranscriptSource::fetch`]); the dialog is rendered on
//! `claudius-dialog` ([`claudius_dialog::Modal`], U27b) for its focus trap,
//! `aria-modal`, Escape/Tab/Shift-Tab handling, and backdrop click-to-close.

use std::rc::Rc;
use std::time::Duration;

use claudius_a11y::{A11yExt as _, A11yExtra, Pressable as _, Ring, Role as AxRole};
use claudius_client::effect::{FetchOutcome, FetchRequest};
use claudius_dialog::{Modal, ModalSpec};
use claudius_gpui_theme::fonts;
use claudius_gpui_theme::thin_scroll::thin_scroll_y;
use gpui_kit::base::{ObservedTextElement, TestTextExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, Div, ElementId, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};

use super::{Colors, RowAction, TranscriptView, a, h, icon, key_scroll, spinning_icon, step, tip};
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
    /// Each prompt's own flow (the web keeps one per button), the one that
    /// settled last at the end: an open dialog stays until it is answered.
    rewinds: Vec<Rewind>,
    /// The open Restore files modal dialog (`claudius-dialog`, U27b).
    dialog: Option<Modal>,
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
/// as a disabled `<button>`. With `spin` (a test's selector), the icon
/// turns.
#[allow(clippy::too_many_arguments)]
fn footer_button(
    id: String,
    selector: &'static str,
    icon_name: &str,
    spin: Option<&'static str>,
    label: &'static str,
    title: &'static str,
    shown: bool,
    c: &Colors,
    focus: Option<FocusHandle>,
    on: Option<Press>,
) -> A11yExtra<Stateful<Div>> {
    let disabled = on.is_none();
    let opacity = match (disabled, shown) {
        (true, _) => 0.4,
        (false, true) => 1.0,
        (false, false) => 0.0,
    };
    let ring = Ring::from(c.accent);
    let lead = match spin {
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
        .aria_description(title)
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(px(10.))
        .line_height(px(14.))
        .text_color(h(c.muted))
        .opacity(opacity)
        .when(!disabled, |d| d.hover(|s| s.text_color(h(c.foreground))))
        .tooltip(tip(title.into()))
        .children(lead)
        .child(label)
        // Disabled: no Tab stop, its handle (the pinned group's, if any)
        // kept so a focus on it keeps its place (T07b2d6a).
        .clickable_or_disabled(disabled, AxRole::Button, label, ring, move |e, w, cx| {
            if let Some(on) = &on {
                on(e, w, cx)
            }
        })
        .when_some(focus, |d, f| d.track_focus(&f.tab_stop(!disabled)))
        .when(!disabled, |d| {
            d.focus_visible(move |s| ring.style(s).opacity(1.))
        })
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

    /// The Restore files flow whose dialog shows, else the latest loading.
    pub fn rewind(&self) -> Option<&Rewind> {
        self.shown_rewind().or(self.acts.rewinds.last())
    }

    /// The flow whose dialog shows: the first that settled. The others'
    /// dialogs follow, one at a time.
    fn shown_rewind(&self) -> Option<&Rewind> {
        self.acts.rewinds.iter().find(|r| r.phase.dialog_open())
    }

    /// Whether the Restore files modal dialog is open.
    pub fn restore_dialog_open(&self) -> bool {
        self.shown_rewind().is_some()
    }

    /// Whether the Restore files modal dialog (or one of its buttons) has focus.
    pub fn restore_dialog_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.acts
            .dialog
            .as_ref()
            .is_some_and(|m| m.has_focus(window, cx))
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
    pub(super) fn post(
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

    /// Like [`Self::post`], racing the fetch against a client-side backstop
    /// timeout (CC 2.1.332: stops spinning if Claude's process never answers).
    fn post_with_timeout(
        &self,
        req: FetchRequest,
        timeout_ms: u64,
        timeout_message: &'static str,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, FetchOutcome, &mut Context<Self>) + 'static,
    ) {
        let rx = self.source.fetch(req);
        cx.spawn(async move |this, cx| {
            let outcome = match rx {
                Some(rx) => {
                    let timer = cx
                        .background_executor()
                        .timer(Duration::from_millis(timeout_ms));
                    futures::pin_mut!(rx, timer);
                    match futures::future::select(rx, timer).await {
                        futures::future::Either::Left((res, _)) => {
                            res.unwrap_or_else(|_| FetchOutcome::Failed(NO_TRANSPORT.into()))
                        }
                        futures::future::Either::Right((_, _)) => {
                            FetchOutcome::Failed(timeout_message.into())
                        }
                    }
                }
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
        self.acts.rewinds.retain(|r| r.uuid != uuid);
        self.acts.rewinds.push(Rewind {
            uuid: uuid.to_owned(),
            target: target.clone(),
            phase: RewindPhase::Loading,
            seq,
        });
        cx.notify();
        let req = acts::rewind_request(&session, &target, true);
        self.post_with_timeout(
            req,
            acts::REWIND_CLIENT_TIMEOUT_MS,
            acts::rewind_timeout_message(true),
            cx,
            move |v, outcome, cx| {
                v.rewind_settled(seq, acts::preview_phase(acts::rewind_reply(&outcome)), cx)
            },
        );
    }

    /// The shown preview's "Restore files" (`confirm`).
    pub fn confirm_restore(&mut self, cx: &mut Context<Self>) {
        if let Some(uuid) = self.shown_rewind().map(|r| r.uuid.clone()) {
            self.confirm_restore_of(&uuid, cx);
        }
    }

    /// `uuid`'s preview confirmed: the button names its own prompt, so a
    /// second press can't answer the dialog that came after it.
    fn confirm_restore_of(&mut self, uuid: &str, cx: &mut Context<Self>) {
        let flow = self.acts.rewinds.iter_mut().find(|r| r.uuid == uuid);
        let (Some(session), Some(r)) = (self.acts.session.clone(), flow) else {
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
        self.post_with_timeout(
            req,
            acts::REWIND_CLIENT_TIMEOUT_MS,
            acts::rewind_timeout_message(false),
            cx,
            move |v, outcome, cx| {
                v.rewind_settled(seq, acts::done_phase(acts::rewind_reply(&outcome)), cx)
            },
        );
    }

    fn rewind_settled(&mut self, seq: u64, phase: RewindPhase, cx: &mut Context<Self>) {
        if let Some(at) = self.acts.rewinds.iter().position(|r| r.seq == seq) {
            let mut r = self.acts.rewinds.remove(at);
            r.phase = phase;
            self.acts.rewinds.push(r);
            cx.notify();
        }
    }

    /// Escape or the backdrop: the shown dialog closes (`setPhase(idle)`).
    pub fn close_restore(&mut self, cx: &mut Context<Self>) {
        if let Some(uuid) = self.shown_rewind().map(|r| r.uuid.clone()) {
            self.close_restore_of(&uuid, cx);
        }
    }

    /// Cancel, Close or Done on `uuid`'s dialog.
    fn close_restore_of(&mut self, uuid: &str, cx: &mut Context<Self>) {
        self.acts
            .rewinds
            .retain(|r| r.uuid != uuid || !r.phase.dialog_open());
        cx.notify();
    }

    /// A flow's prompt left the rows (its component unmounted).
    pub(super) fn drop_gone_actions(&mut self) {
        let rows = &self.transcript.rows;
        let shown = |uuid: &str| {
            rows.iter()
                .any(|r| matches!(r, Row::User(u) if u.uuid == uuid))
        };
        self.acts.rewinds.retain(|r| shown(&r.uuid));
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
            let focus = self.pin_focus_handle(format!("copy:{}", u.uuid), cx);
            el = el.child(footer_button(
                format!("copy-{kind}-{}", u.uuid),
                "user-copy",
                if copied { "Check" } else { "Copy" },
                None,
                if copied { "Copied" } else { "Copy" },
                "Copy message",
                hovered,
                c,
                focus,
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
                .rewinds
                .iter()
                .any(|r| r.uuid == u.uuid && r.phase == RewindPhase::Loading);
            let uuid = u.uuid.clone();
            let focus = self.pin_focus_handle(format!("restore:{}", u.uuid), cx);
            el = el.child(footer_button(
                format!("restore-{kind}-{}", u.uuid),
                "restore-files-button",
                if loading { "Loader2" } else { "History" },
                loading.then_some("restore-files-spinner"),
                "Restore files",
                "Restore files to their state at this message",
                hovered,
                c,
                focus,
                (!loading).then(|| -> Press {
                    Box::new(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.restore_files(&uuid, cx);
                    }))
                }),
            ));
        }
        if u.actions {
            let rewinding = self.acts.forking.as_deref() == Some(acts::forkable_uuid(&u.uuid));
            let uuid = u.uuid.clone();
            let focus = self.pin_focus_handle(format!("fork:{}", u.uuid), cx);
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
                focus,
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

    /// The open dialog over the window (`claudius-dialog`, U27b).
    pub(super) fn restore_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (uuid, phase) = self
            .shown_rewind()
            .map(|r| (r.uuid.clone(), r.phase.clone()))
            .unzip();
        let spec = phase.as_ref().map(|p| {
            let stops = match p {
                RewindPhase::Preview(r) if !r.files_changed.is_empty() => 2,
                _ => 1,
            };
            ModalSpec {
                backdrop: "restore-files-backdrop".into(),
                card: "restore-files-dialog".into(),
                label: None,
                stops,
                max_width: 448,
                priority: Some(1),
                dismiss_on_backdrop: true,
                window_anchored: true,
            }
        });
        claudius_dialog::sync_modal(&mut self.acts.dialog, spec, window, cx);
        let (uuid, phase, modal) = (uuid?, phase?, self.acts.dialog.as_ref()?);
        let c = Colors::of(self.theme);
        let this = cx.entity().downgrade();
        let own = uuid.clone();
        let close: Rc<dyn Fn(&mut App)> = Rc::new(move |cx: &mut App| {
            let _ = this.update(cx, |v, cx| v.close_restore_of(&own, cx));
        });
        let amber_warning = |sel: &'static str, text: String| {
            div()
                .debug_selector(move || sel.into())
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
                .child(text.clone())
                .test_text(text)
        };
        let body = match phase {
            RewindPhase::Preview(r) if r.files_changed.is_empty() => div()
                .debug_selector(|| "restore-files-unknown".into())
                .child(title("Code changes unknown", h(c.foreground)))
                .child(note(UNKNOWN_NOTE, &c))
                .children(
                    acts::failed_backup_preview_note(&r)
                        .map(|w| amber_warning("rewind-failed-backup-preview", w)),
                )
                .child(div().flex().justify_end().child(plain_button(
                    "restore-close",
                    "Close",
                    modal.stop(0),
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
                    .children(
                        acts::failed_backup_preview_note(&r)
                            .map(|w| amber_warning("rewind-failed-backup-preview", w)),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(plain_button(
                                "restore-cancel",
                                "Cancel",
                                modal.stop(0),
                                &c,
                                close.clone(),
                            ))
                            .child(accent_button(
                                "restore-confirm",
                                "Restore files",
                                modal.stop(1),
                                &c,
                                Rc::new(move |cx: &mut App| {
                                    let _ =
                                        this.update(cx, |v, cx| v.confirm_restore_of(&uuid, cx));
                                }),
                            )),
                    )
            }
            RewindPhase::Done(r) => div()
                .debug_selector(|| "restore-files-done".into())
                .child(title(acts::done_title(&r), h(c.foreground)))
                .children(acts::done_note(&r).map(|n| note(n, &c)))
                .children(
                    acts::failed_backup_done_warning(&r)
                        .map(|w| amber_warning("rewind-failed-backup-warning", w)),
                )
                .children(
                    acts::skipped_warning(&r)
                        .map(|w| amber_warning("rewind-skipped-links-warning", w)),
                )
                .child(div().flex().justify_end().child(accent_button(
                    "restore-done",
                    "Done",
                    modal.stop(0),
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
                    modal.stop(0),
                    &c,
                    close.clone(),
                ))),
            RewindPhase::Loading => return None,
        };
        Some(modal.render(
            self.theme,
            body.into_any_element(),
            window,
            cx,
            |view, _, cx| view.close_restore(cx),
        ))
    }
}

/// `h2.mb-1.text-sm.font-semibold`, its text readable as drawn in tests.
fn title(text: &'static str, color: gpui_kit::Hsla) -> ObservedTextElement<Div> {
    div()
        .mb(px(4.))
        .text_size(px(14.))
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(text)
        .test_text(text)
}

/// `p.mb-3.text-xs.text-muted` (`break-words`), its text readable as
/// drawn in tests.
fn note(text: impl Into<SharedString>, c: &Colors) -> ObservedTextElement<Div> {
    let text = text.into();
    div()
        .mb(px(12.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(h(c.muted))
        .whitespace_normal()
        .child(text.clone())
        .test_text(text)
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
        .child({
            let count = acts::files_label(r.files_changed.len());
            div().child(count.clone()).test_text(count)
        })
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
                    .when(i == 0, |d| {
                        d.debug_selector(|| "restore-files-first".into())
                    })
                    .truncate()
                    .tooltip(tip(f.clone()))
                    .child(f.clone())
            }));
        key_scroll(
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
                .bar_selector("restore-files-list-scrollbar"),
            c.accent,
        )
    });
    div().child(stat).children(files)
}

/// `rounded-md border px-3 py-1.5 text-xs hover:bg-panel-2`: a `<button>`
/// named by its text (RewindFilesButton.tsx:205-210, :234-239, :293-298).
fn plain_button(
    id: &'static str,
    label: &'static str,
    focus: &FocusHandle,
    c: &Colors,
    on: Rc<dyn Fn(&mut App)>,
) -> A11yExtra<Stateful<Div>> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .pressable(AxRole::Button, label, c.accent)
        .track_focus(focus)
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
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
    focus: &FocusHandle,
    c: &Colors,
    on: Rc<dyn Fn(&mut App)>,
) -> A11yExtra<Stateful<Div>> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .pressable(AxRole::Button, label, c.foreground)
        .track_focus(focus)
        .rounded(px(6.))
        .bg(h(c.accent))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(h(step("white")))
        .hover(|s| s.opacity(0.9))
        .child(label)
        .on_click(move |_, _, cx| on(cx))
        .a11y()
}
