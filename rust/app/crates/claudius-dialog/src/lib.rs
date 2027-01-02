//! One in-window dialog for the native pages' `alert()`, `confirm()` and
//! `prompt()` (U35). The React pages call the browser's; each native page
//! drew its own copy with the mouse only. This one has the browser's keys,
//! after the HTML Standard's simple dialogs (User prompts: `alert(message)`,
//! `confirm(message)`, `prompt(message, default)`) as Chromium shows them:
//!
//! - **Escape** is the user aborting: `prompt()` returns `null`, `confirm()`
//!   `false` ("the user responded negatively"), `alert()` closes.
//! - **Enter** responds positively: `prompt()` returns the field's text,
//!   `confirm()` `true`, `alert()` closes. On macOS wherever focus is in the
//!   dialog: Chromium's dialog buttons don't take Return there
//!   (`PlatformStyle::kReturnClicksFocusedControl` is false) and the default
//!   button (OK) does. Elsewhere it presses a focused Cancel ([`Platform`]).
//!   **Space** presses the focused button.
//! - **A key held down** since before the dialog opened, or since the answer
//!   to the dialog before it, does nothing in the dialog until it comes up
//!   (see [`follow_keys`]).
//! - `prompt()`'s field starts with the default text **selected**, as
//!   Chromium's prompt does.
//! - **Focus** moves into the dialog when it opens (the field for a prompt,
//!   OK otherwise: the default button), **Tab** / **Shift-Tab** cycle through
//!   the field, Cancel and OK without leaving it, and focus goes back to
//!   where it was when the dialog closes.
//!
//! The look is the pages' own from before (a 420px card, or [`Look::width`],
//! over a black/40 backdrop, 13px message, 12px Cancel / OK buttons, OK in
//! the accent); a button focused from the keyboard also gets a foreground
//! border, the browser's focus ring (`:focus-visible`).
//!
//! Accessibility (U22h): the card is a modal `AlertDialog` (`alert()`,
//! `confirm()`) or `Dialog` (`prompt()`), named by its message (the
//! browser's simple dialogs have no title of their own here); the prompt's
//! field is named by the message too; Cancel and OK are `pressable`
//! Buttons, keeping the foreground focus border above as their ring.
//!
//! A page keeps its pure model's pending dialog as it was. Its view holds an
//! `Option<PageDialog>`, calls [`sync`] with the model's dialog as a [`Spec`]
//! at the top of `render` (that opens, replaces or closes it, and moves the
//! focus), draws [`PageDialog::render`] and maps the [`Answer`] back onto its
//! model.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_gpui_theme::{ThemeName, fonts, hsla};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnchoredPositionMode, AnyElement, AnyWindowHandle, App, AppContext as _, Context, Div,
    ElementId, Entity, FocusHandle, Focusable as _, Global, Hsla, InteractiveElement, IntoElement,
    KeyBinding, KeyDownEvent, KeyUpEvent, KeystrokeEvent, ParentElement as _, SharedString,
    Stateful, StatefulInteractiveElement as _, StyleRefinement, Styled, Window, WindowId, anchored,
    deferred, div, point, px,
};

gpui_kit::actions!(page_dialog, [Cancel, Confirm, FocusNext, FocusPrev]);

/// The dialog's key context.
pub const CONTEXT: &str = "PageDialog";

/// The custom-body modal dialog's key context (U27b): Escape closes, Tab /
/// Shift-Tab stay inside the modal, and Enter is left to the focused button.
pub const MODAL_CONTEXT: &str = "ModalDialog";

/// How long after its last press or repeat a key still counts as held. The
/// slowest repeat a system offers is about 2 s; this only matters for a key
/// that came up unseen (in another window, or with ⌘ down on macOS).
const HELD_FOR: Duration = Duration::from_secs(3);

/// The last key that went down in a window (only that one repeats).
struct Down {
    key: String,
    /// Its press or latest repeat.
    at: Instant,
    /// It was down when a dialog opened or was answered.
    spent: bool,
    /// The latest of these was a repeat, not the press.
    repeat: bool,
}

/// The keys held, per window. Set once [`bind`] ran in this app.
#[derive(Default)]
struct Keys {
    down: HashMap<WindowId, Down>,
    /// The windows whose key-ups are seen ([`follow_keys`]).
    followed: HashSet<WindowId>,
}

