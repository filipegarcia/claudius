//! Pane names (U32): `PaneExt::pane` records an element's name and bounds
//! in each frame a `pane::collect` draws after it, in paint order (a region
//! before the regions inside it), with the part its ancestors' clipping
//! leaves visible; a pane that stops drawing is gone from the next frame;
//! nothing records without a collector; the panes drawn after the
//! collector come after its own in the next collector frame, and a change
//! to them refreshes the window once (U32a), only from the collector's
//! window, and none after `forget_late`; the collector covers its parent
//! out of the flow; the wrapper keeps the element's id and AccessKit node;
//! `innermost` is the last region in paint order under a point. macOS (the
//! CoreText text system, as the other view tests).

#![cfg(target_os = "macos")]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::pane::{self, PaneRect, innermost};
use claudius_a11y::{A11yExt as _, PaneExt as _, Pressable as _, Role, probe};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StyleRefinement, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, div, point, prelude::FluentBuilder as _, px, size,
};
use gpui_apple::AppleTextSystem;

/// A leaf view with a pane of its own, drawn cached.
struct Leaf;

impl Render for Leaf {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(10.)).pane("leaf")
    }
}

struct Scene {
    inner: bool,
    collector: bool,
    /// The left of the pane drawn after the collector.
    late_at: f32,
    leaf: Option<Entity<Leaf>>,
    /// Each collector frame's panes.
    seen: Rc<RefCell<Vec<Vec<PaneRect>>>>,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> gpui::Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h))
}

impl Render for Scene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let seen = self.seen.clone();
        div()
            .size_full()
            .relative()
            .child(
                rect(10., 20., 300., 200.)
                    .when(self.inner, |d| {
                        d.child(rect(30., 40., 50., 60.).pane("inner"))
                    })
                    .pane("outer"),
            )
            .child(rect(400., 20., 100., 50.).pane("side"))
            // A 100 px square that clips: one pane half inside it, one
            // wholly outside.
            .child(
                rect(0., 300., 100., 100.)
                    .overflow_hidden()
                    .child(rect(50., 50., 100., 100.).pane("half"))
                    .child(rect(200., 0., 20., 20.).pane("hidden")),
            )
            .children(self.leaf.clone().map(|l| {
                div()
                    .absolute()
                    .left(px(500.))
                    .top(px(300.))
                    .child(l.cached(StyleRefinement::default().size(px(10.))))
            }))
            // In the flow, before and after the collector, which takes no
            // room of its own.
            .child(
                div()
                    .debug_selector(|| "before".into())
                    .w(px(100.))
                    .h(px(30.)),
            )
            .when(self.collector, |d| {
                d.child(pane::collect(move |panes, bounds, _, _| {
                    seen.borrow_mut().push(panes);
                    div()
                        .debug_selector(|| "collected".into())
                        .w(bounds.size.width)
                        .h(bounds.size.height)
                        .into_any_element()
                }))
            })
            .child(
                div()
                    .debug_selector(|| "after".into())
                    .w(px(10.))
                    .h(px(10.)),
            )
            // After the collector: in the next collector frame.
            .child(rect(self.late_at, 0., 5., 5.).pane("late"))
    }
}

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn open(app: &mut TestAppContext, collector: bool) -> (Entity<Scene>, VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    let (handle, scene) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Scene {
                    inner: true,
                    collector,
                    late_at: 600.,
                    leaf: None,
                    seen: Rc::default(),
                })
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(800.), px(500.)));
    draw(&mut cx);
    (scene, cx)
}

/// A frame drawn from scratch (no cached view reused), then its frame
/// callbacks, as the platform runs them before the next frame.
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window.simulate_next_frame(cx);
    });
}

