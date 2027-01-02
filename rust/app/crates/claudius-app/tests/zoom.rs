//! Native zoom (U18a1): View → Actual Size, Zoom In and Zoom Out, on the
//! vendored gpui-pre's `Window::set_zoom_factor`.
//!
//! First the platform boundary, on a small view in a test window (GPUI's
//! test platform hands events in, and reads the text input's rectangles,
//! the way AppKit does): a zoomed window lays out at its content size over
//! the zoom and draws at the display's scale times it; pointer presses,
//! hover and pixel scrolls land where the window draws; the IME candidate
//! window goes where the zoomed caret is. Then the shell itself: a press
//! on a zoomed control, the title bar's drag area at its zoomed height, the
//! strip's right-click menu under the pointer and inside the zoomed
//! window, and the composer's IME rectangle. Then the View menu's items:
//! Electron's steps and limits, every window zoomed, and the level kept.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_app::data::ShellData;
use claudius_app::fixture::FixtureShellData;
use claudius_app::menu_bar::{ResetZoom, ZoomIn, ZoomOut};
use claudius_app::shell::{Appearance, Shell};
use claudius_app::status::FixtureShellStatus;
use claudius_app::store::{LocalStore, ZOOM_LEVEL_KEY};
use claudius_app::tabs::TabPlacement;
use claudius_app::zoom::{self, MAX_LEVEL, MIN_LEVEL, factor};
use claudius_chat::TranscriptSource;
use claudius_chat::fixture::FixtureTranscripts;
use claudius_composer::fixture::FixtureComposer;
use claudius_gpui_theme::ThemeName;
use claudius_ui_driver::Drive as _;
use gpui::{
    Action, AnyWindowHandle, AppContext as _, Bounds, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, Modifiers, ParentElement as _, Pixels, Point, Render,
    ScrollDelta, ScrollEvent, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    TestAppContext, TouchPhase, VisualTestContext, Window, WindowControlArea, WindowOptions, div,
    point, px, size,
};
use gpui_kit::component::input::{Input, InputState};

// ---- the platform boundary, on a small view ------------------------------

/// A button, a scroller and a text field at fixed logical places, so their
/// logical layout is the same at any zoom.
struct Probe {
    presses: Rc<Cell<usize>>,
    bounds_changes: Rc<Cell<usize>>,
    scroll: ScrollHandle,
    input: Entity<InputState>,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let presses = self.presses.clone();
        div()
            .id("probe")
            .debug_selector(|| "probe".into())
            .size_full()
            .relative()
            .child(
                div()
                    .id("probe-button")
                    .debug_selector(|| "probe-button".into())
                    .absolute()
                    .left(px(100.))
                    .top(px(100.))
                    .w(px(80.))
                    .h(px(40.))
                    .on_click(move |_, _, _| presses.set(presses.get() + 1)),
            )
            .child(
                div()
                    .id("probe-scroller")
                    .debug_selector(|| "probe-scroller".into())
                    .absolute()
                    .left(px(300.))
                    .top(px(100.))
                    .w(px(150.))
                    .h(px(100.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(div().h(px(1000.))),
            )
            .child(
                div()
                    .absolute()
                    .left(px(40.))
                    .top(px(250.))
                    .w(px(300.))
                    .child(Input::new(&self.input)),
            )
    }
}

struct ProbeUi {
    probe: Entity<Probe>,
    cx: VisualTestContext,
}

/// The probe in a 1000 x 800 test window (the test display's scale is 2).
fn probe(app: &mut TestAppContext) -> ProbeUi {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (handle, probe) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let bounds_changes = Rc::new(Cell::new(0));
                    let seen = bounds_changes.clone();
                    cx.observe_window_bounds(window, move |_, _, _| seen.set(seen.get() + 1))
                        .detach();
                    Probe {
                        presses: Rc::default(),
                        bounds_changes,
                        scroll: ScrollHandle::new(),
                        input: cx.new(|cx| InputState::new(window, cx)),
                    }
                })
            })
        })
        .expect("the window");
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1000.), px(800.)));
    cx.update(|window, _| window.activate_window());
    cx.settle();
    ProbeUi { probe, cx }
}

