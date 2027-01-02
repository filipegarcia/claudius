//! The Settings page's "App shortcuts" card (U13): `ShortcutsSection.tsx`
//! over the native keymap (`crate::shortcuts`). It lists the registry by
//! category with each action's effective chord, the "customised" marker,
//! the collisions, and per row Record / Disable / Reset; "Reset all" clears
//! every override. An edit goes to the shell as
//! [`SettingsEvent::Shortcut`], which stores it under
//! `claudius.shortcuts.v1` and rebinds the keymap live.
//!
//! Native differences from the TS card:
//! - The "app menu" badge (ShortcutsSection.tsx:279-286) is on the rows
//!   the TS puts it on in Electron: the registry's `electronMenuOwned`
//!   ones ([`RegistryAction::menu_owned`]).
//! - A row whose chord an override can't reach is read-only, with the
//!   reason, instead of taking a chord that would do nothing (the TS
//!   records one there, and nothing changes). Which rows, and why, comes
//!   from the menu bar's own model ([`menu_bar::fixed_item`], U18a3): Quit,
//!   the window items and the zoom items (enabled since the app zooms,
//!   U18a1) are the menu's fixed chords; a row the app neither binds nor
//!   has in its menu (off macOS, the Window menu's Zoom) has no handler at
//!   all.
//! - Reload and the developer tools have no row (U18a6): the native app
//!   has no page to reload and no web inspector
//!   ([`shortcuts::NOT_IN_NATIVE_APP`]), so their chords aren't counted
//!   in the collisions either.
//! - No "browser reserves this" warning: the window gets every chord (the
//!   TS card drops the warning in Electron too).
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

use claudius_gpui_theme::tracking::{TRACKING_WIDE, tracked};
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    ClickEvent, Context, Div, FocusHandle, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, InteractiveText, IntoElement, Keystroke, ModifiersChangedEvent,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    StyledText, Subscription, UnderlineStyle, Window, div, px,
};

use claudius_a11y::{A11yExt as _, Pressable as _, Role};

use super::{SettingsEvent, SettingsScreen, card_plain};
use crate::menu_bar;
use crate::shortcuts::{
    self, Binding, Edit, Overrides, REGISTRY, Recorded, RegistryAction, format_binding,
};

/// The registry rows the card lists, in its order: every action but the
/// ones the native app doesn't have (U18a6).
fn listed_rows() -> impl Iterator<Item = &'static RegistryAction> {
    let all: &'static [RegistryAction] = &REGISTRY;
    all.iter().filter(|a| shortcuts::in_native_app(a.id))
}

/// The card's collisions: the registry's (`collisions` memo) among the
/// rows it lists, so an action the native app doesn't have collides with
/// nothing.
fn card_collisions(overrides: &Overrides, mac: bool) -> Vec<(String, Vec<&'static str>)> {
    overrides
        .collisions_on(mac)
        .into_iter()
        .filter_map(|(key, ids)| {
            let ids: Vec<&'static str> = ids
                .into_iter()
                .filter(|id| shortcuts::in_native_app(id))
                .collect();
            (ids.len() > 1).then_some((key, ids))
        })
        .collect()
}
use crate::ui::{Colors, icon, tooltip};

/// The card's subtitle, and the link in it.
const SUBTITLE: &str = "Keyboard chords for the app UI \u{2014} tab switching, workspace cycling, side-nav navigation. Persisted on this machine. For Claude Code\u{2019}s input keybindings instead, see /keybindings.";
const KEYBINDINGS: &str = "/keybindings";

/// Why a row without a native handler is read-only.
const NOT_NATIVE: &str = "The native app doesn\u{2019}t handle this action yet, so its chord can\u{2019}t be changed here.";

/// Why a row the menu bar owns with a chord of its own is read-only.
const MENU_FIXED: &str = "Fixed menu chord \u{2014} the app menu owns this action, so its chord can\u{2019}t be changed here.";

/// The same for a menu item that is disabled (none is since the zoom items
/// were enabled, U18a1).
const MENU_FIXED_OFF: &str = "Fixed menu chord \u{2014} its menu item is disabled: the native app doesn\u{2019}t handle this action yet.";

/// The badge on a menu-owned row (ShortcutsSection.tsx:284), drawn in
/// capitals as the TS's `uppercase` does.
const BADGE: &str = "app menu";

/// The badge as drawn: GPUI has no `text-transform`.
fn badge_label() -> String {
    BADGE.to_uppercase()
}

