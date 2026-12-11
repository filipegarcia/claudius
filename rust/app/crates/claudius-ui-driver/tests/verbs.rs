//! Each verb of the driver on a small fixture view, plus the missing and
//! ambiguous selectors' panics (with what is drawn) and the React-id
//! aliases. macOS (CoreText, as the pages' view tests).

#![cfg(target_os = "macos")]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use claudius_ui_driver::{Drive as _, WAIT_STEP, app, open, window};
use gpui::{
    AnyView, AppContext as _, ClickEvent, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, Render, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, TestAppContext, VisualTestContext, Window, canvas, div, point,
    prelude::FluentBuilder as _, px, size,
};

/// When the late row shows, and the later one.
const LATE: Duration = Duration::from_millis(500);
const LATER: Duration = Duration::from_millis(2000);
/// When a timer changes the state without a notify.
const QUIET: Duration = Duration::from_millis(1000);

#[derive(Default)]
struct Log {
    clicks: usize,
    right_clicks: usize,
    right_down: bool,
    double_clicks: usize,
    aliased: usize,
    hovered: bool,
    typed: String,
    keys: Vec<String>,
    dragging: bool,
    /// Each move's left button: held or not.
    held: Vec<bool>,
    drag: Vec<(&'static str, Point<Pixels>)>,
    late: bool,
    later: bool,
    /// Set by the QUIET timer, no notify.
    quiet: bool,
    /// Set by a task a click on `fx-quiet-button` spawns, no notify.
    quiet_clicked: bool,
    /// The tasks each render spawns, and how many of them ran.
    spawned: usize,
    ran: usize,
}

/// A view drawn cached (`AnyView::cached`): it renders again only when
/// notified, or when the window refreshes.
struct Child {
    label: &'static str,
}

impl Render for Child {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        boxed(self.label)
    }
}

struct Fixture {
    focus: FocusHandle,
    input: FocusHandle,
    rows: usize,
    /// A width a canvas measured in its prepaint (no notify): what it
    /// shows needs a second draw, as the tab strip measures, then fits.
    measured: Option<Pixels>,
    child: Entity<Child>,
    log: Log,
}

