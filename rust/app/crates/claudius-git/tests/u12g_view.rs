//! U12g / U12i on the Git page in a headless window (`TestAppContext`,
//! CoreText) over the fixture, under GPUI Kit's `Root` as the app's windows
//! are (the window's text selection and ⌘C live there): the three drag
//! handles resize and store their sizes when the TS does, until the
//! pointer's last button is up (U12g2), and are named separators, the busy icons spin (asking for frames only while shown),
//! the `/git/file` page's Refresh too, a drag over the console's output or
//! the read-only diff selects text that ⌘C copies, and Tab in the editor
//! types two spaces over the selection while the commit box's Tab leaves
//! it; the read-only diff's tabs stop where Chromium's do, and its lines
//! still select, a tab copying as a tab (U36c2q). macOS (CoreText).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claudius_a11y::{Role, probe};
use claudius_git::changes::{DiffMode, DiffSelection};
use claudius_git::console::ConsoleStatus;
use claudius_git::data::GitData;
use claudius_git::fixture::{Call, FixtureGitData};
use claudius_git::page::{GitPage, Scope};
use claudius_git::view::{GitEvent, GitScreen, Prefs};
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, CursorStyle, Entity, FocusHandle, InputEvent as _, KeyDownEvent,
    KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;
use gpui_kit::accesskit::Orientation;
use gpui_kit::base::TextSelection;

const WS: &str = "wks_3f2a9c81d0e4";
const LIST: &str = "components/git/ChangesList.tsx";
const VIEWER: &str = "components/git/DiffViewer.tsx";
const GONE: &str = "docs/old-notes.md";

type Store = Arc<Mutex<HashMap<String, String>>>;

struct Ui {
    screen: Entity<GitScreen>,
    data: FixtureGitData,
    store: Store,
    events: Arc<Mutex<Vec<GitEvent>>>,
    cx: VisualTestContext,
}

fn app() -> TestAppContext {
    let cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_git::view::bind(cx);
    });
    cx
}

fn scope() -> Scope {
    Scope {
        id: WS.into(),
        name: "claudius".into(),
        root_path: "/Users/demo/src/claudius".into(),
        commit_prefix: None,
    }
}

fn open(app: &mut TestAppContext) -> Ui {
    open_with(app, Store::default())
}

/// The page over the demo repo, its sizes read from (and written to)
/// `store`, as the shell's `set_git_data` wires its LocalStore.
fn open_with(app: &mut TestAppContext, store: Store) -> Ui {
    let data = FixtureGitData::demo();
    let git: Arc<dyn GitData> = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| GitScreen::new(git, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    let kept = store.clone();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    cx.update(|_, cx| {
        let read = store.lock().unwrap().clone();
        screen.update(cx, |s, _| s.load_prefs(|k| read.get(k).cloned()));
        cx.subscribe(&screen, move |_, ev: &GitEvent, _| {
            if let GitEvent::Store { key, value } = ev {
                kept.lock().unwrap().insert(key.clone(), value.clone());
            }
            sink.lock().unwrap().push(ev.clone());
        })
        .detach();
        screen.update(cx, |s, cx| s.sync(Some(scope()), ThemeName::Dark, cx));
    });
    let mut ui = Ui {
        screen,
        data,
        store,
        events,
        cx,
    };
    ui.settle();
    ui
}

/// The `/git/file` route's page (U31, `GitFileWindow`) for `path`.
fn open_file_page(app: &mut TestAppContext, path: &str) -> Ui {
    let data = FixtureGitData::demo();
    let git: Arc<dyn GitData> = Arc::new(data.clone());
    let path = path.to_owned();
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_window, cx| {
                cx.new(|cx| {
                    GitScreen::file_page(
                        git,
                        scope(),
                        &path,
                        Some(DiffMode::Worktree),
                        ThemeName::Dark,
                        Prefs::default(),
                        cx,
                    )
                })
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1280.), px(820.)));
    let mut ui = Ui {
        screen,
        data,
        store: Store::default(),
        events: Arc::default(),
        cx,
    };
    ui.settle();
    ui
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

impl Ui {
    fn settle(&mut self) {
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(leak(selector))
            .unwrap_or_else(|| panic!("{selector} isn't on screen"))
    }

    fn drawn(&mut self, selector: &str) -> bool {
        self.cx.debug_bounds(leak(selector)).is_some()
    }

    fn click(&mut self, selector: &str) {
        let at = self.bounds(selector).center();
        self.cx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    fn keys(&mut self, keystrokes: &str) {
        self.cx.simulate_keystrokes(keystrokes);
        self.settle();
    }

    /// A key's press and release: GPUI clicks the focused control on the
    /// release (Enter, Space), as a browser does a focused `<button>`.
    fn key(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn events(&self) -> Vec<GitEvent> {
        self.events.lock().unwrap().clone()
    }

    fn page<T>(&mut self, f: impl FnOnce(&GitPage) -> T) -> T {
        let screen = self.screen.clone();
        self.cx
            .read(|cx| f(screen.read(cx).page().expect("a mounted page")))
    }

    /// The page's state changed as `f` changes it (no requests).
    fn set(&mut self, f: impl FnOnce(&mut GitPage) + 'static) {
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| {
                s.act(
                    |p| {
                        f(p);
                        Vec::new()
                    },
                    cx,
                )
            })
        });
        self.settle();
    }

    fn stored(&self, key: &str) -> Option<String> {
        self.store.lock().unwrap().get(key).cloned()
    }

    fn press(&mut self, at: Point<Pixels>) {
        self.cx
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        self.settle();
    }

    fn move_held(&mut self, at: Point<Pixels>) {
        self.cx
            .simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        self.settle();
    }

    fn release(&mut self, at: Point<Pixels>) {
        self.cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        self.settle();
    }

    /// A press at `from`, a nudge past GPUI's 2 px drag threshold (that
    /// move starts the drag), then the pointer at `to`, still held.
    fn drag_to(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.press(from);
        let nudge = if to.y == from.y {
            point(from.x + px(3.), from.y)
        } else {
            point(from.x, from.y + px(3.))
        };
        self.move_held(nudge);
        self.move_held(to);
    }

    /// Past the kit's transient fades (the scrollbars' 2 s idle and 0.5 s
    /// exit), so that a draw asks for no frames of its own.
    fn quiet(&mut self) {
        self.cx
            .executor()
            .advance_clock(std::time::Duration::from_secs(3));
        self.settle();
        self.cx.update(|window, cx| window.simulate_next_frame(cx));
        self.settle();
    }

    /// How many frame callbacks one draw asks for (an animation asks for
    /// the next frame each time it's drawn): the earlier draws' requests
    /// are delivered first, then one full draw's are counted.
    fn frames_asked(&mut self) -> usize {
        let n = self.cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            window.simulate_next_frame(cx)
        });
        self.cx.run_until_parked();
        n
    }

    fn selected(&mut self) -> String {
        self.cx.update(TextSelection::selected_text)
    }

    fn clipboard(&mut self) -> Option<String> {
        self.cx.read_from_clipboard().and_then(|c| c.text())
    }

    fn drag_cursor(&mut self) -> Option<CursorStyle> {
        self.cx.update(|_, cx| cx.active_drag_cursor_style())
    }

    fn editor_text(&mut self) -> Option<String> {
        let screen = self.screen.clone();
        self.cx.read(|cx| screen.read(cx).editor_text(cx))
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    fn message(&mut self) -> String {
        self.page(|p| p.commit_box.message().to_owned())
    }

    fn probe(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't probed"))
    }

    /// Another workspace's page, then this one's again, in the same
    /// screen: each mount starts from the sizes the screen holds, as the TS
    /// page's next mount reads them back from `localStorage`.
    fn remount(&mut self) {
        let screen = self.screen.clone();
        let other = Scope {
            id: "wks_0b7d6e2a5c19".into(),
            name: "other".into(),
            root_path: "/Users/demo/src/other".into(),
            commit_prefix: None,
        };
        self.cx.update(|_, cx| {
            screen.update(cx, |s, cx| s.sync(Some(other), ThemeName::Dark, cx));
            screen.update(cx, |s, cx| s.sync(Some(scope()), ThemeName::Dark, cx));
        });
        self.settle();
    }

    /// The screen's `cx.notify()`s from now on: each one is GPUI drawing
    /// its window again (the harness's own draws refresh regardless).
    fn notes(&mut self) -> Rc<Cell<usize>> {
        let n = Rc::new(Cell::new(0));
        let counter = n.clone();
        let screen = self.screen.clone();
        self.cx.update(|_, cx| {
            cx.observe(&screen, move |_, _| counter.set(counter.get() + 1))
                .detach();
        });
        n
    }
}

fn row(mode: &str, path: &str) -> String {
    format!("change-row-{mode}-{path}")
}

fn h(b: Bounds<Pixels>) -> f32 {
    f32::from(b.size.height)
}

fn w(b: Bounds<Pixels>) -> f32 {
    f32::from(b.size.width)
}

// ---- U12g: the drag handles -------------------------------------------------

