//! U21c2w2: the title bar's window buttons off macOS (`TrafficLights.tsx`).
//! On win32 and linux the desktop TS's `TitleBar` is `pl-3 pr-0` and ends
//! in Minimize, Maximize and Close (`w-11 h-full` each, lucide's `Minus` /
//! `Square` / `X` at `strokeWidth={1.5}`, `text-[var(--muted)]`, hovered
//! `bg-[var(--panel-2)] text-[var(--foreground)]`, Close `bg-red-600
//! text-white`); on darwin it is `pl-[78px] pr-2` and draws none. On macOS
//! the tests force the other bar with the `TitleBarStyle` global: its
//! layout, names, Tab order, window control areas
//! (`Window::window_control_area`, what Windows' hit test reads) and the
//! actions a press dispatches; the macOS bar stays as it was. The pixels
//! from gpui's headless Metal renderer (skipped without Metal).
//!
//! U21c2w2c: the file runs on every platform, so CI's Linux and Windows
//! jobs draw the bar their own platform picks
//! (`the_unforced_bar_is_the_platform_s`) and run the rest there too (GPUI's
//! test platform; CoreText's glyph widths on macOS, no text system
//! elsewhere, which none of these positions depend on). On Windows the OS
//! takes a pointer's press on a button (`OS_PRESSES_CONTROL_AREAS`), which
//! the test platform has no hit test for: there a click dispatches nothing,
//! and the tests that close or zoom the window with one are skipped. The
//! pixel test is macOS only (Metal).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{Role, probe};
use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::menu_bar::{CloseWindow, Minimize, ZoomWindow};
use claudius_app::nav;
use claudius_app::shell::{Appearance, Shell};
use claudius_app::store::LocalStore;
use claudius_app::traffic_lights::{BUTTON_WIDTH_PX, TitleBarStyle, WindowButton, thin_drawing};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_gpui_theme::{ThemeName, icons::IconAssets};
#[cfg(target_os = "macos")]
use claudius_theme::{Rgba, Theme as Tokens, tailwind};
use claudius_ui_driver::Drive as _;
use gpui::{
    Action, App, AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Pixels, Point, Render,
    Styled as _, TestAppContext, VisualTestContext, Window, WindowControlArea, WindowOptions, div,
    point, px, size,
};
#[cfg(target_os = "macos")]
use gpui::{AnyWindowHandle, HeadlessAppContext, MouseMoveEvent, PlatformInput, WindowBounds};
#[cfg(target_os = "macos")]
use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

/// The window's width.
const W: f32 = 1440.;

/// The title bar's height (`TITLE_BAR_HEIGHT`) and its buttons' (`h-full`
/// inside its `border-b`).
const BAR: f32 = 32.;
const BUTTON_H: f32 = 31.;

/// The app, with `style` forced when given.
fn app(style: Option<TitleBarStyle>) -> TestAppContext {
    let app = claudius_ui_driver::app();
    app.update(|cx| {
        claudius_app::init(ThemeName::Dark, cx);
        if let Some(style) = style {
            cx.set_global(style);
        }
    });
    probe::enable();
    app
}

fn data() -> Arc<dyn ShellData> {
    Arc::new(FixtureShellData::builtin())
}

/// The fixture shell, `W` x 900.
fn open(app: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    claudius_ui_driver::open(app, size(px(W), px(900.)), |window, cx| {
        Shell::new(data(), Appearance::Fixed(ThemeName::Dark), window, cx)
    })
}

/// The window menu's three actions, in the order they reached the window.
type Seen = Rc<RefCell<Vec<&'static str>>>;

/// The shell under a root that takes the window menu's actions before the
/// shell does (the test window can't minimize or zoom) and notes them.
struct Spy {
    shell: Entity<Shell>,
    seen: Seen,
}