impl Fixture {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        for (at, later) in [(LATE, false), (LATER, true)] {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(at).await;
                let _ = this.update(cx, |f, cx| {
                    if later {
                        f.log.later = true;
                    } else {
                        f.log.late = true;
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(QUIET).await;
            let _ = this.update(cx, |f, _| f.log.quiet = true);
        })
        .detach();
        Fixture {
            focus,
            input: cx.focus_handle(),
            rows: 3,
            measured: None,
            child: cx.new(|_| Child {
                label: "fx-child-a",
            }),
            log: Log::default(),
        }
    }
}

fn boxed(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .w(px(120.))
        .h(px(24.))
}

impl Render for Fixture {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Every render leaves a task behind (no notify): settle runs it.
        self.log.spawned += 1;
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |f, _| f.log.ran += 1);
        })
        .detach();
        let this = cx.entity();
        let quiet = div()
            .flex()
            .gap(px(8.))
            .child(
                // GPUI redraws after a click on an element with an id
                // (its active state), so the change comes from a task the
                // click spawns, after that draw.
                boxed("fx-quiet-button").on_click(cx.listener(|_, _, _, cx| {
                    cx.spawn(async move |this, cx| {
                        let _ = this.update(cx, |f, _| f.log.quiet_clicked = true);
                    })
                    .detach();
                })),
            )
            .child(
                canvas(
                    move |bounds, _, cx| {
                        this.update(cx, |f, _| {
                            f.measured.get_or_insert(bounds.size.width);
                        })
                    },
                    |_, _, _, _| {},
                )
                .w(px(50.))
                .h(px(10.)),
            )
            .child(
                AnyView::from(self.child.clone())
                    .cached(StyleRefinement::default().w(px(120.)).h(px(24.))),
            )
            .when(self.measured.is_some(), |d| d.child(boxed("fx-measured")))
            .when(self.log.quiet_clicked, |d| d.child(boxed("fx-quiet-mark")))
            .when(self.log.quiet, |d| d.child(boxed("fx-quiet")));
        let rows = (0..self.rows).map(|i| {
            div()
                .id(("fx-row", i))
                .debug_selector(move || format!("fx-row-{i}"))
                .w(px(60.))
                .h(px(12.))
        });
        div()
            .id("fx-root")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_key_down(cx.listener(|f, ev: &KeyDownEvent, _, cx| {
                let m = ev.keystroke.modifiers;
                let mut k = String::new();
                if m.platform {
                    k.push_str("cmd-");
                }
                if m.alt {
                    k.push_str("alt-");
                }
                k.push_str(&ev.keystroke.key);
                f.log.keys.push(k);
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|f, ev: &MouseMoveEvent, _, cx| {
                f.log.held.push(ev.dragging());
                if f.log.dragging && ev.dragging() {
                    f.log.drag.push(("move", ev.position));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|f, ev: &MouseUpEvent, _, cx| {
                    if f.log.dragging {
                        f.log.dragging = false;
                        f.log.drag.push(("up", ev.position));
                        cx.notify();
                    }
                }),
            )
            .child(
                boxed("fx-button")
                    .on_click(cx.listener(|f, ev: &ClickEvent, _, cx| {
                        if ev.click_count() == 2 {
                            f.log.double_clicks += 1;
                        } else {
                            f.log.clicks += 1;
                        }
                        cx.notify();
                    }))
                    // A right click: its button down, then up.
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|f, _, _, _| f.log.right_down = true),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        cx.listener(|f, _, _, cx| {
                            if std::mem::take(&mut f.log.right_down) {
                                f.log.right_clicks += 1;
                            }
                            cx.notify();
                        }),
                    ),
            )
            // A native selector a React id aliases (`prompt-send`).
            .child(boxed("composer-send").on_click(cx.listener(|f, _, _, cx| {
                f.log.aliased += 1;
                cx.notify();
            })))
            .child(
                boxed("fx-hover").on_hover(cx.listener(|f, on: &bool, _, cx| {
                    f.log.hovered = *on;
                    cx.notify();
                })),
            )
            .when(self.log.hovered, |d| d.child(boxed("fx-tip")))
            .child(
                boxed("fx-input")
                    .track_focus(&self.input)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|f, _, window, cx| window.focus(&f.input, cx)),
                    )
                    .on_key_down(cx.listener(|f, ev: &KeyDownEvent, _, cx| {
                        if let Some(ch) = &ev.keystroke.key_char {
                            f.log.typed.push_str(ch);
                        }
                        cx.notify();
                    })),
            )
            .child(boxed("fx-handle").on_mouse_down(
                MouseButton::Left,
                cx.listener(|f, ev: &MouseDownEvent, _, cx| {
                    f.log.dragging = true;
                    f.log.drag.push(("down", ev.position));
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .id("fx-wide")
                    .debug_selector(|| "fx-wide".into())
                    .w_full()
                    .h(px(80.)),
            )
            .child(boxed("fx-target"))
            .children(rows)
            .child(
                div()
                    .id("fx-one")
                    .debug_selector(|| "fx-one-0".into())
                    .w(px(10.))
                    .h(px(10.)),
            )
            .when(self.log.late, |d| d.child(boxed("fx-late")))
            .when(self.log.later, |d| d.child(boxed("fx-later")))
            .child(quiet)
    }
}

fn fixture(app: &mut TestAppContext) -> (Entity<Fixture>, &mut VisualTestContext) {
    open(app, size(px(800.), px(600.)), Fixture::new)
}

fn log<R>(f: &Entity<Fixture>, cx: &mut VisualTestContext, read: impl Fn(&Log) -> R) -> R {
    cx.read(|cx| read(&f.read(cx).log))
}

/// The panic message of `f`, which must panic.
fn panic_of(f: impl FnOnce()) -> String {
    let err = catch_unwind(AssertUnwindSafe(f)).expect_err("it panics");
    err.downcast_ref::<String>()
        .cloned()
        .or_else(|| err.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_default()
}

#[test]
fn open_draws_the_view_at_its_size() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    let b = cx.bounds("fx-button");
    assert_eq!((b.size.width, b.size.height), (px(120.), px(24.)));
    assert_eq!(b.origin, point(px(0.), px(0.)));
    assert_eq!(
        cx.update(|window, _| window.viewport_size()),
        size(px(800.), px(600.))
    );
    // Settled: the resize's draw left no task behind.
    assert_eq!(log(&f, cx, |l| l.ran), log(&f, cx, |l| l.spawned));
}

#[test]
fn window_opens_at_its_size_for_the_test_to_wire_then_settle() {
    let mut app = app();
    let (f, cx) = window(&mut app, size(px(800.), px(600.)), Fixture::new);
    assert_eq!(
        cx.update(|window, _| window.viewport_size()),
        size(px(800.), px(600.))
    );
    // Wired before the first settle (as a sink or a target would be).
    f.update(cx, |f, _| f.rows = 5);
    cx.settle();
    assert!(cx.drawn("fx-row-4"));
    assert_eq!(cx.bounds("fx-wide").size.width, px(800.));
}

#[test]
fn settle_runs_the_tasks_then_draws() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    assert!(cx.hidden("fx-row-3"));
    // A task that adds a row, queued, not run.
    f.update(cx, |_, cx| {
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |f, cx| {
                f.rows = 4;
                cx.notify();
            });
        })
        .detach();
    });
    assert!(cx.hidden("fx-row-3"));
    cx.settle();
    assert!(cx.drawn("fx-row-3"));
}

