//! The AskUserQuestion card on screen (`AskUserQuestionPrompt.tsx`): the
//! live ask inline at the end of the transcript, or the resurrected modal.

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, BoxShadow, ClipboardEntry, ClipboardItem, Context, Div,
    Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Render, ScrollEvent, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, hsla, point, px,
};

use claudius_a11y::{A11yExt as _, FocusScroll as _, Pressable as _, Role, tab_leaves};
use claudius_gpui_theme::density;
use claudius_gpui_theme::tab_text::tab_text;
use claudius_gpui_theme::thin_scroll::thin_scroll;
use claudius_theme::chat::ChatSize;

use super::preview::HtmlPreview;
use super::style::{
    Colors, Look, a, button, caps, clickable, h, header_button, icon, step, tint, white,
};
use crate::arm::should_dismiss_on_backdrop_click;
use crate::ask::{
    ArrowOut, AskAnswer, AskForm, AskKey, AskMode, AskQuestion, AskStep, DroppedFile,
    PreviewContent, RightPane, arrow_out_of_other, is_rtl_text, session_chip, type_on_option_char,
};

/// The preview pane's padding (`p-4`).
const PANE_PX: f32 = 16.0;

/// What the card asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AskEvent {
    /// `onSubmit(answers)`.
    Submit(Vec<AskAnswer>),
    /// The header's X (`onCancel`).
    Cancel,
    /// Esc / the minimize button / a click outside the modal
    /// (`onMinimize ?? onCancel`).
    Dismiss,
}

/// Which row a pointer last pressed (CC 2.1.339 `pointerRowRef`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OptionRow {
    Option(usize),
    Other,
}

