//! The title bar's window buttons off macOS (U21c2w2; `TrafficLights.tsx`).
//!
//! The desktop TS's `TitleBar` (TitleBar.tsx:76-120) is two bars. On darwin
//! it is `pl-[78px] pr-2`, padded past the traffic lights the OS draws in
//! the `hiddenInset` title bar (`trafficLightPosition { x: 12, y: 10 }`,
//! electron/main.ts:580-584), and `TrafficLights` renders nothing. On win32
//! and linux it is `pl-3 pr-0` and ends in `TrafficLights`
//! (TrafficLights.tsx:37-56): `flex h-full shrink-0 items-stretch`, then
//! Minimize, Maximize and Close. Each is a `<button>`, `flex h-full w-11
//! items-center justify-center text-[var(--muted)]`, named by its
//! `aria-label`, drawing lucide's `Minus` (`h-3.5 w-3.5`), `Square` (`h-3
//! w-3`) or `X` (`h-3.5 w-3.5`) at `strokeWidth={1.5}`. Hovered, Minimize
//! and Maximize are `bg-[var(--panel-2)] text-[var(--foreground)]` (the
//! bar's own background) and Close is `bg-red-600 text-white`.
//!
//! [`TitleBarStyle`] picks the bar. [`TitleBarStyle::native`] follows the
//! platform the app is built for, and a test sets the [`Global`] to draw
//! either bar on any platform.
//!
//! Each button is also its window control area (`WindowControlArea::Min`,
//! `Max`, `Close`), and occludes the bar's drag area under it, which GPUI
//! would otherwise find first. On Windows the area is the press: GPUI's hit
//! test answers `HTMINBUTTON` / `HTMAXBUTTON` / `HTCLOSE`, gpui-pre-windows'
//! non-client mouse-up minimizes, maximizes or restores, or closes the
//! window, and Windows 11 shows its snap layouts over Maximize. Elsewhere
//! GPUI ignores the areas, so a click dispatches the window menu's action
//! (`Minimize`, `ZoomWindow`, `CloseWindow`), which the shell and the
//! detached chat window handle. Enter or Space on a focused button does that
//! on every platform.
//!
//! Electron routes each press to the sending window and toggles maximize
//! and restore in `electron/ipc/window.ts`. On Windows the title bar
//! overlay draws its caption buttons over these controls. On Linux the
//! native frame has its own buttons too.

use std::sync::LazyLock;

use claudius_a11y::{A11yExt as _, Pressable as _, Role};
use claudius_gpui_theme::icons::IconAssets;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Action, App, AssetSource as _, Div, ElementId, Global, InteractiveElement as _,
    ParentElement as _, Stateful, StatefulInteractiveElement as _, Styled as _, WindowControlArea,
    div, px, svg,
};

use crate::menu_bar::{CloseWindow, Minimize, ZoomWindow};
use crate::ui::Colors;

/// Which title bar a window draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleBarStyle {
    /// macOS: the OS's traffic lights in the bar's left 78 px, no buttons
    /// of the bar's own.
    MacTrafficLights,
    /// Windows and Linux: `pl-3`, and Minimize, Maximize and Close at the
    /// bar's right edge.
    WindowButtons,
}

impl Global for TitleBarStyle {}

impl TitleBarStyle {
    /// The bar for the platform the app is built for.
    pub const fn native() -> TitleBarStyle {
        if cfg!(target_os = "macos") {
            TitleBarStyle::MacTrafficLights
        } else {
            TitleBarStyle::WindowButtons
        }
    }

    /// The bar the app's windows draw: the [`Global`] when one is set (set
    /// it before the windows open), else [`native`](Self::native).
    pub fn of(cx: &App) -> TitleBarStyle {
        cx.try_global::<TitleBarStyle>()
            .copied()
            .unwrap_or(TitleBarStyle::native())
    }

    /// The bar's left padding at a window's `zoom`: past the OS's lights
    /// (`pl-[78px]`), or `pl-3`. The lights don't zoom, so zoomed out it
    /// takes more to clear them (GF607).
    pub fn padding_left(self, zoom: f32) -> f32 {
        match self {
            TitleBarStyle::MacTrafficLights => 78. / zoom.min(1.),
            TitleBarStyle::WindowButtons => 12.,
        }
    }

    /// The bar's right padding: `pr-2`, or `pr-0` with the buttons at the
    /// edge.
    pub fn padding_right(self) -> f32 {
        match self {
            TitleBarStyle::MacTrafficLights => 8.,
            TitleBarStyle::WindowButtons => 0.,
        }
    }

    /// The buttons the bar draws at its right edge, in order.
    pub fn buttons(self) -> &'static [WindowButton] {
        match self {
            TitleBarStyle::MacTrafficLights => &[],
            TitleBarStyle::WindowButtons => &WindowButton::ALL,
        }
    }
}

/// One of `TrafficLights`' buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    Maximize,
    Close,
}

