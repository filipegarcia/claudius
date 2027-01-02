//! The AskUserQuestion card on screen (`AskUserQuestionPrompt.tsx`): the
//! live ask inline at the end of the transcript, or the resurrected modal.

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, BoxShadow, ClipboardEntry, ClipboardItem, Context, Div,
    Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Render, ScrollEvent, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, hsla, point, px,
};

use claudius_a11y::{
    A11yExt as _, FocusScroll as _, Pressable as _, Role, field, scroll_by_key, tab_leaves,
};
use claudius_gpui_theme::density;
use claudius_gpui_theme::tab_text::tab_text;
use claudius_gpui_theme::thin_scroll::{thin_scroll, thin_scroll_y};
use claudius_theme::chat::ChatSize;

use super::preview::HtmlPreview;
use super::style::{
    Colors, Look, a, button, caps, clickable, h, header_button, hinted, icon, step, tint, titled,
    white,
};
use crate::arm::should_dismiss_on_backdrop_click;
use crate::ask::{
    ArrowOut, AskAnswer, AskForm, AskKey, AskMode, AskOption, AskQuestion, AskStep, DroppedFile,
    PreviewContent, RightPane, arrow_out_of_other, is_rtl_text, session_chip, type_on_option_char,
};

/// The preview pane's padding (`p-4`).
const PANE_PX: f32 = 16.0;

/// Tailwind's `sm`, `md` and `lg` window widths: the number badges show
/// from the first, the pane beside the options from the second (the options
/// take half, AskUserQuestionPrompt.tsx:579), and from the third they take
/// two fifths.
const SM_PX: f32 = 640.0;
const MD_PX: f32 = 768.0;
const LG_PX: f32 = 1024.0;

/// The options' share of the card beside a pane in a window `width` wide;
/// `None` where the pane is hidden and they take it all.
fn options_share(width: Pixels) -> Option<f32> {
    if width < px(MD_PX) {
        None
    } else if width < px(LG_PX) {
        Some(0.5)
    } else {
        Some(0.4)
    }
}