impl Global for Keys {}

/// Follows the keys of a window whose root is `root`, so that a dialog
/// opening in it knows which one is held. For the root of every window that
/// shows dialogs. (Without it a dialog still knows the key that answered the
/// one it follows directly.)
pub fn follow_keys<E: InteractiveElement>(root: E, window: &Window, cx: &mut App) -> E {
    bind(cx);
    let id = window.window_handle().window_id();
    if !cx.global::<Keys>().followed.contains(&id) {
        cx.global_mut::<Keys>().followed.insert(id);
    }
    root.capture_key_up(key_up)
}

/// A key came up: its next press is a new one.
fn key_up(e: &KeyUpEvent, _: &mut Window, cx: &mut App) {
    // One keyboard: it isn't held in another window either.
    let down = &mut cx.global_mut::<Keys>().down;
    down.retain(|_, d| d.key != e.keystroke.key);
}

/// Whether the key press being handled is a repeat of a key that is still
/// down, in a window whose keys are followed ([`follow_keys`]). On macOS
/// `KeyDownEvent::is_held` is always false for Escape, the arrows and the
/// other keys the input method sees first (GF347). A press that did
/// something else (closed a dialog, or a window) counts: what follows it is
/// its repeat.
pub fn is_repeat(event: &KeyDownEvent, window: &Window, cx: &App) -> bool {
    let id = window.window_handle().window_id();
    event.is_held
        || cx.try_global::<Keys>().is_some_and(|k| {
            k.down
                .get(&id)
                .is_some_and(|d| d.repeat && d.key == event.keystroke.key)
        })
}

/// A key went down or repeated, before anything else sees it: a spent one
/// goes no further while a dialog has the focus.
fn key_down(e: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    if e.keystroke.is_modifier_key() {
        return;
    }
    let in_dialog = e
        .context_stack
        .iter()
        .any(|c| c.contains(CONTEXT) || c.contains(MODAL_CONTEXT));
    let now = cx.background_executor().now();
    let id = window.window_handle().window_id();
    let keys = cx.global_mut::<Keys>();
    let spent = keys.down.get(&id).is_some_and(|d| {
        d.spent && d.key == e.keystroke.key && now.duration_since(d.at) < HELD_FOR
    });
    let repeat = keys
        .down
        .values()
        .any(|d| d.key == e.keystroke.key && now.duration_since(d.at) < HELD_FOR);
    if in_dialog || keys.followed.contains(&id) {
        let down = Down {
            key: e.keystroke.key.clone(),
            at: now,
            spent,
            repeat,
        };
        keys.down.insert(id, down);
    }
    if in_dialog && spent {
        cx.stop_propagation();
    }
}

/// A dialog opened or was answered: the key that is down is used up.
fn spend_key(window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    if let Some(d) = cx.global_mut::<Keys>().down.get_mut(&id) {
        d.spent = true;
    }
}

/// A dialog closed with none after it: in a window that isn't followed
/// nothing sees its key come up any more.
fn forget_unseen(window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let keys = cx.global_mut::<Keys>();
    if !keys.followed.contains(&id) {
        keys.down.remove(&id);
    }
}