#[test]
fn the_default_panel_wraps_commit_and_push_onto_its_own_row() {
    let mut app = app();
    let mut ui = open(&mut app);
    // Chromium at 320 px: 16 padding + 15 hint + 12 gaps + 26.5 + 24.5.
    assert_eq!(h(ui.bounds("commit-footer")), 94.);
    let generate = ui.bounds("commit-generate");
    let commit = ui.bounds("commit-button");
    let push = ui.bounds("commit-and-push-button");
    // 320 px minus the aside border and px-3. Each row is end-aligned.
    assert_eq!(commit.right(), px(307.));
    assert_eq!(push.right(), commit.right());
    assert_eq!(generate.center().y, commit.center().y);
    // gap-1.5 on each side of the 1 px divider and between rows.
    assert_eq!(commit.left() - generate.right(), px(13.));
    assert_eq!(push.top() - generate.bottom(), px(6.));
}

#[test]
fn the_commit_box_strip_grows_the_message_and_stores_it_on_release() {
    // CommitBox.tsx:121-160: up grows the text area from its drawn height;
    // `claudius.git.commitBoxHeight` is written when the pointer comes up.
    let mut app = app();
    let mut ui = open(&mut app);
    assert_eq!(ui.page(|p| p.commit_box_height), None);
    let natural = h(ui.bounds("commit-message"));
    assert!(natural > 40., "three rows: {natural}");
    let strip = ui.bounds("commit-box-resizer");
    assert_eq!(h(strip), 6., "`h-1.5`");
    let from = strip.center();
    assert!(!ui.drawn("commit-box-resizer-held"));
    ui.drag_to(from, point(from.x, from.y - px(40.)));
    assert_eq!(ui.drag_cursor(), Some(CursorStyle::ResizeUpDown));
    // Lit while held (Chromium's `:hover` follows the pointer capture);
    // the other handles aren't.
    assert!(ui.drawn("commit-box-resizer-held"));
    assert!(!ui.drawn("git-panel-resizer-held"));
    let grown = f64::from(natural) + 40.;
    assert_eq!(ui.page(|p| p.commit_box_height), Some(grown));
    assert!((h(ui.bounds("commit-message")) - grown as f32).abs() < 0.5);
    assert_eq!(ui.stored("claudius.git.commitBoxHeight"), None, "not yet");
    ui.release(point(from.x, from.y - px(40.)));
    assert!(!ui.drawn("commit-box-resizer-held"));
    assert_eq!(
        ui.stored("claudius.git.commitBoxHeight"),
        Some(claudius_git::types::js_number(grown))
    );
    // The next mount starts from it.
    ui.remount();
    assert_eq!(ui.page(|p| p.commit_box_height), Some(grown));
    // Clamped at 600 up and 60 down, from the stored height now.
    let from = ui.bounds("commit-box-resizer").center();
    ui.drag_to(from, point(from.x, px(-2000.)));
    assert_eq!(ui.page(|p| p.commit_box_height), Some(600.));
    ui.release(point(from.x, px(-2000.)));
    let from = ui.bounds("commit-box-resizer").center();
    ui.drag_to(from, point(from.x, px(2000.)));
    assert_eq!(ui.page(|p| p.commit_box_height), Some(60.));
    assert!((h(ui.bounds("commit-message")) - 60.).abs() < 0.5);
    ui.release(point(from.x, px(2000.)));
    assert_eq!(ui.stored("claudius.git.commitBoxHeight"), Some("60".into()));
    // A new page reads it back.
    let mut app2 = self::app();
    let mut again = open_with(&mut app2, ui.store.clone());
    assert_eq!(again.page(|p| p.commit_box_height), Some(60.));
}

#[test]
fn the_console_strip_resizes_it_and_stores_every_change() {
    // GitConsole.tsx:109-126 + page.tsx:247-250: the height is stored as
    // it changes (the page's effect), clamped to 80..600.
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("git-console-toggle");
    assert_eq!(h(ui.bounds("git-console-open")), 200.);
    let from = ui.bounds("git-console-resizer").center();
    ui.drag_to(from, point(from.x, from.y - px(60.)));
    assert!(ui.drawn("git-console-resizer-held"));
    assert!(!ui.drawn("commit-box-resizer-held"));
    assert!(!ui.drawn("git-panel-resizer-held"));
    assert_eq!(ui.page(|p| p.console.height), 260.);
    assert_eq!(h(ui.bounds("git-console-open")), 260.);
    assert_eq!(
        ui.stored("claudius.git.consoleHeight"),
        Some("260".into()),
        "stored before the release"
    );
    // A move that changes no height writes nothing (the effect runs on a
    // change only).
    let writes = Rc::new(Cell::new(0));
    let counter = writes.clone();
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        cx.subscribe(&screen, move |_, ev: &GitEvent, _| {
            if matches!(ev, GitEvent::Store { key, .. } if key == "claudius.git.consoleHeight") {
                counter.set(counter.get() + 1);
            }
        })
        .detach();
    });
    ui.move_held(point(from.x + px(40.), from.y - px(60.)));
    assert_eq!(writes.get(), 0, "sideways");
    ui.move_held(point(from.x, px(2000.)));
    assert_eq!(writes.get(), 1);
    assert_eq!(ui.page(|p| p.console.height), 80.);
    assert_eq!(ui.stored("claudius.git.consoleHeight"), Some("80".into()));
    ui.move_held(point(from.x, px(-2000.)));
    assert_eq!(ui.page(|p| p.console.height), 600.);
    ui.release(point(from.x, px(-2000.)));
    assert!(!ui.drawn("git-console-resizer-held"));
    assert_eq!(ui.stored("claudius.git.consoleHeight"), Some("600".into()));
    // After the release the pointer moves nothing.
    ui.cx
        .simulate_mouse_move(point(from.x, px(400.)), None, Modifiers::none());
    ui.settle();
    assert_eq!(ui.page(|p| p.console.height), 600.);
    // The next mount starts from it (and its mount effect writes it back).
    ui.remount();
    assert_eq!(ui.page(|p| p.console.height), 600.);
    assert_eq!(ui.stored("claudius.git.consoleHeight"), Some("600".into()));
}

#[test]
fn the_panel_seam_resizes_the_changes_stores_on_release_and_resets_on_double_click() {
    // page.tsx:174-216: 320 by default, 200..720, stored on pointer up and
    // by the double click's reset; the 12 px target straddles the `w-1`.
    let mut app = app();
    let mut ui = open(&mut app);
    assert_eq!(w(ui.bounds("git-changes-panel")), 320.);
    let seam = ui.bounds("git-panel-resizer");
    assert_eq!(w(seam), 12.);
    let panel = ui.bounds("git-changes-panel");
    assert_eq!(seam.left(), panel.right() - px(4.), "over the panel's edge");
    assert_eq!(
        (seam.top(), seam.bottom()),
        (panel.top(), panel.bottom()),
        "the row's height (`inset-y-0`)"
    );
    // The diff starts past the seam's `w-1` band.
    assert_eq!(ui.bounds("git-diff-pane").left(), panel.right() + px(4.));
    // Grabbed inside the panel's last pixels, as the TS's `-left-1` span.
    let from = point(panel.right() - px(2.), seam.center().y);
    ui.drag_to(from, point(from.x + px(80.), from.y));
    assert_eq!(ui.drag_cursor(), Some(CursorStyle::ResizeColumn));
    assert!(ui.drawn("git-panel-resizer-held"));
    assert!(!ui.drawn("commit-box-resizer-held"));
    assert_eq!(ui.page(|p| p.panel_width), 400.);
    assert_eq!(w(ui.bounds("git-changes-panel")), 400.);
    assert_eq!(ui.stored("claudius.git.changesPanelWidth"), None);
    ui.release(point(from.x + px(80.), from.y));
    assert!(!ui.drawn("git-panel-resizer-held"));
    assert_eq!(
        ui.stored("claudius.git.changesPanelWidth"),
        Some("400".into())
    );
    ui.remount();
    assert_eq!(w(ui.bounds("git-changes-panel")), 400.);
    // Clamped both ways.
    let from = ui.bounds("git-panel-resizer").center();
    ui.drag_to(from, point(px(5000.), from.y));
    assert_eq!(ui.page(|p| p.panel_width), 720.);
    ui.move_held(point(px(-5000.), from.y));
    assert_eq!(ui.page(|p| p.panel_width), 200.);
    ui.release(point(px(-5000.), from.y));
    assert_eq!(
        ui.stored("claudius.git.changesPanelWidth"),
        Some("200".into())
    );
    // A double click: back to 320, stored.
    let at = ui.bounds("git-panel-resizer").center();
    for count in 1..=2 {
        ui.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: count,
            first_mouse: false,
        });
        ui.cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: count,
        });
    }
    ui.settle();
    assert_eq!(ui.page(|p| p.panel_width), 320.);
    assert_eq!(
        ui.stored("claudius.git.changesPanelWidth"),
        Some("320".into())
    );
    ui.remount();
    assert_eq!(ui.page(|p| p.panel_width), 320.);
}

