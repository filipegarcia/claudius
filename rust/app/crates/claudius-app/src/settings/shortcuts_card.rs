//! The Settings page's "App shortcuts" card (U13): `ShortcutsSection.tsx`
//! over the native keymap (`crate::shortcuts`). It lists the registry by
//! category with each action's effective chord, the "customised" marker,
//! the collisions, and per row Record / Disable / Reset; "Reset all" clears
//! every override. An edit goes to the shell as
//! [`SettingsEvent::Shortcut`], which stores it under
//! `claudius.shortcuts.v1` and rebinds the keymap live.
//!
//! Native differences from the TS card:
//! - An action the app has no handler for yet (the Electron menu's window
//!   and view items, Open Workspace and Quit, the sidebar toggle, the title
//!   focus) is read-only, with the reason, instead of taking a chord that
//!   would do nothing.
//! - No "browser reserves this" warning and no "app menu" badge: the
//!   window gets every chord (the TS card drops the warning in Electron
//!   too), and the native app has no OS menu yet (U18).
//! - The recorder takes the keys the keymap has codes for (letters,
//!   digits, arrows, punctuation, editing and F1–F12 keys); another key
//!   shows a note and keeps listening. A stored code outside them (a
//!   hand-edited store) shows, with a note that it binds nothing.
//!
//! The recorder listens through a keystroke interceptor, which runs before
//! the keymap: while it listens, a chord reaches it rather than firing its
//! action (as the TS's capture listener with `stopPropagation`, and the
//! Electron menu's `setRecording`). It listens only while its row has the
//! focus, so leaving the page (or focusing a field) stops it.

use std::ops::Range;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, Div, FocusHandle, FontWeight, HighlightStyle, Hsla, InteractiveElement as _,
    InteractiveText, Keystroke, ModifiersChangedEvent, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, UnderlineStyle, Window,
    div, px,
};

use super::{SettingsEvent, SettingsScreen, card_plain};
use crate::shortcuts::{
    self, Binding, Edit, Overrides, REGISTRY, Recorded, RegistryAction, format_binding,
};
use crate::ui::{Colors, icon, tooltip};

/// The card's subtitle, and the link in it.
const SUBTITLE: &str = "Keyboard chords for the app UI \u{2014} tab switching, workspace cycling, side-nav navigation. Persisted on this machine. For Claude Code\u{2019}s input keybindings instead, see /keybindings.";
const KEYBINDINGS: &str = "/keybindings";

/// Why a row without a native handler is read-only.
const NOT_NATIVE: &str = "The native app doesn\u{2019}t handle this action yet, so its chord can\u{2019}t be changed here.";

/// The card's state: the overrides it shows (the keymap's, pushed by the
/// shell) and the press-to-record widget.
pub(super) struct Recorder {
    overrides: Overrides,
    /// The action the recorder is listening for.
    recording: Option<&'static str>,
    /// The modifiers held so far while listening.
    preview: Option<Binding>,
    /// A key the keymap can't bind was pressed.
    note: Option<String>,
    /// The listening row's focus: keys reach the recorder only while it
    /// has it.
    focus: FocusHandle,
    _intercept: Subscription,
}

impl Recorder {
    pub(super) fn new(cx: &mut Context<SettingsScreen>) -> Self {
        let weak = cx.entity().downgrade();
        let intercept = cx.intercept_keystrokes(move |ev, window, cx| {
            let Some(view) = weak.upgrade() else { return };
            let handled = view.update(cx, |v, cx| v.on_record_keystroke(&ev.keystroke, window, cx));
            if handled {
                cx.stop_propagation();
            }
        });
        Recorder {
            overrides: Overrides::default(),
            recording: None,
            preview: None,
            note: None,
            focus: cx.focus_handle(),
            _intercept: intercept,
        }
    }
}

/// Tailwind's `amber-<step>` at `/<pct>`.
fn amber(step: u16, pct: f32) -> Hsla {
    let mut h = Colors::step(&format!("amber-{step}"));
    h.a = pct / 100.;
    h
}

impl SettingsScreen {
    /// The keymap's overrides (pushed on every shell sync).
    pub fn set_shortcut_overrides(&mut self, overrides: Overrides, cx: &mut Context<Self>) {
        if self.keymap.overrides != overrides {
            self.keymap.overrides = overrides;
            cx.notify();
        }
    }

