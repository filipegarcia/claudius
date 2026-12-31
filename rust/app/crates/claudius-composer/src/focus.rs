//! The composer's focus rules (U07f) and the pickers' window keys (U07h),
//! pure, each citing its `components/chat/PromptInput.tsx` line.
//!
//! - The session switch / become-ready effect (:484–512): when
//!   `[sessionId, ready]` changes to a bound, ready session and no other
//!   editor holds focus, the box takes focus on the next frame, unless by
//!   then a permission card is up or another editor took focus. The
//!   effect's cleanup cancels the frame when the deps change again.
//! - The window `focus` listener (:527–552, the Electron build's, so
//!   always on in the desktop app): the box takes focus on the next frame
//!   unless another editor holds it then. It doesn't look at the
//!   permission card (mirrored).
//! - The handlers' own `requestAnimationFrame(() => taRef.current?.focus())`
//!   (a send :1160, the hidden-characters hold :1076, a failed send put
//!   back :1242, an injection :615, a picker's insert :1602 / :1628 /
//!   :1648): unconditional.
//! - `focus()` on a `disabled` textarea does nothing (the browser's rule):
//!   the box is disabled while the session isn't ready or a `!` command
//!   runs (`inputDisabled || bashRunning`).
//!
//! `requestAnimationFrame` is the view's next render: the next frame that
//! draws the composer. Unbinding it (leaving the chat page) cancels what
//! is queued, as the TS's unmount cancels the effects' frames.
//!
//! One deliberate difference: none of them lands while a window overlay
//! (the command palette, the help) is open. The TS's overlays listen on
//! the window, so the box can take focus under one and its Escape still
//! closes it; here the overlay keeps the focus for its keys (U10a), and
//! gives it back to the box (the focus it opened over) when it closes.
//!
//! The pickers' `keydown` listeners are on the window, in the capture
//! phase (SlashCommandPicker.tsx:217, AtMentionPicker.tsx:182,
//! EmojiShortcodePicker.tsx:66): an open picker takes its keys wherever
//! the focus is, ahead of the focused element and of every other
//! listener, while the composer is mounted in that window.

/// Where the window's focus is, as `inOtherEditor` reads
/// `document.activeElement`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FocusAt {
    /// Nothing, the page (`document.body`: the shell's root), or an
    /// element that isn't a text field (a button, a row).
    #[default]
    Elsewhere,
    /// The composer's box (`taRef.current`).
    Box,
    /// Another text field: `INPUT`, `TEXTAREA` or `isContentEditable`
    /// (a gpui-component input, textarea or code editor, by its `Input`
    /// key context; the composer's own sudo field is one too).
    Field,
    /// A web page shown in the app (an HTML preview): it has the keyboard
    /// from a press in it on, as an `<iframe>` has (GF847).
    Page,
}

/// The key context of a web page that has the focus
/// (`claudius_webview::pane::KEY_CONTEXT`).
pub const WEB_PAGE: &str = "WebPage";

/// `inOtherEditor()` (PromptInput.tsx:487–494; inline at :536–543):
/// `ae && ae !== document.body && ae !== taRef.current && (INPUT ||
/// TEXTAREA || isContentEditable)`.
pub fn in_other_editor(at: FocusAt) -> bool {
    at == FocusAt::Field
}

/// What the host answers for the frame's checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostFocus {
    /// A permission card is up (`document.querySelector(
    /// "[data-permission-modal]")`, :504).
    pub permission_up: bool,
    /// A window overlay holds the keys (the module's difference).
    pub overlay_open: bool,
}

/// The become-ready effect's deps, `[sessionId, ready]` (:511).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadyDeps {
    pub session_id: Option<String>,
    pub ready: bool,
}

/// What the focus effects queued for the next frame: one slot per
/// `requestAnimationFrame` handle the TS keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pending {
    /// The become-ready effect's frame (:497).
    pub ready: bool,
    /// The window `focus` listener's frame (:533).
    pub activation: bool,
    /// A handler's unconditional focus (a send, a pick, an injection, ...).
    pub action: bool,
}

impl Pending {
    /// Anything queued.
    pub fn any(self) -> bool {
        self.ready || self.activation || self.action
    }

    /// The become-ready effect, when its deps changed: the cleanup
    /// cancels the frame it queued (`cancelAnimationFrame`, :511), and
    /// the body queues a new one for a bound, ready session (:485–486)
    /// while no other editor holds focus (:495).
    pub fn on_ready_deps(&mut self, before: &ReadyDeps, now: &ReadyDeps, at: FocusAt) {
        if before == now {
            return;
        }
        self.ready = now.ready && now.session_id.is_some() && !in_other_editor(at);
    }

    /// The window regained focus (:531): a new frame replaces the queued
    /// one (:532). The listener exists while the composer is mounted.
    pub fn on_activation(&mut self, mounted: bool) {
        if mounted {
            self.activation = true;
        }
    }

    /// A handler's `requestAnimationFrame(() => taRef.current?.focus())`.
    pub fn on_action(&mut self) {
        self.action = true;
    }

    /// The composer unmounts: the effects' cleanups cancel their frames
    /// (:511, :550); a handler's frame finds `taRef.current` null.
    pub fn cancel(&mut self) {
        *self = Pending::default();
    }

    /// The frame came: whether the box takes focus.
    ///
    /// - become-ready (:504–509): not while a permission card is up
    ///   (`[data-permission-modal]`), nor another editor holds focus;
    /// - window focus (:535–545): not while another editor holds focus, nor
    ///   a web page (the window's `focus` goes to the `<iframe>`'s document);
    /// - a handler's: always;
    ///
    /// and none of them on a disabled box or under a window overlay.
    pub fn lands(self, at: FocusAt, host: HostFocus, disabled: bool) -> bool {
        if disabled || host.overlay_open {
            return false;
        }
        let other = in_other_editor(at);
        self.action
            || (self.activation && !other && at != FocusAt::Page)
            || (self.ready && !host.permission_up && !other)
    }
}

/// Who hears a key (U07h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyPath {
    /// The box has focus: every composer rule (the pickers' listeners
    /// first, then `onKeyDown`).
    Box,
    /// The focus is elsewhere in the composer's window: only an open
    /// picker's window listener; `onKeyDown` is the textarea's.
    Picker,
    /// The composer isn't mounted in the key's window: no listener of its
    /// is.
    None,
}

/// The key's path: the box's handler only with focus; the pickers'
/// window listeners while mounted.
pub fn key_path(box_focused: bool, mounted: bool) -> KeyPath {
    if box_focused {
        KeyPath::Box
    } else if mounted {
        KeyPath::Picker
    } else {
        KeyPath::None
    }
}

#[cfg(test)]
mod tests;