/// Escape, Enter, Tab and Shift-Tab in the dialog, and the watch for held
/// keys. [`sync`] and [`sync_modal`] call it when a dialog opens, so a page
/// needn't; the app calls it at startup, for the key that opens the first
/// one. Binding twice is a no-op.
pub fn bind(cx: &mut App) {
    if cx.has_global::<Keys>() {
        return;
    }
    cx.set_global(Keys::default());
    cx.intercept_keystrokes(key_down).detach();
    cx.bind_keys([
        KeyBinding::new("escape", Cancel, Some(CONTEXT)),
        KeyBinding::new("enter", Confirm, Some(CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrev, Some(CONTEXT)),
        KeyBinding::new("escape", Cancel, Some(MODAL_CONTEXT)),
        KeyBinding::new("tab", FocusNext, Some(MODAL_CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrev, Some(MODAL_CONTEXT)),
    ]);
}

/// The focus a layer (a form, a picker, a find bar) took when it opened, to
/// give back when it closes. A click elsewhere meanwhile ends the loan: the
/// caret stays where the user put it (GF638).
pub struct FocusLoan {
    window: AnyWindowHandle,
    /// The layer's own focus; the controls in it count as the layer.
    layer: FocusHandle,
    before: Option<FocusHandle>,
}

impl FocusLoan {
    /// Moves the focus to `layer`.
    pub fn take(layer: &FocusHandle, window: &mut Window, cx: &mut App) -> Self {
        let loan = Self::note(layer, window, cx);
        window.focus(layer, cx);
        loan
    }

    /// [`Self::take`] for a layer that focuses a control of its own.
    pub fn note(layer: &FocusHandle, window: &Window, cx: &App) -> Self {
        Self::of(layer, window.focused(cx), window)
    }

    /// The focus `layer` has already taken from `before`.
    pub fn of(layer: &FocusHandle, before: Option<FocusHandle>, window: &Window) -> Self {
        FocusLoan {
            window: window.window_handle(),
            layer: layer.clone(),
            before,
        }
    }

    /// What gets the focus if nothing had it.
    pub fn or(mut self, fallback: FocusHandle) -> Self {
        self.before.get_or_insert(fallback);
        self
    }

    /// The layer closed, while its last frame is still the drawn one.
    pub fn give_back(self, window: &mut Window, cx: &mut App) {
        let free = window.focused(cx).is_none() || self.layer.contains_focused(window, cx);
        if free && let Some(before) = self.before {
            window.focus(&before, cx);
        }
    }

    /// [`Self::give_back`] where the window isn't at hand.
    pub fn give_back_later(self, cx: &mut App) {
        cx.defer(move |cx| {
            let _ = self
                .window
                .update(cx, move |_, window, cx| self.give_back(window, cx));
        });
    }
}

/// Which of the browser's dialogs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `alert(message)`: OK only.
    Alert,
    /// `confirm(message)`: Cancel / OK.
    Confirm,
    /// `prompt(message, default)`: a field, Cancel / OK.
    Prompt { default: String },
}

/// Whose dialog buttons to follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// Enter is always the default button, OK.
    Mac,
    /// Enter presses the focused button.
    Other,
}

impl Platform {
    /// This build's.
    pub const CURRENT: Platform = if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Other
    };
}

/// How the dialog closed, as the browser's call returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// `alert()` closed (OK, Enter or Escape).
    Alert,
    /// `confirm()`'s `true` (OK, Enter) or `false` (Cancel, Escape).
    Confirm(bool),
    /// `prompt()`'s text (OK, Enter) or `null` (Cancel, Escape).
    Prompt(Option<String>),
}

impl Answer {
    /// Whether the user responded positively (OK / Enter).
    pub fn ok(&self) -> bool {
        match self {
            Answer::Alert => true,
            Answer::Confirm(yes) => *yes,
            Answer::Prompt(text) => text.is_some(),
        }
    }

    /// `prompt()`'s return value (`None` for the other two).
    pub fn into_text(self) -> Option<String> {
        match self {
            Answer::Prompt(text) => text,
            _ => None,
        }
    }
}

/// Under unsaved text whose file changed since it was opened (GF375).
pub fn changed_notice(name: &str) -> String {
    format!("{name} has changed since you began editing it. Save replaces it with your text.")
}

/// What an editor asks before its unsaved text goes (GF294, GF369): another
/// file, or its window or the app closing. The one question of the Files page,
/// the Git page and the shell.
pub fn discard_question<S: AsRef<str>>(files: &[S]) -> String {
    let names: Vec<&str> = files.iter().map(AsRef::as_ref).collect();
    format!("Discard unsaved changes to {}?", names.join(", "))
}

/// The test selectors (and element ids) of a dialog's parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ids {
    /// The backdrop over the page.
    pub backdrop: SharedString,
    /// The card.
    pub card: SharedString,
    /// The message line.
    pub message: SharedString,
    /// The prompt's field.
    pub input: SharedString,
    pub cancel: SharedString,
    pub ok: SharedString,
}

impl Ids {
    /// The pages' ids from before: `<page>-dialog` for the backdrop,
    /// `<page>-<word>` for the card (`skills-prompt`, `mcp-confirm`), and
    /// `<card>-message`, `<card>-input`, `<card>-cancel`, `<card>-ok`.
    pub fn page(page: &str, word: &str) -> Ids {
        let card = format!("{page}-{word}");
        Ids {
            backdrop: format!("{page}-dialog").into(),
            message: format!("{card}-message").into(),
            input: format!("{card}-input").into(),
            cancel: format!("{card}-cancel").into(),
            ok: format!("{card}-ok").into(),
            card: card.into(),
        }
    }
}