    /// The registry action the recorder is listening for.
    pub fn recording_shortcut(&self) -> Option<&'static str> {
        self.keymap.recording
    }

    /// The Record button: starts listening for `id` (taking the focus), or
    /// stops when it already is.
    fn toggle_recording(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.keymap.preview = None;
        self.keymap.note = None;
        if self.keymap.recording == Some(id) {
            self.keymap.recording = None;
        } else {
            self.keymap.recording = Some(id);
            window.focus(&self.keymap.focus, cx);
        }
        cx.notify();
    }

    fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if self.keymap.recording.take().is_some() {
            self.keymap.preview = None;
            self.keymap.note = None;
            cx.notify();
        }
    }

    /// A keystroke while the recorder may be listening; `true` when it
    /// took it (so nothing else sees it). Escape cancels; a bare modifier
    /// waits for the key; a chord is saved (a modifier-only action keeps
    /// only its modifiers) and ends the listening.
    fn on_record_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(id) = self.keymap.recording else {
            return false;
        };
        if !self.keymap.focus.is_focused(window) {
            self.stop_recording(cx);
            return false;
        }
        if keystroke.key == "escape" {
            self.stop_recording(cx);
            return true;
        }
        let modifier_only = shortcuts::action(id).is_some_and(|a| a.modifier_only);
        let binding = match shortcuts::record(keystroke) {
            Recorded::Modifier => return true,
            Recorded::Chord(b) if modifier_only => Binding { code: None, ..b },
            Recorded::Unknown { mods, .. } if modifier_only => mods,
            Recorded::Chord(b) => b,
            Recorded::Unknown { key, .. } => {
                self.keymap.note = Some(format!(
                    "\u{201c}{key}\u{201d} can\u{2019}t be bound in the native app. Press another key, or Esc to cancel."
                ));
                cx.notify();
                return true;
            }
        };
        cx.emit(SettingsEvent::Shortcut(Edit::Set(id, Some(binding))));
        self.stop_recording(cx);
        true
    }

    /// The React `ShortcutsSection`.
    pub(super) fn shortcuts_section(&self, c: &Colors, cx: &mut Context<Self>) -> Div {
        let overrides = &self.keymap.overrides;
        let collisions = overrides.collisions();
        let any_custom = REGISTRY.iter().any(|a| overrides.is_custom(a.id));

        let link = link_range();
        let underline = HighlightStyle {
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(c.muted),
                wavy: false,
            }),
            ..Default::default()
        };
        let weak = cx.entity().downgrade();
        let subtitle = InteractiveText::new(
            "shortcuts-subtitle",
            StyledText::new(SUBTITLE).with_highlights([(link.clone(), underline)]),
        )
        .on_click(vec![link], move |_, _, cx| {
            weak.update(cx, |_, cx| cx.emit(SettingsEvent::Navigate(KEYBINDINGS)))
                .ok();
        });
        let mut head = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(icon(IconName::Keyboard, 14., c.muted))
                            .child("App shortcuts"),
                    )
                    .child(div().text_size(px(11.)).text_color(c.muted).child(subtitle)),
            );
        if any_custom {
            head = head.child(
                div()
                    .id("shortcuts-reset-all")
                    .debug_selector(|| "shortcuts-reset-all".into())
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.panel_2)
                    .text_size(px(11.))
                    .cursor_pointer()
                    .hover(|d| d.bg(c.panel))
                    .child(icon(IconName::RotateCcw, 12., c.foreground))
                    .child("Reset all")
                    .tooltip(tooltip("Restore every shortcut to its default".into()))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(SettingsEvent::Shortcut(Edit::ResetAll));
                    })),
            );
        }
        let mut card = card_plain(c).child(head);

        if !collisions.is_empty() {
            let n = collisions.len();
            let count = n.to_string();
            let text = format!(
                "{count} {} detected. Two or more shortcuts share a key \u{2014} the first action to register the handler wins, and behaviour may be unpredictable.",
                if n == 1 { "collision" } else { "collisions" }
            );
            let bold = HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            };
            card =
                card.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(amber(500, 30.))
                        .bg(amber(500, 10.))
                        .text_size(px(11.))
                        .text_color(Colors::step("amber-300"))
                        .child(
                            icon(IconName::TriangleAlert, 14., Colors::step("amber-300"))
                                .flex_none(),
                        )
                        .child(div().flex_1().min_w_0().child(
                            StyledText::new(text).with_highlights([(0..count.len(), bold)]),
                        )),
                );
        }

        let mut groups = div().flex().flex_col().gap(px(16.));
        for (category, label) in claudius_overlays::help::SHORTCUT_CATEGORIES {
            let rows: Vec<&'static RegistryAction> = {
                let all: &'static [RegistryAction] = &REGISTRY;
                all.iter().filter(|a| a.category.id() == category).collect()
            };
            if rows.is_empty() {
                continue;
            }
            let mut list = div().flex().flex_col().gap(px(4.));
            for a in rows {
                list = list.child(self.shortcut_row(a, &collisions, c, cx));
            }
            groups = groups.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(c.muted)
                            .child(SharedString::from(label.to_uppercase())),
                    )
                    .child(list),
            );
        }
        card.child(groups)
    }

    /// `ShortcutRow`: the label, its markers, the description and the
    /// warnings; the chord and the row's buttons.
    fn shortcut_row(
        &self,
        a: &'static RegistryAction,
        collisions: &[(String, Vec<&'static str>)],
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = a.id;
        let overrides = &self.keymap.overrides;
        let binding = overrides.resolve(id);
        let custom = overrides.is_custom(id);
        let recording = self.keymap.recording == Some(id);
        let editable = shortcuts::rebindable(id);
        let collides_with: Vec<&str> = binding
            .map(shortcuts::canonical_key)
            .and_then(|key| collisions.iter().find(|(k, _)| *k == key))
            .map(|(_, ids)| ids.iter().copied().filter(|other| *other != id).collect())
            .unwrap_or_default();
        let unbindable = editable && binding.is_some_and(|b| !shortcuts::bindable(id, b));
        let mac = cfg!(target_os = "macos");
        let warn = Colors::step("amber-300");

        let mut title = div().flex().items_center().gap(px(8.)).child(
            div()
                .font_family(claudius_gpui_theme::fonts::MONO)
                .text_size(px(12.))
                .child(a.label),
        );
        if a.modifier_only {
            title = title.child(pill("+ 1\u{2013}9", c.muted, c.panel));
        }
        if custom {
            title = title.child(pill("customised", c.accent, c.alpha(c.accent, 15.)));
        }
        let mut left = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .flex_1()
            .min_w_0()
            .child(title);
        if let Some(description) = a.description {
            left = left.child(
                div()
                    .text_size(px(11.))
                    .text_color(c.muted)
                    .child(description),
            );
        }
        let warning = |text: String| {
            div()
                .flex()
                .items_start()
                .gap(px(4.))
                .text_size(px(10.5))
                .text_color(warn)
                .child(icon(IconName::TriangleAlert, 12., warn).flex_none())
                .child(div().flex_1().min_w_0().child(SharedString::from(text)))
        };
        if !recording && !collides_with.is_empty() {
            let labels: Vec<&str> = collides_with
                .iter()
                .map(|other| shortcuts::action(other).map_or(*other, |o| o.label))
                .collect();
            left = left.child(warning(format!("Collides with {}", labels.join(", "))));
        }
        if !recording && unbindable {
            left = left.child(warning(
                "The native app can\u{2019}t bind this key, so the shortcut is off. Record another chord."
                    .into(),
            ));
        }
        if !editable {
            left = left.child(
                div()
                    .text_size(px(10.5))
                    .text_color(c.muted)
                    .child(NOT_NATIVE),
            );
        }
        if let Some(note) = self.keymap.note.clone().filter(|_| recording) {
            left = left.child(warning(note));
        }

        let shown = if recording {
            self.keymap.preview
        } else {
            binding
        };
        let mut right = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(chip(shown, recording, mac, c));
        if editable {
            right = right.child(self.record_button(id, recording, c, cx));
            let square = |name: &str, glyph: IconName, tip: &str| {
                let selector = format!("shortcut-{name}-{id}");
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(c.border)
                    .bg(c.panel)
                    .cursor_pointer()
                    .hover(|d| d.bg(c.panel_2))
                    .child(icon(glyph, 12., c.muted))
                    .tooltip(tooltip(tip.to_owned()))
            };
            if binding.is_some() && !recording {
                right = right.child(
                    square("disable", IconName::Trash, "Disable this shortcut").on_click(
                        cx.listener(move |_, _, _, cx| {
                            cx.emit(SettingsEvent::Shortcut(Edit::Set(id, None)));
                        }),
                    ),
                );
            }
            if binding.is_none() && !recording && a.default.is_some() {
                right = right.child(
                    square("restore", IconName::RotateCcw, "Restore default binding").on_click(
                        cx.listener(move |_, _, _, cx| {
                            cx.emit(SettingsEvent::Shortcut(Edit::Reset(id)));
                        }),
                    ),
                );
            }
            if custom && !recording && binding.is_some() {
                right = right.child(
                    square("reset", IconName::RotateCcw, "Reset to default").on_click(cx.listener(
                        move |_, _, _, cx| {
                            cx.emit(SettingsEvent::Shortcut(Edit::Reset(id)));
                        },
                    )),
                );
            }
        }

        let selector = format!("shortcut-row-{id}");
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .flex()
            .items_start()
            .gap(px(8.))
            .p(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(if recording { c.accent } else { c.border })
            .bg(c.alpha(c.panel_2, 40.))
            .when(recording, |d| {
                d.track_focus(&self.keymap.focus)
                    .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, _, cx| {
                        // A bare modifier shows what's held so far.
                        let m = ev.modifiers;
                        let held = m.platform || m.control || m.alt || m.shift;
                        this.keymap.preview = held.then_some(Binding {
                            cmd: m.platform || m.control,
                            alt: m.alt,
                            shift: m.shift,
                            code: None,
                        });
                        cx.notify();
                    }))
            })
            .child(left)
            .child(right)
    }

    /// The row's Record button: "Listening…" while it listens; a click
    /// outside it stops listening.
    fn record_button(
        &self,
        id: &'static str,
        recording: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selector = format!("shortcut-record-{id}");
        let (glyph, label, tip) = if recording {
            (
                IconName::Circle,
                "Listening\u{2026}",
                "Press the chord, or Esc to cancel",
            )
        } else {
            (IconName::Keyboard, "Record", "Record a new chord")
        };
        let fg = if recording { c.accent } else { c.foreground };
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(if recording { c.accent } else { c.border })
            .bg(if recording {
                c.alpha(c.accent, 15.)
            } else {
                c.panel
            })
            .text_size(px(11.))
            .text_color(fg)
            .cursor_pointer()
            .child(icon(glyph, 12., fg))
            .child(label)
            .tooltip(tooltip(tip.to_owned()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_recording(id, window, cx);
            }))
            .when(recording, |d| {
                d.on_mouse_down_out(cx.listener(|this, _, _, cx| this.stop_recording(cx)))
            })
    }
}