#[test]
fn the_handles_redraw_the_page_as_they_are_held_and_let_go() {
    // GPUI draws a window again when a view in it notifies (the harness's
    // own draws refresh regardless): the press lights the handle and the
    // release puts it out. (The moves between are drawn by GPUI itself,
    // which redraws after every move of a drag.)
    let mut app = app();
    let mut ui = open(&mut app);
    let notes = ui.notes();
    let at = ui.bounds("commit-box-resizer").center();
    let seen = notes.get();
    ui.press(at);
    assert!(notes.get() > seen, "the press");
    ui.move_held(point(at.x, at.y - px(3.)));
    ui.move_held(point(at.x, at.y - px(20.)));
    let seen = notes.get();
    ui.release(point(at.x, at.y - px(20.)));
    assert!(notes.get() > seen, "the release");
    assert!(!ui.drawn("commit-box-resizer-held"));
}

// ---- U12g2: the pointer's last button ends a drag --------------------------
//
// Each handle captures the pointer (`onPointerDown` + `setPointerCapture`,
// page.tsx:190-194, CommitBox.tsx:137-146, GitConsole.tsx:110-114) and ends
// at `onPointerUp` / `onPointerCancel` (page.tsx:204-211, CommitBox.tsx
// :154-160, GitConsole.tsx:122-126), with no `e.button` test. Under the
// capture a second button's press and release are chorded `pointermove`s;
// `pointerup` comes with the last button up.

/// The three handles, as the tests below walk them.
#[derive(Clone, Copy, Debug)]
enum Handle {
    Panel,
    CommitBox,
    Console,
}

const HANDLES: [Handle; 3] = [Handle::Panel, Handle::CommitBox, Handle::Console];

impl Handle {
    fn id(self) -> &'static str {
        match self {
            Handle::Panel => "git-panel-resizer",
            Handle::CommitBox => "commit-box-resizer",
            Handle::Console => "git-console-resizer",
        }
    }

    fn held(self) -> String {
        format!("{}-held", self.id())
    }

    fn key(self) -> &'static str {
        match self {
            Handle::Panel => "claudius.git.changesPanelWidth",
            Handle::CommitBox => "claudius.git.commitBoxHeight",
            Handle::Console => "claudius.git.consoleHeight",
        }
    }

    /// `d` px from `from` the way that grows it: right for the seam, up
    /// for the strips.
    fn along(self, from: Point<Pixels>, d: f32) -> Point<Pixels> {
        match self {
            Handle::Panel => point(from.x + px(d), from.y),
            _ => point(from.x, from.y - px(d)),
        }
    }

    /// The size a drag from `start` reaches `d` px along, clamped.
    fn grown(self, start: f64, d: f64) -> f64 {
        use claudius_git::resize::{commit_box_drag, console_drag, panel_drag};
        match self {
            Handle::Panel => panel_drag(start, 0., d),
            Handle::CommitBox => commit_box_drag(start, 0., -d),
            Handle::Console => console_drag(start, 0., -d),
        }
    }

    /// Whether it's stored on the release (the console: on every change).
    fn stored_on_release(self) -> bool {
        !matches!(self, Handle::Console)
    }
}

/// The page with `h` on screen (the console opened for its strip) and the
/// size its drag starts from.
fn open_for(app: &mut TestAppContext, h: Handle) -> (Ui, f64) {
    let mut ui = open(app);
    let start = match h {
        Handle::Panel => ui.page(|p| p.panel_width),
        Handle::CommitBox => f64::from(self::h(ui.bounds("commit-message"))),
        Handle::Console => {
            ui.click("git-console-toggle");
            ui.page(|p| p.console.height)
        }
    };
    (ui, start)
}

impl Ui {
    fn down_with(&mut self, at: Point<Pixels>, button: MouseButton) {
        self.cx.simulate_mouse_down(at, button, Modifiers::none());
        self.settle();
    }

    fn up_with(&mut self, at: Point<Pixels>, button: MouseButton) {
        self.cx.simulate_mouse_up(at, button, Modifiers::none());
        self.settle();
    }

    fn move_with(&mut self, at: Point<Pixels>, button: Option<MouseButton>) {
        self.cx.simulate_mouse_move(at, button, Modifiers::none());
        self.settle();
    }

    /// `h`'s size now (the commit box's is `None` until a drag sets it).
    fn size_of(&mut self, h: Handle) -> Option<f64> {
        self.page(|p| match h {
            Handle::Panel => Some(p.panel_width),
            Handle::CommitBox => p.commit_box_height,
            Handle::Console => Some(p.console.height),
        })
    }

    /// How many times `key` has been stored since the page opened.
    fn stores(&self, key: &str) -> usize {
        self.events()
            .iter()
            .filter(|e| matches!(e, GitEvent::Store { key: k, .. } if k == key))
            .count()
    }
}

#[test]
fn a_second_buttons_press_and_release_keep_the_drag_until_the_first_is_up() {
    // Replaces U12g's `any_buttons_release_ends_the_drag_as_it_ends_gpuis`,
    // which asserted the old rule. A right or middle press and release
    // while the left is held are `pointermove`s: the drag goes on, nothing
    // is stored, and the left button's release is the `pointerup`.
    for h in HANDLES {
        for chord in [MouseButton::Right, MouseButton::Middle] {
            let mut app = app();
            let (mut ui, start) = open_for(&mut app, h);
            let what = format!("{h:?}, {chord:?}");
            let from = ui.bounds(h.id()).center();
            let stores = ui.stores(h.key());
            ui.down_with(from, MouseButton::Left);
            // Followed from the first move (`onPointerMove`), under GPUI's
            // 2 px drag threshold; no shield yet.
            ui.move_with(h.along(from, 1.), Some(MouseButton::Left));
            assert_eq!(ui.size_of(h), Some(h.grown(start, 1.)), "{what}");
            assert!(!ui.drawn("git-strip-shield"), "{what}");
            ui.move_with(h.along(from, 30.), Some(MouseButton::Left));
            assert_eq!(ui.size_of(h), Some(h.grown(start, 30.)), "{what}");
            assert!(ui.drawn("git-strip-shield"), "{what}");
            ui.down_with(h.along(from, 30.), chord);
            assert!(ui.drawn(&h.held()), "{what}: the chord's press");
            ui.up_with(h.along(from, 30.), chord);
            assert_eq!(ui.drag_cursor(), None, "{what}: GPUI cancelled its drag");
            assert!(ui.drawn(&h.held()), "{what}: still held");
            assert!(ui.drawn("git-strip-shield"), "{what}: the shield stays");
            let changes = if h.stored_on_release() { 0 } else { 2 };
            assert_eq!(ui.stores(h.key()) - stores, changes, "{what}: no store");
            ui.move_with(h.along(from, 70.), Some(MouseButton::Left));
            assert_eq!(
                ui.size_of(h),
                Some(h.grown(start, 70.)),
                "{what}: still followed"
            );
            ui.up_with(h.along(from, 70.), MouseButton::Left);
            assert!(!ui.drawn(&h.held()), "{what}: let go");
            assert!(!ui.drawn("git-strip-shield"), "{what}");
            assert_eq!(
                ui.stored(h.key()),
                Some(claudius_git::types::js_number(h.grown(start, 70.))),
                "{what}"
            );
            assert_eq!(
                ui.stores(h.key()) - stores,
                if h.stored_on_release() { 1 } else { 3 },
                "{what}: stored once, at the release (the console at each change)"
            );
            ui.move_with(h.along(from, 100.), Some(MouseButton::Left));
            assert_eq!(ui.size_of(h), Some(h.grown(start, 70.)), "{what}");
        }
    }
}

#[test]
fn the_last_button_up_ends_the_drag_whichever_it_is() {
    // Left down, right down, left up: the pointer still has a button down
    // (`buttons` 2), so that's a `pointermove`; the right's release is the
    // `pointerup`.
    for h in HANDLES {
        let mut app = app();
        let (mut ui, start) = open_for(&mut app, h);
        let from = ui.bounds(h.id()).center();
        let stores = ui.stores(h.key());
        ui.down_with(from, MouseButton::Left);
        ui.move_with(h.along(from, 30.), Some(MouseButton::Left));
        ui.down_with(h.along(from, 30.), MouseButton::Right);
        ui.up_with(h.along(from, 30.), MouseButton::Left);
        assert!(ui.drawn(&h.held()), "{h:?}: the right button is down");
        if h.stored_on_release() {
            assert_eq!(ui.stores(h.key()), stores, "{h:?}");
        }
        ui.move_with(h.along(from, 60.), Some(MouseButton::Right));
        assert_eq!(ui.size_of(h), Some(h.grown(start, 60.)), "{h:?}");
        ui.up_with(h.along(from, 60.), MouseButton::Right);
        assert!(!ui.drawn(&h.held()), "{h:?}");
        assert_eq!(
            ui.stored(h.key()),
            Some(claudius_git::types::js_number(h.grown(start, 60.))),
            "{h:?}"
        );
        if h.stored_on_release() {
            assert_eq!(ui.stores(h.key()) - stores, 1, "{h:?}");
        }
        // A chord pressed on the handle itself, before any move, is no new
        // drag: the middle button's release goes on to the left's.
        let from = ui.bounds(h.id()).center();
        let start = ui.size_of(h).expect("dragged above");
        ui.down_with(from, MouseButton::Left);
        ui.down_with(from, MouseButton::Middle);
        ui.up_with(from, MouseButton::Middle);
        assert!(ui.drawn(&h.held()), "{h:?}: the left button is down");
        ui.move_with(h.along(from, 20.), Some(MouseButton::Left));
        assert_eq!(ui.size_of(h), Some(h.grown(start, 20.)), "{h:?}");
        ui.up_with(h.along(from, 20.), MouseButton::Left);
        assert!(!ui.drawn(&h.held()), "{h:?}");
    }
}