pub struct AskView {
    pub(crate) form: AskForm,
    mode: AskMode,
    has_minimize: bool,
    session_label: Option<String>,
    colors: Colors,
    chat_size: ChatSize,
    /// The "Other" field, shared by the questions (it shows the active one's
    /// draft).
    other: Option<Entity<TextareaState>>,
    /// The question the field holds the draft of.
    other_for: Option<usize>,
    /// The `focus_other` bump last acted on.
    focused_gen: u64,
    /// Per-option tab-stop focus handles (for arrow-key focus sync & typing-on-option).
    option_handles: Vec<FocusHandle>,
    /// Tab-stop focus handle for the "Other" row button.
    other_button: FocusHandle,
    /// Next's and Submit's focus handle (T07b2d6b): React keeps the one
    /// `<button>` for both (`{!isLast ? <button>Next</button> :
    /// <button>Submit</button>}`, AskUserQuestionPrompt.tsx:817-836), so a
    /// focus on Next stays on Submit when the last question comes, and on
    /// Next when Back leaves it.
    primary: FocusHandle,
    /// CC 2.1.337 — inline Escape from Other leaves the field for the Other row;
    /// the next activation of Other resumes the field instead of toggling it off.
    resume_other: bool,
    /// CC 2.1.339 — row last pressed by a pointer (so typing meant for the
    /// composer after clicking an inline option doesn't hijack it).
    pointer_row: Option<OptionRow>,
    /// CC 2.1.330 — whether the current pointer press started on the modal backdrop.
    backdrop_press: bool,
    /// The focused option's HTML preview, parsed (U08b); kept while another
    /// kind of preview shows.
    html_preview: Option<HtmlPreview>,
    /// The preview pane's scroll, both axes (U08p).
    preview_scroll: ScrollHandle,
    /// The plain-text preview's sideways scroll (U08t).
    preview_text_scroll: ScrollHandle,
    /// The `(active question, focused option)` last shown in the preview pane,
    /// so switching options or questions resets `preview_text_scroll`.
    preview_for: Option<(usize, usize)>,
    /// The card's focus (U08e): a press on the card background takes it,
    /// while a press on a pressable option focuses that option (inside the
    /// card, since U22l — matching Chromium focusing a clicked button), and
    /// the resurrected modal takes it when it opens (its first option's
    /// `focus()`, AskUserQuestionPrompt.tsx:183). While focus is on the
    /// card or any non-field control inside it, a paste goes into "Other"
    /// (`onPaste`).
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<AskEvent> for AskView {}

impl Focusable for AskView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AskView {
    pub fn new(
        request_id: String,
        questions: Vec<AskQuestion>,
        mode: AskMode,
        session_label: Option<String>,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Self {
        let opt_count = questions.first().map_or(0, |q| q.options.len());
        let option_handles = (0..opt_count)
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        AskView {
            form: AskForm::new(request_id, questions),
            mode,
            // The resurrected modal minimizes (it closes); the inline card
            // has no minimize.
            has_minimize: mode == AskMode::Modal,
            session_label,
            colors,
            chat_size: ChatSize::default(),
            other: None,
            other_for: None,
            focused_gen: 0,
            option_handles,
            other_button: cx.focus_handle().tab_stop(true),
            primary: cx.focus_handle(),
            resume_other: false,
            pointer_row: None,
            backdrop_press: false,
            html_preview: None,
            preview_scroll: ScrollHandle::new(),
            preview_text_scroll: ScrollHandle::new(),
            preview_for: None,
            focus: cx.focus_handle(),
            _subs: Vec::new(),
        }
    }

    pub fn form(&self) -> &AskForm {
        &self.form
    }

    pub fn request_id(&self) -> &str {
        &self.form.request_id
    }

    /// Settings → Chat size, as the host set it (the inline card's `--chat-col`).
    pub fn chat_size(&self) -> ChatSize {
        self.chat_size
    }

    pub fn set_chat_size(&mut self, size: ChatSize, cx: &mut Context<Self>) {
        if self.chat_size != size {
            self.chat_size = size;
            cx.notify();
        }
    }

    /// The "Other" field, once drawn.
    pub fn other_input(&self) -> Option<Entity<TextareaState>> {
        self.other.clone()
    }

    pub fn set_colors(&mut self, colors: Colors, session_label: Option<String>) {
        self.colors = colors;
        self.session_label = session_label;
    }

    /// The HTML preview as last built, once an HTML preview showed.
    pub fn html_preview(&self) -> Option<&HtmlPreview> {
        self.html_preview.as_ref()
    }

    /// The preview pane's scroll (U08p).
    pub fn preview_scroll(&self) -> &ScrollHandle {
        &self.preview_scroll
    }

    /// The plain-text preview's sideways scroll (U08t).
    pub fn preview_text_scroll(&self) -> &ScrollHandle {
        &self.preview_text_scroll
    }

    pub fn other_focused(&self, window: &Window, cx: &App) -> bool {
        self.other
            .as_ref()
            .is_some_and(|o| o.focus_handle(cx).is_focused(window))
    }

    /// The "Other" row button's focus handle.
    pub fn other_button_handle(&self) -> &FocusHandle {
        &self.other_button
    }

    /// An option row's focus handle (if created).
    pub fn option_handle(&self, i: usize) -> Option<&FocusHandle> {
        self.option_handles.get(i)
    }

    fn sync_option_handles(&mut self, cx: &mut Context<Self>) {
        let need = self.form.question().map_or(0, |q| q.options.len());
        while self.option_handles.len() < need {
            self.option_handles.push(cx.focus_handle().tab_stop(true));
        }
    }

    fn focus_highlighted_option(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.option_handles.get(self.form.focused_option) {
            window.focus(h, cx);
        }
    }

    fn step(&mut self, step: AskStep, cx: &mut Context<Self>) {
        match step {
            AskStep::Stay => {}
            AskStep::Submit(answers) => cx.emit(AskEvent::Submit(answers)),
            AskStep::Dismiss => cx.emit(AskEvent::Dismiss),
        }
        cx.notify();
    }

    /// The modal's keyboard (forwarded by the overlays; the inline card
    /// takes none).
    pub fn key(&mut self, key: AskKey, in_field: bool, cx: &mut Context<Self>) -> bool {
        if self.mode != AskMode::Modal {
            return false;
        }
        let step = self.form.key(key, in_field);
        let handled = key == AskKey::Escape || !in_field;
        self.step(step, cx);
        handled
    }

    /// Window-aware modal keyboard handler (CC 2.1.330): moves real focus with
    /// the highlight, lets ArrowUp/ArrowDown leave the "Other" textarea at its
    /// edges, steps Up from the Other row to the last option, and preserves
    /// Enter's button meaning when focus is on a non-option control.
    pub fn key_in_window(
        &mut self,
        key: AskKey,
        in_field: bool,
        modified_for_arrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.mode != AskMode::Modal {
            return false;
        }
        self.sync_option_handles(cx);
        if key == AskKey::Escape {
            self.step(AskStep::Dismiss, cx);
            return true;
        }
        if in_field {
            // CC 2.1.330 — ArrowUp/ArrowDown from the edge of Other's textarea
            // returns to the option list.
            if let Some(other) = &self.other
                && other.focus_handle(cx).is_focused(window)
            {
                let arrow_key = match key {
                    AskKey::Up => Some("up"),
                    AskKey::Down => Some("down"),
                    _ => None,
                };
                if let Some(ak) = arrow_key {
                    let state = other.read(cx);
                    let value = state.value();
                    let range = state.selected_range();
                    if let Some(out) = arrow_out_of_other(
                        ak,
                        modified_for_arrow,
                        value.as_ref(),
                        Some(range.start),
                        Some(range.end),
                    ) {
                        let n = self.form.question().map_or(0, |q| q.options.len());
                        if n > 0 {
                            self.pointer_row = None;
                            self.form.focused_option = match out {
                                ArrowOut::Up => n - 1,
                                ArrowOut::Down => 0,
                            };
                            self.focus_highlighted_option(window, cx);
                            cx.notify();
                            return true;
                        }
                    }
                }
            }
            return false;
        }
        let n = self.form.question().map_or(0, |q| q.options.len());
        match key {
            AskKey::Up | AskKey::Down => {
                self.pointer_row = None;
                let from = if self.other_button.is_focused(window) {
                    n
                } else {
                    self.form.focused_option
                };
                let next = if key == AskKey::Down {
                    (from + 1).min(n.saturating_sub(1))
                } else {
                    from.saturating_sub(1)
                };
                self.form.focused_option = next;
                self.focus_highlighted_option(window, cx);
                cx.notify();
                true
            }
            AskKey::Digit(_) => {
                let step = self.form.key(key, false);
                self.focus_highlighted_option(window, cx);
                self.step(step, cx);
                true
            }
            AskKey::Enter => {
                let on_other_control = self.other_button.is_focused(window);
                let step = self.form.key_with_control(key, false, on_other_control);
                self.step(step, cx);
                true
            }
            _ => {
                let step = self.form.key(key, false);
                self.step(step, cx);
                true
            }
        }
    }

    pub fn pick(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(label) = self
            .form
            .question()
            .and_then(|q| q.options.get(i))
            .map(|o| o.label.clone())
        else {
            return;
        };
        self.form.pick(&label);
        self.form.focused_option = i;
        cx.notify();
    }

    pub fn pick_other(&mut self, cx: &mut Context<Self>) {
        self.form.pick_other();
        cx.notify();
    }

    fn pick_other_in_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // CC 2.1.337 — back into the field after an Escape, not a toggle-off
        // that would throw the typed answer away.
        if self.resume_other {
            self.resume_other = false;
            if self.form.working().show_other
                && let Some(other) = &self.other
            {
                let handle = other.focus_handle(cx);
                window.focus(&handle, cx);
                cx.notify();
                return;
            }
        }
        self.pick_other(cx);
    }