/// A button's width (`w-11`).
pub const BUTTON_WIDTH_PX: f32 = 44.;

/// What the buttons' sizes are multiplied by at a window's `zoom`. On
/// Windows they are the OS's own in Electron (the title bar overlay draws
/// them), which the page zoom doesn't reach; a bar zoomed far out would
/// also leave them inside the window's resize edge, where a press resizes
/// (GF611). On Linux they are the page's, and zoom with it.
pub(crate) fn button_scale(zoom: f32, windows: bool) -> f32 {
    if windows { 1. / zoom } else { 1. }
}

/// Whether the OS takes a pointer's press on a control area itself
/// (gpui-pre-windows' `handle_nc_mouse_up_msg`), so the click must leave it
/// alone, or the window would be maximized and restored again by one press.
const OS_PRESSES_CONTROL_AREAS: bool = cfg!(target_os = "windows");

impl WindowButton {
    /// The buttons in `TrafficLights`' order.
    pub const ALL: [WindowButton; 3] = [
        WindowButton::Minimize,
        WindowButton::Maximize,
        WindowButton::Close,
    ];

    /// Its `aria-label`.
    pub fn label(self) -> &'static str {
        match self {
            WindowButton::Minimize => "Minimize",
            WindowButton::Maximize => "Maximize",
            WindowButton::Close => "Close",
        }
    }

    /// Its debug selector and a11y id.
    pub fn selector(self) -> &'static str {
        match self {
            WindowButton::Minimize => "window-minimize",
            WindowButton::Maximize => "window-maximize",
            WindowButton::Close => "window-close",
        }
    }

    /// The window control area it is.
    pub fn control_area(self) -> WindowControlArea {
        match self {
            WindowButton::Minimize => WindowControlArea::Min,
            WindowButton::Maximize => WindowControlArea::Max,
            WindowButton::Close => WindowControlArea::Close,
        }
    }

    /// The window menu's action it dispatches.
    pub fn action(self) -> Box<dyn Action> {
        match self {
            WindowButton::Minimize => Box::new(Minimize),
            WindowButton::Maximize => Box::new(ZoomWindow),
            WindowButton::Close => Box::new(CloseWindow),
        }
    }

    /// Its icon's side: `h-3.5` (`Minus`, `X`) or `h-3` (`Square`).
    pub fn icon_px(self) -> f32 {
        match self {
            WindowButton::Maximize => 12.,
            WindowButton::Minimize | WindowButton::Close => 14.,
        }
    }

    /// Its lucide icon's path in the app's [`IconAssets`].
    fn icon_path(self) -> &'static str {
        match self {
            WindowButton::Minimize => "icons/minus.svg",
            WindowButton::Maximize => "icons/square.svg",
            WindowButton::Close => "icons/x.svg",
        }
    }

    /// Its icon as `TrafficLights` draws it: see [`thin_drawing`].
    pub fn drawing(self) -> &'static [u8] {
        static DRAWINGS: LazyLock<[Vec<u8>; 3]> =
            LazyLock::new(|| WindowButton::ALL.map(|b| thin_drawing(b.icon_path())));
        &DRAWINGS[self as usize]
    }
}

/// lucide-react's `strokeWidth={1.5}`: the app's drawing of the icon
/// (lucide-react 1.14's, `claudius_gpui_theme::icons`) with the root's
/// `stroke-width="2"` set to 1.5, as lucide-react sets the attribute.
pub fn thin_drawing(path: &str) -> Vec<u8> {
    let svg = IconAssets
        .load(path)
        .ok()
        .flatten()
        .unwrap_or_else(|| panic!("{path} is one of the app's icons"));
    let svg = std::str::from_utf8(&svg).expect("an SVG is text");
    assert_eq!(
        svg.matches("stroke-width=\"2\"").count(),
        1,
        "{path} draws at lucide's default stroke"
    );
    svg.replacen("stroke-width=\"2\"", "stroke-width=\"1.5\"", 1)
        .into_bytes()
}