#[test]
fn a_middle_press_drags_a_handle_and_a_right_press_starts_none() {
    // No `e.button` test in the TS: a middle press captures the pointer
    // and drags. A right press opens the window's context menu there
    // (Electron, context-menu.ts:281-339), which takes the gesture; the
    // native handles have none, and the press starts nothing.
    for h in HANDLES {
        let mut app = app();
        let (mut ui, start) = open_for(&mut app, h);
        let from = ui.bounds(h.id()).center();
        let stores = ui.stores(h.key());
        let notes = ui.notes();
        ui.down_with(from, MouseButton::Middle);
        assert!(ui.drawn(&h.held()), "{h:?}");
        // GPUI's drag takes the left button only: the shield from the press.
        assert!(ui.drawn("git-strip-shield"), "{h:?}");
        let seen = notes.get();
        ui.move_with(h.along(from, 1.), Some(MouseButton::Middle));
        assert_eq!(ui.size_of(h), Some(h.grown(start, 1.)), "{h:?}");
        // With no GPUI drag on, GPUI draws a move only when the page asks.
        assert!(notes.get() > seen, "{h:?}: drawn");
        ui.move_with(h.along(from, 40.), Some(MouseButton::Middle));
        assert_eq!(ui.size_of(h), Some(h.grown(start, 40.)), "{h:?}");
        ui.up_with(h.along(from, 40.), MouseButton::Middle);
        assert!(!ui.drawn(&h.held()), "{h:?}");
        assert!(!ui.drawn("git-strip-shield"), "{h:?}");
        assert_eq!(
            ui.stored(h.key()),
            Some(claudius_git::types::js_number(h.grown(start, 40.))),
            "{h:?}"
        );
        if h.stored_on_release() {
            assert_eq!(ui.stores(h.key()) - stores, 1, "{h:?}");
        }
        // A right press on the handle: no hold, no resize, no store.
        let from = ui.bounds(h.id()).center();
        let (size, stores) = (ui.size_of(h), ui.stores(h.key()));
        ui.down_with(from, MouseButton::Right);
        assert!(!ui.drawn(&h.held()), "{h:?}");
        ui.move_with(h.along(from, 30.), Some(MouseButton::Right));
        assert_eq!(ui.size_of(h), size, "{h:?}");
        ui.up_with(h.along(from, 30.), MouseButton::Right);
        assert_eq!(ui.stores(h.key()), stores, "{h:?}");
    }
}

#[test]
fn a_move_with_no_button_down_ends_a_hold_whose_release_never_came() {
    // A native menu's tracking can take the release (gpui-macos
    // `synthetic_drag`): the next move with no button down is where the
    // `pointerup` would have been. It resizes nothing itself.
    for h in HANDLES {
        let mut app = app();
        let (mut ui, start) = open_for(&mut app, h);
        let from = ui.bounds(h.id()).center();
        ui.down_with(from, MouseButton::Left);
        ui.move_with(h.along(from, 30.), Some(MouseButton::Left));
        ui.move_with(h.along(from, 50.), None);
        assert!(!ui.drawn(&h.held()), "{h:?}");
        assert!(!ui.drawn("git-strip-shield"), "{h:?}");
        assert_eq!(ui.size_of(h), Some(h.grown(start, 30.)), "{h:?}");
        assert_eq!(
            ui.stored(h.key()),
            Some(claudius_git::types::js_number(h.grown(start, 30.))),
            "{h:?}"
        );
    }
}

#[test]
fn the_held_handle_takes_every_press_in_the_window() {
    // Chromium sends the captured pointer's button changes to the handle,
    // so nothing under the pointer reacts to them; the shield, over the
    // whole window, does that here.
    let mut app = app();
    let mut ui = open(&mut app);
    let list = row("worktree", LIST);
    // Over the row's path, clear of its actions at the panel's 200 px.
    let target = point(px(80.), ui.bounds(&list).center().y);
    assert_ne!(
        ui.page(|p| p.selected.as_ref().map(|s| s.path.clone())),
        Some(LIST.to_owned())
    );
    let selected = ui.page(|p| p.selected.clone());
    // The seam held and dragged to x = 80 (the panel at its 200 px).
    let seam = ui.bounds("git-panel-resizer").center();
    ui.down_with(seam, MouseButton::Left);
    ui.move_with(point(seam.x - px(3.), seam.y), Some(MouseButton::Left));
    ui.move_with(target, Some(MouseButton::Left));
    assert_eq!(ui.page(|p| p.panel_width), 200.);
    assert!(ui.bounds(&list).contains(&target));
    assert_eq!(
        ui.bounds("git-strip-shield"),
        Bounds::new(point(px(0.), px(0.)), size(px(1440.), px(900.)))
    );
    // A right press over a row opens no row menu (ChangesList's
    // `onContextMenu`), with GPUI's drag on and after that release ended it.
    for _ in 0..2 {
        ui.down_with(target, MouseButton::Right);
        assert!(ui.page(|p| p.menu.is_none()));
        ui.up_with(target, MouseButton::Right);
        assert!(ui.drawn("git-panel-resizer-held"));
    }
    ui.up_with(target, MouseButton::Left);
    assert!(!ui.drawn("git-panel-resizer-held"));
    // A middle hold: a left click over the row is a chord, not a click.
    let seam = ui.bounds("git-panel-resizer").center();
    ui.down_with(seam, MouseButton::Middle);
    ui.move_with(target, Some(MouseButton::Middle));
    ui.down_with(target, MouseButton::Left);
    ui.up_with(target, MouseButton::Left);
    assert_eq!(ui.page(|p| p.selected.clone()), selected);
    assert!(ui.drawn("git-panel-resizer-held"));
    ui.up_with(target, MouseButton::Middle);
    assert!(!ui.drawn("git-panel-resizer-held"));
    assert!(!ui.drawn("git-strip-shield"));
    // Nothing held: the same presses reach the row.
    ui.down_with(target, MouseButton::Left);
    ui.up_with(target, MouseButton::Left);
    assert_eq!(
        ui.page(|p| p.selected.as_ref().map(|s| s.path.clone())),
        Some(LIST.to_owned())
    );
    ui.down_with(target, MouseButton::Right);
    assert!(ui.page(|p| p.menu.is_some()));
}

#[test]
fn a_click_on_a_handle_ends_with_its_release_frames_or_none_between() {
    // The window's listeners are there on every frame: a press and its
    // release with no frame between (a trackpad's tap sends both at once;
    // the harness draws after each update, so both go in one) end the hold.
    let mut app = app();
    let mut ui = open(&mut app);
    let at = ui.bounds("commit-box-resizer").center();
    ui.cx.update(|window, cx| {
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    ui.settle();
    assert!(!ui.drawn("commit-box-resizer-held"));
    // The seam's double click with a frame after each event, as the app
    // draws them: no shield over a press that hasn't moved, so the second
    // release lands on the seam (`onDoubleClick`, page.tsx:212-217).
    let from = ui.bounds("git-panel-resizer").center();
    ui.down_with(from, MouseButton::Left);
    ui.move_with(point(from.x + px(80.), from.y), Some(MouseButton::Left));
    ui.up_with(point(from.x + px(80.), from.y), MouseButton::Left);
    assert_eq!(ui.page(|p| p.panel_width), 400.);
    let at = ui.bounds("git-panel-resizer").center();
    for count in 1..=2 {
        ui.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: count,
            first_mouse: false,
        });
        ui.settle();
        assert!(ui.drawn("git-panel-resizer-held"));
        assert!(!ui.drawn("git-strip-shield"));
        ui.cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: count,
        });
        ui.settle();
    }
    assert!(!ui.drawn("git-panel-resizer-held"));
    assert_eq!(ui.page(|p| p.panel_width), 320.);
    assert_eq!(
        ui.stored("claudius.git.changesPanelWidth"),
        Some("320".into())
    );
}