impl ProbeUi {
    fn zoom(&mut self, zoom: f32) {
        self.cx
            .update(|window, cx| window.set_zoom_factor(zoom, cx));
        self.cx.settle();
    }

    fn presses(&mut self) -> usize {
        let probe = self.probe.clone();
        self.cx.read(|cx| probe.read(cx).presses.get())
    }

    fn bounds_changes(&mut self) -> usize {
        let probe = self.probe.clone();
        self.cx.read(|cx| probe.read(cx).bounds_changes.get())
    }

    fn scroll_offset(&mut self) -> Point<Pixels> {
        let probe = self.probe.clone();
        self.cx.read(|cx| probe.read(cx).scroll.offset())
    }

    fn focus_input(&mut self) {
        let probe = self.probe.clone();
        self.cx.update(|window, cx| {
            let focus = probe.read(cx).input.focus_handle(cx);
            window.focus(&focus, cx);
        });
        self.cx.settle();
    }
}

fn scaled(b: Bounds<Pixels>, by: f32) -> Bounds<Pixels> {
    b.map(|v| v * by)
}

fn near(a: Pixels, b: Pixels) -> bool {
    (f32::from(a) - f32::from(b)).abs() <= 0.5
}

fn near_bounds(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
    near(a.origin.x, b.origin.x)
        && near(a.origin.y, b.origin.y)
        && near(a.size.width, b.size.width)
        && near(a.size.height, b.size.height)
}

/// GF609: the edges of a frame the app draws itself (Linux on Wayland) are
/// where the zoomed window draws them.
#[test]
fn a_zoomed_windows_edges_are_where_it_draws_them() {
    use gpui::{ResizeEdge, Tiling};
    let mut app = claudius_ui_driver::app();
    let mut ui = probe(&mut app);
    let mut edge = |x: f32, y: f32| {
        ui.cx.update(|window, _| {
            gpui_kit::component::window_resize_edge(
                point(px(x), px(y)),
                px(20.),
                &Tiling::default(),
                window,
            )
        })
    };
    assert_eq!(edge(980., 400.), Some(ResizeEdge::Right));
    assert_eq!(edge(500., 780.), Some(ResizeEdge::Bottom));
    ui.zoom(2.);
    // 500 x 400 logical pixels now.
    let mut edge = |x: f32, y: f32| {
        ui.cx.update(|window, _| {
            gpui_kit::component::window_resize_edge(
                point(px(x), px(y)),
                px(20.),
                &Tiling::default(),
                window,
            )
        })
    };
    assert_eq!(edge(480., 200.), Some(ResizeEdge::Right));
    assert_eq!(edge(250., 380.), Some(ResizeEdge::Bottom));
    assert_eq!(edge(20., 200.), Some(ResizeEdge::Left));
    assert_eq!(edge(250., 200.), None);
}

#[test]
fn a_zoomed_window_lays_out_at_its_content_size_over_the_zoom() {
    let mut app = claudius_ui_driver::app();
    let mut ui = probe(&mut app);
    let state = |ui: &mut ProbeUi| {
        ui.cx.update(|window, _| {
            (
                window.zoom_factor(),
                window.scale_factor(),
                window.viewport_size(),
                window.bounds().size,
            )
        })
    };
    assert_eq!(
        state(&mut ui),
        (
            1.0,
            2.0,
            size(px(1000.), px(800.)),
            size(px(1000.), px(800.))
        )
    );
    let before = ui.bounds_changes();
    ui.zoom(1.25);
    // The layout area is the content over the zoom and draws at the
    // display's scale times it; the window's place on screen is the same.
    assert_eq!(
        state(&mut ui),
        (
            1.25,
            2.5,
            size(px(800.), px(640.)),
            size(px(1000.), px(800.))
        )
    );
    assert_eq!(ui.cx.bounds("probe").size, size(px(800.), px(640.)));
    // The viewport's observers hear of it, as of a resize.
    assert!(ui.bounds_changes() > before);
    // A resize and a display change keep the zoom.
    ui.cx.simulate_resize(size(px(1200.), px(900.)));
    ui.cx.settle();
    assert_eq!(
        state(&mut ui),
        (
            1.25,
            2.5,
            size(px(960.), px(720.)),
            size(px(1200.), px(900.))
        )
    );
    ui.cx.simulate_scale_factor_change(1.0);
    ui.cx.settle();
    assert_eq!(state(&mut ui).1, 1.25);
    assert_eq!(state(&mut ui).2, size(px(960.), px(720.)));
    // The platform's visible viewport is logical too.
    let handle = ui.cx.update(|window, _| window.window_handle());
    ui.cx.simulate_window_visual_viewport_change(
        handle,
        Bounds::new(point(px(0.), px(100.)), size(px(1200.), px(500.))),
    );
    assert_eq!(
        ui.cx.update(|window, _| window.visual_viewport_bounds()),
        Bounds::new(point(px(0.), px(80.)), size(px(960.), px(400.)))
    );
    // Not finite, or not positive: ignored.
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        ui.zoom(bad);
        assert_eq!(state(&mut ui).0, 1.25);
    }
    ui.zoom(1.0);
    assert_eq!(
        state(&mut ui),
        (
            1.0,
            1.0,
            size(px(1200.), px(900.)),
            size(px(1200.), px(900.))
        )
    );
}