    pub fn set_active(&mut self, i: usize, cx: &mut Context<Self>) {
        self.form.set_active(i);
        cx.notify();
    }

    pub fn submit(&mut self, cx: &mut Context<Self>) {
        let step = self.form.submit();
        self.step(step, cx);
    }

    /// Text into "Other" as if typed (the tests; a drop's text).
    pub fn append_to_other(&mut self, text: &str, cx: &mut Context<Self>) {
        self.form.append_to_other(text);
        self.other_for = None;
        cx.notify();
    }

    /// A paste outside a text field: into "Other" (`onPaste`).
    pub fn paste(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let taken = self.form.paste(text);
        if taken {
            self.other_for = None;
            cx.notify();
        }
        taken
    }

    /// A clipboard pasted on the card: its text (`getData("text/plain")`,
    /// AskUserQuestionPrompt.tsx:138) through [`Self::paste`]. An image or
    /// copied files carry no text, so nothing is taken (the TS reads only
    /// the text).
    pub fn paste_item(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let text: String = item
            .entries()
            .iter()
            .filter_map(|e| match e {
                ClipboardEntry::String(s) => Some(s.text.as_str()),
                _ => None,
            })
            .collect();
        self.paste(&text, cx)
    }

    /// Files dropped on the resurrected modal (`onDrop`,
    /// AskUserQuestionPrompt.tsx:166): the ones that aren't images go into
    /// "Other" as `@path`. The inline card takes no drop (:167): the chat's
    /// drop zone gives its files to the composer.
    pub fn drop_paths(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) -> bool {
        if self.mode != AskMode::Modal {
            return false;
        }
        let files: Vec<DroppedFile> = paths
            .paths()
            .iter()
            .map(|p| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                DroppedFile {
                    path: Some(p.to_string_lossy().into_owned()),
                    image: claudius_composer::intake::image_media_type(&name).is_some(),
                    name,
                }
            })
            .collect();
        let taken = self.form.drop_files(&files);
        if taken {
            cx.notify();
        }
        taken
    }