/// The few ways the pages' dialogs looked different, kept as they were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// Drawn `deferred` (over the page's other overlays) at this priority;
    /// `None` draws it in place.
    pub priority: Option<usize>,
    /// The field in a rounded `panel-2` box with a border (the workspace
    /// tile menu's rename).
    pub framed_input: bool,
    /// The field's text in the mono font (the Files page's names).
    pub mono_input: bool,
    /// The workspace pages' buttons: OK without a border, Cancel on
    /// `panel-2` hovering to `panel`.
    pub form_buttons: bool,
    /// The buttons' line at 16px (`claudius-workspaces-ui`'s `button`, the
    /// tile menu's), not the text's own.
    pub tight_buttons: bool,
    /// The card's width, px: [`PAGE_WIDTH`] (the pages'), or the shell's
    /// "Close all tabs" 380.
    pub width: u16,
}

/// The pages' card width, px ([`Look::default`]'s).
pub const PAGE_WIDTH: u16 = 420;

impl Default for Look {
    fn default() -> Look {
        Look {
            priority: Some(2),
            framed_input: false,
            mono_input: false,
            form_buttons: false,
            tight_buttons: false,
            width: PAGE_WIDTH,
        }
    }
}

/// A dialog to show: the page's model's pending dialog, in this crate's
/// terms. [`sync`] reopens the dialog when it changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spec {
    pub kind: Kind,
    pub message: SharedString,
    pub ids: Ids,
    pub look: Look,
    /// [`Platform::CURRENT`], but in a test.
    pub platform: Platform,
}

impl Spec {
    pub fn alert(message: impl Into<SharedString>, ids: Ids) -> Spec {
        Spec::new(Kind::Alert, message, ids)
    }

    pub fn confirm(message: impl Into<SharedString>, ids: Ids) -> Spec {
        Spec::new(Kind::Confirm, message, ids)
    }

    pub fn prompt(message: impl Into<SharedString>, default: impl Into<String>, ids: Ids) -> Spec {
        Spec::new(
            Kind::Prompt {
                default: default.into(),
            },
            message,
            ids,
        )
    }

    fn new(kind: Kind, message: impl Into<SharedString>, ids: Ids) -> Spec {
        Spec {
            kind,
            message: message.into(),
            ids,
            look: Look::default(),
            platform: Platform::CURRENT,
        }
    }

    pub fn platform(mut self, platform: Platform) -> Spec {
        self.platform = platform;
        self
    }

    pub fn look(mut self, look: Look) -> Spec {
        self.look = look;
        self
    }
}

/// What the listeners need: cheap clones of the dialog's handles.
#[derive(Clone)]
struct Parts {
    kind: Kind,
    input: Option<Entity<InputState>>,
    cancel: FocusHandle,
    ok: FocusHandle,
}

impl Parts {
    fn answer(&self, ok: bool, cx: &App) -> Answer {
        match self.kind {
            Kind::Alert => Answer::Alert,
            Kind::Confirm => Answer::Confirm(ok),
            Kind::Prompt { .. } => Answer::Prompt(
                ok.then(|| self.input.as_ref().map(|i| i.read(cx).value().to_string()))
                    .flatten(),
            ),
        }
    }

    /// The tab stops in order: the field, Cancel, OK.
    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let mut stops = Vec::with_capacity(3);
        if let Some(i) = &self.input {
            stops.push(i.read(cx).focus_handle(cx));
        }
        if self.kind != Kind::Alert {
            stops.push(self.cancel.clone());
        }
        stops.push(self.ok.clone());
        stops
    }

    fn focused(&self, window: &Window, cx: &App) -> bool {
        self.stops(cx).iter().any(|h| h.is_focused(window))
    }

    /// Focus the field with its text selected, or OK.
    fn focus_first(&self, window: &mut Window, cx: &mut App) {
        match &self.input {
            Some(i) => select_field(i, window, cx),
            None => window.focus(&self.ok, cx),
        }
    }

    /// Tab / Shift-Tab: the next or previous stop, wrapping.
    fn cycle(&self, forward: bool, window: &mut Window, cx: &mut App) {
        let stops = self.stops(cx);
        let n = stops.len();
        let at = stops.iter().position(|h| h.is_focused(window));
        let next = match (at, forward) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        };
        match &self.input {
            // Tabbing into a text field selects its text, as in the browser.
            Some(i) if next == 0 => select_field(i, window, cx),
            _ => window.focus(&stops[next], cx),
        }
    }
}