#[test]
fn presses_hover_and_pixel_scrolls_land_where_the_zoomed_window_draws() {
    let mut app = claudius_ui_driver::app();
    let mut ui = probe(&mut app);
    ui.zoom(2.0);
    let button = ui.cx.bounds("probe-button");
    assert_eq!(
        button,
        Bounds::new(point(px(100.), px(100.)), size(px(80.), px(40.)))
    );
    // On screen the button is twice as large and twice as far.
    let on_screen = scaled(button, 2.0);
    ui.cx.click(on_screen.center());
    assert_eq!(ui.presses(), 1);
    // Its logical place, read as a screen point, is up and left of it.
    ui.cx.click(button.center());
    assert_eq!(ui.presses(), 1);
    // Hover: the pointer's logical position.
    ui.cx.hover(point(px(300.), px(250.)));
    assert_eq!(
        ui.cx.update(|window, _| window.mouse_position()),
        point(px(150.), px(125.))
    );
    // A trackpad's pixel scroll moves the content by its logical length:
    // 100 screen points are 50 logical pixels.
    let scroller = scaled(ui.cx.bounds("probe-scroller"), 2.0);
    ui.cx.simulate_event(ScrollEvent {
        position: scroller.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-100.))),
        modifiers: Modifiers::none(),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    });
    ui.cx.settle();
    assert_eq!(ui.scroll_offset().y, px(-50.));
}

#[test]
fn the_ime_candidate_window_goes_where_the_zoomed_caret_is() {
    let mut app = claudius_ui_driver::app();
    let mut ui = probe(&mut app);
    ui.focus_input();
    ui.cx.simulate_input("hello");
    ui.cx.settle();
    let caret = |ui: &mut ProbeUi, at: usize| {
        ui.cx
            .platform_bounds_for_range(at..at)
            .expect("the focused field's caret")
    };
    // At 100 % the platform's rectangle is the field's own, and so is the
    // character under a point.
    let unzoomed: Vec<_> = (0..=5).map(|i| caret(&mut ui, i)).collect();
    let field = ui.cx.bounds("probe");
    assert!(field.contains(&unzoomed[5].origin));
    let index_at = |ui: &mut ProbeUi, caret: Bounds<Pixels>, by: f32| {
        let at = point(caret.origin.x + px(0.25 * by), caret.center().y);
        ui.cx.platform_character_index_for_point(at)
    };
    let indices: Vec<_> = unzoomed
        .iter()
        .map(|c| index_at(&mut ui, *c, 1.0))
        .collect();
    assert_eq!(indices[..5], [Some(0), Some(1), Some(2), Some(3), Some(4)]);
    for zoom in [2.0, 1.25, 0.5] {
        ui.zoom(zoom);
        for (i, want) in unzoomed.iter().enumerate() {
            // `firstRectForCharacterRange:` (macOS) is the caret in window
            // points: the logical caret times the zoom.
            let got = caret(&mut ui, i);
            assert!(
                near_bounds(got, scaled(*want, zoom)),
                "zoom {zoom}, caret {i}: {got:?} is not {want:?} x {zoom}"
            );
            // `characterIndexForPoint:` takes a point in window points.
            assert_eq!(index_at(&mut ui, got, zoom), indices[i], "zoom {zoom}, {i}");
        }
        // Windows' and Linux's candidate rectangle: the caret, zoomed.
        let candidate = ui.cx.platform_ime_candidate_bounds().expect("a caret");
        assert!(near_bounds(candidate, scaled(unzoomed[5], zoom)));
    }
}