#[test]
fn a_stored_width_and_height_size_the_next_page() {
    let store = Store::default();
    store
        .lock()
        .unwrap()
        .insert("claudius.git.changesPanelWidth".into(), "999".into());
    store
        .lock()
        .unwrap()
        .insert("claudius.git.commitBoxHeight".into(), "150".into());
    let mut app = app();
    let mut ui = open_with(&mut app, store);
    assert_eq!(w(ui.bounds("git-changes-panel")), 720.);
    assert!((h(ui.bounds("commit-message")) - 150.).abs() < 0.5);
    // The `/git/file` page's write re-reads the store into the mounted
    // page (claudius-app's `git_file.rs`), as the page's next mount would.
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| {
        screen.update(cx, |s, _| {
            s.load_prefs(|k| match k {
                "claudius.git.changesPanelWidth" => Some("480".into()),
                "claudius.git.commitBoxHeight" => Some("90".into()),
                _ => None,
            })
        })
    });
    ui.settle();
    assert_eq!(w(ui.bounds("git-changes-panel")), 480.);
    assert!((h(ui.bounds("commit-message")) - 90.).abs() < 0.5);
}

#[test]
fn the_three_handles_are_named_separators_and_no_tab_stops() {
    // `role="separator"` with `aria-orientation` and `aria-label`, no
    // `tabIndex` (page.tsx:1858-1862, CommitBox.tsx:351-354,
    // GitConsole.tsx:267-270).
    probe::enable();
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("git-console-toggle");
    for (id, name, orientation) in [
        (
            "git-panel-resizer",
            "Resize changes panel",
            Orientation::Vertical,
        ),
        (
            "commit-box-resizer",
            "Resize commit box",
            Orientation::Horizontal,
        ),
        (
            "git-console-resizer",
            "Resize console",
            Orientation::Horizontal,
        ),
    ] {
        let s = ui.probe(id);
        assert_eq!(s.role(), Some(Role::Splitter), "{id}");
        assert_eq!(s.name(), Some(name), "{id}");
        assert_eq!(s.node().orientation(), Some(orientation), "{id}");
        assert!(!s.focusable(), "{id} is no tab stop");
        assert!(s.in_tree(), "{id}");
    }
}

// ---- U12g: the busy icons ---------------------------------------------------

#[test]
fn the_busy_icons_show_while_busy_and_ask_for_no_frames() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.quiet();
    assert_eq!(ui.frames_asked(), 0, "an idle page asks for no frames");
    assert!(!ui.drawn("git-refresh-spinner"));
    // statusLoading: the header's and the list's Refresh (page.tsx:1782,
    // ChangesList.tsx:491). They turn without a draw (GF836).
    ui.set(|p| p.status_loading = true);
    assert!(ui.drawn("git-refresh-spinner"));
    assert!(ui.drawn("changes-refresh-spinner"));
    assert_eq!(ui.frames_asked(), 0);
    ui.set(|p| p.status_loading = false);
    assert!(!ui.drawn("git-refresh-spinner"));
    assert!(!ui.drawn("changes-refresh-spinner"));
    // Cancelling (CommitBox.tsx:492).
    ui.set(|p| p.commit_box.cancelling = true);
    assert!(ui.drawn("commit-and-push-spinner"));
    assert_eq!(ui.frames_asked(), 0);
    // `infinite`: still turning past its first second.
    ui.cx.executor().advance_clock(Duration::from_millis(1500));
    ui.settle();
    assert!(ui.drawn("commit-and-push-spinner"));
    assert_eq!(ui.frames_asked(), 0, "past a turn");
    ui.set(|p| p.commit_box.cancelling = false);
    assert!(!ui.drawn("commit-and-push-spinner"));
    assert_eq!(ui.frames_asked(), 0);
    // Generate's pulse (:427) moves on the window's clock, without a draw.
    ui.set(|p| p.commit_box.generating = true);
    assert!(ui.drawn("commit-generate-pulse"));
    assert_eq!(ui.frames_asked(), 0);
    let notes = ui.notes();
    ui.cx.executor().advance_clock(Duration::from_millis(40));
    ui.cx.run_until_parked();
    assert_eq!(notes.get(), 0, "the pulse draws nothing");
    ui.set(|p| p.commit_box.generating = false);
    assert!(!ui.drawn("commit-generate-pulse"));
    // The console prompt while a command runs (GitConsole.tsx:448).
    ui.click("git-console-toggle");
    ui.quiet();
    ui.set(|p| p.console.prompt.running = true);
    assert!(ui.drawn("git-console-prompt-spinner"));
    assert_eq!(ui.frames_asked(), 0);
    ui.set(|p| p.console.prompt.running = false);
    assert!(!ui.drawn("git-console-prompt-spinner"));
    assert_eq!(ui.frames_asked(), 0);
    // The branch popover's Refresh while the list loads (BranchSwitcher.tsx:487).
    ui.click("branch-switcher-button");
    ui.set(|p| p.branches.loading = true);
    assert!(ui.drawn("branch-switcher-refresh-spinner"));
    ui.set(|p| p.branches.loading = false);
    assert!(!ui.drawn("branch-switcher-refresh-spinner"));
}

#[test]
fn the_file_pages_refresh_spins_while_its_status_loads() {
    // GitFileWindow.tsx:69 (`loading && "animate-spin"`): the `/git/file`
    // route's page (U31) and the pop-out window draw it.
    let mut app = app();
    let mut ui = open_file_page(&mut app, VIEWER);
    ui.quiet();
    assert!(ui.drawn("git-window-refresh"));
    assert!(!ui.drawn("git-window-refresh-spinner"));
    assert_eq!(ui.frames_asked(), 0);
    ui.set(|p| p.status_loading = true);
    assert!(ui.drawn("git-window-refresh-spinner"));
    assert_eq!(ui.frames_asked(), 0);
    ui.set(|p| p.status_loading = false);
    assert!(!ui.drawn("git-window-refresh-spinner"));
    assert_eq!(ui.frames_asked(), 0);
}

#[test]
fn reduce_motion_holds_the_spinners_still() {
    // Under `App::reduce_motion` they are drawn, and still (the app sets the flag from the OS and the user's
    // `prefersReducedMotion`).
    let mut app = app();
    let mut ui = open(&mut app);
    ui.quiet();
    ui.cx.update(|_, cx| cx.set_reduce_motion(true));
    ui.set(|p| p.status_loading = true);
    assert!(ui.drawn("git-refresh-spinner"));
    assert_eq!(ui.frames_asked(), 0);
}

#[test]
fn the_editors_save_and_old_side_spin_while_they_load() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.put_file(LIST, "alpha\nbeta\n");
    ui.data.put_shown(LIST, "", "alpha\n");
    ui.click(&row("worktree", LIST));
    assert!(ui.drawn("git-file-editor"));
    // The page's frame requests stop with the editor idle and unfocused.
    ui.set(|p| p.editor.as_mut().unwrap().saving = true);
    assert!(ui.drawn("git-file-editor-save-spinner"));
    ui.set(|p| {
        let e = p.editor.as_mut().unwrap();
        e.saving = false;
        e.old_loading = true;
    });
    assert!(!ui.drawn("git-file-editor-save-spinner"));
    assert!(ui.drawn("git-file-editor-old-spinner"));
    ui.set(|p| p.editor.as_mut().unwrap().old_loading = false);
    assert!(!ui.drawn("git-file-editor-old-spinner"));
}

// ---- U12i: selectable text --------------------------------------------------

#[test]
fn a_drag_over_the_console_output_selects_it_and_cmd_c_copies() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.click("git-console-toggle");
    ui.set(|p| {
        p.console
            .push("git status -sb", ConsoleStatus::Ok, "## main\n M a.ts");
        p.console
            .push("git log -1", ConsoleStatus::Ok, "commit abc\nAuthor: x");
    });
    let first = ui.bounds("git-console-output-0");
    let second = ui.bounds("git-console-output-1");
    // From the first output's first glyph to past the second's last line.
    let from = point(first.left() + px(1.), first.top() + px(4.));
    let to = point(second.right() - px(1.), second.bottom() - px(3.));
    ui.press(from);
    ui.move_held(to);
    ui.release(to);
    let picked = ui.selected();
    // The second entry's whole line comes along: its time, its cwd and
    // its command, each a run of its own.
    let (time, cwd) = ui.page(|p| {
        let e = &p.console.entries[1];
        (
            claudius_git::console::format_time(e.timestamp),
            e.cwd.clone().expect("the workspace root"),
        )
    });
    assert_eq!(
        picked,
        format!("## main\n M a.ts\n{time}:\n[{cwd}]\ngit log -1\ncommit abc\nAuthor: x")
    );
    ui.keys("cmd-c");
    assert_eq!(ui.clipboard(), Some(picked));
    // A double click takes a word of the output.
    let at = point(first.left() + px(20.), first.top() + px(4.));
    ui.cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    ui.cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    ui.settle();
    assert_eq!(ui.selected(), "main");
}

#[test]
fn a_drag_over_the_read_only_diff_selects_its_lines_without_the_gutters() {
    // DiffViewer.tsx:101-108: the line numbers and the `+` / `−` column are
    // `select-none`; the text cell selects, the lines in their order (six,
    // so that an order the runs don't carry shows: the window's selection
    // holds them in a hash map).
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.put_diff(
        GONE,
        DiffMode::Worktree,
        "@@ -1,6 +0,0 @@\n-first old line\n-second\n-third\n-fourth\n-fifth\n-sixth old line\n",
    );
    ui.click(&row("worktree", GONE));
    assert!(ui.drawn("diff-rows"));
    let a = ui.bounds("diff-text-1");
    let b = ui.bounds("diff-text-6");
    let from = point(a.left() + px(9.), a.center().y);
    let to = point(b.right() - px(2.), b.center().y);
    ui.press(from);
    ui.move_held(to);
    ui.release(to);
    let lines = "first old line\nsecond\nthird\nfourth\nfifth\nsixth old line";
    assert_eq!(ui.selected(), lines);
    ui.keys("cmd-c");
    assert_eq!(ui.clipboard().as_deref(), Some(lines));
}