/// What settle promises: the frame shows the state, whatever changed it
/// (a view that didn't notify, a cached view, a measure that needs a
/// second draw), and no task is left pending.
#[test]
fn settle_draws_the_state_and_leaves_nothing_pending() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    assert!(cx.drawn("fx-measured") && cx.drawn("fx-child-a"));
    // A cached view changed without a notify, where nothing else moved
    // (new bounds alone would draw it again): drawn again all the same.
    let child = cx.read(|cx| f.read(cx).child.clone());
    child.update(cx, |c, _| c.label = "fx-child-b");
    cx.settle();
    assert!(cx.drawn("fx-child-b") && cx.hidden("fx-child-a"));
    // No notify: nothing marks the window dirty.
    f.update(cx, |f, _| {
        f.rows = 5;
        f.measured = None;
    });
    cx.settle();
    assert!(cx.drawn("fx-row-4"));
    // Measured on the first draw, shown on the next.
    assert!(cx.drawn("fx-measured"));
    // The last draw's task ran.
    let (spawned, ran) = log(&f, cx, |l| (l.spawned, l.ran));
    assert!(spawned > 1);
    assert_eq!(ran, spawned);
}

#[test]
fn advance_moves_the_test_clock() {
    let mut app = app();
    let (_f, cx) = fixture(&mut app);
    cx.advance(LATE - Duration::from_millis(1));
    assert!(cx.hidden("fx-late"));
    cx.advance(Duration::from_millis(1));
    assert!(cx.drawn("fx-late"));
    assert!(cx.hidden("fx-later"));
    // A timer that changed the state without a notify: drawn all the same.
    assert!(cx.hidden("fx-quiet"));
    cx.advance(QUIET - LATE);
    assert!(cx.drawn("fx-quiet"));
}

#[test]
fn drawn_hidden_bounds_and_try_bounds() {
    let mut app = app();
    let (_f, cx) = fixture(&mut app);
    assert!(cx.drawn("fx-button") && !cx.hidden("fx-button"));
    assert!(cx.hidden("fx-tip") && !cx.drawn("fx-tip"));
    assert_eq!(cx.try_bounds("fx-tip"), None);
    assert_eq!(cx.try_bounds("fx-button"), Some(cx.bounds("fx-button")));
    // Under the button, a gap of 8.
    let send = cx.bounds("composer-send");
    assert_eq!(send.origin.y, px(32.));
}

#[test]
fn click() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    cx.click("fx-button");
    assert_eq!(
        log(&f, cx, |l| (l.clicks, l.right_clicks, l.double_clicks)),
        (1, 0, 0)
    );
    // At a point too.
    let p = cx.bounds("fx-button").center();
    cx.click(p);
    assert_eq!(log(&f, cx, |l| l.clicks), 2);
    // A miss clicks nothing.
    cx.click(point(px(700.), px(5.)));
    assert_eq!(log(&f, cx, |l| l.clicks), 2);
    // A change the click's task made without a notify: the frame shows it.
    cx.click("fx-quiet-button");
    assert!(cx.drawn("fx-quiet-mark"));
}

#[test]
fn right_click() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    cx.right_click("fx-button");
    assert_eq!(
        log(&f, cx, |l| (l.clicks, l.right_clicks, l.double_clicks)),
        (0, 1, 0)
    );
}

#[test]
fn double_click() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    cx.double_click("fx-button");
    assert_eq!(
        log(&f, cx, |l| (l.clicks, l.right_clicks, l.double_clicks)),
        (1, 0, 1)
    );
}