// ---- the shell ----------------------------------------------------------

const W: f32 = 1440.;
const H: f32 = 900.;

fn app() -> TestAppContext {
    let cx = claudius_ui_driver::app();
    cx.update(|cx| claudius_app::init(ThemeName::Dark, cx));
    cx
}

fn open_shell(
    app: &mut TestAppContext,
    store: LocalStore,
) -> (Entity<Shell>, &mut VisualTestContext) {
    let data: Arc<dyn ShellData> = Arc::new(FixtureShellData::builtin());
    claudius_ui_driver::open(app, size(px(W), px(H)), |window, cx| {
        Shell::with_store(data, Appearance::Fixed(ThemeName::Dark), store, window, cx)
    })
}

fn set_zoom(cx: &mut VisualTestContext, zoom: f32) {
    cx.update(|window, cx| window.set_zoom_factor(zoom, cx));
    cx.settle();
}

#[test]
fn a_zoomed_shell_takes_a_press_where_it_draws_the_control() {
    let mut app = app();
    let (shell, cx) = open_shell(&mut app, LocalStore::in_memory());
    let appearance = |cx: &mut VisualTestContext| cx.read(|cx| shell.read(cx).appearance());
    set_zoom(cx, 1.5);
    assert_eq!(
        cx.update(|w, _| w.viewport_size()),
        size(px(960.), px(600.))
    );
    let before = appearance(cx);
    let button = cx.bounds("appearance");
    cx.click(scaled(button, 1.5).center());
    assert_ne!(appearance(cx), before);
    // The window draws every control inside its zoomed viewport.
    let viewport = Bounds::new(point(px(0.), px(0.)), size(px(960.), px(600.)));
    for selector in ["titlebar", "nav-rail", "session-tabs", "tabs-new"] {
        let b = cx.bounds(selector);
        assert!(
            viewport.contains(&b.origin) && b.right() <= px(960.) && b.bottom() <= px(600.),
            "{selector}: {b:?}"
        );
    }
}

#[test]
fn the_title_bar_drags_over_its_zoomed_height() {
    let mut app = app();
    let (_shell, cx) = open_shell(&mut app, LocalStore::in_memory());
    let area_at = |cx: &mut VisualTestContext, at: Point<Pixels>| {
        cx.hover(at);
        cx.update(|window, _| window.window_control_area())
    };
    let bar = cx.bounds("titlebar");
    assert_eq!(bar.size.height, px(32.));
    // 40 points down is below the 32 px bar at 100 % …
    let x = bar.center().x;
    assert_eq!(area_at(cx, point(x, px(40.))), None);
    // … and on it at 150 %, where the bar is 48 points tall, up to its
    // bottom edge; the traffic lights' native buttons don't zoom.
    set_zoom(cx, 1.5);
    let bar = cx.bounds("titlebar");
    assert_eq!(bar.size.height, px(32.));
    let x = scaled(bar, 1.5).center().x;
    assert_eq!(
        area_at(cx, point(x, px(40.))),
        Some(WindowControlArea::Drag)
    );
    assert_eq!(
        area_at(cx, point(x, px(47.))),
        Some(WindowControlArea::Drag)
    );
    assert_eq!(area_at(cx, point(x, px(49.))), None);
}