#[test]
fn a_drag_from_the_diff_into_the_console_selects_in_reading_order() {
    // The console sits after the diff in the document: a drag from a diff
    // line down into the console's output takes the rest of that line,
    // then the console's entry up to the pointer.
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.put_diff(
        GONE,
        DiffMode::Worktree,
        "@@ -1,2 +0,0 @@\n-first old line\n-second old line\n",
    );
    ui.click(&row("worktree", GONE));
    ui.click("git-console-toggle");
    ui.set(|p| {
        p.console
            .push("git status -sb", ConsoleStatus::Ok, "## main")
    });
    let a = ui.bounds("diff-text-2");
    let out = ui.bounds("git-console-output-0");
    // From the diff's last line to the output's end.
    let from = point(a.left() + px(9.), a.center().y);
    let to = point(out.right() - px(1.), out.center().y);
    ui.press(from);
    ui.move_held(to);
    ui.release(to);
    let picked = ui.selected();
    assert!(picked.starts_with("second old line\n"), "{picked:?}");
    assert!(picked.ends_with("git status -sb\n## main"), "{picked:?}");
    assert!(!picked.contains("first"), "{picked:?}");
}

// ---- U36c2q: the diff's tabs at Chromium's stops ---------------------------

/// `pre_wrap_text_golden.json`'s `call_pre` cases (headless Chromium, a
/// `white-space: pre` box in Geist Mono 12px, the diff's `font-mono
/// text-[12px]`): `(line, its width)` for each line of case `name`.
fn chromium_lines(name: &str) -> Vec<(String, f32)> {
    let golden: serde_json::Value = serde_json::from_str(include_str!(
        "../../claudius-gpui-theme/tests/fixtures/pre_wrap_text_golden.json"
    ))
    .unwrap();
    let case = golden["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["site"] == "call_pre" && c["name"] == name)
        .unwrap_or_else(|| panic!("no call_pre case {name}"));
    assert_eq!(case["family"], "Geist Mono");
    assert_eq!(case["font_px"], 12);
    assert_eq!(case["white_space"], "pre");
    let text = case["text"].as_str().unwrap();
    case["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let (start, end) = (
                l["start"].as_u64().unwrap() as usize,
                l["end"].as_u64().unwrap() as usize,
            );
            let line = text[start..end].trim_end_matches('\n').to_owned();
            let x = l["x"].as_array().unwrap();
            (line.clone(), x[line.len()].as_f64().unwrap() as f32)
        })
        .collect()
}

/// The read-only diff showing `lines` as context rows (after the hunk's).
fn diff_of(lines: &[&str]) -> Ui {
    let mut app = app();
    let mut ui = open(&mut app);
    let body: String = lines.iter().map(|l| format!(" {l}\n")).collect();
    let n = lines.len();
    ui.data.put_diff(
        GONE,
        DiffMode::Worktree,
        &format!("@@ -1,{n} +1,{n} @@\n{body}"),
    );
    ui.click(&row("worktree", GONE));
    assert!(ui.drawn("diff-rows"));
    ui
}

#[test]
fn a_tab_in_the_read_only_diff_stops_where_chromium_s_does() {
    // DiffViewer.tsx:105: `<td className="whitespace-pre px-2">`, no
    // `tab-size`: a tab goes to the next of eight 7.2 px spaces from the
    // cell's start (57.6 px), not to CoreText's next 28 px, so each line
    // is as wide as Chromium lays it out: three tabs, two tabs after a
    // stop (the first goes a whole stop on), a tab late in a long line, and
    // lines without one. The cell is the text and its `px-2`.
    let mut want = Vec::new();
    for name in [
        "pre_wrap_tabs_set_at_8_columns",
        "pre_wrap_two_tabs_after_a_stop",
        "pre_wrap_a_wrapped_line_s_tab_sets_the_next_wrap",
    ] {
        want.extend(chromium_lines(name));
    }
    assert_eq!(want.iter().filter(|(l, _)| l.contains('\t')).count(), 3);
    let lines: Vec<&str> = want.iter().map(|(l, _)| l.as_str()).collect();
    let mut ui = diff_of(&lines);
    for (i, (line, chromium)) in want.iter().enumerate() {
        // Row 0 is the hunk's.
        let cell = ui.bounds(&format!("diff-text-{}", i + 1));
        let text = w(cell) - 16.;
        assert!(
            (text - chromium).abs() < 1.,
            "{line:?}: {text} px wide, Chromium {chromium}"
        );
        assert_eq!(h(cell), 20., "{line:?} on one line");
    }
}

#[test]
fn a_diff_line_wider_than_the_pane_stays_whole() {
    // `whitespace-pre`: the line never wraps, the table grows past the
    // pane and the pane scrolls it sideways (`overflow-auto`).
    let long = format!("{}\tend", "x".repeat(200));
    let mut ui = diff_of(&[&long]);
    let rows = ui.bounds("diff-rows");
    let cell = ui.bounds("diff-text-1");
    assert_eq!(h(cell), 20., "one line");
    // 200 × 7.2 = 1440 is a stop: the tab goes a whole one on.
    let text = w(cell) - 16.;
    assert!((text - (1497.6 + 3. * 7.2)).abs() < 1., "{text}");
    assert!(cell.right() > rows.right(), "{cell:?} in {rows:?}");
}

#[test]
fn a_drag_over_a_diff_line_with_tabs_selects_and_copies_its_tabs() {
    let line = "ab\tcdef\tgh\tij klmnop qrstu vwxyz";
    let mut ui = diff_of(&["first", line]);
    let cell = ui.bounds("diff-text-2");
    let from = point(cell.left() + px(9.), cell.center().y);
    let to = point(cell.right() - px(9.), cell.center().y);
    ui.press(from);
    ui.move_held(to);
    ui.release(to);
    assert_eq!(ui.selected(), line);
    ui.keys("cmd-c");
    assert_eq!(ui.clipboard().as_deref(), Some(line));
    // From the first line into the second: a line break between them.
    let first = ui.bounds("diff-text-1");
    ui.press(point(first.left() + px(9.), first.center().y));
    ui.move_held(to);
    ui.release(to);
    assert_eq!(ui.selected(), format!("first\n{line}"));
}

#[test]
fn a_double_click_after_a_tab_takes_the_word_drawn_there() {
    // Each word where Chromium draws it: "klmnop" starts three columns past
    // the third tab's stop (172.8 px), where CoreText's stops would have
    // drawn "qrstu".
    let line = "ab\tcdef\tgh\tij klmnop qrstu vwxyz";
    let mut ui = diff_of(&[line]);
    let cell = ui.bounds("diff-text-1");
    let y = cell.center().y;
    for (x, word) in [
        (7.2, "ab"),
        (57.6 + 14.4, "cdef"),
        (115.2 + 7.2, "gh"),
        (172.8 + 7.2, "ij"),
        (172.8 + 3. * 7.2 + 21.6, "klmnop"),
        (172.8 + 10. * 7.2 + 18., "qrstu"),
    ] {
        let at = point(cell.left() + px(8. + x), y);
        for clicks in [1, 2] {
            ui.cx.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count: clicks,
                first_mouse: false,
            });
            ui.cx.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count: clicks,
            });
        }
        ui.settle();
        assert_eq!(ui.selected(), word, "at {x}");
    }
}

// ---- U12i: the editor's Tab -------------------------------------------------