/// A frame drawn only as far as the window asked: a cached view is reused
/// unless the window was refreshed.
fn draw_as_asked(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// A change to the scene and one frame drawn from scratch, with nothing in
/// between (no frame callback, no other frame).
fn frame(scene: &Entity<Scene>, cx: &mut VisualTestContext, change: impl FnOnce(&mut Scene)) {
    cx.update(|window, cx| {
        scene.update(cx, |s, cx| {
            change(s);
            cx.notify();
        });
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn last(scene: &Entity<Scene>, cx: &mut VisualTestContext) -> Vec<PaneRect> {
    cx.read(|cx| scene.read(cx).seen.borrow().last().cloned())
        .expect("a collector frame")
}

fn names(panes: &[PaneRect]) -> Vec<&str> {
    panes.iter().map(|p| p.name.as_ref()).collect()
}

fn b(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

#[test]
fn names_and_bounds_as_drawn_in_paint_order() {
    let mut app = app();
    let (scene, mut cx) = open(&mut app, true);
    let panes = last(&scene, &mut cx);
    // Document order: a region before the ones inside it; then the one
    // drawn after the collector, from the frame before.
    assert_eq!(
        names(&panes),
        ["outer", "inner", "side", "half", "hidden", "late"]
    );
    let by = |n: &str| panes.iter().find(|p| p.name == n).unwrap().clone();
    assert_eq!(by("outer").bounds, b(10., 20., 300., 200.));
    // Window coordinates: the parent's origin plus its own offset.
    assert_eq!(by("inner").bounds, b(40., 60., 50., 60.));
    assert_eq!(by("side").bounds, b(400., 20., 100., 50.));
    // Unclipped regions are visible whole.
    assert_eq!(by("outer").visible, Some(by("outer").bounds));
    assert_eq!(by("inner").visible, Some(by("inner").bounds));
    // Clipped: the bounds as laid out, the visible part cut to the clip.
    assert_eq!(by("half").bounds, b(50., 350., 100., 100.));
    assert_eq!(by("half").visible, Some(b(50., 350., 50., 50.)));
    assert_eq!(by("hidden").bounds, b(200., 300., 20., 20.));
    assert_eq!(by("hidden").visible, None);
    assert_eq!(by("late").bounds, b(600., 0., 5., 5.));
    // The collector drew what its closure returned, over its bounds (its
    // parent's, here the window's, out of the flow), and stopped recording.
    assert_eq!(cx.debug_bounds("collected"), Some(b(0., 0., 800., 500.)));
    assert_eq!(cx.debug_bounds("before"), Some(b(0., 0., 100., 30.)));
    assert_eq!(cx.debug_bounds("after"), Some(b(0., 30., 10., 10.)));
    assert!(!cx.update(|_, cx| pane::recording(cx)));
}

#[test]
fn a_pane_that_stops_drawing_is_gone_from_the_next_frame() {
    let mut app = app();
    let (scene, mut cx) = open(&mut app, true);
    assert!(names(&last(&scene, &mut cx)).contains(&"inner"));
    scene.update(&mut cx, |s, cx| {
        s.inner = false;
        cx.notify();
    });
    draw(&mut cx);
    assert_eq!(
        names(&last(&scene, &mut cx)),
        ["outer", "side", "half", "hidden", "late"]
    );
    // And back: each frame has its own list, none carried over.
    scene.update(&mut cx, |s, cx| {
        s.inner = true;
        cx.notify();
    });
    draw(&mut cx);
    assert_eq!(
        names(&last(&scene, &mut cx)),
        ["outer", "inner", "side", "half", "hidden", "late"]
    );
}

#[test]
fn nothing_records_without_a_collector() {
    let mut app = app();
    // Panes draw before any collector ever did: no recording, no panic.
    let (scene, mut cx) = open(&mut app, false);
    draw(&mut cx);
    assert!(cx.read(|cx| scene.read(cx).seen.borrow().is_empty()));
    assert!(!cx.update(|_, cx| pane::recording(cx)));
    // A collector frame, then a frame without: still nothing recording.
    scene.update(&mut cx, |s, cx| {
        s.collector = true;
        cx.notify();
    });
    draw(&mut cx);
    assert_eq!(
        names(&last(&scene, &mut cx))[..5],
        ["outer", "inner", "side", "half", "hidden"]
    );
    assert!(
        !cx.update(|_, cx| pane::recording(cx)),
        "the frame's end stops it"
    );
    let frames = |cx: &mut VisualTestContext| cx.read(|cx| scene.read(cx).seen.borrow().len());
    let before = frames(&mut cx);
    scene.update(&mut cx, |s, cx| {
        s.collector = false;
        cx.notify();
    });
    draw(&mut cx);
    draw(&mut cx);
    assert!(!cx.update(|_, cx| pane::recording(cx)));
    assert_eq!(frames(&mut cx), before, "no collector, no frame");
}

#[test]
fn a_reused_cached_view_reports_no_panes() {
    let mut app = app();
    let (scene, mut cx) = open(&mut app, true);
    let leaf = cx.update(|_, cx| cx.new(|_| Leaf));
    scene.update(&mut cx, |s, cx| {
        s.leaf = Some(leaf);
        cx.notify();
    });
    // Drawn from scratch: the leaf's pane is there.
    draw(&mut cx);
    let panes = last(&scene, &mut cx);
    let leaf = panes.iter().find(|p| p.name == "leaf").expect("the leaf");
    assert_eq!(leaf.bounds, b(500., 300., 10., 10.));
    // A frame that only the scene asked for reuses the leaf's prepaint:
    // its pane's prepaint doesn't run (the module's documented limit).
    scene.update(&mut cx, |_, cx| cx.notify());
    draw_as_asked(&mut cx);
    assert!(!names(&last(&scene, &mut cx)).contains(&"leaf"));
}

/// The scene with a cached leaf before the collector: drawn again only on
/// a refresh, so its pane shows whether the window was refreshed.
fn with_leaf(app: &mut TestAppContext) -> (Entity<Scene>, VisualTestContext) {
    let (scene, mut cx) = open(app, true);
    let leaf = cx.update(|_, cx| cx.new(|_| Leaf));
    scene.update(&mut cx, |s, cx| {
        s.leaf = Some(leaf);
        cx.notify();
    });
    draw(&mut cx);
    (scene, cx)
}

#[test]
fn a_pane_drawn_after_the_collector_comes_a_frame_late_with_one_refresh() {
    let mut app = app();
    let (scene, mut cx) = with_leaf(&mut app);
    let late = |scene: &Entity<Scene>, cx: &mut VisualTestContext| {
        last(scene, cx)
            .into_iter()
            .find(|p| p.name == "late")
            .map(|p| p.bounds)
    };
    let frames = |scene: &Entity<Scene>, cx: &mut VisualTestContext| {
        cx.read(|cx| scene.read(cx).seen.borrow().len())
    };
    // The frame's end, as the platform delivers it: its callbacks, then a
    // frame if the window is dirty.
    let frame_end = |cx: &mut VisualTestContext| {
        let ran = cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        ran
    };
    assert_eq!(late(&scene, &mut cx), Some(b(600., 0., 5., 5.)));
    // It moves: the frame that moves it still hands on where it was, and
    // records until its end.
    frame(&scene, &mut cx, |s| s.late_at = 700.);
    assert_eq!(late(&scene, &mut cx), Some(b(600., 0., 5., 5.)));
    assert!(
        cx.update(|_, cx| pane::recording(cx)),
        "until the frame's end"
    );
    // The frame's end sees the change and refreshes the window: one more
    // frame, which draws every view again (the cached leaf too) and hands
    // on where it is now.
    let before = frames(&scene, &mut cx);
    assert_eq!(frame_end(&mut cx), 1, "one callback per collector frame");
    assert_eq!(frames(&scene, &mut cx), before + 1, "refreshed");
    assert_eq!(late(&scene, &mut cx), Some(b(700., 0., 5., 5.)));
    assert!(names(&last(&scene, &mut cx)).contains(&"leaf"));
    // Unchanged: that frame's end refreshes nothing, so no frame follows.
    let before = frames(&scene, &mut cx);
    assert_eq!(frame_end(&mut cx), 1);
    assert_eq!(frames(&scene, &mut cx), before, "not refreshed");
    assert!(!cx.update(|_, cx| pane::recording(cx)));
    // A frame the scene asks for reuses the leaf: no refresh in it either.
    scene.update(&mut cx, |_, cx| cx.notify());
    draw_as_asked(&mut cx);
    assert!(!names(&last(&scene, &mut cx)).contains(&"leaf"));
    frame_end(&mut cx);
    // Moved again: handed on once more from where it was, then from where
    // it is in the frame the refresh brings.
    frame(&scene, &mut cx, |s| s.late_at = 900.);
    assert_eq!(late(&scene, &mut cx), Some(b(700., 0., 5., 5.)));
    frame_end(&mut cx);
    assert_eq!(late(&scene, &mut cx), Some(b(900., 0., 5., 5.)));
}

#[test]
fn forget_late_drops_them_until_a_collector_frame_draws_some() {
    let mut app = app();
    let (scene, mut cx) = open(&mut app, true);
    assert!(names(&last(&scene, &mut cx)).contains(&"late"));
    cx.update(|_, cx| pane::forget_late(cx));
    frame(&scene, &mut cx, |_| {});
    assert_eq!(
        names(&last(&scene, &mut cx)),
        ["outer", "inner", "side", "half", "hidden"]
    );
    draw(&mut cx);
    assert!(names(&last(&scene, &mut cx)).contains(&"late"));
}

#[test]
fn another_windows_panes_are_never_late_ones() {
    let mut app = app();
    let (scene, mut cx) = open(&mut app, true);
    let (_other, mut other) = open(&mut app, false);
    // The collector's frame, then another window's, before its end; then
    // the collector's next frame, which hands on its late panes (no
    // refresh frame in between).
    frame(&scene, &mut cx, |_| {});
    other.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    assert!(
        cx.update(|_, cx| pane::recording(cx)),
        "still the collector's frame"
    );
    frame(&scene, &mut cx, |_| {});
    assert_eq!(
        names(&last(&scene, &mut cx)),
        ["outer", "inner", "side", "half", "hidden", "late"]
    );
}

#[test]
fn the_wrapper_keeps_the_elements_id_and_node() {
    // The node the element writes, through the wrapper.
    let n = probe::node_of(
        div()
            .id("bee")
            .pressable(Role::Button, "Bee", ThemeName::Dark)
            .a11y()
            .pane("hive"),
    );
    assert_eq!(n.role(), Some(Role::Button));
    assert_eq!(n.name(), Some("Bee"));
    assert!(n.focusable());

    // Drawn: the probe finds it by its own id.
    struct One;
    impl Render for One {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                div()
                    .id("bee")
                    .w(px(40.))
                    .h(px(20.))
                    .pressable(Role::Button, "Bee", ThemeName::Dark)
                    .a11y()
                    .pane("hive"),
            )
        }
    }
    let app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
    });
    probe::enable();
    let (handle, _) = app
        .update(|cx| gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| One)))
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    draw(&mut cx);
    let found = cx
        .update(|window, _| probe::find(window, "bee"))
        .expect("drawn");
    assert_eq!(found.role(), Some(Role::Button));
    assert_eq!(found.bounds.map(|b| b.size), Some(size(px(40.), px(20.))));
}

