//! The changes list holds its place while the page reads the status again
//! (GF633): a file another process adds or removes above the rows on
//! screen, and the error line over the list, leave the row under the
//! pointer there, so a click acts on the row the user saw. At its very top
//! the list stays there, as in the browser. Each refresh is drawn by the
//! app alone (no forced frame), and nothing moves the pointer in between.
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_git::data::StageOp;
use claudius_git::fixture::{Call, FixtureGitData};
use claudius_git::page::{Scope, Then};
use claudius_git::types::GitFileChange;
use claudius_git::view::GitScreen;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, MouseButton, Pixels, Point, ScrollDelta, ScrollEvent,
    TestAppContext, TestDispatcher, VisualTestContext, WindowOptions, point, px, size,
};
use gpui_apple::AppleTextSystem;

struct Ui {
    screen: Entity<GitScreen>,
    data: FixtureGitData,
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

fn path(i: usize) -> String {
    format!("src/f{i:02}.rs")
}

/// The page over 70 changed files, `src/f00.rs` first.
fn open(app: &mut TestAppContext) -> Ui {
    let data = FixtureGitData::demo();
    let mut status = data.repo().status;
    status.files = (0..70)
        .map(|i| GitFileChange::new(&path(i), " ", "M"))
        .collect();
    data.set_status(status);
    let git = Arc::new(data.clone());
    let (handle, screen) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| GitScreen::new(git, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1440.), px(900.)));
    cx.update(|_, cx| {
        let scope = Scope {
            id: "wks_3f2a9c81d0e4".into(),
            name: "claudius".into(),
            root_path: "/Users/demo/src/claudius".into(),
            commit_prefix: None,
        };
        screen.update(cx, |s, cx| s.sync(Some(scope), ThemeName::Dark, cx));
    });
    cx.run_until_parked();
    Ui { screen, data, cx }
}

impl Ui {
    fn at(&mut self, selector: &str) -> Option<Point<Pixels>> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s).map(|b| b.center())
    }

    fn revert(&mut self, path: &str) -> Point<Pixels> {
        self.at(&format!("changes-revert-worktree-{path}"))
            .unwrap_or_else(|| panic!("{path} isn't drawn"))
    }

    fn row(&mut self, path: &str) -> Pixels {
        self.at(&format!("change-row-worktree-{path}"))
            .unwrap_or_else(|| panic!("{path} isn't drawn"))
            .y
    }

    /// The wheel over the list, `y` px down.
    fn wheel(&mut self, y: f32) {
        let scroll = self.cx.read(|cx| {
            let s = self.screen.read(cx);
            s.changes_scroll().bounds()
        });
        self.cx.simulate_event(ScrollEvent {
            position: scroll.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-y))),
            ..Default::default()
        });
        self.cx.run_until_parked();
    }

    fn scrolled(&mut self) -> f32 {
        self.cx.read(|cx| {
            let s = self.screen.read(cx);
            -f32::from(s.changes_scroll().offset().y)
        })
    }

    /// The path of the first row the list shows, whole or cut.
    fn first(&mut self) -> usize {
        let top = self
            .cx
            .read(|cx| self.screen.read(cx).changes_scroll().bounds().top());
        (0..70)
            .find(|i| {
                let s: &'static str =
                    Box::leak(format!("change-row-worktree-{}", path(*i)).into_boxed_str());
                self.cx.debug_bounds(s).is_some_and(|b| b.bottom() > top)
            })
            .expect("a row on screen")
    }

    fn files(&self, f: impl FnOnce(&mut Vec<GitFileChange>)) {
        let mut status = self.data.repo().status;
        f(&mut status.files);
        self.data.set_status(status);
    }

    /// The page's own timer reads the status again.
    fn poll(&mut self) {
        self.data.clear_calls();
        self.cx
            .executor()
            .advance_clock(Duration::from_millis(4_100));
        self.cx.run_until_parked();
        assert!(self.data.calls().contains(&Call::Status), "it polled");
    }

    fn click(&mut self, at: Point<Pixels>) {
        self.data.clear_calls();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    /// The question (GF634) names the row that was seen.
    #[track_caller]
    fn asked_to_revert(&self, path: &str) {
        let then = self.cx.read(|cx| {
            let page = self.screen.read(cx).page().unwrap();
            page.question.as_ref().map(|q| q.then.clone())
        });
        assert_eq!(then, Some(Then::Rollback(path.to_owned())));
    }

    fn reverted(&self) -> Vec<Vec<String>> {
        self.data
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Stage {
                    paths,
                    op: StageOp::Discard,
                } => Some(paths),
                _ => None,
            })
            .collect()
    }
}