#[test]
fn tab_in_the_editor_types_two_spaces_over_the_selection() {
    // FileEditor.tsx:679-686: `draft.slice(0, selectionStart) + "  " +
    // draft.slice(selectionEnd)`, the caret after the two spaces; not
    // gpui-base's indent (every selected line) or its tab stops.
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.put_file(LIST, "alpha\nbeta\ngamma\n");
    ui.data.put_shown(LIST, "", "alpha\n");
    ui.click(&row("worktree", LIST));
    ui.click("git-file-editor-textarea");
    // A selection over two lines ("pha\nbe") becomes two spaces.
    ui.keys("cmd-up right right shift-down");
    ui.keys("tab");
    assert_eq!(ui.editor_text().as_deref(), Some("al  ta\ngamma\n"));
    assert_eq!(
        ui.page(|p| p.editor.as_ref().unwrap().draft.clone()),
        "al  ta\ngamma\n"
    );
    assert!(ui.page(|p| p.editor.as_ref().unwrap().dirty()));
    // The caret sits after them: typing goes there.
    ui.cx.simulate_input("X");
    ui.settle();
    assert_eq!(ui.editor_text().as_deref(), Some("al  Xta\ngamma\n"));
    // No selection: two spaces at the caret, on an odd column too (a tab
    // stop would be one space away).
    ui.keys("cmd-up right");
    ui.keys("tab");
    assert_eq!(ui.editor_text().as_deref(), Some("a  l  Xta\ngamma\n"));
    ui.keys("cmd-down");
    ui.keys("tab");
    assert_eq!(ui.editor_text().as_deref(), Some("a  l  Xta\ngamma\n  "));
    ui.keys("tab");
    assert_eq!(ui.editor_text().as_deref(), Some("a  l  Xta\ngamma\n    "));
    // A non-ASCII selection keeps the bytes around it.
    ui.keys("cmd-a");
    ui.cx.simulate_input("\u{e9}\u{2192}x");
    ui.settle();
    ui.keys("cmd-up right shift-right");
    ui.keys("tab");
    assert_eq!(ui.editor_text().as_deref(), Some("\u{e9}  x"));
    // Shift+Tab types nothing (no outdent of the line's indent): the
    // browser moves the focus back out of the field.
    ui.keys("cmd-up tab");
    assert_eq!(ui.editor_text().as_deref(), Some("  \u{e9}  x"));
    let field = ui.focused();
    ui.keys("shift-tab");
    assert_eq!(ui.editor_text().as_deref(), Some("  \u{e9}  x"));
    assert_ne!(ui.focused(), field, "Shift+Tab left the field");
    // Backwards: Tab from there comes straight back.
    ui.keys("tab");
    assert_eq!(ui.focused(), field, "Tab came back");
    assert_eq!(ui.editor_text().as_deref(), Some("  \u{e9}  x"));
}

#[test]
fn tab_in_a_read_only_file_types_nothing_and_leaves() {
    // FileEditor.tsx:677: `if (readOnly) return;` before the Tab, so the
    // browser's Tab moves the focus on.
    let mut app = app();
    let mut ui = open(&mut app);
    let mut latin = claudius_git::fixture::file_payload(VIEWER, "caf\u{e9}\n");
    latin.encoding = Some("latin1".into());
    latin.editable = Some(false);
    latin.read_only_reason = Some("Saving isn't supported for Latin-1 files.".into());
    ui.data.put_file_payload(latin);
    ui.click(&row("worktree", VIEWER));
    assert!(ui.page(|p| p.editor.as_ref().unwrap().read_only()));
    ui.click("git-file-editor-textarea");
    ui.keys("cmd-up");
    let field = ui.focused();
    assert!(field.is_some());
    ui.keys("tab");
    assert_eq!(ui.editor_text().as_deref(), Some("caf\u{e9}\n"));
    assert_ne!(ui.focused(), field, "Tab left the field");
}

/// The Split view of `LIST`, writable and not edited: the old side lost
/// "beta" and the editable side gained "gamma", so each side's minimap has
/// a marker (line 2) beside its field.
fn split_with_marks(app: &mut TestAppContext) -> Ui {
    let mut ui = open(app);
    ui.data.put_file(LIST, "alpha\ngamma\n");
    ui.data.put_shown(LIST, "", "alpha\nbeta\n");
    ui.data.put_diff(
        LIST,
        DiffMode::Worktree,
        "@@ -1,2 +1,2 @@\n alpha\n-beta\n+gamma\n",
    );
    ui.click(&row("worktree", LIST));
    assert!(ui.drawn("git-file-editor-old-minimap-line-2"));
    assert!(ui.drawn("git-file-editor-minimap-line-2"));
    ui
}

/// The Split view of `VIEWER` as a Latin-1 file, which can't be saved
/// (FileEditor.tsx:677 `if (readOnly) return;`): Tab leaves the editable
/// side too, so the whole lap can be walked. Each minimap has a marker.
fn split_read_only(app: &mut TestAppContext) -> Ui {
    let mut ui = open(app);
    let mut latin = claudius_git::fixture::file_payload(VIEWER, "caf\u{e9}\nnew\n");
    latin.encoding = Some("latin1".into());
    latin.editable = Some(false);
    latin.read_only_reason = Some("Saving isn't supported for Latin-1 files.".into());
    ui.data.put_file_payload(latin);
    ui.data.put_shown(VIEWER, "", "caf\u{e9}\nold\n");
    ui.data.put_diff(
        VIEWER,
        DiffMode::Worktree,
        "@@ -1,2 +1,2 @@\n caf\u{e9}\n-old\n+new\n",
    );
    ui.click(&row("worktree", VIEWER));
    assert!(ui.page(|p| p.editor.as_ref().unwrap().read_only()));
    assert!(ui.drawn("git-file-editor-old-minimap-line-2"));
    assert!(ui.drawn("git-file-editor-minimap-line-2"));
    ui
}

impl Ui {
    /// The focus a click on one side's editor gives it.
    fn field(&mut self, side: &str) -> FocusHandle {
        self.click(side);
        self.focused()
            .unwrap_or_else(|| panic!("a click on {side} focused nothing"))
    }

    /// The focus after `key`.
    fn step(&mut self, key: &str) -> FocusHandle {
        self.keys(key);
        self.focused()
            .unwrap_or_else(|| panic!("{key} left nothing focused"))
    }

    fn clear_events(&mut self) {
        self.events.lock().unwrap().clear();
    }

    fn old_text(&mut self) -> Option<String> {
        let screen = self.screen.clone();
        self.cx.read(|cx| screen.read(cx).old_text(cx))
    }
}

#[test]
fn tab_on_the_old_side_leaves_it() {
    // The Split old side is a `<textarea readOnly>` with no key handler
    // (FileEditor.tsx:797-808). The browser's Tab goes straight on to the
    // editable `<textarea>`: the old minimap and its markers between them
    // (:1063-1122, a `<div role="presentation">` and `<div title>`s, no
    // `tabIndex`) are no stops (U12i1). Shift+Tab goes back to "Open in
    // new window" (page.tsx:1890): Discard and Save (FileEditor.tsx:
    // 735-759) are disabled while nothing is edited.
    let mut app = app();
    let mut ui = split_with_marks(&mut app);
    let new = ui.field("git-file-editor-textarea");
    let old = ui.field("git-file-editor-readonly");
    assert_ne!(old, new);
    assert_eq!(ui.step("tab"), new, "Tab: the editable side");
    assert_eq!(ui.editor_text().as_deref(), Some("alpha\ngamma\n"));
    assert_eq!(ui.step("shift-tab"), old, "Shift+Tab: the old side");
    let open = ui.step("shift-tab");
    assert_ne!(open, old);
    ui.clear_events();
    ui.key("enter");
    assert_eq!(
        ui.events(),
        vec![GitEvent::OpenInWindow(DiffSelection::new(
            LIST,
            DiffMode::Worktree
        ))],
        "Shift+Tab from the old side: Open in new window"
    );
    assert_eq!(ui.step("tab"), old, "and Tab from it, the old side");
    assert_eq!(ui.old_text().as_deref(), Some("alpha\nbeta\n"));
}

#[test]
fn tab_walks_the_split_view_in_the_ts_dom_order() {
    // The TS's stops, in DOM order: the layout tabs Unified and Split
    // (GitFileView.tsx:182-222; no mode tabs for a change on one side),
    // "Open in new window" (page.tsx:1890), Discard and Save
    // (FileEditor.tsx:735-759, disabled here), the old side's `<textarea
    // readOnly>` (:797-808), the editable side's (:818-832), then the
    // closed console's toggle (GitConsole.tsx:233). No minimap or marker
    // (:1063-1122) is one.
    let mut app = app();
    let mut ui = split_read_only(&mut app);
    let new = ui.field("git-file-editor-textarea");
    let old = ui.field("git-file-editor-readonly");
    let open = ui.step("shift-tab");
    let split = ui.step("shift-tab");
    let unified = ui.step("shift-tab");
    let forth: Vec<FocusHandle> = (0..5).map(|_| ui.step("tab")).collect();
    let console = forth[4].clone();
    assert_eq!(
        forth,
        vec![
            split.clone(),
            open.clone(),
            old.clone(),
            new.clone(),
            console.clone()
        ],
        "Tab from Unified retraces Shift+Tab's steps, on to the console"
    );
    let lap = [unified, split, open, old.clone(), new.clone(), console];
    for (i, stop) in lap.iter().enumerate() {
        assert!(!lap[i + 1..].contains(stop), "stop {i} comes once");
    }
    assert_eq!(ui.step("shift-tab"), new);
    assert_eq!(ui.step("shift-tab"), old);

    // What each stop is, pressed in a page of its own.
    let mut app = self::app();
    let mut ui = split_read_only(&mut app);
    ui.click("git-file-editor-readonly");
    ui.keys("shift-tab");
    ui.clear_events();
    ui.key("enter");
    assert_eq!(
        ui.events(),
        vec![GitEvent::OpenInWindow(DiffSelection::new(
            VIEWER,
            DiffMode::Worktree
        ))],
        "one back: Open in new window"
    );
    ui.keys("shift-tab shift-tab");
    ui.key("space");
    assert!(!ui.page(|p| p.split_mode), "three back: Unified");
    assert!(!ui.drawn("git-file-editor-readonly"));
    ui.keys("tab");
    ui.key("space");
    assert!(ui.page(|p| p.split_mode), "two back: Split");
    assert!(ui.drawn("git-file-editor-readonly"));
    assert!(!ui.page(|p| p.console.open));
    ui.click("git-file-editor-readonly");
    ui.keys("tab tab");
    ui.key("enter");
    assert!(ui.page(|p| p.console.open), "two on: the console's toggle");
}