impl Render for Spy {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let note = |name: &'static str| {
            let seen = self.seen.clone();
            move |cx: &mut App| {
                seen.borrow_mut().push(name);
                cx.stop_propagation();
            }
        };
        let (min, max, close) = (note("minimize"), note("zoom"), note("close"));
        div()
            .size_full()
            .capture_action(move |_: &Minimize, _, cx| min(cx))
            .capture_action(move |_: &ZoomWindow, _, cx| max(cx))
            .capture_action(move |_: &CloseWindow, _, cx| close(cx))
            .child(self.shell.clone())
    }
}

/// The fixture shell under a [`Spy`], under gpui-kit's `Root` (which
/// binds Tab), `W` x 900.
fn open_spied(app: &mut TestAppContext) -> (Seen, VisualTestContext) {
    let seen = Seen::default();
    let noted = seen.clone();
    let handle = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let shell = cx.new(|cx| {
                        Shell::new(data(), Appearance::Fixed(ThemeName::Dark), window, cx)
                    });
                    Spy { shell, seen: noted }
                })
            })
        })
        .expect("the window")
        .0;
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(W), px(900.)));
    cx.settle();
    (seen, cx)
}

/// The app's windows.
fn windows(cx: &mut VisualTestContext) -> usize {
    cx.run_until_parked();
    cx.read(|cx| cx.windows().len())
}

/// A click on `selector` that may close the window (no settle after it).
fn click_closing(cx: &mut VisualTestContext, selector: &str) {
    let at = cx.bounds(selector).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

/// The control area GPUI hands the platform's hit test with the pointer at
/// `at` (Windows' `WM_NCHITTEST`).
fn area_at(cx: &mut VisualTestContext, at: Point<Pixels>) -> Option<WindowControlArea> {
    cx.hover(at);
    cx.update(|window, _| window.window_control_area())
}

/// A key's press and release (GPUI clicks a focused control on the
/// release).
fn press(cx: &mut VisualTestContext, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    cx.settle();
}

/// The focus is in the workspace rail.
fn in_workspace_rail(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| {
        window
            .context_stack()
            .iter()
            .any(|c| c.contains(nav::WORKSPACE_RAIL_CONTEXT))
    })
}

/// Whether this platform's own hit test takes a pointer's press on a
/// window button (Windows; `OS_PRESSES_CONTROL_AREAS`).
const OS_PRESSES: bool = cfg!(target_os = "windows");

/// The bar this platform draws, and the other one.
fn native_and_other() -> (TitleBarStyle, TitleBarStyle) {
    if cfg!(target_os = "macos") {
        (
            TitleBarStyle::MacTrafficLights,
            TitleBarStyle::WindowButtons,
        )
    } else {
        (
            TitleBarStyle::WindowButtons,
            TitleBarStyle::MacTrafficLights,
        )
    }
}

#[test]
fn the_platform_picks_its_bar_and_a_global_overrides_it() {
    let (native, other) = native_and_other();
    assert_eq!(TitleBarStyle::native(), native);
    let app = app(None);
    assert_eq!(app.update(|cx| TitleBarStyle::of(cx)), native);
    app.update(|cx| cx.set_global(other));
    assert_eq!(app.update(|cx| TitleBarStyle::of(cx)), other);
    let mac = TitleBarStyle::MacTrafficLights;
    let buttons = TitleBarStyle::WindowButtons;
    assert_eq!((mac.padding_left(1.), mac.padding_right()), (78., 8.));
    assert_eq!(
        (buttons.padding_left(0.5), buttons.padding_right()),
        (12., 0.)
    );
    assert!(mac.buttons().is_empty());
    assert_eq!(buttons.buttons(), &WindowButton::ALL[..]);
}