/// The badge's tooltip (the TS `title`, ShortcutsSection.tsx:281).
const BADGE_TITLE: &str = "The native app menu owns the canonical handler for this chord. Remapping here still works, but the menu accelerator is what reliably reaches the app when the chord is browser-reserved.";

/// The tooltip on a fixed row: [`BADGE_TITLE`]'s first sentence, without
/// "Remapping here still works", which isn't true of a row with no Record
/// button.
const BADGE_TITLE_FIXED: &str = "The native app menu owns the canonical handler for this chord.";

/// Why a row can't be rebound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lock {
    /// The menu bar has the action as an item with a chord of its own.
    MenuFixed,
    /// The same, and the item is disabled.
    MenuFixedOff,
    /// The app neither binds the action nor has it in its menu.
    NoHandler,
}

impl Lock {
    fn reason(self) -> &'static str {
        match self {
            Lock::MenuFixed => MENU_FIXED,
            Lock::MenuFixedOff => MENU_FIXED_OFF,
            Lock::NoHandler => NOT_NATIVE,
        }
    }

    /// The reason line's test selector, before the action's id.
    fn selector(self) -> &'static str {
        match self {
            Lock::MenuFixed => "shortcut-menu-fixed",
            Lock::MenuFixedOff => "shortcut-menu-fixed-off",
            Lock::NoHandler => "shortcut-not-native",
        }
    }
}

/// What a row says about the app menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MenuMarks {
    /// The "app menu" badge: `action.electronMenuOwned && isElectron`
    /// (ShortcutsSection.tsx:279); the native app is the desktop one.
    badge: bool,
    /// The badge's tooltip.
    badge_title: Option<&'static str>,
    /// Why the row is read-only; `None` when it takes a chord.
    lock: Option<Lock>,
}