fn select_field(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    input.update(cx, |s, cx| {
        s.focus(window, cx);
        s.select_all(window, cx);
    });
}

/// An element with an id and a test selector.
fn hit(id: &SharedString) -> Stateful<Div> {
    let sel = id.to_string();
    div()
        .id(ElementId::Name(id.clone()))
        .debug_selector(move || sel.clone())
}

/// An open dialog: the view's half of the model's pending dialog.
pub struct PageDialog {
    spec: Spec,
    parts: Parts,
    /// Where focus was when the dialog opened.
    restore: Option<FocusHandle>,
}

impl PageDialog {
    fn open(spec: Spec, restore: Option<FocusHandle>, window: &mut Window, cx: &mut App) -> Self {
        bind(cx);
        spend_key(window, cx);
        let input = match &spec.kind {
            Kind::Prompt { default } => {
                let default = default.clone();
                Some(cx.new(|cx| InputState::new(window, cx).default_value(default)))
            }
            _ => None,
        };
        let parts = Parts {
            kind: spec.kind.clone(),
            input,
            cancel: cx.focus_handle(),
            ok: cx.focus_handle(),
        };
        parts.focus_first(window, cx);
        PageDialog {
            spec,
            parts,
            restore,
        }
    }

    /// Give focus back to where it was, unless whoever answered moved it
    /// somewhere else already.
    fn close(self, window: &mut Window, cx: &mut App) {
        let ours = self.parts.focused(window, cx) || window.focused(cx).is_none();
        if !ours {
            return;
        }
        match self.restore {
            Some(h) => window.focus(&h, cx),
            None => window.blur(cx),
        }
    }

    pub fn spec(&self) -> &Spec {
        &self.spec
    }

    /// The prompt's field.
    pub fn input(&self) -> Option<&Entity<InputState>> {
        self.parts.input.as_ref()
    }

    /// The prompt's text as it stands.
    pub fn text(&self, cx: &App) -> Option<String> {
        self.input().map(|i| i.read(cx).value().to_string())
    }

    /// Type into the prompt's field (the views' test hooks).
    pub fn set_text(&self, text: &str, window: &mut Window, cx: &mut App) {
        if let Some(i) = self.input() {
            let text = text.to_owned();
            i.update(cx, |s, cx| s.set_value(text, window, cx));
        }
    }

    /// The answer OK (`true`) or Cancel (`false`) gives now.
    pub fn answer(&self, ok: bool, cx: &App) -> Answer {
        self.parts.answer(ok, cx)
    }