/// `TrafficLights`' buttons, their `aria-label`s, areas and actions.
#[test]
fn each_button_is_named_and_has_its_area_and_action() {
    let want: [(&str, WindowControlArea, &dyn Action); 3] = [
        ("Minimize", WindowControlArea::Min, &Minimize),
        ("Maximize", WindowControlArea::Max, &ZoomWindow),
        ("Close", WindowControlArea::Close, &CloseWindow),
    ];
    for (b, (label, area, action)) in WindowButton::ALL.into_iter().zip(want) {
        assert_eq!(b.label(), label);
        assert_eq!(b.control_area(), area);
        assert!(
            b.action().partial_eq(action),
            "{label}: {}",
            b.action().name()
        );
    }
    assert_eq!(BUTTON_WIDTH_PX, 44.);
    assert_eq!(
        WindowButton::ALL.map(WindowButton::icon_px),
        [14., 12., 14.],
        "h-3.5, h-3, h-3.5"
    );
}

/// lucide-react 1.14's `Minus`, `Square` and `X` (their `__iconNode`s) at
/// `strokeWidth={1.5}`, the app's own drawings otherwise.
#[test]
fn the_icons_are_lucide_s_at_a_one_and_a_half_stroke() {
    use gpui::AssetSource as _;
    for (b, path, node) in [
        (
            WindowButton::Minimize,
            "icons/minus.svg",
            vec![r#"d="M5 12h14""#],
        ),
        (
            WindowButton::Maximize,
            "icons/square.svg",
            vec![
                r#"width="18""#,
                r#"height="18""#,
                r#"x="3""#,
                r#"y="3""#,
                r#"rx="2""#,
            ],
        ),
        (
            WindowButton::Close,
            "icons/x.svg",
            vec![r#"d="M18 6 6 18""#, r#"d="m6 6 12 12""#],
        ),
    ] {
        let drawn = std::str::from_utf8(b.drawing()).unwrap();
        let app_s = IconAssets.load(path).unwrap().unwrap();
        let app_s = std::str::from_utf8(&app_s).unwrap();
        assert_eq!(
            drawn,
            app_s.replace(r#"stroke-width="2""#, r#"stroke-width="1.5""#)
        );
        assert_eq!(drawn.as_bytes(), thin_drawing(path).as_slice());
        assert!(drawn.contains(r#"stroke-width="1.5""#), "{path}");
        assert!(!drawn.contains(r#"stroke-width="2""#), "{path}");
        for attr in node {
            assert!(drawn.contains(attr), "{path}: {attr}");
        }
    }
}

/// The macOS bar as it was: `pl-[78px]` past the OS's lights, `pr-2`, no
/// buttons of its own, the band between its controls the drag area.
#[test]
fn the_mac_bar_draws_no_buttons_and_keeps_its_paddings() {
    let mut app = app(Some(TitleBarStyle::MacTrafficLights));
    let (_, cx) = open(&mut app);
    let bar = cx.bounds("titlebar");
    assert_eq!(
        bar,
        Bounds::new(point(px(0.), px(0.)), size(px(W), px(BAR)))
    );
    assert!(!cx.drawn("traffic-lights"));
    for b in WindowButton::ALL {
        assert!(!cx.drawn(b.selector()), "{}", b.label());
        assert!(
            cx.update(|window, _| probe::find(window, b.selector()))
                .is_none()
        );
    }
    assert_eq!(cx.bounds("history-back").left(), px(78.));
    assert_eq!(cx.bounds("appearance").right(), px(W - 8.));
    for sel in ["history-back", "history-forward", "appearance"] {
        let at = cx.bounds(sel).center();
        assert_eq!(area_at(cx, at), None, "{sel}");
    }
    for x in [1., 40., 77., 300., 720., 1200., W - 4., W - 1.] {
        assert_eq!(
            area_at(cx, point(px(x), px(BAR / 2.))),
            Some(WindowControlArea::Drag),
            "x {x}"
        );
    }
    assert_eq!(area_at(cx, point(px(720.), px(BAR + 20.))), None);
}

/// U21c2w2c: with nothing forced, the bar is the platform's: on macOS the
/// OS's lights and no buttons; on Linux and Windows (CI's jobs) the three
/// buttons at the right edge, each its window control area, the bar
/// `pl-3`.
#[test]
fn the_unforced_bar_is_the_platform_s() {
    let mut app = app(None);
    let (_, cx) = open(&mut app);
    let off_mac = !cfg!(target_os = "macos");
    assert_eq!(cx.drawn("traffic-lights"), off_mac);
    for (i, b) in WindowButton::ALL.into_iter().enumerate() {
        assert_eq!(cx.drawn(b.selector()), off_mac, "{}", b.label());
        if off_mac {
            let r = cx.bounds(b.selector());
            assert_eq!(
                r,
                Bounds::new(
                    point(px(W - (3 - i) as f32 * BUTTON_WIDTH_PX), px(0.)),
                    size(px(BUTTON_WIDTH_PX), px(BUTTON_H))
                ),
                "{}",
                b.label()
            );
            assert_eq!(area_at(cx, r.center()), Some(b.control_area()));
        }
    }
    let left = if off_mac { 12. } else { 78. };
    assert_eq!(cx.bounds("history-back").left(), px(left));
}

/// Off macOS: `pl-3 pr-0`, the three buttons at the right edge in
/// `TrafficLights`' order, `w-11` and the bar's height inside its border,
/// 8 px after the appearance toggle; Buttons named by their `aria-label`.
#[test]
fn off_macos_the_bar_ends_in_minimize_maximize_close() {
    let mut app = app(Some(TitleBarStyle::WindowButtons));
    let (_, cx) = open(&mut app);
    let bar = cx.bounds("titlebar");
    assert_eq!(
        bar,
        Bounds::new(point(px(0.), px(0.)), size(px(W), px(BAR)))
    );
    let lights = cx.bounds("traffic-lights");
    assert_eq!(
        lights,
        Bounds::new(
            point(px(W - 3. * BUTTON_WIDTH_PX), px(0.)),
            size(px(3. * BUTTON_WIDTH_PX), px(BUTTON_H))
        )
    );
    for (i, b) in WindowButton::ALL.into_iter().enumerate() {
        let at = cx.bounds(b.selector());
        assert_eq!(
            at,
            Bounds::new(
                point(px(W - (3 - i) as f32 * BUTTON_WIDTH_PX), px(0.)),
                size(px(BUTTON_WIDTH_PX), px(BUTTON_H))
            ),
            "{}",
            b.label()
        );
        let n = cx
            .update(|window, _| probe::find(window, b.selector()))
            .unwrap_or_else(|| panic!("{} is probed", b.label()));
        assert_eq!(n.role(), Some(Role::Button));
        assert_eq!(n.name(), Some(b.label()));
        assert!(
            n.in_tree() && n.focusable() && n.clickable(),
            "{}",
            b.label()
        );
    }
    assert_eq!(cx.bounds("history-back").left(), px(12.));
    assert_eq!(
        cx.bounds("appearance").right(),
        px(W - 3. * BUTTON_WIDTH_PX - 8.)
    );
}

/// What Windows' hit test reads: each button is its own area, the bar's
/// other controls none (they occlude the drag area, or the OS would take a
/// press on Back as a window drag), and the rest of the band the drag area.
#[test]
fn off_macos_each_button_is_its_window_control_area() {
    let mut app = app(Some(TitleBarStyle::WindowButtons));
    let (_, cx) = open(&mut app);
    for b in WindowButton::ALL {
        let r = cx.bounds(b.selector());
        for at in [
            r.center(),
            point(r.left() + px(1.), r.top() + px(1.)),
            point(r.right() - px(1.), r.bottom() - px(1.)),
        ] {
            assert_eq!(
                area_at(cx, at),
                Some(b.control_area()),
                "{} at {at:?}",
                b.label()
            );
        }
    }
    for sel in ["history-back", "history-forward", "appearance"] {
        let at = cx.bounds(sel).center();
        assert_eq!(area_at(cx, at), None, "{sel}");
    }
    // `pl-3`, between the controls, the title, past the toggle.
    let past_toggle = f32::from(cx.bounds("appearance").right()) + 4.;
    for x in [1., 11., 36., 300., 720., 1200., past_toggle] {
        assert_eq!(
            area_at(cx, point(px(x), px(BAR / 2.))),
            Some(WindowControlArea::Drag),
            "x {x}"
        );
    }
    // The bar's bottom border, under the buttons, is the drag area.
    let close = cx.bounds(WindowButton::Close.selector());
    assert_eq!(
        area_at(cx, point(close.center().x, px(BAR - 0.5))),
        Some(WindowControlArea::Drag)
    );
}

/// A click on each button dispatches the window menu's action:
/// `Minimize`, `ZoomWindow` (maximize or restore), `CloseWindow`. On
/// Windows the OS takes the press (its hit test answers the button's area),
/// so the click dispatches nothing.
#[test]
fn off_macos_a_click_dispatches_the_window_s_action() {
    let mut app = app(Some(TitleBarStyle::WindowButtons));
    let (seen, mut cx) = open_spied(&mut app);
    for b in WindowButton::ALL {
        cx.click(b.selector());
    }
    let want: &[&str] = if OS_PRESSES {
        &[]
    } else {
        &["minimize", "zoom", "close"]
    };
    assert_eq!(*seen.borrow(), want);
    // The bar's own controls keep their clicks.
    cx.click("appearance");
    assert_eq!(seen.borrow().len(), want.len());
}

/// U21c2w2a: both presses must reach the window so it can restore on
/// the second one, as Electron does in its maximize handler.
#[test]
#[cfg_attr(
    target_os = "windows",
    ignore = "the OS takes a pointer's press on a window button"
)]
fn pressing_maximize_twice_dispatches_two_zoom_actions() {
    let mut app = app(Some(TitleBarStyle::WindowButtons));
    let (seen, mut cx) = open_spied(&mut app);
    cx.click(WindowButton::Maximize.selector());
    cx.click(WindowButton::Maximize.selector());
    assert_eq!(*seen.borrow(), ["zoom", "zoom"]);
}

/// The real `CloseWindow` handler: Close closes the window.
#[test]
#[cfg_attr(
    target_os = "windows",
    ignore = "the OS takes a pointer's press on a window button"
)]
fn off_macos_close_closes_the_window() {
    let mut app = app(Some(TitleBarStyle::WindowButtons));
    let (_, cx) = open(&mut app);
    assert_eq!(windows(cx), 1);
    click_closing(cx, WindowButton::Close.selector());
    assert_eq!(windows(cx), 0, "Close removed the window");
}

/// The `TitleBar` is first in the layout's DOM (app/layout.tsx:115), so
/// Tab starts on Minimize, then Maximize and Close, then the workspace
/// rail; Space presses the focused one.
#[test]
fn off_macos_tab_starts_on_the_buttons() {
    let mut app = app(Some(TitleBarStyle::WindowButtons));
    let (seen, mut cx) = open_spied(&mut app);
    let cx = &mut cx;
    cx.update(|window, cx| window.blur(cx));
    cx.settle();
    for want in ["minimize", "zoom", "close"] {
        cx.press("tab");
        assert!(!in_workspace_rail(cx));
        press(cx, "space");
        assert_eq!(seen.borrow().last().copied(), Some(want));
    }
    cx.press("tab");
    assert!(in_workspace_rail(cx), "then the workspace rail");
    assert_eq!(seen.borrow().len(), 3);
}

/// A detached chat window's bar (its own `TitleBar`) ends in the same
/// buttons, and Close closes it.
#[test]
fn off_macos_the_chat_window_s_bar_has_the_buttons() {
    let app = app(Some(TitleBarStyle::WindowButtons));
    let transcripts: Arc<dyn TranscriptSource> = FixtureTranscripts::builtin();
    let (handle, shell) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    Shell::with_parts(
                        data(),
                        transcripts,
                        Appearance::Fixed(ThemeName::Dark),
                        LocalStore::in_memory(),
                        window,
                        cx,
                    )
                })
            })
        })
        .expect("the main window");
    let mut main_cx = VisualTestContext::from_window(handle, &app);
    main_cx.simulate_resize(size(px(W), px(900.)));
    main_cx.settle();
    let session = main_cx.read(|cx| {
        let s = shell.read(cx).state();
        let ws = s.active_workspace().unwrap().id.clone();
        s.strip(&ws).unwrap().tabs()[1].clone()
    });
    main_cx.update(|window, cx| shell.update(cx, |s, cx| s.pop_out_session(&session, window, cx)));
    main_cx.settle();
    let child = main_cx
        .read(|cx| shell.read(cx).detached_window(&session).cloned())
        .expect("the detached window");
    let mut cx = VisualTestContext::from_window(child.window, &app);
    cx.simulate_resize(size(px(820.), px(900.)));
    cx.settle();
    assert_eq!(cx.bounds("chat-window-titlebar").right(), px(820.));
    assert_eq!(
        cx.bounds("traffic-lights"),
        Bounds::new(
            point(px(820. - 3. * BUTTON_WIDTH_PX), px(0.)),
            size(px(3. * BUTTON_WIDTH_PX), px(BUTTON_H))
        )
    );
    for b in WindowButton::ALL {
        let at = cx.bounds(b.selector()).center();
        assert_eq!(
            area_at(&mut cx, at),
            Some(b.control_area()),
            "{}",
            b.label()
        );
    }
    assert_eq!(
        area_at(&mut cx, point(px(300.), px(BAR / 2.))),
        Some(WindowControlArea::Drag)
    );
    if OS_PRESSES {
        // The OS would close it (the test platform has no hit test).
        return;
    }
    click_closing(&mut cx, WindowButton::Close.selector());
    main_cx.settle();
    assert!(
        main_cx.read(|cx| shell.read(cx).detached_windows().is_empty()),
        "Close closed the chat window"
    );
    assert_eq!(app.update(|cx| cx.windows().len()), 1);
}