/// What has the keyboard, for the modal's Enter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holder {
    /// An option row or the "Other" row.
    Row(OptionRow),
    /// Another control: its own Enter.
    Control,
    /// Nothing that takes Enter (the card, the page).
    Page,
}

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
    pub(super) session_label: Option<String>,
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
    /// The question's and its options' scroll. Its children are the
    /// question, one per option, "Other", and the field under it.
    options_scroll: ScrollHandle,
    /// The question chips' sideways scroll.
    tabs_scroll: ScrollHandle,
    /// The question last drawn, and whether it showed "Other"'s field: a
    /// change moves the focus ([`Self::sync_focus`]).
    shown: Option<(usize, bool)>,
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
    _tab: Option<Subscription>,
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
        // The window's root takes Tab as an action, before any key listener
        // of the card's (GF333).
        let tab = (mode == AskMode::Modal).then(|| {
            let card = cx.weak_entity();
            cx.intercept_keystrokes(move |ev, window, cx| {
                let k = &ev.keystroke;
                if k.key == "tab"
                    && !k.modifiers.modified()
                    && card
                        .update(cx, |v, cx| v.tab_to_next_question(window, cx))
                        .unwrap_or(false)
                {
                    cx.stop_propagation();
                }
            })
        });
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
            options_scroll: ScrollHandle::new(),
            tabs_scroll: ScrollHandle::new(),
            shown: None,
            preview_scroll: ScrollHandle::new(),
            preview_text_scroll: ScrollHandle::new(),
            preview_for: None,
            focus: cx.focus_handle(),
            _tab: tab,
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

    /// The options' scroll.
    pub fn options_scroll(&self) -> &ScrollHandle {
        &self.options_scroll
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

    /// Focuses the highlighted option and scrolls it into view, as
    /// `focus()` does in a browser. The modal's focus starts there, unless
    /// the user is typing elsewhere (AskUserQuestionPrompt.tsx:253).
    pub fn focus_highlighted_option(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_option_handles(cx);
        let i = self.form.focused_option;
        let n = self.form.question().map_or(0, |q| q.options.len());
        if i < n
            && let Some(h) = self.option_handles.get(i)
        {
            window.focus(h, cx);
            self.reveal(i + 1, window, cx);
        }
    }

    /// Scrolls the options' child `ix` into view: now, and once more after
    /// the next frame, when a card just opened or resized has its new
    /// height.
    fn reveal(&self, ix: usize, window: &Window, cx: &mut Context<Self>) {
        self.options_scroll.scroll_to_item(ix);
        cx.defer_in(window, move |this, _, cx| {
            this.options_scroll.scroll_to_item(ix);
            cx.notify();
        });
    }

    /// The option row that has the focus.
    fn focused_option_row(&self, window: &Window) -> Option<usize> {
        let n = self.form.question().map_or(0, |q| q.options.len());
        self.option_handles
            .iter()
            .take(n)
            .position(|h| h.is_focused(window))
    }

    fn holder(&self, window: &Window, cx: &App) -> Holder {
        if let Some(i) = self.focused_option_row(window) {
            Holder::Row(OptionRow::Option(i))
        } else if self.other_button.is_focused(window) {
            Holder::Row(OptionRow::Other)
        } else if self.primary.is_focused(window) || window.focused(cx).is_some_and(|f| f.tab_stop)
        {
            // Next / Submit keeps its place while disabled, as no Tab stop.
            Holder::Control
        } else {
            Holder::Page
        }
    }

    /// The highlighted option is the one with the focus while a row has it
    /// (`onFocus={() => setFocusedOption(i)}`, AskUserQuestionPrompt.tsx:628).
    fn highlight_focused_option(&mut self, window: &Window) {
        if let Some(i) = self.focused_option_row(window) {
            self.form.focused_option = i;
        }
    }

    /// Keeps the focus and the highlight one state. Another question first
    /// moves the focus (the effects at AskUserQuestionPrompt.tsx:144 and
    /// :253): to its "Other" field when that holds a typed answer, else, in
    /// the modal, to its highlighted option; the live card only follows
    /// "Other" being revealed.
    fn sync_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let w = self.form.working();
        let now = (self.form.active, w.show_other);
        let before = self.shown.replace(now);
        if let Some((active, other_shown)) = before
            && active != now.0
        {
            self.options_scroll.set_offset(point(px(0.), px(0.)));
            let row = self
                .option_handles
                .iter()
                .chain([&self.other_button])
                .any(|h| h.is_focused(window));
            let typed = self.form.other_typed();
            if self.mode == AskMode::Modal || row {
                if typed {
                    self.form.focus_other += 1;
                } else {
                    self.focus_highlighted_option(window, cx);
                }
            } else if w.show_other && !other_shown {
                self.form.focus_other += 1;
            }
        }
        self.highlight_focused_option(window);
    }

    /// The pointer moved over option `i`: it is highlighted
    /// (`onMouseEnter`), and takes the focus along when another row has it,
    /// so Enter and Space act on the row that is marked.
    fn hover_option(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.focused_option == i {
            return;
        }
        if let Some(from) = self.focused_option_row(window) {
            if self.pointer_row == Some(OptionRow::Option(from)) {
                self.pointer_row = Some(OptionRow::Option(i));
            }
            if let Some(h) = self.option_handles.get(i) {
                window.focus(h, cx);
            }
        }
        self.form.focused_option = i;
        cx.notify();
    }

    /// A scroll key on one of the card's controls scrolls the question and
    /// its options, as Chromium scrolls the box around the focus: long text
    /// can be read by keyboard. In the modal the plain arrows walk the
    /// options.
    fn scroll_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        let arrow = matches!(ks.key.as_str(), "up" | "down") && !ks.modifiers.modified();
        if self.other_focused(window, cx) || (self.mode == AskMode::Modal && arrow) {
            return;
        }
        if scroll_by_key(&self.options_scroll, ks, window) {
            if arrow {
                self.pointer_row = None;
            }
            cx.stop_propagation();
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
    /// edges and steps Up from the Other row to the last option. Enter on an
    /// option picks it and goes on; on another control it is that control's
    /// (not taken here).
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
        self.highlight_focused_option(window);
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
                let step = match self.holder(window, cx) {
                    Holder::Control => return false,
                    Holder::Row(OptionRow::Other) => {
                        if !self.form.working().show_other {
                            self.pick_other(cx);
                            return true;
                        }
                        if !self.form.other_typed() {
                            // Nothing typed yet: into the field.
                            self.form.focus_other += 1;
                            cx.notify();
                            return true;
                        }
                        self.form.key_with_control(key, false, true)
                    }
                    Holder::Row(OptionRow::Option(_)) | Holder::Page => self.form.key(key, false),
                };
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

    /// Tab in the modal goes to the next question once this one has its
    /// answer, and through the controls before that; in a field it leaves
    /// the field.
    ///
    /// Not TS: with one question it goes on through the controls, where the
    /// TS's Tab does nothing.
    fn tab_to_next_question(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.form.working.len() > 1
            && self.form.is_ready(self.form.active)
            && self.focus.contains_focused(window, cx)
            && !self.other_focused(window, cx)
            && self.key_in_window(AskKey::Tab, false, false, window, cx)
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
                        .placeholder("Type your answer\u{2026} (\u{2318}/Ctrl+Enter to continue)")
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
            if self.pane(window) != RightPane::Other {
                // The field under the "Other" row.
                let n = self.form.question().map_or(0, |q| q.options.len());
                self.reveal(n + 2, window, cx);
            }
        }
    }

    /// The pane beside the options: none in a window under
    /// [`MD_PX`] wide (`hidden md:flex`).
    fn pane(&self, window: &Window) -> RightPane {
        match options_share(window.viewport_size().width) {
            Some(_) => self.form.right_pane(),
            None => RightPane::Empty,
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

    /// "Other"'s field, `height` tall, or less where the card is short.
    fn other_box(&self, selector: &'static str, height: f32) -> Option<Div> {
        let other = self.other.as_ref()?;
        let rtl = is_rtl_text(&self.form.working().custom);
        Some(
            tab_leaves(div())
                .debug_selector(move || selector.into())
                .h(px(height))
                .min_h_0()
                .child(field(
                    Textarea::new(other)
                        .aria_label("Your answer")
                        .h_full()
                        .when(rtl, |t| t.text_right()),
                )),
        )
    }

    fn header(&self, q: &AskQuestion, cx: &mut Context<Self>) -> Div {
        let c = self.colors;
        let green = tint(&c, "emerald-300", "emerald-700");
        let mut row = div()
            .debug_selector(|| "ask-header".into())
            .on_key_down(cx.listener(Self::scroll_key))
            .flex()
            .flex_none()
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
                    .flex_none()
                    .rounded(px(6.))
                    .bg(a(c.accent, 15.))
                    .px(px(8.))
                    .py(px(2.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(h(c.accent))
                    .child("QUESTION"),
            );
        if let Some(label) = session_chip(self.session_label.as_deref()) {
            row = row.child(hinted(
                div()
                    .id("ask-session-label")
                    .debug_selector(|| "ask-session-label".into())
                    .max_w(px(256.))
                    .min_w_0()
                    .truncate()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .px(px(8.))
                    .py(px(2.))
                    .child(label.to_owned()),
                format!("From session: {label}"),
            ));
        }
        row = row.child(
            div()
                .debug_selector(|| "ask-position".into())
                .flex_none()
                .text_color(h(c.muted))
                .child(self.form.position()),
        );
        if q.multi_select {
            row = row.child(hinted(
                div()
                    .id("ask-multiselect-badge")
                    .debug_selector(|| "ask-multiselect-badge".into())
                    .flex()
                    .flex_none()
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
                "This question accepts multiple answers",
            ));
        }
        let chips = self.form.chips();
        if !chips.is_empty() {
            let mut strip = div()
                .debug_selector(|| "ask-tabs".into())
                .w_full()
                .flex()
                .items_center()
                .gap(px(4.));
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
            row = row.child(
                thin_scroll("ask-tabs", strip)
                    .handle(self.tabs_scroll.clone())
                    .frame(|f| f.ml(px(8.)).min_w_0().flex_1())
                    .bar_selector("ask-tabs-scrollbar")
                    .wrap_scroller(|body, handle| {
                        body.scroll_focus_into_view(handle).into_any_element()
                    }),
            );
        }
        let mut first_right = true;
        if self.has_minimize {
            first_right = false;
            row = row.child(titled(
                header_button("ask-minimize", "Minus", &c)
                    .ml_auto()
                    .flex_none()
                    .pressable(Role::Button, "Minimize", c.accent)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AskEvent::Dismiss)))
                    .a11y(),
                "Hide for now (Esc) \u{2014} the question stays pending",
                "",
            ));
        }
        row.child(titled(
            header_button("ask-cancel", "X", &c)
                .when(first_right, |d| d.ml_auto())
                .flex_none()
                .pressable(Role::Button, "Cancel", c.accent)
                .on_click(cx.listener(|_, _, _, cx| cx.emit(AskEvent::Cancel)))
                .a11y(),
            "Cancel \u{2014} declines the question",
            "",
        ))
    }

    /// The options column (`flex w-full min-w-0 shrink-0 flex-col
    /// overflow-y-auto scroll-thin`, AskUserQuestionPrompt.tsx:579): the
    /// question and its rows scroll together. The rows are the scroll box's
    /// own children, for [`Self::focus_highlighted_option`].
    fn options(
        &self,
        q: &AskQuestion,
        pane: RightPane,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
        let mut list = div()
            .debug_selector(|| "ask-options".into())
            .flex_1()
            .min_h_0()
            .pb(px(8.))
            .child(intro);
        let item = || div().px(px(8.)).pb(px(4.));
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
                item().child(
                    clickable(format!("ask-option-{i}"))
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
                        // `hidden sm:inline-block`.
                        .when(width >= px(SM_PX), |d| {
                            d.child(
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
                        })
                        // `onMouseEnter`, on a real move only: the preview beside
                        // the rows changes the card's height, which slides the
                        // rows under a still pointer. GPUI re-hovers on every
                        // layout, so hover-to-focus flipped between two rows'
                        // previews each frame.
                        .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, window, cx| {
                            this.hover_option(i, window, cx)
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, _| {
                                this.pointer_row = Some(OptionRow::Option(i));
                            }),
                        )
                        // A `<button>`'s name is all its text.
                        .pressable(role, option_name(opt, i, width), c.accent)
                        .when_some(opt_handle, |d, fh| d.track_focus(&fh))
                        .toggle(selected)
                        .on_click(cx.listener(move |this, _, _, cx| this.pick(i, cx)))
                        .a11y(),
                ),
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
            item().child(
                clickable("ask-option-other")
                    .when(!w.show_other, |d| d.hover(move |s| s.bg(a(c.panel_2, 60.))))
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
                    .pressable(other_role, "Other Provide your own answer", c.accent)
                    .track_focus(&self.other_button)
                    .toggle(w.show_other)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.pick_other_in_window(window, cx)),
                    )
                    .a11y(),
            ),
        );
        // The field under "Other" when the right pane holds a preview.
        if w.show_other && pane != RightPane::Other {
            list = list.children(
                self.other_box("ask-other-input-inline", 56.)
                    .map(|b| div().pb(px(8.)).px(px(20.)).child(b)),
            );
        }
        thin_scroll_y("ask-options", list)
            .handle(self.options_scroll.clone())
            .bar_selector("ask-options-scrollbar")
            .frame(|f| {
                f.flex()
                    .flex_col()
                    .min_w_0()
                    .min_h_0()
                    .on_key_down(cx.listener(Self::scroll_key))
                    .map(|d| match options_share(width) {
                        Some(share) if pane != RightPane::Empty => d
                            .w(gpui_kit::relative(share))
                            .flex_none()
                            .border_r_1()
                            .border_color(h(c.border)),
                        _ => d.w_full(),
                    })
            })
            .wrap_scroller(|body, handle| body.scroll_focus_into_view(handle).into_any_element())
            .into_any_element()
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
        let mut right = div()
            .ml_auto()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.));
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
            .debug_selector(|| "ask-footer".into())
            .on_key_down(cx.listener(Self::scroll_key))
            .flex()
            .flex_none()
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
                    .min_w_0()
                    .text_color(h(c.muted))
                    .child(self.form.hint(self.mode, self.has_minimize)),
            )
            .child(right)
    }
}

/// An option's name: its label, its description and, where it shows, its key.
fn option_name(opt: &AskOption, ix: usize, width: Pixels) -> String {
    let mut name = opt.label.clone();
    if !opt.description.is_empty() {
        name = format!("{name} {}", opt.description);
    }
    if width >= px(SM_PX) {
        name = format!("{name} {}", ix + 1);
    }
    name
}

impl Render for AskView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(q) = self.form.question().cloned() else {
            return div().into_any_element();
        };
        self.sync_option_handles(cx);
        self.sync_focus(window, cx);
        self.sync_other(window, cx);
        self.sync_preview(window, cx);
        let c = self.colors;
        let inline = self.mode == AskMode::Inline;
        let width = window.viewport_size().width;
        let pane = self.pane(window);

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
                    .flex_none()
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
                // Clipped: a row out of view takes no click.
                div()
                    .debug_selector(|| "ask-body".into())
                    .flex()
                    .min_h_0()
                    .flex_1()
                    .overflow_hidden()
                    .child(self.options(&q, pane, width, cx))
                    .children(self.right(pane, window)),
            )
            .child(self.footer(cx));
        let card = card.a11y_texts();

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
