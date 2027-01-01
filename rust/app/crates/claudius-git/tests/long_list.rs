//! Ten thousand changed files (GF881): a draw builds the rows in and near
//! the view, and no tree; the list scrolls, holds its place, and answers the
//! arrows, Tab and the folder ticks as one built whole. macOS (the CoreText
//! text system).

#![cfg(target_os = "macos")]

use std::sync::Arc;
use std::time::Duration;

use claudius_git::changes::{DiffMode, DiffSelection, times_grouped};
use claudius_git::fixture::FixtureGitData;
use claudius_git::page::{GitPage, Scope};
use claudius_git::types::GitFileChange;
use claudius_git::view::GitScreen;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Bounds, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, Pixels,
    ScrollDelta, ScrollEvent, TestAppContext, TestDispatcher, VisualTestContext, WindowOptions,
    point, px, size,
};
use gpui_apple::AppleTextSystem;

const FILES: usize = 10_000;
/// More rows than three views hold.
const NEAR: usize = 200;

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

/// Folders `d00` to `d99` of a hundred files each.
fn path(i: usize) -> String {
    format!("d{:02}/f{:02}.rs", i / 100, i % 100)
}

fn files(n: usize) -> Vec<GitFileChange> {
    (0..n)
        .map(|i| GitFileChange::new(&path(i), " ", "M"))
        .collect()
}