fn added(path: &str) -> GitFileChange {
    GitFileChange::new(path, " ", "M")
}

#[test]
fn a_file_added_above_leaves_the_rows_and_a_click_acts_on_the_one_seen() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.wheel(500.);
    assert_eq!(ui.scrolled(), 500.);
    let seen = path(ui.first() + 6);
    let aimed = ui.revert(&seen);
    ui.files(|f| f.insert(0, added("src/a.rs")));
    ui.poll();
    assert!(ui.scrolled() > 510., "scrolled by the new row's height");
    assert_eq!(ui.revert(&seen), aimed, "the same row in the same place");
    ui.click(aimed);
    ui.asked_to_revert(&seen);
}

#[test]
fn a_file_removed_above_leaves_the_rows_and_a_click_acts_on_the_one_seen() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.wheel(500.);
    let seen = path(ui.first() + 6);
    let aimed = ui.revert(&seen);
    ui.files(|f| {
        f.drain(2..4);
    });
    ui.poll();
    assert_eq!(ui.revert(&seen), aimed, "the same row in the same place");
    ui.click(aimed);
    ui.asked_to_revert(&seen);
}

#[test]
fn the_first_row_shown_going_away_too_leaves_the_next_one() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.wheel(500.);
    let first = ui.first();
    let next = path(first + 1);
    let at = ui.row(&next);
    ui.files(|f| {
        f.remove(first);
        f.insert(0, added("src/a.rs"));
        f.insert(0, added("src/b.rs"));
    });
    ui.poll();
    assert_eq!(ui.row(&next), at);
}

#[test]
fn the_error_line_coming_and_going_leaves_the_rows() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.wheel(500.);
    let seen = path(ui.first() + 6);
    let aimed = ui.revert(&seen);
    ui.data.fail("status", "fatal: unable to read the index");
    ui.poll();
    assert!(ui.at("git-banner").is_some(), "the error line shows");
    assert_eq!(ui.revert(&seen), aimed, "the same row in the same place");
    ui.data.heal("status");
    ui.cx.executor().advance_clock(Duration::from_secs(60));
    ui.cx.run_until_parked();
    assert!(ui.at("git-banner").is_none(), "the error line is gone");
    assert_eq!(ui.scrolled(), 500.);
    assert_eq!(ui.revert(&seen), aimed);
    ui.click(aimed);
    ui.asked_to_revert(&seen);
}

#[test]
fn at_the_very_top_the_list_stays_at_the_top() {
    let mut app = app();
    let mut ui = open(&mut app);
    let first = ui.row(&path(0));
    ui.files(|f| f.insert(0, added("src/a.rs")));
    ui.poll();
    assert_eq!(ui.scrolled(), 0.);
    assert_eq!(ui.row("src/a.rs"), first, "the new file shows, as in TS");
}

#[test]
fn a_press_on_one_row_released_on_another_reverts_nothing() {
    let mut app = app();
    let mut ui = open(&mut app);
    // At the top, where the rows do move.
    let aimed = ui.revert(&path(5));
    ui.cx
        .simulate_mouse_down(aimed, MouseButton::Left, Modifiers::none());
    ui.files(|f| f.insert(0, added("src/a.rs")));
    ui.poll();
    assert_eq!(ui.revert(&path(4)), aimed, "another row is there now");
    ui.data.clear_calls();
    ui.cx
        .simulate_mouse_up(aimed, MouseButton::Left, Modifiers::none());
    ui.cx.run_until_parked();
    assert_eq!(ui.reverted(), Vec::<Vec<String>>::new());
}

#[test]
fn a_refresh_that_changes_nothing_keeps_the_offset() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.wheel(137.5);
    ui.poll();
    assert_eq!(ui.scrolled(), 137.5);
}