/// A small marker beside the label (`+ 1–9`, `customised`).
fn pill(text: &'static str, fg: Hsla, bg: Hsla) -> Div {
    div()
        .px(px(6.))
        .rounded(px(4.))
        .bg(bg)
        .text_size(px(9.))
        .text_color(fg)
        .child(text)
}

/// `BindingChip`: the chord; "Press keys…" while listening with nothing
/// held; "off" without a binding.
fn chip(binding: Option<Binding>, recording: bool, mac: bool, c: &Colors) -> Div {
    let base = div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .h(px(28.))
        .min_w(px(88.))
        .px(px(8.))
        .rounded(px(6.))
        .border_1()
        .font_family(claudius_gpui_theme::fonts::MONO)
        .text_size(px(11.));
    match binding {
        None if recording => base
            .border_dashed()
            .border_color(c.accent)
            .bg(c.alpha(c.accent, 5.))
            .text_color(c.accent)
            .child("Press keys\u{2026}"),
        None => base
            .border_dashed()
            .border_color(c.border)
            .text_color(c.muted)
            .child(icon(IconName::CircleX, 12., c.muted))
            .child("off"),
        Some(b) => base
            .border_color(if recording { c.accent } else { c.border })
            .bg(c.panel)
            .text_size(px(11.5))
            .text_color(if recording { c.accent } else { c.foreground })
            .child(SharedString::from(format_binding(b, mac))),
    }
}

/// Where the subtitle's `/keybindings` link is.
fn link_range() -> Range<usize> {
    SUBTITLE
        .find(KEYBINDINGS)
        .map_or(0..0, |at| at..at + KEYBINDINGS.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_subtitle_links_keybindings() {
        assert_eq!(&SUBTITLE[link_range()], KEYBINDINGS);
    }
}