    /// A key on the card. The TS's `onPaste` sits on the card's root
    /// (AskUserQuestionPrompt.tsx:321): it hears a paste whose target is
    /// inside the card, and returns for a field's own (:134). Here the
    /// card's key listener sees Cmd+V (Ctrl+V off macOS, the inputs'
    /// binding) while focus is on the card or a descendant control inside
    /// it (such as a focused option button since U22l): a focused field
    /// inside it (the "Other" box) takes its `Paste` binding first. The
    /// key goes on to the window's listeners: the browser's paste is an
    /// event of its own, and the keydown still bubbles.
    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        if ks.key == "v"
            && ks.modifiers == Modifiers::secondary_key(cx)
            && let Some(item) = cx.read_from_clipboard()
        {
            self.paste_item(&item, cx);
            return;
        }
        // CC 2.1.337 — inline Escape inside the Other textarea leaves the field
        // for the Other row, keeping what was typed.
        if self.mode == AskMode::Inline && ks.key == "escape" && self.other_focused(window, cx) {
            self.resume_other = true;
            window.focus(&self.other_button, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // CC 2.1.339 — moving with Tab or Arrow clears pointerRowRef.
        if ks.key == "tab" || matches!(ks.key.as_str(), "up" | "down" | "left" | "right") {
            self.pointer_row = None;
            return;
        }
        // CC 2.1.339 — typing a printable non-space, non-digit key on a
        // keyboard-focused option row (or the Other row) starts answering in
        // Other.
        if self.other_focused(window, cx) {
            return;
        }
        let focused_row = if self.other_button.is_focused(window) {
            Some(OptionRow::Other)
        } else {
            self.option_handles
                .iter()
                .position(|h| h.is_focused(window))
                .map(OptionRow::Option)
        };
        let Some(row) = focused_row else {
            return;
        };
        if self.pointer_row == Some(row) {
            return;
        }
        let m = ks.modifiers;
        let modified = m.control || m.alt || m.platform || m.function;
        let key_str = ks.key_char.as_deref().unwrap_or(ks.key.as_str());
        if let Some(ch) = type_on_option_char(key_str, modified) {
            self.resume_other = false;
            self.append_to_other(ch, cx);
            cx.stop_propagation();
        }
    }

    /// Keeps the "Other" field on the active question's draft, and focuses
    /// it when the form asked to.
    fn sync_other(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.form.working().show_other {
            return;
        }
        let other = match &self.other {
            Some(o) => o.clone(),
            None => {
                let o = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .rows(2)
                        .placeholder("Type your answer\u{2026}")
                });
                let sub = cx.subscribe(&o, |this: &mut Self, o, e: &InputEvent, cx| match e {
                    InputEvent::Focus => {
                        this.resume_other = false;
                    }
                    InputEvent::Change => {
                        let v = o.read(cx).value().to_string();
                        if this.form.working().custom != v {
                            this.form.set_custom(&v);
                            cx.notify();
                        }
                    }
                    // ⌘/Ctrl+Enter (`onSubmitShortcut`).
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => {
                        let step = this.form.advance();
                        this.step(step, cx);
                    }
                    _ => {}
                });
                self._subs.push(sub);
                self.other = Some(o.clone());
                o
            }
        };
        let custom = self.form.working().custom;
        if self.other_for != Some(self.form.active) || other.read(cx).value().as_ref() != custom {
            // A controlled textarea's programmatic value puts the caret at
            // the end (HTML's value setter), so text pasted on the card and
            // then typed follows it (U08e).
            let end = custom.len();
            other.update(cx, |o, cx| {
                o.set_value(custom, window, cx);
                o.set_selected_range(end..end, cx);
            });
            self.other_for = Some(self.form.active);
        }
        if self.form.focus_other != self.focused_gen {
            self.focused_gen = self.form.focus_other;
            let handle = other.focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    /// Builds the focused option's HTML preview when it changed, and resets
    /// the plain-text preview's scroll when switching options or questions.
    fn sync_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.right_pane() != RightPane::Preview {
            return;
        }
        let key = (self.form.active, self.form.focused_option);
        if self.preview_for != Some(key) {
            self.preview_for = Some(key);
            self.preview_text_scroll.set_offset(point(px(0.), px(0.)));
        }
        if let (PreviewContent::Html(raw), _) = self.form.preview() {
            HtmlPreview::sync(&mut self.html_preview, &raw, window, cx);
        }
    }