#[test]
fn innermost_is_the_last_region_in_paint_order_under_the_point() {
    let r = |name: &'static str,
             bounds: Bounds<gpui::Pixels>,
             visible: Option<Bounds<gpui::Pixels>>| {
        PaneRect {
            name: name.into(),
            bounds,
            visible,
        }
    };
    let outer = b(0., 0., 100., 100.);
    let inner = b(10., 10., 20., 20.);
    let panes = [
        r("outer", outer, Some(outer)),
        r("inner", inner, Some(inner)),
        // Overlaps the outer's lower right, painted later: on top.
        r("over", b(80., 80., 40., 40.), Some(b(80., 80., 40., 40.))),
        // Laid out under the point, but clipped away there.
        r("clipped", b(0., 0., 100., 100.), Some(b(0., 0., 5., 5.))),
        r("gone", b(0., 0., 100., 100.), None),
    ];
    let at =
        |x: f32, y: f32| innermost(&panes, point(px(x), px(y))).map(|i| panes[i].name.as_ref());
    assert_eq!(at(15., 15.), Some("inner"), "the nested one");
    assert_eq!(at(50., 50.), Some("outer"), "the outer around it");
    assert_eq!(at(90., 90.), Some("over"), "of two overlapping, the later");
    assert_eq!(at(2., 2.), Some("clipped"), "its visible part");
    assert_eq!(at(110., 110.), Some("over"));
    assert_eq!(at(150., 150.), None, "outside every region");
    assert!(panes[3].hit(point(px(4.), px(4.))));
    assert!(!panes[3].hit(point(px(6.), px(6.))), "clipped away");
    assert!(!panes[4].hit(point(px(1.), px(1.))), "no visible part");
}