/// `TrafficLights` for `style` (nothing for the macOS bar): the buttons,
/// each passed through `each` (the shell forwards the pointer's moves to
/// the strip's drags there). They are the first Tab stops of the window's
/// page, as the `TitleBar` is first in the layout's DOM (app/layout.tsx:115):
/// painted where the bar is first, or at the place of the page's first stop
/// when the bar is drawn over the page (the shell's). At a `scale`
/// ([`button_scale`]) other than 1 they are that much larger, and hang over
/// the bar's lower edge when it is the smaller.
pub(crate) fn element(
    style: TitleBarStyle,
    c: &Colors,
    scale: f32,
    each: impl Fn(Stateful<Div>) -> Stateful<Div>,
) -> Option<Div> {
    let buttons = style.buttons();
    if buttons.is_empty() {
        return None;
    }
    let red = Colors::step("red-600");
    let white = Colors::step("white");
    Some(
        div()
            .debug_selector(|| "traffic-lights".into())
            .flex()
            .h_full()
            .flex_none()
            .items_start()
            .children(buttons.iter().map(|&b| {
                let (hover_bg, hover_fg) = if b == WindowButton::Close {
                    (red, white)
                } else {
                    (c.panel_2, c.foreground)
                };
                let group = b.selector();
                div()
                    .id(ElementId::Name(group.into()))
                    .debug_selector(move || group.into())
                    .group(group)
                    .flex()
                    .flex_none()
                    .map(|d| match scale {
                        1. => d.h_full(),
                        s => d.h(px(crate::ui::TITLE_BAR_PX * s)),
                    })
                    .w(px(BUTTON_WIDTH_PX * scale))
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(hover_bg))
                    .window_control_area(b.control_area())
                    .occlude()
                    .child(
                        svg()
                            .data(b.drawing())
                            .flex_none()
                            .size(px(b.icon_px() * scale))
                            .text_color(c.muted)
                            .group_hover(group, move |s| s.text_color(hover_fg)),
                    )
                    .pressable(Role::Button, b.label(), c.accent)
                    .on_click(move |ev, window, cx| {
                        if OS_PRESSES_CONTROL_AREAS && !ev.is_keyboard() {
                            return;
                        }
                        window.dispatch_action(b.action(), cx);
                    })
                    .map(&each)
                    .a11y()
            })),
    )
}

/// Starts a window's move, as the system does it.
#[derive(Clone)]
pub struct WindowMove(pub std::rc::Rc<dyn Fn(&mut gpui_kit::Window)>);

impl Global for WindowMove {}

/// Not in `init`: a test window has nothing to move it.
pub fn install_move(cx: &mut App) {
    cx.set_global(WindowMove(std::rc::Rc::new(|window| {
        window.start_window_move()
    })));
}

/// Linux ignores `WindowControlArea::Drag`, and macOS's own drag area doesn't
/// follow the zoom, so the windows turn it off (`app_owns_titlebar_drag`,
/// GF606). Wait for motion before handing the press to the system, so that a
/// stationary click can still double-click (on macOS the bar sees to that).
/// Both bars occlude their controls separately, excluding them from presses.
pub(crate) fn move_gestures(
    bar: Stateful<Div>,
    window: &mut gpui_kit::Window,
    cx: &mut App,
) -> Stateful<Div> {
    use gpui_kit::MouseButton::Left;
    if cfg!(target_os = "windows") {
        return bar;
    }
    // Keep the press across repaints, scoped to this window.
    let pending = window.use_keyed_state("titlebar-move", cx, |_, _| PendingMove::default());
    let press = pending.clone();
    let release = pending.clone();
    let outside = pending.clone();
    bar.on_mouse_down(Left, move |ev, window, cx| {
        if press
            .read(cx)
            .press(ev.click_count, window.default_prevented())
            && cfg!(target_os = "linux")
        {
            window.zoom_window();
        }
    })
    .on_mouse_up(Left, move |_, _, cx| release.read(cx).cancel())
    .on_mouse_up_out(Left, move |_, _, cx| outside.read(cx).cancel())
    .on_mouse_move(move |ev, window, cx| {
        if pending.read(cx).motion(ev.pressed_button == Some(Left))
            && let Some(start) = cx.try_global::<WindowMove>().cloned()
        {
            (start.0)(window);
        }
    })
}

#[derive(Default)]
struct PendingMove(std::cell::Cell<bool>);

impl PendingMove {
    /// Returns whether the press should toggle maximization.
    fn press(&self, count: usize, prevented: bool) -> bool {
        self.0.set(!prevented && count == 1);
        !prevented && count == 2
    }

    fn cancel(&self) {
        self.0.set(false);
    }

    fn motion(&self, left_down: bool) -> bool {
        self.0.replace(false) && left_down
    }
}

#[test]
fn linux_bar_moves_once_per_drag_and_keeps_double_click_for_zoom() {
    let bar = PendingMove::default();
    assert!(!bar.motion(true)); // drag entered from a tab
    assert!(!bar.press(1, false));
    assert!(bar.motion(true));
    assert!(!bar.motion(true));
    assert!(!bar.press(1, false));
    bar.cancel();
    assert!(!bar.motion(true));
    assert!(bar.press(2, false));
    assert!(!bar.motion(true));
    assert!(!bar.press(2, true));
    assert!(!bar.press(1, true));
    assert!(!bar.motion(true));
    assert!(!bar.press(1, false));
    assert!(!bar.motion(false));
    assert!(!bar.motion(true));
}

/// GF611: on Windows a button is 44 by 32 window points at every zoom.
#[test]
fn windows_buttons_keep_their_size_at_every_zoom() {
    for zoom in [0.25, 0.5, 1., 1.5, 5.] {
        let s = button_scale(zoom, true);
        assert_eq!(BUTTON_WIDTH_PX * s * zoom, 44.);
        assert_eq!(crate::ui::TITLE_BAR_PX * s * zoom, 32.);
        assert_eq!(button_scale(zoom, false), 1.);
    }
}