/// A row's marks. The badge is the registry's flag, as in the TS; the lock
/// is read from the keymap ([`shortcuts::rebindable`]) and the menu bar's
/// model ([`menu_bar::fixed_item`]), so the card says "fixed menu chord"
/// exactly where the menu has one.
fn menu_marks(a: &RegistryAction, mac: bool) -> MenuMarks {
    let lock = if shortcuts::rebindable(a.id) {
        None
    } else {
        Some(match menu_bar::fixed_item(a.id, mac) {
            Some(item) if item.enabled => Lock::MenuFixed,
            Some(_) => Lock::MenuFixedOff,
            None => Lock::NoHandler,
        })
    };
    let badge_title = match lock {
        _ if !a.menu_owned => None,
        None => Some(BADGE_TITLE),
        Some(Lock::MenuFixed | Lock::MenuFixedOff) => Some(BADGE_TITLE_FIXED),
        // The menu doesn't have the action: nothing true to say.
        Some(Lock::NoHandler) => None,
    };
    MenuMarks {
        badge: a.menu_owned,
        badge_title,
        lock,
    }
}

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
        let binding = match shortcuts::record_on(keystroke, &shortcuts::Layout::current(cx)) {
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
        let collisions = card_collisions(overrides, cfg!(target_os = "macos"));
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
        // ShortcutsSection.tsx:87-92: the paragraph's inline `<Link>`. The
        // text is one `InteractiveText` (the pointer clicks the link's
        // range), so the paragraph's box is the Link the keyboard reaches:
        // Enter / Space (and VoiceOver's press) follow it, a pointer click
        // outside the link's words still does nothing.
        let subtitle = div()
            .id("shortcuts-keybindings-link")
            .pressable(Role::Link, KEYBINDINGS, c.accent)
            .on_click(cx.listener(|_, ev: &ClickEvent, _, cx| {
                if matches!(ev, ClickEvent::Keyboard(_)) {
                    cx.emit(SettingsEvent::Navigate(KEYBINDINGS));
                }
            }))
            .text_size(px(11.))
            .text_color(c.muted)
            .child(
                InteractiveText::new(
                    "shortcuts-subtitle",
                    StyledText::new(SUBTITLE).with_highlights([(link.clone(), underline)]),
                )
                .on_click(vec![link], move |_, _, cx| {
                    weak.update(cx, |_, cx| cx.emit(SettingsEvent::Navigate(KEYBINDINGS)))
                        .ok();
                }),
            )
            .a11y();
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
                    .child(subtitle),
            );
        if any_custom {
            head = head.child(
                div()
                    .id("shortcuts-reset-all")
                    // ShortcutsSection.tsx:97-104: named by its text, the `title` describes it.
                    .pressable(Role::Button, "Reset all", c.accent)
                    .aria_description("Restore every shortcut to its default")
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
                    .hover(|d| d.bg(c.panel))
                    .child(icon(IconName::RotateCcw, 12., c.foreground))
                    .child("Reset all")
                    .tooltip(tooltip("Restore every shortcut to its default".into()))
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.emit(SettingsEvent::Shortcut(Edit::ResetAll));
                    }))
                    .a11y(),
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
            let rows: Vec<&'static RegistryAction> = listed_rows()
                .filter(|a| a.category.id() == category)
                .collect();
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
                            .child(tracked(label.to_uppercase(), TRACKING_WIDE)),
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
        let mac = cfg!(target_os = "macos");
        let marks = menu_marks(a, mac);
        let editable = marks.lock.is_none();
        let collides_with: Vec<&str> = binding
            .map(shortcuts::canonical_key)
            .and_then(|key| collisions.iter().find(|(k, _)| *k == key))
            .map(|(_, ids)| ids.iter().copied().filter(|other| *other != id).collect())
            .unwrap_or_default();
        let unbindable = editable && binding.is_some_and(|b| !shortcuts::bindable(id, b));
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
        if marks.badge {
            let selector = format!("shortcut-menu-badge-{id}");
            let badge = pill(tracked(badge_label(), TRACKING_WIDE), c.muted, c.panel)
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone());
            title = title.child(match marks.badge_title {
                Some(text) => badge
                    .role(Role::Label)
                    .aria_value(badge_label())
                    .aria_description(text)
                    .tooltip(tooltip(text.to_owned())),
                None => badge,
            });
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
        if let Some(lock) = marks.lock {
            let selector = format!("{}-{id}", lock.selector());
            left = left.child(
                div()
                    .debug_selector(move || selector.clone())
                    .text_size(px(10.5))
                    .text_color(c.muted)
                    .child(lock.reason()),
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
            right = right.child(self.record_button(id, recording, c, cx).a11y());
            let square = |name: &str, glyph: IconName, tip: &str, danger: bool| {
                let selector = format!("shortcut-{name}-{id}");
                let red_500 = Colors::step("red-500");
                let red_border = Hsla { a: 0.3, ..red_500 };
                let red_bg = Hsla { a: 0.1, ..red_500 };
                let red_fg = Colors::step("red-400");
                let (panel_2, foreground) = (c.panel_2, c.foreground);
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
                    .hover(move |d| {
                        if danger {
                            d.border_color(red_border).bg(red_bg).text_color(red_fg)
                        } else {
                            d.bg(panel_2).text_color(foreground)
                        }
                    })
                    // The glyph takes the button's colour.
                    .text_color(c.muted)
                    .child(Icon::new(glyph).size(px(12.)))
                    .tooltip(tooltip(tip.to_owned()))
            };
            if binding.is_some() && !recording {
                right = right.child(
                    // ShortcutsSection.tsx:343-352: an icon button named by its `title`.
                    square("disable", IconName::Trash, "Disable this shortcut", true)
                        .pressable(Role::Button, "Disable this shortcut", c.accent)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(SettingsEvent::Shortcut(Edit::Set(id, None)));
                        }))
                        .a11y(),
                );
            }
            if binding.is_none() && !recording && a.default_for(mac).is_some() {
                right = right.child(
                    // ShortcutsSection.tsx:355-364.
                    square(
                        "restore",
                        IconName::RotateCcw,
                        "Restore default binding",
                        false,
                    )
                    .pressable(Role::Button, "Restore default binding", c.accent)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::Shortcut(Edit::Reset(id)));
                    }))
                    .a11y(),
                );
            }
            if custom && !recording && binding.is_some() {
                right = right.child(
                    // ShortcutsSection.tsx:365-374.
                    square("reset", IconName::RotateCcw, "Reset to default", false)
                        .pressable(Role::Button, "Reset to default", c.accent)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(SettingsEvent::Shortcut(Edit::Reset(id)));
                        }))
                        .a11y(),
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
                            ctrl: false,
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
            // ShortcutsSection.tsx:314-341: named by its text, the `title` describes it.
            .pressable(Role::Button, label, c.accent)
            .aria_description(tip)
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
            .when(!recording, |d| d.hover(|d| d.bg(c.panel_2)))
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