// ---- the pixels, from the headless Metal renderer --------------------------

#[cfg(target_os = "macos")]
fn metal() -> bool {
    match MetalHeadlessRenderer::new() {
        Ok(_) => true,
        Err(e) => {
            // GF817: CI can ask for the pixels.
            let required = std::env::var_os("CLAUDIUS_REQUIRE_METAL").is_some();
            assert!(!required, "no Metal renderer: {e}");
            eprintln!("no Metal renderer ({e}): skipped");
            false
        }
    }
}

#[cfg(target_os = "macos")]
fn rgb(c: Rgba) -> [u8; 3] {
    let u = |v: f32| (v * 255.).round() as u8;
    [u(c.r), u(c.g), u(c.b)]
}

/// How far apart two colours are: the largest channel gap.
#[cfg(target_os = "macos")]
fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
}

/// The fixture shell, dark, `W` x 900, the bar off macOS, drawn by Metal.
#[cfg(target_os = "macos")]
struct Stage {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
}

#[cfg(target_os = "macos")]
impl Stage {
    fn new() -> Stage {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            claudius_app::init(ThemeName::Dark, cx);
            cx.set_reduce_motion(true);
            cx.set_global(TitleBarStyle::WindowButtons);
        });
        probe::enable();
        let (handle, _): (AnyWindowHandle, Entity<Shell>) = cx
            .update(|cx| {
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds {
                            origin: Default::default(),
                            size: size(px(W), px(900.)),
                        })),
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    cx,
                    |window, cx| {
                        cx.new(|cx| {
                            Shell::new(data(), Appearance::Fixed(ThemeName::Dark), window, cx)
                        })
                    },
                )
            })
            .expect("the window");
        let mut stage = Stage { cx, handle };
        stage.draw();
        stage
    }

    fn draw(&mut self) {
        for _ in 0..4 {
            self.cx.run_until_parked();
            self.cx
                .update_window(self.handle, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                })
                .expect("the window");
        }
        self.cx.run_until_parked();
    }

    fn pointer(&mut self, position: Point<Pixels>) {
        self.cx
            .update_window(self.handle, |_, window, cx| {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            })
            .expect("the window");
        self.draw();
    }

    fn bounds(&mut self, id: &str) -> Bounds<Pixels> {
        self.cx
            .update_window(self.handle, |_, window, _| probe::find(window, id))
            .expect("the window")
            .and_then(|s| s.bounds)
            .unwrap_or_else(|| panic!("{id} isn't drawn"))
    }

    /// The colour of the window pixel at `p` (its device pixel at the
    /// middle).
    fn pixel(&mut self, p: Point<Pixels>) -> [u8; 3] {
        let image = self
            .cx
            .capture_screenshot(self.handle)
            .expect("a screenshot");
        let scale = image.width() as f32 / W;
        let d = |v: Pixels| ((f32::from(v) + 0.5) * scale) as u32;
        let px = image.get_pixel(d(p.x), d(p.y));
        [px[0], px[1], px[2]]
    }
}