    fn tick(on: bool, square: bool, c: &Colors) -> Div {
        div()
            .mt(px(2.))
            .size(px(16.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .map(|d| {
                if square {
                    d.rounded(px(3.))
                } else {
                    d.rounded_full()
                }
            })
            .border_color(if on { h(c.accent) } else { h(c.border) })
            .when(on, |d| d.bg(h(c.accent)))
            .children(on.then(|| icon("Check", 12., white())).flatten())
    }

    fn other_box(&self, selector: &'static str, height: f32) -> Option<AnyElement> {
        let other = self.other.as_ref()?;
        Some(
            tab_leaves(div())
                .debug_selector(move || selector.into())
                .child(Textarea::new(other).h(px(height)))
                .into_any_element(),
        )
    }

    fn header(&self, q: &AskQuestion, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let green = tint(&c, "emerald-300", "emerald-700");
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(h(c.border))
            .px(px(16.))
            .py(px(12.))
            .text_size(px(12.))
            .line_height(gpui_kit::relative(4. / 3.))
            .child(
                div()
                    .rounded(px(6.))
                    .bg(a(c.accent, 15.))
                    .px(px(8.))
                    .py(px(2.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(h(c.accent))
                    .child("QUESTION"),
            );
        if let Some(label) = session_chip(self.session_label.as_deref()) {
            row = row.child(
                div()
                    .debug_selector(|| "ask-session-label".into())
                    .max_w(px(256.))
                    .truncate()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .px(px(8.))
                    .py(px(2.))
                    .child(label.to_owned()),
            );
        }
        row = row.child(
            div()
                .debug_selector(|| "ask-position".into())
                .text_color(h(c.muted))
                .child(self.form.position()),
        );
        if q.multi_select {
            row = row.child(
                div()
                    .debug_selector(|| "ask-multiselect-badge".into())
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(a(step("emerald-400"), 40.))
                    .bg(a(step("emerald-400"), 10.))
                    .px(px(8.))
                    .py(px(2.))
                    .text_size(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(green)
                    .children(icon("CheckSquare", 12., green))
                    .child("MULTIPLE CHOICE"),
            );
        }
        let chips = self.form.chips();
        if !chips.is_empty() {
            let mut strip = div().ml(px(8.)).flex().flex_1().items_center().gap(px(4.));
            for (i, chip) in chips.into_iter().enumerate() {
                let active = i == self.form.active;
                let ready = self.form.is_ready(i);
                let (border, bg, fg) = if active {
                    (h(c.accent), a(c.accent, 15.), h(c.foreground))
                } else if ready {
                    (
                        a(step("emerald-400"), 40.),
                        a(step("emerald-400"), 10.),
                        tint(&c, "emerald-200", "emerald-700"),
                    )
                } else {
                    (h(c.border), h(c.panel_2), h(c.muted))
                };
                let idle = !active && !ready;
                strip = strip.child(
                    clickable(format!("ask-tab-{i}"))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .px(px(8.))
                        .py(px(2.))
                        .text_size(px(10.))
                        .text_color(fg)
                        .when(idle, |d| d.hover(move |s| s.bg(h(c.panel))))
                        .pressable(Role::Tab, chip.clone(), c.accent)
                        .aria_selected(active)
                        .children(ready.then(|| icon("Check", 12., fg)).flatten())
                        .child(chip)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_active(i, cx)))
                        .a11y(),
                );
            }
            row = row.child(strip);
        }
        let mut first_right = true;
        if self.has_minimize {
            first_right = false;
            row = row.child(
                header_button("ask-minimize", "Minus", &c)
                    .ml_auto()
                    .pressable(Role::Button, "Minimize", c.accent)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AskEvent::Dismiss)))
                    .a11y(),
            );
        }
        row.child(
            header_button("ask-cancel", "X", &c)
                .when(first_right, |d| d.ml_auto())
                .pressable(Role::Button, "Cancel", c.accent)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(AskEvent::Cancel)))
                .a11y(),
        )
    }

    fn options(&self, q: &AskQuestion, pane: RightPane, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let w = self.form.working();
        let green = tint(&c, "emerald-300", "emerald-700");
        let mut intro = div().px(px(20.)).pb(px(12.)).pt(px(16.));
        if !q.header.is_empty() {
            intro = intro.child(
                caps(q.header.clone(), &c)
                    .text_size(px(10.))
                    .line_height(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .mb(px(4.))
                    .when(is_rtl_text(&q.header), |d| d.text_right())
                    .debug_selector(|| "ask-question-header".into()),
            );
        }
        intro = intro.child(
            div()
                .debug_selector(|| "ask-question".into())
                .text_size(px(14.))
                .line_height(px(19.25))
                .font_weight(FontWeight::MEDIUM)
                .when(is_rtl_text(&q.question), |d| d.text_right())
                .child(q.question.clone()),
        );
        if let Some((hint, count)) = self.form.multi_hint() {
            intro = intro.child(
                div()
                    .debug_selector(|| "ask-multiselect-hint".into())
                    .mt(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .line_height(px(16.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(green)
                    .children(icon("CheckSquare", 12., green))
                    .child(hint)
                    .children(count.map(|n| div().text_color(h(c.muted)).child(n))),
            );
        }
        let mut list = div().flex_1().px(px(8.)).pb(px(8.));
        for (i, opt) in q.options.iter().enumerate() {
            let selected = w.selected_labels.contains(&opt.label);
            let focused = i == self.form.focused_option;
            let (border, bg) = if selected {
                (h(c.accent), a(c.accent, 10.))
            } else if focused {
                (h(c.border), h(c.panel_2))
            } else {
                (gpui_kit::transparent_black(), gpui_kit::transparent_black())
            };
            let role = if q.multi_select {
                Role::CheckBox
            } else {
                Role::RadioButton
            };
            let opt_handle = self.option_handles.get(i).cloned();
            list = list.child(
                clickable(format!("ask-option-{i}"))
                    .mb(px(4.))
                    .flex()
                    .items_start()
                    .gap(px(12.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .px(px(12.))
                    .py(px(8.))
                    .child(Self::tick(selected, q.multi_select, &c))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .debug_selector(move || format!("ask-option-label-{i}"))
                                    .text_size(px(14.))
                                    .line_height(px(20.))
                                    .truncate()
                                    .when(is_rtl_text(&opt.label), |d| d.text_right())
                                    .child(opt.label.clone()),
                            )
                            .when(!opt.description.is_empty(), |d| {
                                d.child(
                                    div()
                                        .debug_selector(move || {
                                            format!("ask-option-description-{i}")
                                        })
                                        .mt(px(2.))
                                        .text_size(px(11.))
                                        .line_height(px(15.125))
                                        .text_color(h(c.muted))
                                        .when(is_rtl_text(&opt.description), |d| d.text_right())
                                        .child(opt.description.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("ask-option-kbd-{i}"))
                            .ml(px(8.))
                            .mt(px(2.))
                            .flex_none()
                            .rounded(px(3.))
                            .border_1()
                            .border_color(h(c.border))
                            .bg(h(c.panel_2))
                            .px(px(4.))
                            .font_family(claudius_gpui_theme::fonts::MONO)
                            .text_size(px(10.))
                            .line_height(px(15.))
                            .text_color(h(c.muted))
                            .child(format!("{}", i + 1)),
                    )
                    // `onMouseEnter`, on a real move only: the preview beside
                    // the rows changes the card's height, which slides the
                    // rows under a still pointer. GPUI re-hovers on every
                    // layout, so hover-to-focus flipped between two rows'
                    // previews each frame.
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| {
                        if this.form.focused_option != i {
                            this.form.focused_option = i;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, _| {
                            this.pointer_row = Some(OptionRow::Option(i));
                        }),
                    )
                    .pressable(role, opt.label.clone(), c.accent)
                    .when_some(opt_handle, |d, fh| d.track_focus(&fh))
                    .toggle(selected)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(i, cx)))
                    .a11y(),
            );
        }
        let (border, bg) = if w.show_other {
            (h(c.accent), a(c.accent, 10.))
        } else {
            (gpui_kit::transparent_black(), gpui_kit::transparent_black())
        };
        let other_role = if q.multi_select {
            Role::CheckBox
        } else {
            Role::RadioButton
        };
        list = list.child(
            clickable("ask-option-other")
                .when(!w.show_other, |d| d.hover(move |s| s.bg(a(c.panel_2, 60.))))
                .mb(px(4.))
                .flex()
                .items_start()
                .gap(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(border)
                .bg(bg)
                .px(px(12.))
                .py(px(8.))
                .child(Self::tick(w.show_other, q.multi_select, &c))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .debug_selector(|| "ask-option-other-label".into())
                                .text_size(px(14.))
                                .line_height(px(20.))
                                .child("Other"),
                        )
                        .child(
                            div()
                                .debug_selector(|| "ask-option-other-description".into())
                                .mt(px(2.))
                                .text_size(px(11.))
                                .line_height(px(15.125))
                                .text_color(h(c.muted))
                                .child("Provide your own answer"),
                        ),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, _| {
                        this.pointer_row = Some(OptionRow::Other);
                    }),
                )
                .pressable(other_role, "Other", c.accent)
                .track_focus(&self.other_button)
                .toggle(w.show_other)
                .on_click(cx.listener(|this, _, window, cx| this.pick_other_in_window(window, cx)))
                .a11y(),
        );
        // The field under "Other" when the right pane holds a preview.
        if w.show_other && pane != RightPane::Other {
            list = list.children(
                self.other_box("ask-other-input-inline", 56.)
                    .map(|b| div().mb(px(8.)).px(px(12.)).child(b)),
            );
        }
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .map(|d| {
                if pane == RightPane::Empty {
                    d.w_full()
                } else {
                    d.w(gpui_kit::relative(0.4))
                        .flex_none()
                        .border_r_1()
                        .border_color(h(c.border))
                }
            })
            .child(intro)
            .child(list)
    }

    fn right(&self, pane: RightPane, window: &Window) -> Option<AnyElement> {
        let c = self.colors;
        match pane {
            RightPane::Empty => None,
            RightPane::Other => Some(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .p(px(16.))
                    .child(
                        div()
                            .debug_selector(|| "ask-other-header".into())
                            .mb(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .children(icon("Pencil", 12., h(c.muted)))
                            .child(
                                caps("Your answer", &c)
                                    .text_size(px(10.))
                                    .line_height(px(15.)),
                            ),
                    )
                    .children(self.other_box("ask-other-input", 180.))
                    .into_any_element(),
            ),
            RightPane::Preview => {
                let (content, label) = self.form.preview();
                // `overflow-y-auto` makes x `auto` too (CSS Overflow 3
                // §3.1): content wider than the canvas scrolls sideways
                // (U08p), the spacer below holding its measured width.
                let html = match (&content, &self.html_preview) {
                    (PreviewContent::Html(_), Some(p)) => Some(p.scroll_extent().clone()),
                    _ => None,
                };
                let mut pane = div()
                    .debug_selector(|| "ask-preview".into())
                    .size_full()
                    .flex()
                    .flex_col()
                    .p(px(PANE_PX));
                if !label.is_empty() {
                    pane = pane.child(
                        caps(format!("Preview \u{00B7} {label}"), &c)
                            .text_size(px(10.))
                            .line_height(px(15.))
                            .mb(px(8.))
                            .debug_selector(|| "ask-preview-label".into()),
                    );
                }
                pane = pane.child(match content {
                    PreviewContent::None => div()
                        .debug_selector(|| "ask-preview-empty".into())
                        .text_size(px(11.))
                        .line_height(px(16.5))
                        .italic()
                        .text_color(h(c.muted))
                        .child("No preview for this option.")
                        .into_any_element(),
                    // Rendered natively on the TS's light box (U08b);
                    // `sync_preview` parsed it before this frame.
                    PreviewContent::Html(_) => match &self.html_preview {
                        Some(p) => p.element(&c, window),
                        None => div().into_any_element(),
                    },
                    // Plain text (`<pre class="whitespace-pre overflow-x-auto ...">`,
                    // AskUserQuestionPrompt.tsx:789): scrolls sideways inside the
                    // bordered box rather than scrolling the outer pane (U08t).
                    PreviewContent::Text(text) => {
                        let handle = self.preview_text_scroll.clone();
                        div()
                            .debug_selector(|| "ask-preview-text".into())
                            .flex_none()
                            .w_full()
                            .min_w_0()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(h(c.border))
                            .bg(a(c.panel_2, 40.))
                            .overflow_hidden()
                            .child(
                                div()
                                    .id("ask-preview-text-scroll")
                                    .debug_selector(|| "ask-preview-text-scroll".into())
                                    .w_full()
                                    .flex()
                                    .overflow_x_scroll()
                                    .restrict_scroll_to_axis()
                                    .on_scroll(move |event: &ScrollEvent, window, cx| {
                                        let delta = event.delta.pixel_delta(window.line_height());
                                        let dx = delta.x;
                                        let max_x = handle.max_offset().x;
                                        if max_x > px(0.)
                                            && dx != px(0.)
                                            && dx.abs() >= delta.y.abs()
                                        {
                                            let before = handle.offset().x - dx;
                                            if (dx < px(0.) && before > -max_x)
                                                || (dx > px(0.) && before < px(0.))
                                            {
                                                cx.stop_propagation();
                                            }
                                        }
                                    })
                                    .child(
                                        div()
                                            .flex_none()
                                            .min_w_full()
                                            .flex()
                                            .flex_col()
                                            .p(px(12.))
                                            .font_family(claudius_gpui_theme::fonts::MONO)
                                            .text_size(px(12.))
                                            .line_height(px(19.5))
                                            .whitespace_nowrap()
                                            .children(
                                                // No line after the text's last
                                                // `\n`, as Chromium's `<pre>`
                                                // (U36c2n).
                                                claudius_gpui_theme::tab_text::laid_out(&text)
                                                    .split('\n')
                                                    .enumerate()
                                                    .map(|(i, l)| {
                                                        div()
                                                            .debug_selector(move || {
                                                                format!("ask-preview-text-line-{i}")
                                                            })
                                                            .child(tab_text(l.to_owned()))
                                                    })
                                                    .collect::<Vec<_>>(),
                                            ),
                                    )
                                    .scroll_focus_into_view(&self.preview_text_scroll)
                                    .keyboard_scroll(c.accent),
                            )
                            .into_any_element()
                    }
                });
                if let Some(e) = &html {
                    pane = pane.child(div().flex_none().h(px(0.)).w(px(e.spacer(PANE_PX))));
                }
                Some(
                    thin_scroll("ask-preview", pane)
                        .handle(self.preview_scroll.clone())
                        .frame(|f| f.min_w_0().flex_1().flex().flex_col())
                        .bar_selector("ask-preview-scrollbar")
                        .wrap_scroller(move |body, handle| {
                            body.scroll_focus_into_view(handle)
                                .keyboard_scroll(c.accent)
                                .into_any_element()
                        })
                        .into_any_element(),
                )
            }
        }
    }

    /// The card's `rounded-2xl` (AskUserQuestionPrompt.tsx:347).
    const CARD_RADIUS: f32 = 16.;

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let ready = self.form.is_ready(self.form.active);
        let mut right = div().ml_auto().flex().items_center().gap(px(8.));
        if self.form.active > 0 {
            right = right.child(
                button("ask-prev", "Back", Look::Secondary, true, false, &c).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.form.back();
                        cx.notify();
                    },
                )),
            );
        }
        // One handle for Next and Submit (React's one `<button>`), a Tab
        // stop while enabled (`pressable_or_disabled`'s rule).
        let primary = |enabled: bool| self.primary.clone().tab_stop(enabled);
        right = if !self.form.is_last() {
            right.child(
                button("ask-next", "Next", Look::Primary, true, !ready, &c)
                    .children(icon("ArrowRight", 12., white()))
                    .when(ready, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            this.form.next();
                            cx.notify();
                        }))
                    })
                    .track_focus(&primary(ready)),
            )
        } else {
            let all = self.form.all_ready();
            right.child(
                button("ask-submit", "Submit", Look::Primary, true, !all, &c)
                    .when(all, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                    })
                    .track_focus(&primary(all)),
            )
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(h(c.border))
            .bg(a(c.panel_2, 40.))
            // The card's last row: its background on the card's inner
            // curve, which `overflow-hidden rounded-2xl` clips it to
            // (U21c2y).
            .rounded_b(super::style::inner_radius(Self::CARD_RADIUS))
            .px(px(16.))
            .py(px(8.))
            .text_size(px(12.))
            .line_height(px(16.))
            .child(
                div()
                    .debug_selector(|| "ask-hint".into())
                    .text_color(h(c.muted))
                    .child(self.form.hint(self.mode, self.has_minimize)),
            )
            .child(right)
    }
}