/// GF606: a drag on the bar moves the window, at any zoom, and none that
/// starts on a control or below the bar. GF607: Back stays clear of the
/// window's own buttons, which don't zoom.
#[test]
fn a_drag_on_the_bar_moves_the_window_at_every_zoom() {
    let mut app = app();
    let (_shell, cx) = open_shell(&mut app, LocalStore::in_memory());
    let moves = Rc::new(Cell::new(0));
    let count = moves.clone();
    cx.update(|_, cx| {
        cx.set_global(claudius_app::traffic_lights::WindowMove(Rc::new(
            move |_| count.set(count.get() + 1),
        )))
    });
    for level in [-3., -2., -1., 0., 1., 4.] {
        let zoom = factor(level);
        set_zoom(cx, zoom);
        // In window points, as the pointer and the system's buttons are.
        let at = |cx: &mut VisualTestContext, selector| scaled(cx.bounds(selector), zoom).center();
        let drag = |cx: &mut VisualTestContext, from: Point<Pixels>| {
            moves.set(0);
            cx.simulate_mouse_down(from, gpui::MouseButton::Left, Modifiers::none());
            for step in 1..4 {
                let to = from + point(px(4. * step as f32), px(0.));
                cx.simulate_mouse_move(to, gpui::MouseButton::Left, Modifiers::none());
            }
            cx.simulate_mouse_up(from, gpui::MouseButton::Left, Modifiers::none());
            cx.settle();
            moves.get()
        };
        let bar = scaled(cx.bounds("titlebar"), zoom);
        let low = point(at(cx, "titlebar-title").x, bar.bottom() - px(2.));
        assert_eq!(drag(cx, low), 1, "the bar at level {level}");
        for control in ["history-back", "appearance", "tab-0"] {
            let from = at(cx, control);
            assert_eq!(drag(cx, from), 0, "{control} at level {level}");
        }
        let back = scaled(cx.bounds("history-back"), zoom).left();
        assert!(back >= px(77.99), "Back at {back:?}, level {level}");
    }
}

#[test]
fn the_strip_menu_opens_under_the_zoomed_pointer_and_inside_the_window() {
    let mut app = app();
    let (shell, cx) = open_shell(&mut app, LocalStore::in_memory());
    set_zoom(cx, 1.5);
    let tab = cx.bounds("tab-1");
    let at = scaled(tab, 1.5).center();
    cx.right_click(at);
    assert!(cx.drawn("tab-menu"));
    // It opens at the pointer's logical place.
    let menu = cx.bounds("tab-menu");
    assert!(near(menu.origin.x, at.x / 1.5) && near(menu.origin.y, at.y / 1.5));
    // A row takes the press where it is drawn.
    let right = cx.bounds("tab-menu-placement-right");
    cx.click(scaled(right, 1.5).center());
    assert!(!cx.drawn("tab-menu"));
    assert_eq!(
        cx.read(|cx| shell.read(cx).tab_placement()),
        TabPlacement::Right
    );
    // From the column's bottom-right corner (the window's last screen
    // point) it stays inside the zoomed window, 960 x 600.
    cx.right_click(point(px(W - 3.), px(H - 3.)));
    assert!(cx.drawn("tab-menu"));
    let menu = cx.bounds("tab-menu");
    assert!(
        menu.right() <= px(960.) && menu.bottom() <= px(600.),
        "{menu:?}"
    );
    assert!(menu.right() > px(900.), "{menu:?}");
}

#[test]
fn the_composers_ime_rectangle_is_in_window_points() {
    let mut app = app();
    let fixture = FixtureShellData::builtin();
    let status = FixtureShellStatus::new(fixture.clone());
    let data: Arc<dyn ShellData> = Arc::new(fixture);
    let src = FixtureTranscripts::builtin();
    let fx = FixtureComposer::builtin(src.clone(), None);
    let transcripts: Arc<dyn TranscriptSource> = src;
    let (shell, cx) = claudius_ui_driver::open(&mut app, size(px(W), px(H)), |window, cx| {
        let mut shell = Shell::with_transcripts(
            data,
            transcripts,
            Appearance::Fixed(ThemeName::Dark),
            window,
            cx,
        );
        shell.set_status_target(status, cx);
        shell
    });
    shell.update(cx, |s, cx| s.set_composer_target(fx, cx));
    cx.settle();
    cx.update(|window, cx| {
        let c = shell.read(cx).composer().expect("the composer");
        let f = c.read(cx).focus_handle(cx);
        window.focus(&f, cx);
    });
    cx.settle();
    cx.simulate_input("hello there");
    cx.settle();
    set_zoom(cx, 1.5);
    let input = cx.bounds("composer-input");
    let caret = cx
        .platform_bounds_for_range(11..11)
        .expect("the composer's caret");
    // The caret is in the composer as the screen shows it: its logical
    // bounds times the zoom (the composer sits at the window's bottom, so
    // its logical place is far above that).
    let on_screen = scaled(input, 1.5);
    assert!(
        on_screen.contains(&caret.origin) && caret.bottom() <= on_screen.bottom(),
        "caret {caret:?}, composer on screen {on_screen:?}"
    );
    assert!(caret.origin.y > input.bottom(), "{caret:?} {input:?}");
}