    /// Whether focus is on one of the dialog's controls.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.parts.focused(window, cx)
    }

    /// The dialog over the page: the backdrop fills the nearest positioned
    /// ancestor (the page's root), as the pages' own did. `on_answer` gets
    /// every way it closes: the buttons, Escape, Enter and Space.
    pub fn render<V: 'static>(
        &self,
        theme: ThemeName,
        cx: &mut Context<V>,
        on_answer: impl Fn(&mut V, Answer, &mut Window, &mut Context<V>) + 'static,
    ) -> AnyElement {
        let on_answer: OnAnswer<V> = Rc::new(on_answer);
        let c = Colors::of(theme);
        let Spec {
            kind,
            message,
            ids,
            look,
            platform,
        } = &self.spec;
        let answer = |ok: bool| {
            let parts = self.parts.clone();
            let on_answer = on_answer.clone();
            move |view: &mut V, window: &mut Window, cx: &mut Context<V>| {
                let a = parts.answer(ok, cx);
                // The same question asked again is a new one to answer.
                spend_key(window, cx);
                on_answer(view, a, window, cx);
            }
        };
        let control = |id: &SharedString, label: &'static str, ok: bool, cx: &mut Context<V>| {
            let handle = if ok {
                &self.parts.ok
            } else {
                &self.parts.cancel
            };
            let click = answer(ok);
            let space = answer(ok);
            button(id, label, ok, look, &c)
                .pressable(Role::Button, label, c.accent)
                .focus_visible(focus_border(look, &c))
                .track_focus(handle)
                .on_click(cx.listener(move |view, _, window, cx| click(view, window, cx)))
                .on_key_down(cx.listener(move |view, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "space" && !e.keystroke.modifiers.modified() {
                        cx.stop_propagation();
                        space(view, window, cx);
                    }
                }))
                .a11y()
        };
        let mut buttons = div().flex().justify_end().gap(px(8.));
        if *kind != Kind::Alert {
            buttons = buttons.child(control(&ids.cancel, "Cancel", false, cx));
        }
        buttons = buttons.child(control(&ids.ok, "OK", true, cx));
        let field = self.parts.input.as_ref().map(|i| {
            let input = Input::new(i)
                .aria_label(message.clone())
                .h(px(26.))
                .text_size(px(12.))
                .when(look.mono_input, |i| i.font_family(fonts::MONO));
            tag(div(), &ids.input)
                .when(look.framed_input, |d| {
                    d.rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel_2))
                })
                .child(input)
        });
        let (cancel, no, yes) = (answer(false), answer(false), answer(true));
        let on_cancel = (*platform == Platform::Other).then(|| self.parts.cancel.clone());
        let (next, prev) = (self.parts.clone(), self.parts.clone());
        let role = match kind {
            Kind::Prompt { .. } => Role::Dialog,
            Kind::Alert | Kind::Confirm => Role::AlertDialog,
        };
        let card = hit(&ids.card)
            .role(role)
            .aria_label(message.clone())
            .key_context(CONTEXT)
            .on_action(cx.listener(move |view, _: &Cancel, window, cx| cancel(view, window, cx)))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                if on_cancel.as_ref().is_some_and(|h| h.is_focused(window)) {
                    no(view, window, cx);
                } else {
                    yes(view, window, cx);
                }
            }))
            .capture_key_up(key_up)
            .on_action(
                cx.listener(move |_, _: &FocusNext, window, cx| next.cycle(true, window, cx)),
            )
            .on_action(
                cx.listener(move |_, _: &FocusPrev, window, cx| prev.cycle(false, window, cx)),
            )
            .w(px(f32::from(look.width)))
            .p(px(16.))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .text_color(h(c.foreground))
            .shadow_2xl()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                tag(div(), &ids.message)
                    .text_size(px(13.))
                    .child(message.clone()),
            )
            .children(field)
            .child(buttons)
            .a11y_modal(true);
        let backdrop = hit(&ids.backdrop)
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(a(step("black"), 40.))
            .occlude()
            .child(card);
        match look.priority {
            Some(p) => deferred(backdrop).with_priority(p).into_any_element(),
            None => backdrop.into_any_element(),
        }
    }
}

/// The page's answer handler, shared by every way the dialog closes.
type OnAnswer<V> = Rc<dyn Fn(&mut V, Answer, &mut Window, &mut Context<V>)>;

/// The modal's close handler, shared by Escape and backdrop click.
type OnClose<V> = Rc<dyn Fn(&mut V, &mut Window, &mut Context<V>)>;

/// Open, replace or close `slot`'s dialog to match `want` (the model's
/// pending dialog), moving the focus in or back. A page calls it at the top
/// of `render`. A dialog that replaces another (a prompt's alert) keeps the
/// first one's focus to go back to.
pub fn sync(slot: &mut Option<PageDialog>, want: Option<Spec>, window: &mut Window, cx: &mut App) {
    match want {
        None => {
            if let Some(d) = slot.take() {
                d.close(window, cx);
                forget_unseen(window, cx);
            }
        }
        Some(want) => {
            if slot.as_ref().is_some_and(|d| d.spec == want) {
                return;
            }
            let restore = match slot.take() {
                Some(d) => d.restore,
                None => window.focused(cx),
            };
            *slot = Some(PageDialog::open(want, restore, window, cx));
        }
    }
}