#[test]
fn hover() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    assert!(cx.hidden("fx-tip"));
    cx.hover("fx-hover");
    assert!(log(&f, cx, |l| l.hovered));
    assert!(cx.drawn("fx-tip"));
    // No button held: no drag, no click.
    assert_eq!(log(&f, cx, |l| (l.clicks, l.drag.len())), (0, 0));
    assert_eq!(log(&f, cx, |l| l.held.clone()), [false]);
    cx.hover(point(px(700.), px(590.)));
    assert!(!log(&f, cx, |l| l.hovered));
    assert!(cx.hidden("fx-tip"));
}

#[test]
fn type_in() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    cx.type_in("fx-input", "hello");
    assert_eq!(log(&f, cx, |l| l.typed.clone()), "hello");
    // The click focused it.
    assert!(cx.update(|window, cx| f.read(cx).input.is_focused(window)));
}

#[test]
fn press() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    cx.press("cmd-k");
    cx.press("alt-left b");
    assert_eq!(log(&f, cx, |l| l.keys.clone()), ["cmd-k", "alt-left", "b"]);
    // Root has the focus: nothing typed into the input.
    assert_eq!(log(&f, cx, |l| l.typed.clone()), "");
}

#[test]
fn drag() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    let from = cx.bounds("fx-handle").center();
    let to = cx.bounds("fx-target").center();
    cx.drag("fx-handle", "fx-target");
    let steps = log(&f, cx, |l| l.drag.clone());
    let kinds: Vec<_> = steps.iter().map(|s| s.0).collect();
    assert_eq!(kinds, ["down", "move", "move", "move", "move", "up"]);
    assert_eq!(steps[0].1, from);
    assert_eq!(steps[4].1, to);
    assert_eq!(steps[5].1, to);
    // The moves go there in even steps.
    let quarter = (to.y - from.y) * 0.25;
    assert_eq!(steps[1].1, point(from.x, from.y + quarter));
    assert!(!log(&f, cx, |l| l.dragging));
}

#[test]
fn pointer_steps() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    let from = cx.bounds("fx-handle").center();
    cx.pointer_down("fx-handle");
    assert!(log(&f, cx, |l| l.dragging));
    let mid = point(from.x + px(30.), from.y);
    cx.pointer_move(mid);
    // Held: the move is a drag step, and the drag goes on.
    assert_eq!(log(&f, cx, |l| l.held.clone()), [true]);
    assert_eq!(
        log(&f, cx, |l| l.drag.clone()),
        [("down", from), ("move", mid)]
    );
    assert!(log(&f, cx, |l| l.dragging));
    cx.pointer_up("fx-target");
    let end = cx.bounds("fx-target").center();
    assert_eq!(log(&f, cx, |l| l.drag.last().copied()), Some(("up", end)));
    assert!(!log(&f, cx, |l| l.dragging));
}

#[test]
fn wait_until_runs_the_test_clock_no_further_than_needed() {
    let mut app = app();
    let (_f, cx) = fixture(&mut app);
    assert!(cx.hidden("fx-late"));
    cx.wait_until("the late row", Duration::from_secs(1), |cx| {
        cx.drawn("fx-late")
    });
    assert!(cx.hidden("fx-later"), "stopped at the late row");
    // In steps of 16 ms: 32 of them, to 512 ms.
    let at = WAIT_STEP * 32;
    assert_eq!(at, Duration::from_millis(512));
    cx.advance(LATER - at - Duration::from_millis(1));
    assert!(cx.hidden("fx-later"));
    cx.advance(Duration::from_millis(1));
    assert!(cx.drawn("fx-later"));
    // An `Option` predicate's value comes back.
    let rows = cx.wait_until("three rows", Duration::from_millis(100), |cx| {
        let n = cx.count("fx-row-{n}");
        (n == 3).then_some(n)
    });
    assert_eq!(rows, 3);
}

/// Each step settles: a change made without a notify shows.
#[test]
fn wait_until_settles_each_step() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    f.update(cx, |f, _| f.rows = 5);
    cx.wait_until("the fifth row", Duration::from_millis(100), |cx| {
        cx.drawn("fx-row-4")
    });
    // A timer's change, no notify: drawn at the step it fired.
    cx.wait_until("the quiet row", QUIET + WAIT_STEP, |cx| {
        cx.drawn("fx-quiet")
    });
    assert!(cx.hidden("fx-later"));
}

#[test]
fn wait_until_panics_with_what_after_the_limit() {
    let mut app = app();
    let (_f, cx) = fixture(&mut app);
    let t0 = Instant::now();
    let msg = panic_of(|| {
        cx.wait_until("the later row", Duration::from_millis(1000), |cx| {
            cx.drawn("fx-later")
        })
    });
    assert_eq!(
        msg,
        "timed out after 1s (test clock) waiting for the later row"
    );
    // Test time, not wall time.
    assert!(t0.elapsed() < Duration::from_secs(10));
    // It ran the clock to its limit, short of 2 s.
    assert!(cx.drawn("fx-late") && cx.hidden("fx-later"));
}