impl Render for AskView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(q) = self.form.question().cloned() else {
            return div().into_any_element();
        };
        self.sync_option_handles(cx);
        self.sync_other(window, cx);
        self.sync_preview(window, cx);
        let c = self.colors;
        let inline = self.mode == AskMode::Inline;
        let pane = self.form.right_pane();

        let mut card = div()
            .debug_selector(|| "ask-user-question".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .w_full()
            .overflow_hidden()
            .rounded(px(Self::CARD_RADIUS))
            .bg(h(c.panel))
            .text_color(h(c.foreground))
            .border_1();
        card = if inline {
            let lg = hsla(0., 0., 0., 0.1);
            // `shadow-lg`, then `ring-1 ring-[var(--accent)]/20` (Tailwind
            // composes `--tw-ring-shadow` on top of `--tw-shadow`, and GPUI
            // paints `box_shadow` in Vec order so the later ring paints over
            // the drop shadow).
            card.max_h(window.viewport_size().height * 0.7)
                .border_color(a(c.accent, 50.))
                .shadow(vec![
                    BoxShadow::new(px(0.), px(10.), lg)
                        .blur_radius(px(15.))
                        .spread_radius(px(-3.)),
                    BoxShadow::new(px(0.), px(4.), lg)
                        .blur_radius(px(6.))
                        .spread_radius(px(-4.)),
                    BoxShadow::new(px(0.), px(0.), a(c.accent, 20.)).spread_radius(px(1.)),
                ])
        } else {
            card.max_w(px(896.))
                .max_h(window.viewport_size().height * 0.85)
                .border_color(h(c.border))
                .shadow_2xl()
        };
        if inline {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(h(c.border))
                    .bg(a(c.panel_2, 40.))
                    // The card's first row: on its inner curve (U21c2y).
                    .rounded_t(super::style::inner_radius(Self::CARD_RADIUS))
                    .px(px(16.))
                    .py(px(6.))
                    .text_size(px(12.))
                    .line_height(gpui_kit::relative(4. / 3.))
                    .children(icon("Wrench", 14., h(c.accent)))
                    .child(
                        div()
                            .font_family(claudius_gpui_theme::fonts::MONO)
                            .child("AskUserQuestion"),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(10.))
                            .text_color(h(c.accent))
                            .child(div().size(px(8.)).rounded_full().bg(h(c.accent)))
                            .child("Waiting for your answer"),
                    ),
            );
        }
        card = card
            .child(self.header(&q, cx))
            .child(
                div()
                    .flex()
                    .min_h_0()
                    .flex_1()
                    .child(self.options(&q, pane, cx))
                    .children(self.right(pane, window)),
            )
            .child(self.footer(cx));

        if inline {
            // In the chat column, as the transcript's rows are.
            let (col, _) = density::chat_column(window.viewport_size().width, self.chat_size);
            return div()
                .debug_selector(|| "ask-user-question-inline".into())
                .w_full()
                .px(px(16.))
                .pt(px(8.))
                .pb(px(12.))
                .child(div().mx_auto().w_full().max_w(col).child(card))
                .into_any_element();
        }
        // The modal: a click on the dimmed area dismisses ONLY when the press
        // also started on the backdrop itself (CC 2.1.330 — dragging a text
        // selection out of the panel onto the backdrop must not close it).
        // Capture-phase listeners run top-down (`ask-backdrop` -> `ask-modal`),
        // so a press inside `ask-modal` resets `backdrop_press` to `false`
        // without stopping propagation to text selection or inputs inside it.
        div()
            .id("ask-backdrop")
            .debug_selector(|| "ask-backdrop".into())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .bg(gpui_kit::black().opacity(0.6))
            .occlude()
            .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, _| {
                this.backdrop_press = true;
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                let started = std::mem::take(&mut this.backdrop_press);
                if should_dismiss_on_backdrop_click(started, true) {
                    cx.emit(AskEvent::Dismiss);
                }
            }))
            // `onDrop` on the modal's root, the dimmed area included
            // (AskUserQuestionPrompt.tsx:325): the backdrop sits over the
            // chat, so a drop here never reaches the chat's drop zone.
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.drop_paths(paths, cx);
            }))
            .child(
                div()
                    .id("ask-modal")
                    .w_full()
                    .flex()
                    .justify_center()
                    .capture_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, _, _| {
                        this.backdrop_press = false;
                    }))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(card),
            )
            .into_any_element()
    }
}
