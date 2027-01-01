//! A large diff on the Git page (GF875, GF876): one tooltip text for each
//! changed block, and a diff parsed once however often the page draws.

#![cfg(target_os = "macos")]

use std::sync::Arc;

use claudius_git::changes::DiffMode;
use claudius_git::data::GitData;
use claudius_git::diff::{diffs_parsed, parse_unified_diff};
use claudius_git::editor::{removed_by_new_line, stripe_tooltip, stripe_tooltips};
use claudius_git::fixture::FixtureGitData;
use claudius_git::page::{GitPage, Scope};
use claudius_git::view::GitScreen;
use claudius_gpui_theme::ThemeName;
use gpui::{
    AppContext as _, Entity, Modifiers, MouseButton, Point, TestAppContext, TestDispatcher,
    VisualTestContext, WindowOptions, px, size,
};
use gpui_apple::AppleTextSystem;

const WS: &str = "wks_3f2a9c81d0e4";
const LIST: &str = "components/git/ChangesList.tsx";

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

fn open(app: &mut TestAppContext) -> Ui {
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
    cx.update(|_, cx| {
        screen.update(cx, |s, cx| {
            s.sync(
                Some(Scope {
                    id: WS.into(),
                    name: "claudius".into(),
                    root_path: "/Users/demo/src/claudius".into(),
                    commit_prefix: None,
                }),
                ThemeName::Dark,
                cx,
            );
        });
    });
    let mut ui = Ui { screen, data, cx };
    ui.settle();
    ui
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

    fn drawn(&mut self, id: &str) -> bool {
        let id: &'static str = Box::leak(id.to_owned().into_boxed_str());
        self.cx.debug_bounds(id).is_some()
    }

    fn click(&mut self, id: &str) {
        let id: &'static str = Box::leak(id.to_owned().into_boxed_str());
        let b = self
            .cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} not drawn"));
        self.click_at(b.center());
    }

    fn click_at(&mut self, at: Point<gpui::Pixels>) {
        self.cx
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        self.cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        self.settle();
    }
}

/// splitmix64.
fn rng(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The page's tooltips are the ones made a line at a time, as the TS does.
#[test]
fn tooltips_in_one_pass_are_the_ones_made_for_each_line() {
    let mut seed = 875;
    let mut checked = 0;
    for _ in 0..400 {
        let mut diff = String::new();
        for hunk in 0..1 + rng(&mut seed) % 3 {
            // Hunks may repeat line numbers: the last text of a line stays.
            let at = 1 + hunk * (rng(&mut seed) % 20);
            diff += &format!("@@ -{at},9 +{at},9 @@\n");
            for _ in 0..rng(&mut seed) % 40 {
                let n = rng(&mut seed) % 100;
                diff += &match rng(&mut seed) % 12 {
                    0..=4 => format!("-old {n}\n"),
                    5..=9 => format!("+new {n}\n"),
                    10 => format!(" same {n}\n"),
                    _ => "\\ No newline at end of file\n".to_owned(),
                };
            }
        }
        let each: Vec<(f64, String)> = removed_by_new_line(&diff)
            .into_iter()
            .filter_map(|(line, removed)| Some((line, stripe_tooltip(&removed)?)))
            .collect();
        let once: Vec<(f64, String)> = stripe_tooltips(&parse_unified_diff(&diff))
            .into_iter()
            .map(|(line, text)| (line, text.to_string()))
            .collect();
        assert_eq!(once, each, "{diff}");
        checked += each.len();
    }
    assert!(checked > 1000, "{checked} tooltips");
}

/// GF875: a rewritten file is one block. Each of its lines had its own copy
/// of the whole block.
#[test]
fn a_rewritten_files_lines_share_one_tooltip() {
    let n = 20_000;
    let mut diff = format!("@@ -1,{n} +1,{n} @@\n");
    for i in 0..n {
        diff += &format!("-old line {i}\n");
    }
    for i in 0..n {
        diff += &format!("+new line {i}\n");
    }
    let tooltips = stripe_tooltips(&parse_unified_diff(&diff));
    assert_eq!(tooltips.len(), n);
    let first = &tooltips[0].1;
    assert!(
        first.starts_with("Was here before:\nold line 0\n"),
        "{first}"
    );
    assert!(first.len() < 400, "{first}");
    assert!(tooltips.iter().all(|(_, text)| Arc::ptr_eq(text, first)));
}

fn notify(ui: &mut Ui) {
    let screen = ui.screen.clone();
    ui.cx.update(|_, cx| screen.update(cx, |_, cx| cx.notify()));
    ui.cx.run_until_parked();
}

fn refresh_diff(ui: &mut Ui) {
    let screen = ui.screen.clone();
    ui.cx
        .update(|_, cx| screen.update(cx, |s, cx| s.act(GitPage::refresh_diff, cx)));
    ui.cx.run_until_parked();
}

fn tooltip_lines(ui: &mut Ui) -> Vec<usize> {
    let screen = ui.screen.clone();
    let mut lines: Vec<usize> = ui.cx.read(|cx| {
        let tooltips = screen.read(cx).editor_gutter_tooltips().unwrap();
        tooltips.keys().copied().collect()
    });
    lines.sort_unstable();
    lines
}

fn markers(ui: &mut Ui) -> Vec<usize> {
    let screen = ui.screen.clone();
    ui.cx
        .read(|cx| screen.read(cx).editor_minimap_markers().unwrap().to_vec())
}

/// GF876: the diff was parsed up to six times for each draw.
#[test]
fn a_diff_is_parsed_once_however_often_the_page_draws() {
    let mut app = app();
    let mut ui = open(&mut app);
    let old: String = (1..=300).map(|n| format!("line {n}\n")).collect();
    let new = old.replacen("line 10\n", "ten\n", 1);
    let diff = "@@ -10,1 +10,1 @@\n-line 10\n+ten\n";
    ui.data.put_file(LIST, &new);
    ui.data.put_shown(LIST, "", &old);
    ui.data.put_diff(LIST, DiffMode::Worktree, diff);
    let before = diffs_parsed();
    ui.click(&format!("change-row-worktree-{LIST}"));
    assert!(ui.drawn("git-file-editor-gutter-tip-10"));
    assert_eq!(diffs_parsed() - before, 1, "opened");
    for _ in 0..5 {
        notify(&mut ui);
    }

    // An edit drops the marks' texts, and taking it back shows them again.
    let screen = ui.screen.clone();
    let type_in = |ui: &mut Ui, text: &str| {
        ui.cx.update(|window, cx| {
            screen.update(cx, |s, cx| s.type_in_editor(text, window, cx));
        });
        ui.settle();
    };
    type_in(&mut ui, &format!("{new}more\n"));
    assert!(tooltip_lines(&mut ui).is_empty(), "edited");
    type_in(&mut ui, &new);
    assert_eq!(tooltip_lines(&mut ui), [10], "as saved again");
    assert_eq!(markers(&mut ui), [10]);
    assert_eq!(diffs_parsed() - before, 1, "after draws and edits");

    // The same diff read again keeps what was made from it; another one of the
    // same file shows its own marks.
    refresh_diff(&mut ui);
    assert_eq!(tooltip_lines(&mut ui), [10], "read again");
    ui.data.put_diff(
        LIST,
        DiffMode::Worktree,
        &format!("{diff}@@ -20,1 +20,1 @@\n-line 20\n+twenty\n"),
    );
    refresh_diff(&mut ui);
    assert_eq!(markers(&mut ui), [10, 20]);
    assert_eq!(tooltip_lines(&mut ui), [10, 20]);
    assert_eq!(diffs_parsed() - before, 2, "another diff");
}