/// The buttons' colours: the glyph `text-[var(--muted)]` on the bar's
/// `bg-[var(--panel-2)]`; hovered, Minimize's glyph turns
/// `text-[var(--foreground)]` on the same `bg-[var(--panel-2)]`, Close's
/// box `bg-red-600` and its glyph `text-white`.
#[cfg(target_os = "macos")]
#[test]
fn the_buttons_hover_as_the_ts_s() {
    if !metal() {
        return;
    }
    let p = Tokens::of(ThemeName::Dark).palette;
    let (panel_2, muted, fg) = (rgb(p.panel_2), rgb(p.muted), rgb(p.foreground));
    let red = rgb(tailwind::color("red-600").unwrap());
    let white = [255, 255, 255];
    let mut stage = Stage::new();
    let min = stage.bounds(WindowButton::Minimize.selector());
    let close = stage.bounds(WindowButton::Close.selector());
    let corner = |r: Bounds<Pixels>| point(r.left() + px(3.), r.top() + px(3.));
    // `Minus`'s stroke is the icon's middle row (`M5 12h14`); `X`'s
    // strokes cross at its centre.
    let minus = point(min.center().x, min.top() + px(15.));
    let cross = close.center();

    assert!(off(stage.pixel(corner(min)), panel_2) <= 1);
    assert!(off(stage.pixel(corner(close)), panel_2) <= 1);
    let (m, x) = (stage.pixel(minus), stage.pixel(cross));
    assert!(off(m, muted) < off(m, panel_2), "Minus is muted: {m:?}");
    assert!(off(x, muted) < off(x, panel_2), "X is muted: {x:?}");

    stage.pointer(min.center());
    assert!(
        off(stage.pixel(corner(min)), panel_2) <= 1,
        "Minimize's hover is the bar's own panel-2"
    );
    let hovered = stage.pixel(minus);
    assert!(
        off(hovered, fg) < off(m, fg) && off(hovered, fg) < off(hovered, muted),
        "Minus turns foreground: {hovered:?} (was {m:?}, fg {fg:?})"
    );
    assert!(off(stage.pixel(cross), x) <= 1, "Close isn't hovered");

    stage.pointer(close.center());
    assert!(
        off(stage.pixel(corner(close)), red) <= 2,
        "Close's hover is red-600: {:?} vs {red:?}",
        stage.pixel(corner(close))
    );
    let hovered = stage.pixel(cross);
    assert!(
        off(hovered, white) < off(hovered, red) && off(hovered, white) < 40,
        "X turns white: {hovered:?}"
    );
    assert!(off(stage.pixel(minus), m) <= 1, "Minimize is back to muted");
}