#[test]
fn wait_until_real_waits_on_the_wall_clock() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    let flag = Arc::new(AtomicBool::new(false));
    let set = flag.clone();
    let t0 = Instant::now();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        set.store(true, Ordering::SeqCst);
    });
    cx.wait_until_real("the flag", Duration::from_secs(10), |_| {
        flag.load(Ordering::SeqCst)
    });
    assert!(t0.elapsed() >= Duration::from_millis(60));
    // The test clock stood still.
    assert!(cx.hidden("fx-late"));
    // Each check settles: a change made without a notify shows.
    f.update(cx, |f, _| f.rows = 5);
    cx.wait_until_real("the fifth row", Duration::from_millis(500), |cx| {
        cx.drawn("fx-row-4")
    });
    let t0 = Instant::now();
    let mut checks = 0;
    let msg = panic_of(|| {
        cx.wait_until_real("never", Duration::from_millis(80), |_| {
            checks += 1;
            false
        })
    });
    assert_eq!(msg, "timed out after 80ms waiting for never");
    assert!(t0.elapsed() >= Duration::from_millis(80));
    // A check every 20 ms, not a spin.
    assert!((2..=6).contains(&checks), "{checks} checks");
}

#[test]
fn a_missing_selector_panics_listing_what_is_drawn() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    f.update(cx, |f, cx| {
        f.rows = 7;
        cx.notify();
    });
    cx.settle();
    let msg = panic_of(|| cx.click("fx-nope"));
    // A `format!` selector's member, listed from its template.
    let seventh = format!("fx-row-{}", 6);
    assert!(msg.contains(&seventh), "{seventh} in {msg}");
    assert!(
        msg.starts_with("`fx-nope` isn't drawn. Drawn now ("),
        "{msg}"
    );
    // This file's selectors and the sources' (`composer-send`), as drawn.
    for sel in [
        "composer-send",
        "fx-button",
        "fx-row-2",
        "fx-one-0",
        "fx-target",
    ] {
        assert!(msg.contains(sel), "{sel} in {msg}");
    }
    assert!(!msg.contains("fx-tip"), "not drawn: {msg}");
    let msg = panic_of(|| {
        cx.bounds("fx-nope-{n}");
    });
    assert!(
        msg.starts_with("`fx-nope-{n}` has no member drawn. Drawn now ("),
        "{msg}"
    );
    // An alias names its native selector.
    let msg = panic_of(|| {
        cx.bounds("prompt-input");
    });
    assert!(
        msg.starts_with("`prompt-input` (the React id of `composer-input`) isn't drawn."),
        "{msg}"
    );
}

#[test]
fn an_ambiguous_family_panics_listing_its_members() {
    let mut app = app();
    let (_f, cx) = fixture(&mut app);
    let msg = panic_of(|| cx.click("fx-row-{n}"));
    assert_eq!(
        msg,
        "`fx-row-{n}` is ambiguous: 3 elements drawn (fx-row-0, fx-row-1, fx-row-2). \
         Name one, or ask for members()"
    );
    let msg = panic_of(|| {
        cx.drawn("fx-row-{n}");
    });
    assert!(msg.contains("is ambiguous"), "{msg}");
    assert_eq!(
        cx.members("fx-row-{n}"),
        ["fx-row-0", "fx-row-1", "fx-row-2"]
    );
    assert_eq!(cx.count("fx-row-{n}"), 3);
    // A family with one member drawn names it.
    assert_eq!(cx.members("fx-one-{n}"), ["fx-one-0"]);
    assert_eq!(cx.bounds("fx-one-{n}"), cx.bounds("fx-one-0"));
    // One selector's members: itself, when drawn.
    assert_eq!(cx.members("fx-button"), ["fx-button"]);
    assert_eq!(cx.count("fx-tip"), 0);
}

#[test]
fn a_react_test_id_drives_its_native_selector() {
    let mut app = app();
    let (f, cx) = fixture(&mut app);
    assert_eq!(cx.bounds("prompt-send"), cx.bounds("composer-send"));
    cx.click("prompt-send");
    assert_eq!(log(&f, cx, |l| (l.aliased, l.clicks)), (1, 0));
}