/// A small marker beside the label (`+ 1–9`, `customised`, `APP MENU`).
fn pill(child: impl IntoElement, fg: Hsla, bg: Hsla) -> Div {
    div()
        .px(px(6.))
        .rounded(px(4.))
        .bg(bg)
        .text_size(px(9.))
        .text_color(fg)
        .child(child)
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
            .border_color(c.alpha(c.accent, 60.))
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
            .border_color(if recording {
                c.alpha(c.accent, 60.)
            } else {
                c.border
            })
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

    fn tsx() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../components/settings/ShortcutsSection.tsx");
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// The ids of the rows the card lists with `lock`, in the registry's
    /// order.
    fn locked(lock: Lock, mac: bool) -> Vec<&'static str> {
        listed_rows()
            .filter(|a| menu_marks(a, mac).lock == Some(lock))
            .map(|a| a.id)
            .collect()
    }

    /// The badge, its condition and its title are ShortcutsSection.tsx's
    /// (279-286). When this fails the TS card's wording moved: port it.
    #[test]
    fn the_badge_and_its_title_are_the_tsxs() {
        let tsx = tsx();
        assert!(tsx.contains("{action.electronMenuOwned && isElectron && ("));
        assert!(tsx.contains(&format!("title=\"{BADGE_TITLE}\"")));
        assert!(tsx.contains(&format!(
            "uppercase tracking-wide text-[var(--muted)]\"\n            >\n              {BADGE}\n            </span>"
        )));
        assert_eq!(BADGE, "app menu");
        assert_eq!(badge_label(), "APP MENU");
        // The fixed rows' title is the TS title's first sentence.
        assert_eq!(
            BADGE_TITLE.split_inclusive(". ").next().map(str::trim_end),
            Some(BADGE_TITLE_FIXED)
        );
        // The TS has no read-only row, so no reason of its own to port.
        assert!(!tsx.to_lowercase().contains("fixed menu chord"));
    }

    #[test]
    fn the_badge_is_on_the_registrys_menu_owned_rows() {
        for a in &REGISTRY {
            assert_eq!(menu_marks(a, true).badge, a.menu_owned, "{}", a.id);
            assert_eq!(menu_marks(a, false).badge, a.menu_owned, "{}", a.id);
        }
        let badge = |id: &str| menu_marks(shortcuts::action(id).expect(id), true).badge;
        for id in [
            "tab.next",
            "tab.new",
            "tab.go8",
            "app.preferences",
            "app.openWorkspace",
            "app.quit",
            "window.minimize",
            "window.toggleFullscreen",
            "view.zoomIn",
        ] {
            assert!(badge(id), "{id}");
        }
        for id in [
            "tab.selectByNumber",
            "nav.git",
            "workspace.go1",
            "session.focusTitle",
            "nav.commandPalette",
        ] {
            assert!(!badge(id), "{id}");
        }
    }

    #[test]
    fn the_quit_window_and_view_rows_are_locked_with_their_reason() {
        // The zoom items are enabled (U18a1), so their rows have the plain
        // reason, as Quit and the window items do.
        assert_eq!(
            locked(Lock::MenuFixed, true),
            [
                "window.minimize",
                "window.zoom",
                "window.toggleFullscreen",
                "view.zoomIn",
                "view.zoomOut",
                "view.zoomReset",
                "app.quit"
            ]
        );
        assert!(locked(Lock::MenuFixedOff, true).is_empty());
        // Reload and the developer tools have no row (U18a6), so on macOS no
        // listed row is without a handler.
        assert!(locked(Lock::NoHandler, true).is_empty());
        // Off macOS the Window menu has no Zoom item.
        assert_eq!(
            locked(Lock::MenuFixed, false),
            [
                "window.minimize",
                "window.toggleFullscreen",
                "view.zoomIn",
                "view.zoomOut",
                "view.zoomReset",
                "app.quit"
            ]
        );
        assert!(locked(Lock::MenuFixedOff, false).is_empty());
        assert_eq!(locked(Lock::NoHandler, false), ["window.zoom"]);
        assert_eq!(
            Lock::MenuFixed.reason(),
            "Fixed menu chord \u{2014} the app menu owns this action, so its chord can\u{2019}t be changed here."
        );
        assert_eq!(
            Lock::MenuFixedOff.reason(),
            "Fixed menu chord \u{2014} its menu item is disabled: the native app doesn\u{2019}t handle this action yet."
        );
        assert_eq!(
            Lock::NoHandler.reason(),
            "The native app doesn\u{2019}t handle this action yet, so its chord can\u{2019}t be changed here."
        );
        assert_eq!(Lock::MenuFixed.selector(), "shortcut-menu-fixed");
        assert_eq!(Lock::MenuFixedOff.selector(), "shortcut-menu-fixed-off");
        assert_eq!(Lock::NoHandler.selector(), "shortcut-not-native");
    }

    /// `view.splitChat` is registered, and since U40 bound it (Mod+Backslash,
    /// the split view's toggle) its row takes a chord on both platforms: it
    /// is in neither platform's lock lists and has no menu item or badge.
    /// While it was unbound, both `NoHandler` lists had it.
    #[test]
    fn the_split_view_row_takes_a_chord_on_both_platforms() {
        let split = shortcuts::action("view.splitChat").expect("registered");
        assert!(shortcuts::rebindable(split.id));
        for mac in [true, false] {
            let marks = menu_marks(split, mac);
            assert_eq!(marks.lock, None, "mac {mac}");
            assert!(!marks.badge, "mac {mac}");
            assert_eq!(marks.badge_title, None, "mac {mac}");
            for lock in [Lock::MenuFixed, Lock::MenuFixedOff, Lock::NoHandler] {
                assert!(!locked(lock, mac).contains(&split.id), "{lock:?} mac {mac}");
            }
            assert!(menu_bar::fixed_item(split.id, mac).is_none(), "mac {mac}");
        }
    }

    /// Every other row takes a chord, as before: the lock is exactly "the
    /// app doesn't bind it".
    #[test]
    fn a_row_is_locked_only_when_the_app_does_not_bind_it() {
        for mac in [true, false] {
            for a in &REGISTRY {
                assert_eq!(
                    menu_marks(a, mac).lock.is_none(),
                    shortcuts::rebindable(a.id),
                    "{}",
                    a.id
                );
            }
        }
        assert_eq!(
            listed_rows()
                .filter(|a| menu_marks(a, true).lock.is_some())
                .count(),
            7
        );
    }

    /// U18a6: the card lists every registry row but Reload and the
    /// developer tools, which the native app doesn't have.
    #[test]
    fn the_card_leaves_out_the_electron_only_actions() {
        let listed: Vec<&str> = listed_rows().map(|a| a.id).collect();
        assert_eq!(listed.len(), REGISTRY.len() - 2);
        let gone: Vec<&str> = REGISTRY
            .iter()
            .map(|a| a.id)
            .filter(|id| !listed.contains(id))
            .collect();
        assert_eq!(gone, ["view.toggleDevTools", "view.reload"]);
        assert_eq!(gone, shortcuts::NOT_IN_NATIVE_APP);
    }

    /// U18a5 / U18a6: with the defaults the card reports no collision on
    /// either platform. Full screen's ⌃⌘F (F11 off macOS) isn't Find
    /// session's ⌘F, and the developer tools' ⌥⌘I, which the registry
    /// still shares with Open Assets on macOS, has no row here.
    #[test]
    fn the_defaults_collide_nowhere_on_the_card() {
        let none = Overrides::default();
        for mac in [true, false] {
            assert!(card_collisions(&none, mac).is_empty(), "mac {mac}");
        }
        // The registry's own (the TS card's) still has the developer tools'.
        assert_eq!(none.collisions_on(true).len(), 1);
        // A real one still shows: Open Git on Open Chat's chord.
        let mut o = Overrides::default();
        o.set(
            "nav.git",
            Some(shortcuts::action("nav.chat").unwrap().default.unwrap()),
        );
        assert_eq!(
            card_collisions(&o, true),
            [("mod+alt+KeyC".to_owned(), vec!["nav.chat", "nav.git"])]
        );
        // An override onto a missing action's chord collides with nothing.
        let mut o = Overrides::default();
        o.set(
            "nav.git",
            Some(shortcuts::action("view.reload").unwrap().default.unwrap()),
        );
        assert!(card_collisions(&o, true).is_empty());
        assert_eq!(o.collisions_on(true).len(), 2);
    }

    /// From the menu's side, so the card can't drift from it: each item
    /// with a chord of its own that stands for a registry row locks that
    /// row (disabled or not, as the item is), and each registry-dispatched
    /// item's row takes a chord.
    #[test]
    fn the_locks_follow_the_menu_bars_model() {
        for mac in [true, false] {
            let mut fixed = Vec::new();
            for menu in menu_bar::model(mac, &Overrides::default()) {
                for item in menu.items() {
                    let Some(id) = item.command.registry_id() else {
                        continue;
                    };
                    let a = shortcuts::action(id).unwrap_or_else(|| panic!("{id} is a row"));
                    let lock = menu_marks(a, mac).lock;
                    if matches!(item.command, menu_bar::Command::Shortcut(_)) {
                        assert_eq!(lock, None, "{id}");
                    } else {
                        let want = if item.enabled {
                            Lock::MenuFixed
                        } else {
                            Lock::MenuFixedOff
                        };
                        assert_eq!(lock, Some(want), "{id}");
                        // The TS marks each of them `electronMenuOwned`.
                        assert!(a.menu_owned, "{id}");
                        fixed.push(id);
                    }
                }
            }
            // And nothing else says "fixed menu chord".
            let mut said: Vec<&str> = locked(Lock::MenuFixed, mac);
            said.extend(locked(Lock::MenuFixedOff, mac));
            fixed.sort_unstable();
            said.sort_unstable();
            assert_eq!(said, fixed);
        }
    }

    /// Where the TS card and the native menu disagree, the card keeps the
    /// TS's wording. Pinned, so a change on either side shows here.
    #[test]
    fn the_known_disagreements_with_the_menu_are_pinned() {
        let menus = menu_bar::model(true, &Overrides::default());
        let in_menu: Vec<&str> = menus
            .iter()
            .flat_map(|m| m.items())
            .filter_map(|i| i.command.registry_id())
            .collect();
        // In the menu, without the TS's flag: no badge.
        let unbadged: Vec<&str> = REGISTRY
            .iter()
            .filter(|a| in_menu.contains(&a.id) && !a.menu_owned)
            .map(|a| a.id)
            .collect();
        assert_eq!(
            unbadged,
            ["nav.commandPalette", "nav.toggleSidebar", "nav.cheatsheet"]
        );
        // Flagged by the TS, with no native menu item: no row on the card
        // (U18a6).
        let menuless: Vec<&str> = REGISTRY
            .iter()
            .filter(|a| a.menu_owned && !in_menu.contains(&a.id))
            .map(|a| a.id)
            .collect();
        assert_eq!(menuless, ["view.toggleDevTools", "view.reload"]);
        assert!(listed_rows().all(|a| !menuless.contains(&a.id)));
        // A fixed row's chip is the registry's chord, as in the TS, and the
        // registry's chord is the menu's own on both platforms (U18a5:
        // full screen was ⌘F, Electron's role fires ⌃⌘F, F11 off macOS).
        let differs = |mac: bool| -> Vec<&'static str> {
            REGISTRY
                .iter()
                .filter(|a| {
                    menu_bar::fixed_item(a.id, mac).is_some_and(|i| {
                        i.accel
                            != a.default_for(mac)
                                .and_then(|b| menu_bar::Accel::from_binding(b, mac))
                    })
                })
                .map(|a| a.id)
                .collect()
        };
        assert!(differs(true).is_empty(), "{:?}", differs(true));
        assert!(differs(false).is_empty(), "{:?}", differs(false));
        let chip = |mac: bool| {
            let fs = shortcuts::action("window.toggleFullscreen").unwrap();
            format_binding(fs.default_for(mac).unwrap(), mac)
        };
        assert_eq!(chip(true), "⌃⌘F");
        assert_eq!(chip(false), "F11");
    }

    #[test]
    fn the_badges_title_says_remapping_works_only_where_it_does() {
        let title = |id: &str| menu_marks(shortcuts::action(id).expect(id), true).badge_title;
        // Rebindable, menu-owned: the TS title.
        assert_eq!(title("tab.new"), Some(BADGE_TITLE));
        assert_eq!(title("app.preferences"), Some(BADGE_TITLE));
        // Fixed: its first sentence.
        assert_eq!(title("app.quit"), Some(BADGE_TITLE_FIXED));
        assert_eq!(title("window.minimize"), Some(BADGE_TITLE_FIXED));
        assert_eq!(title("view.zoomIn"), Some(BADGE_TITLE_FIXED));
        // Not in the native menu (off macOS, the Window menu's Zoom): the
        // badge alone.
        let zoom = shortcuts::action("window.zoom").unwrap();
        assert_eq!(menu_marks(zoom, false).lock, Some(Lock::NoHandler));
        assert_eq!(menu_marks(zoom, false).badge_title, None);
        // No badge, no title.
        assert_eq!(title("nav.git"), None);
        assert_eq!(title("nav.commandPalette"), None);
        for a in &REGISTRY {
            let m = menu_marks(a, true);
            assert!(m.badge || m.badge_title.is_none(), "{}", a.id);
        }
    }
}