// ---- View → Actual Size, Zoom In, Zoom Out --------------------------------

fn dispatch(cx: &mut VisualTestContext, action: &dyn Action) {
    cx.update(|window, _| window.activate_window());
    cx.cx.update(|cx| cx.dispatch_action(action));
    cx.settle();
}

fn zoom_of(cx: &mut VisualTestContext) -> f32 {
    cx.update(|window, _| window.zoom_factor())
}

fn stored(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        shell
            .read(cx)
            .store()
            .get(ZOOM_LEVEL_KEY)
            .map(str::to_owned)
    })
}

#[test]
fn the_items_step_the_level_as_electrons_roles_and_stop_at_the_limits() {
    let mut app = app();
    let (shell, cx) = open_shell(&mut app, LocalStore::in_memory());
    assert_eq!(zoom_of(cx), 1.0);
    dispatch(cx, &ZoomIn);
    assert_eq!(zoom_of(cx), factor(0.5));
    assert_eq!(cx.update(|w, _| w.scale_factor()), 2.0 * factor(0.5));
    // The layout area is the window's over the zoom.
    let viewport = cx.update(|w, _| w.viewport_size());
    assert!(near(viewport.width, px(W / factor(0.5))));
    dispatch(cx, &ZoomIn);
    assert_eq!(zoom_of(cx), factor(1.0));
    assert_eq!(stored(&shell, cx).as_deref(), Some("1"));
    dispatch(cx, &ResetZoom);
    assert_eq!(zoom_of(cx), 1.0);
    // At the default the store keeps nothing.
    assert_eq!(stored(&shell, cx), None);
    dispatch(cx, &ZoomOut);
    assert_eq!(zoom_of(cx), factor(-0.5));
    assert_eq!(stored(&shell, cx).as_deref(), Some("-0.5"));
    // The chords: ⌘=, ⌘- and ⌘0 (menu.ts's accelerators).
    cx.press("cmd-= cmd-= cmd-=");
    assert_eq!(zoom_of(cx), factor(1.0));
    cx.press("cmd--");
    assert_eq!(zoom_of(cx), factor(0.5));
    cx.press("cmd-0");
    assert_eq!(zoom_of(cx), 1.0);
    // The top: 500 % after 18 presses, and no further; one Zoom Out
    // changes the size at once.
    for _ in 0..25 {
        cx.press("cmd-=");
    }
    assert_eq!(cx.read(zoom::level), MAX_LEVEL);
    assert_eq!(zoom_of(cx), 5.0);
    assert_eq!(
        cx.update(|w, _| w.viewport_size()),
        size(px(W / 5.), px(H / 5.))
    );
    cx.press("cmd--");
    assert_eq!(zoom_of(cx), factor(MAX_LEVEL - 0.5));
    // The bottom: 25 %.
    for _ in 0..40 {
        cx.press("cmd--");
    }
    assert_eq!(cx.read(zoom::level), MIN_LEVEL);
    assert_eq!(zoom_of(cx), 0.25);
    assert_eq!(stored(&shell, cx).as_deref(), Some("-8"));
    cx.press("cmd-=");
    assert_eq!(zoom_of(cx), factor(MIN_LEVEL + 0.5));
}

/// A small window of its own (as the detached chat and the git file
/// windows are), opened through gpui-kit like every app window.
struct Other;