/// A custom-body modal dialog (U27b): same `aria-modal`, focus trap, Escape
/// and focus restoration as [`PageDialog`], with a caller-supplied body
/// element and optional backdrop click-to-close.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModalSpec {
    /// The backdrop's id and debug selector.
    pub backdrop: SharedString,
    /// The dialog card's id and debug selector.
    pub card: SharedString,
    /// Optional accessible name (`aria-label`) on the dialog card.
    pub label: Option<SharedString>,
    /// Number of focusable controls (tab stops) inside the dialog.
    pub stops: usize,
    /// Maximum card width, px (e.g. 448 for Tailwind `max-w-md`).
    pub max_width: u16,
    /// Drawn `deferred` at this priority; `None` draws in place.
    pub priority: Option<usize>,
    /// Whether clicking outside the card (on the backdrop) closes it.
    pub dismiss_on_backdrop: bool,
    /// Whether the backdrop anchors to the whole window (`fixed inset-0`)
    /// rather than the nearest positioned ancestor (`absolute inset-0`).
    pub window_anchored: bool,
}

/// An open custom-body modal dialog: owns the container focus handle, the
/// tab-stop handles for its controls, and where to restore focus on close.
pub struct Modal {
    spec: ModalSpec,
    focus: FocusHandle,
    stops: Vec<FocusHandle>,
    /// Where focus was when the modal opened.
    restore: Option<FocusHandle>,
}

impl Modal {
    fn open(
        spec: ModalSpec,
        restore: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        bind(cx);
        spend_key(window, cx);
        let focus = cx.focus_handle();
        let stops: Vec<FocusHandle> = (0..spec.stops)
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        window.focus(&focus, cx);
        Modal {
            spec,
            focus,
            stops,
            restore,
        }
    }

    /// Give focus back to where it was, unless whoever closed the modal moved
    /// it somewhere else already.
    fn close(self, window: &mut Window, cx: &mut App) {
        let ours = self.has_focus(window, cx) || window.focused(cx).is_none();
        if !ours {
            return;
        }
        match self.restore {
            Some(h) => window.focus(&h, cx),
            None => window.blur(cx),
        }
    }

    pub fn spec(&self) -> &ModalSpec {
        &self.spec
    }

    /// The modal container's focus handle (not a tab stop).
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// The focus handles for the modal's focusable controls, in tab order.
    pub fn stops(&self) -> &[FocusHandle] {
        &self.stops
    }

    /// The `index`-th control's focus handle.
    pub fn stop(&self, index: usize) -> &FocusHandle {
        &self.stops[index]
    }

    /// Whether focus is on the modal container or any of its controls.
    pub fn has_focus(&self, window: &Window, _cx: &App) -> bool {
        self.focus.is_focused(window) || self.stops.iter().any(|h| h.is_focused(window))
    }