fn open(app: &mut TestAppContext, n: usize) -> Ui {
    let data = FixtureGitData::demo();
    let mut status = data.repo().status;
    status.files = files(n);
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
    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        let s: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(s)
    }

    fn row(&mut self, i: usize) -> Option<Bounds<Pixels>> {
        self.bounds(&format!("change-row-worktree-{}", path(i)))
    }

    fn view(&mut self) -> Bounds<Pixels> {
        self.cx
            .read(|cx| self.screen.read(cx).changes_scroll().bounds())
    }

    fn shown(&mut self, i: usize) -> bool {
        let view = self.view();
        self.row(i)
            .is_some_and(|b| b.top() >= view.top() && b.bottom() <= view.bottom())
    }

    fn wheel(&mut self, y: f32) {
        let position = self.view().center();
        self.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-y))),
            ..Default::default()
        });
        self.cx.run_until_parked();
    }

    fn page<R>(&mut self, f: impl FnOnce(&GitPage) -> R) -> R {
        self.cx.read(|cx| f(self.screen.read(cx).page().unwrap()))
    }

    fn click(&mut self, selector: &str) {
        let at = self.bounds(selector).expect(selector).center();
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    fn select(&mut self, i: usize) {
        let to = DiffSelection::new(&path(i), DiffMode::Worktree);
        self.screen.update(&mut self.cx, |s, cx| {
            s.act(|p| p.select_change(Some(to)), cx);
        });
        self.cx.run_until_parked();
    }

    fn selected(&mut self) -> String {
        self.page(|p| p.selected.clone().unwrap().path)
    }

    /// Ten redraws, as of ten caret blinks: the rows built in one, and how
    /// often the files were grouped.
    fn redraws(&mut self) -> (usize, usize) {
        let before = (claudius_a11y::rows::built(), times_grouped());
        for _ in 0..10 {
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        let built = claudius_a11y::rows::built() - before.0;
        (built / 10, times_grouped() - before.1)
    }
}

#[test]
fn a_redraw_builds_the_rows_near_the_view_and_no_tree() {
    let mut app = app();
    let mut ui = open(&mut app, FILES);
    let (built, grouped) = ui.redraws();
    eprintln!("{FILES} files: {built} rows a draw, grouped {grouped} times in 10");
    assert!(built < NEAR, "{built}");
    assert_eq!(grouped, 0);
    ui.click("changes-view-options");
    ui.click("changes-group-by-directory");
    ui.wheel(50_000.);
    let (built, grouped) = ui.redraws();
    assert!(built < NEAR, "{built}");
    assert_eq!(grouped, 0);
}

#[test]
fn the_list_is_as_high_as_one_built_whole_and_scrolls_to_its_end() {
    let mut app = app();
    let mut ui = open(&mut app, 199);
    let gap = ui.row(150).unwrap().top() - ui.row(3).unwrap().top();
    assert_eq!(gap, px(147. * 20.), "a row is 20 px high");
    drop(ui);
    let mut app = self::app();
    let mut ui = open(&mut app, FILES);
    let list = ui.bounds("changes-list").unwrap();
    let first = ui.row(0).unwrap();
    assert_eq!(
        list.bottom() - first.top(),
        px(FILES as f32 * 20. + 1.),
        "with the line under the group"
    );
    for (by, near) in [(40_000., 2_000), (60_000., 5_000), (1e7, FILES - 1)] {
        ui.wheel(by);
        assert!(ui.shown(near), "{near}");
        // Nothing in view is an empty box.
        let view = ui.view();
        let mut y = view.top() + px(1.);
        while y < view.bottom() {
            let at = ((y - ui.bounds("changes-list").unwrap().top()) / px(1.)) as usize;
            let i = at.saturating_sub(f32::from(first.top() - list.top()) as usize) / 20;
            assert!(ui.row(i.min(FILES - 1)).is_some(), "{i} isn't drawn");
            y += px(20.);
        }
    }
}

#[test]
fn a_file_added_above_leaves_the_rows() {
    let mut app = app();
    let mut ui = open(&mut app, FILES);
    ui.wheel(100_000.);
    let seen = (0..FILES).find(|i| ui.shown(*i)).unwrap() + 5;
    let at = ui.row(seen).unwrap();
    let mut status = ui.data.repo().status;
    let more = (0..300).map(|i| GitFileChange::new(&format!("a/{i}.rs"), " ", "M"));
    status.files.splice(0..0, more);
    ui.data.set_status(status);
    ui.cx.executor().advance_clock(Duration::from_millis(4_100));
    ui.cx.run_until_parked();
    assert_eq!(ui.row(seen), Some(at), "the same row in the same place");
}

#[test]
fn the_arrows_walk_to_rows_that_arent_built() {
    let mut app = app();
    let mut ui = open(&mut app, FILES);
    ui.select(7_000);
    assert!(ui.row(7_000).is_none(), "far from the view");
    ui.cx.simulate_keystrokes("down");
    ui.cx.run_until_parked();
    assert_eq!(ui.selected(), path(7_001));
    assert!(ui.shown(7_001));
    ui.cx.simulate_keystrokes("up up up");
    ui.cx.run_until_parked();
    assert_eq!(ui.selected(), path(6_998));
    assert!(ui.shown(6_998));
}

#[test]
fn select_all_and_a_folder_s_tick_reach_every_file() {
    let mut app = app();
    let mut ui = open(&mut app, FILES);
    ui.click("changes-select-all");
    assert_eq!(ui.page(|p| p.checked.len()), FILES);
    ui.click("changes-select-all");
    assert_eq!(ui.page(|p| p.checked.len()), 0);
    ui.click("changes-view-options");
    ui.click("changes-group-by-directory");
    ui.click("changes-dir-check-worktree-d00");
    assert_eq!(ui.page(|p| p.checked.len()), 100);
    assert!(ui.page(|p| p.checked.contains(&path(99))));
    // Folded, the next folder comes up.
    ui.click("changes-dir-worktree-d00");
    assert!(ui.row(0).is_none());
    assert!(ui.shown(100));
}

#[test]
fn a_focused_control_stays_when_the_list_scrolls_away() {
    let mut app = app();
    let mut ui = open(&mut app, FILES);
    ui.click(&format!("change-check-worktree-{}", path(4)));
    assert_eq!(ui.page(|p| p.checked.len()), 1);
    ui.wheel(100_000.);
    assert!(ui.row(4).is_some(), "the row with the focus");
    assert!(ui.row(40).is_none());
    // GPUI clicks the focused control on the release.
    let keystroke = Keystroke::parse("space").unwrap();
    ui.cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    ui.cx.simulate_event(KeyUpEvent { keystroke });
    ui.cx.run_until_parked();
    assert_eq!(ui.page(|p| p.checked.len()), 0);
}