impl Render for Other {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn open_other(cx: &mut VisualTestContext) -> AnyWindowHandle {
    let handle = cx
        .cx
        .update(|cx| gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Other)))
        .expect("the window")
        .0;
    cx.run_until_parked();
    handle
}

fn zoom_in(cx: &mut VisualTestContext, handle: AnyWindowHandle) -> f32 {
    cx.cx
        .update(|cx| handle.update(cx, |_, window, _| window.zoom_factor()))
        .expect("the window is open")
}

#[test]
fn a_step_zooms_every_window_and_a_new_one_opens_zoomed() {
    let mut app = app();
    let (_shell, cx) = open_shell(&mut app, LocalStore::in_memory());
    let other = open_other(cx);
    assert_eq!(zoom_in(cx, other), 1.0);
    dispatch(cx, &ZoomIn);
    assert_eq!(zoom_of(cx), factor(0.5));
    assert_eq!(zoom_in(cx, other), factor(0.5));
    // From the other window too (Electron zooms the host, every window).
    cx.cx.update(|cx| {
        other
            .update(cx, |_, window, cx| {
                window.activate_window();
                window.dispatch_action(Box::new(ZoomIn), cx);
            })
            .unwrap()
    });
    cx.run_until_parked();
    assert_eq!(zoom_in(cx, other), factor(1.0));
    assert_eq!(zoom_of(cx), factor(1.0));
    let later = open_other(cx);
    assert_eq!(zoom_in(cx, later), factor(1.0));
    dispatch(cx, &ResetZoom);
    for w in [other, later] {
        assert_eq!(zoom_in(cx, w), 1.0);
    }
}

#[test]
fn the_shell_opens_at_the_level_it_kept() {
    let mut store = LocalStore::in_memory();
    store.set(ZOOM_LEVEL_KEY, "1.5");
    let mut app = app();
    let (shell, cx) = open_shell(&mut app, store);
    assert_eq!(zoom_of(cx), factor(1.5));
    assert_eq!(cx.read(zoom::level), 1.5);
    let viewport = cx.update(|w, _| w.viewport_size());
    assert!(near(viewport.width, px(W / factor(1.5))));
    assert!(near(viewport.height, px(H / factor(1.5))));
    dispatch(cx, &ZoomIn);
    assert_eq!(stored(&shell, cx).as_deref(), Some("2"));
    // A bad stored level is the default.
    let mut store = LocalStore::in_memory();
    store.set(ZOOM_LEVEL_KEY, "huge");
    let mut app = self::app();
    let (_, cx) = open_shell(&mut app, store);
    assert_eq!(zoom_of(cx), 1.0);
}

#[test]
fn the_store_file_keeps_the_level_across_launches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local-storage.json");
    {
        let mut app = app();
        let (_shell, cx) = open_shell(&mut app, LocalStore::open(&path));
        dispatch(cx, &ZoomIn);
        dispatch(cx, &ZoomIn);
        dispatch(cx, &ZoomIn);
    }
    assert_eq!(LocalStore::open(&path).get(ZOOM_LEVEL_KEY), Some("1.5"));
    let mut app = app();
    let (_shell, cx) = open_shell(&mut app, LocalStore::open(&path));
    assert_eq!(zoom_of(cx), factor(1.5));
}

/// The in-app browser's window keeps the web's own size while the app's
/// windows zoom (GF581).
#[gpui::test]
fn the_browser_window_keeps_its_own_size(cx: &mut TestAppContext) {
    use claudius_webview::browser::BrowserView;
    let mut ui = probe(cx);
    let browser = ui.cx.update(|_, cx| {
        cx.open_window(WindowOptions::default(), |_, cx| {
            cx.new(|cx| BrowserView::blank(cx))
        })
        .expect("the window")
    });
    ui.cx.update(|_, cx| zoom::set_level(2., cx));
    ui.cx.settle();
    let app = ui.cx.update(|window, _| window.zoom_factor());
    let seen = ui
        .cx
        .update(|_, cx| browser.update(cx, |_, window, _| window.zoom_factor()))
        .expect("the browser's window");
    assert_eq!((app, seen), (factor(2.), 1.));
}