#[test]
fn an_edit_puts_discard_and_save_before_the_old_side() {
    // FileEditor.tsx:735-759: once the draft differs, Discard and Save are
    // enabled, so Shift+Tab from the old side reaches Save, then Discard,
    // then "Open in new window"; Tab comes back the same way.
    let edited = |app: &mut TestAppContext| {
        let mut ui = split_with_marks(app);
        ui.click("git-file-editor-textarea");
        ui.keys("cmd-down");
        ui.cx.simulate_input("x");
        ui.settle();
        assert!(ui.page(|p| p.editor.as_ref().unwrap().dirty()));
        ui
    };
    let mut app = app();
    let mut ui = edited(&mut app);
    let old = ui.field("git-file-editor-readonly");
    let save = ui.step("shift-tab");
    let discard = ui.step("shift-tab");
    let open = ui.step("shift-tab");
    assert_eq!(ui.step("tab"), discard);
    assert_eq!(ui.step("tab"), save);
    assert_eq!(ui.step("tab"), old);
    assert!(save != discard && discard != open && open != old && save != old);

    let mut app = self::app();
    let mut ui = edited(&mut app);
    ui.click("git-file-editor-readonly");
    ui.keys("shift-tab");
    ui.data.clear_calls();
    ui.key("enter");
    assert_eq!(
        ui.data.actions(),
        vec![Call::SaveFile {
            path: LIST.into(),
            text: "alpha\ngamma\nx".into(),
        }],
        "one back: Save"
    );

    let mut app = self::app();
    let mut ui = edited(&mut app);
    ui.click("git-file-editor-readonly");
    ui.keys("shift-tab shift-tab");
    ui.key("enter");
    assert_eq!(
        ui.editor_text().as_deref(),
        Some("alpha\ngamma\n"),
        "two back: Discard edits"
    );
    // Nothing to save or discard now: the old side's Shift+Tab is "Open
    // in new window" again.
    ui.click("git-file-editor-readonly");
    ui.keys("shift-tab");
    ui.clear_events();
    ui.key("enter");
    assert_eq!(
        ui.events(),
        vec![GitEvent::OpenInWindow(DiffSelection::new(
            LIST,
            DiffMode::Worktree
        ))]
    );
}

#[test]
fn the_file_pages_split_view_has_no_stop_between_its_sides() {
    // U31: `GitFileWindow` (GitFileWindow.tsx:91-97) draws the same
    // `GitFileView` and `FileEditor`, without "Open in new window": from
    // the old side Tab reaches the editable side, and two Shift+Tabs
    // Unified.
    let mut app = app();
    let mut ui = open_file_page(&mut app, VIEWER);
    let screen = ui.screen.clone();
    let marked = ui.cx.read(|cx| {
        let s = screen.read(cx);
        (
            s.old_minimap_markers().map(<[usize]>::len),
            s.editor_minimap_markers().map(<[usize]>::len),
        )
    });
    assert!(matches!(marked, (Some(1..), Some(1..))), "{marked:?}");
    assert!(!ui.drawn("diff-open-window"));
    let new = ui.field("git-file-editor-textarea");
    let old = ui.field("git-file-editor-readonly");
    assert_eq!(ui.step("tab"), new, "Tab: the editable side");
    assert_eq!(ui.step("shift-tab"), old, "Shift+Tab: the old side");
    ui.keys("shift-tab shift-tab");
    ui.key("space");
    assert!(!ui.drawn("git-file-editor-readonly"), "two back: Unified");
}

#[test]
fn the_commit_boxs_tab_leaves_it_while_the_editors_types() {
    // U22k5 (`tab_leaves`): a browser's Tab leaves the commit box's
    // `<textarea>` (CommitBox.tsx:374); FileEditor's types (U12i). Both
    // fields on one page.
    let mut app = app();
    let mut ui = open(&mut app);
    ui.data.put_file(LIST, "alpha\n");
    ui.data.put_shown(LIST, "", "alpha\n");
    ui.click(&row("worktree", LIST));
    ui.click("commit-message");
    let in_box = ui.focused();
    ui.cx.simulate_input("x");
    ui.settle();
    assert_eq!(ui.message(), "x");
    ui.keys("tab");
    assert_ne!(ui.focused(), in_box, "Tab left the box");
    assert_eq!(ui.message(), "x", "and typed nothing in it");
    ui.click("git-file-editor-textarea");
    ui.keys("cmd-up tab");
    assert_eq!(ui.editor_text().as_deref(), Some("  alpha\n"));
    assert_eq!(ui.message(), "x");
}

#[test]
fn a_chord_from_outside_cannot_start_a_resize() {
    for h in HANDLES {
        let mut app = app();
        let (mut ui, start) = open_for(&mut app, h);
        let at = ui.bounds(h.id()).center();
        let away = h.along(at, 40.);
        ui.down_with(away, MouseButton::Left);
        ui.move_with(at, Some(MouseButton::Left));
        ui.down_with(at, MouseButton::Middle);
        assert!(!ui.drawn(&h.held()));
        ui.move_with(away, Some(MouseButton::Middle));
        ui.up_with(away, MouseButton::Middle);
        ui.up_with(away, MouseButton::Left);
        assert_eq!(ui.size_of(h).unwrap_or(start), start);
        ui.down_with(at, MouseButton::Middle);
        assert!(ui.drawn(&h.held()));
        ui.up_with(at, MouseButton::Middle);
    }
}

#[test]
fn captured_second_release_resets_even_outside_the_panel_seam() {
    let mut app = app();
    let (mut ui, _) = open_for(&mut app, Handle::Panel);
    let at = ui.bounds("git-panel-resizer").center();
    ui.down_with(at, MouseButton::Left);
    ui.up_with(at, MouseButton::Left);
    ui.cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    let outside = point(at.x + px(50.), px(-10.));
    ui.move_with(outside, Some(MouseButton::Left));
    assert_eq!(ui.page(|p| p.panel_width), 370.);
    ui.cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: outside,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    ui.settle();
    assert_eq!(ui.page(|p| p.panel_width), 320.);
    assert_eq!(ui.stored(Handle::Panel.key()), Some("320".into()));
}

/// GF941: with 20,000 lines shown a redraw builds those near the view, as
/// wide and as high as if all were there.
#[test]
fn a_long_diff_builds_the_lines_near_the_view() {
    let wide = 15_000;
    let mut lines = numbered(20_000);
    lines[wide - 1] = format!("line {}", "x".repeat(300));
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut ui = diff_of(&lines);
    ui.click("diff-show-all");
    let before = claudius_a11y::rows::built();
    for _ in 0..10 {
        ui.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    let built = (claudius_a11y::rows::built() - before) / 10;
    eprintln!("20,000 lines: {built} rows a draw");
    assert!(built < 300, "{built}");
    assert!(!ui.drawn("diff-text-1000"));
    // The ends are as far apart as with all between, and the widest line
    // keeps the room to scroll sideways.
    let gap = ui.bounds("diff-text-20000").top() - ui.bounds("diff-text-1").top();
    assert_eq!(gap, px(19_999. * 20.));
    assert!(w(ui.bounds(&format!("diff-text-{wide}"))) > 300. * 7.);
}

fn numbered(n: usize) -> Vec<String> {
    (1..=n).map(|i| format!("line {i}")).collect()
}

/// GF941: a selection that goes past the lines near the view copies every
/// line.
#[test]
fn a_selection_over_lines_out_of_view_copies_them_all() {
    let lines = numbered(1_500);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut ui = diff_of(&lines);
    assert!(!ui.drawn("diff-text-700"), "not all are built");
    let area = ui.bounds("diff-rows");
    let first = ui.bounds("diff-text-1");
    let wheel = |ui: &mut Ui, y: f32| {
        ui.cx.simulate_event(gpui::ScrollEvent {
            position: area.center(),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-y))),
            ..Default::default()
        });
        ui.settle();
    };
    ui.press(point(first.left() + px(9.), first.center().y));
    ui.move_held(point(first.left() + px(60.), first.center().y + px(40.)));
    wheel(&mut ui, 20_000.);
    let last = ui.bounds("diff-text-1005");
    assert!(area.contains(&last.center()), "{last:?}");
    let to = point(last.right() - px(2.), last.center().y);
    ui.move_held(to);
    ui.release(to);
    let picked = ui.selected();
    assert_eq!(picked.lines().count(), 1_005);
    assert_eq!(picked, lines[..1_005].join("\n"));
    // Scrolled out of view, it still copies whole.
    wheel(&mut ui, 100_000.);
    ui.keys("cmd-c");
    assert_eq!(ui.clipboard(), Some(picked));
}