    /// The modal dialog over the window or page, wrapping `body`. `on_close`
    /// fires on Escape and (when `dismiss_on_backdrop` is set) a click outside
    /// the card.
    pub fn render<V: 'static>(
        &self,
        theme: ThemeName,
        body: AnyElement,
        window: &Window,
        cx: &mut Context<V>,
        on_close: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> AnyElement {
        let on_close: OnClose<V> = Rc::new(on_close);
        let c = Colors::of(theme);
        let ModalSpec {
            backdrop,
            card,
            label,
            max_width,
            priority,
            dismiss_on_backdrop,
            window_anchored,
            ..
        } = &self.spec;
        let backdrop_close = on_close.clone();
        let card_el = hit(card)
            .role(Role::Dialog)
            .when_some(label.clone(), |d, name| d.aria_label(name))
            .w_full()
            .max_w(px(f32::from(*max_width)))
            .rounded(px(8.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .p(px(16.))
            .shadow_xl()
            .text_color(h(c.foreground))
            .when(*dismiss_on_backdrop, |d| {
                d.on_mouse_down_out(cx.listener(move |view, _, window, cx| {
                    backdrop_close(view, window, cx);
                }))
            })
            .child(body)
            .a11y_modal(true);
        let esc_close = on_close;
        let next_stops = self.stops.clone();
        let prev_stops = self.stops.clone();
        let mut backdrop_el = hit(backdrop)
            .key_context(MODAL_CONTEXT)
            .capture_key_up(key_up)
            .on_action(cx.listener(move |view, _: &Cancel, window, cx| {
                esc_close(view, window, cx);
            }))
            .on_action(cx.listener(move |_, _: &FocusNext, window, cx| {
                cycle_stops(&next_stops, true, window, cx);
            }))
            .on_action(cx.listener(move |_, _: &FocusPrev, window, cx| {
                cycle_stops(&prev_stops, false, window, cx);
            }))
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(a(step("black"), 40.))
            .p(px(16.))
            .child(card_el);
        backdrop_el = if *window_anchored {
            let vp = window.viewport_size();
            backdrop_el.w(vp.width).h(vp.height)
        } else {
            backdrop_el.absolute().inset_0()
        };
        let trapped = backdrop_el.focus_trap(backdrop.clone(), &self.focus);
        let positioned = if *window_anchored {
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .position(point(px(0.), px(0.)))
                .child(trapped)
                .into_any_element()
        } else {
            trapped.into_any_element()
        };
        match priority {
            Some(p) => deferred(positioned).with_priority(*p).into_any_element(),
            None => positioned,
        }
    }
}

/// Tab / Shift-Tab inside a [`Modal`]: move to the next or previous stop,
/// wrapping so focus never escapes to the content behind the modal.
fn cycle_stops(stops: &[FocusHandle], forward: bool, window: &mut Window, cx: &mut App) {
    let n = stops.len();
    if n == 0 {
        return;
    }
    let at = stops.iter().position(|h| h.is_focused(window));
    let next = match (at, forward) {
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
        (None, true) => 0,
        (None, false) => n - 1,
    };
    window.focus(&stops[next], cx);
}

/// Open, replace or close `slot`'s [`Modal`] to match `want`, moving focus in
/// or back.
pub fn sync_modal(
    slot: &mut Option<Modal>,
    want: Option<ModalSpec>,
    window: &mut Window,
    cx: &mut App,
) {
    match want {
        None => {
            if let Some(m) = slot.take() {
                m.close(window, cx);
                forget_unseen(window, cx);
            }
        }
        Some(want) => {
            if slot.as_ref().is_some_and(|m| m.spec == want) {
                return;
            }
            let restore = match slot.take() {
                Some(m) => m.restore,
                None => window.focused(cx),
            };
            *slot = Some(Modal::open(want, restore, window, cx));
        }
    }
}

/// The palette colours the card uses.
struct Colors {
    foreground: Rgba,
    panel: Rgba,
    panel_2: Rgba,
    border: Rgba,
    accent: Rgba,
}

impl Colors {
    fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            accent: p.accent,
        }
    }
}

fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

fn tag(d: Div, id: &SharedString) -> Div {
    let sel = id.to_string();
    d.debug_selector(move || sel.clone())
}

/// Cancel / OK as the pages drew them: `px-3 py-1.5 rounded-md border
/// text-xs`, OK in the accent with white text, Cancel on `panel` hovering to
/// `panel-2`; or the workspace pages' ([`Look::form_buttons`],
/// [`Look::tight_buttons`]). A keyboard focus gets a foreground border
/// (`:focus-visible`).
fn button(
    id: &SharedString,
    label: &'static str,
    primary: bool,
    look: &Look,
    c: &Colors,
) -> Stateful<Div> {
    let (panel, panel_2) = (h(c.panel), h(c.panel_2));
    let base = hit(id)
        .flex_none()
        .px(px(12.))
        .py(px(6.))
        .rounded(px(6.))
        .text_size(px(12.))
        .when(look.tight_buttons, |d| {
            d.flex().items_center().line_height(px(16.))
        });
    let styled = if look.form_buttons {
        base.when(primary, |d| d.bg(h(c.accent)).text_color(h(step("white"))))
            .when(!primary, |d| {
                d.border_1()
                    .border_color(h(c.border))
                    .bg(panel_2)
                    .hover(move |d| d.bg(panel))
            })
    } else {
        base.border_1()
            .border_color(h(c.border))
            .when(primary, |d| {
                d.bg(h(c.accent))
                    .text_color(h(step("white")))
                    .border_color(h(c.accent))
            })
            .when(!primary, |d| d.bg(panel).hover(move |d| d.bg(panel_2)))
    };
    styled.cursor_pointer().child(label)
}

/// A button's keyboard focus ring: a foreground border (`:focus-visible`),
/// over [`claudius_a11y::Pressable`]'s accent ring.
fn focus_border(look: &Look, c: &Colors) -> impl FnOnce(StyleRefinement) -> StyleRefinement {
    let ring = h(c.foreground);
    let form = look.form_buttons;
    move |s| {
        if form {
            s.border_1().border_color(ring)
        } else {
            s.border_color(ring)
        }
    }
}
