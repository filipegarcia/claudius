//! U12h: FileEditor's "Was here before" gutter tooltips (`↤`) and the
//! minimap's click-to-jump markers ("Line N — click to jump") with the
//! viewport box.

use claudius_git::editor;

// ---- pure geometry & formatting ----------------------------------------------

#[test]
fn gutter_label_adds_arrow_only_when_tooltip_present() {
    assert_eq!(editor::gutter_label(1, false), "1");
    assert_eq!(editor::gutter_label(42, true), "42↤");
}

#[test]
fn minimap_marker_title_matches_ts() {
    assert_eq!(editor::minimap_marker_title(1), "Line 1 — click to jump");
    assert_eq!(
        editor::minimap_marker_title(128),
        "Line 128 — click to jump"
    );
}

#[test]
fn minimap_marker_geometry_matches_ts() {
    let first = editor::minimap_marker(1, 10);
    assert_eq!(first.line, 1);
    assert!((first.top_frac - 0.0).abs() < 1e-6);
    assert!((first.height_frac - 0.1).abs() < 1e-6);

    let fifth = editor::minimap_marker(5, 10);
    assert!((fifth.top_frac - 0.4).abs() < 1e-6);
    assert!((fifth.height_frac - 0.1).abs() < 1e-6);

    let zero_lines = editor::minimap_marker(1, 0);
    assert!((zero_lines.top_frac - 0.0).abs() < 1e-6);
    assert!((zero_lines.height_frac - 1.0).abs() < 1e-6);
}

#[test]
fn minimap_viewport_hides_when_file_fits_and_clamps_minimum_height() {
    assert_eq!(editor::minimap_viewport(0., 100., 200.), None);
    assert_eq!(editor::minimap_viewport(0., 200., 200.), None);
    assert_eq!(editor::minimap_viewport(0., 0., 200.), None);

    let vp = editor::minimap_viewport(200., 1000., 250.).unwrap();
    assert!((vp.top_frac - 0.2).abs() < 1e-6);
    assert!((vp.height_frac - 0.25).abs() < 1e-6);

    // TS `Math.max(4, (clientHeight / scrollHeight) * 100)%`
    let tiny = editor::minimap_viewport(0., 10_000., 100.).unwrap();
    assert!((tiny.height_frac - 0.04).abs() < 1e-6);
}

#[test]
fn minimap_jump_scroll_top_centers_and_clamps() {
    // Track [100..500] (height 400), document 2000px tall, viewport 400px tall.
    // max_scroll = 1600.
    let top = editor::minimap_jump_scroll_top(100., 100., 400., 2000., 400.);
    assert_eq!(top, 0.);

    let mid = editor::minimap_jump_scroll_top(300., 100., 400., 2000., 400.);
    // ratio = 0.5 -> 0.5 * 2000 - 200 = 800
    assert!((mid - 800.).abs() < 1e-4);

    let bottom = editor::minimap_jump_scroll_top(500., 100., 400., 2000., 400.);
    assert_eq!(bottom, 1600.);

    // Outside track bounds clamps cleanly.
    assert_eq!(
        editor::minimap_jump_scroll_top(50., 100., 400., 2000., 400.),
        0.
    );
    assert_eq!(
        editor::minimap_jump_scroll_top(700., 100., 400., 2000., 400.),
        1600.
    );

    // Document shorter than viewport stays at 0.
    assert_eq!(
        editor::minimap_jump_scroll_top(300., 100., 400., 200., 400.),
        0.
    );
}

#[test]
fn minimap_jump_to_line_centers_target_line() {
    // 200 lines * 18px = 3600px, viewport 360px -> max_scroll = 3240px.
    assert_eq!(editor::minimap_jump_to_line(1, 200, 3600., 360.), 0.);
    let mid = editor::minimap_jump_to_line(100, 200, 3600., 360.);
    // ((99.5 / 200) * 3600) - 180 = 1791 - 180 = 1611
    assert!((mid - 1611.).abs() < 1e-3);
    assert_eq!(editor::minimap_jump_to_line(200, 200, 3600., 360.), 3240.);
}

#[test]
fn visible_gutter_lines_windows_around_scroll_top() {
    assert!(editor::visible_gutter_lines(0, 0., 18., 360.).is_empty());
    assert_eq!(editor::visible_gutter_lines(200, 0., 0., 0.), 1..61);
    // scroll_top = 180 (line 11), viewport = 180 (10 rows + 2 overscan -> 12).
    assert_eq!(editor::visible_gutter_lines(200, 180., 18., 180.), 11..24);
    // Clamps to line_count at the end.
    assert_eq!(editor::visible_gutter_lines(20, 270., 18., 180.), 16..21);
}

// ---- headless GPUI view tests (macOS CoreText) -------------------------------

#[cfg(target_os = "macos")]
mod view_tests {
    use std::sync::Arc;

    use claudius_git::changes::DiffMode;
    use claudius_git::data::GitData;
    use claudius_git::fixture::FixtureGitData;
    use claudius_git::page::Scope;
    use claudius_git::view::GitScreen;
    use claudius_gpui_theme::ThemeName;
    use gpui::{
        AppContext as _, Entity, Modifiers, MouseButton, Point, TestAppContext, TestDispatcher,
        VisualTestContext, WindowOptions, point, px, size,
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

    #[test]
    fn gutter_shows_was_here_before_tip_and_drops_it_when_dirty() {
        let mut app = app();
        let mut ui = open(&mut app);
        ui.data.put_file(LIST, "alpha\nnew one\nomega\n");
        ui.data
            .put_shown(LIST, "", "alpha\nold one\nold two\nomega\n");
        ui.data.put_diff(
            LIST,
            DiffMode::Worktree,
            "@@ -1,4 +1,3 @@\n alpha\n-old one\n-old two\n+new one\n omega\n",
        );
        ui.click(&format!("change-row-worktree-{LIST}"));
        assert!(ui.drawn("git-file-editor-gutter"));
        assert!(ui.drawn("git-file-editor-gutter-tip-2"));
        assert!(!ui.drawn("git-file-editor-gutter-tip-1"));

        let screen = ui.screen.clone();
        let tip = ui
            .cx
            .read(|cx| screen.read(cx).editor_gutter_tooltips().cloned())
            .unwrap();
        assert_eq!(
            tip.get(&2).map(String::as_str),
            Some("Was here before:\nold one\nold two")
        );

        // Editing makes the draft dirty -> tooltips drop (FileEditor.tsx:831).
        ui.cx.update(|window, cx| {
            screen.update(cx, |s, cx| {
                s.type_in_editor("alpha\nnew one edited\nomega\n", window, cx);
            });
        });
        ui.settle();
        assert!(!ui.drawn("git-file-editor-gutter-tip-2"));
        let dirty_tips = ui
            .cx
            .read(|cx| screen.read(cx).editor_gutter_tooltips().cloned())
            .unwrap();
        assert!(dirty_tips.is_empty());

        // Discarding restores the clean draft -> tooltip returns.
        ui.click("git-file-editor-discard");
        assert!(ui.drawn("git-file-editor-gutter-tip-2"));
    }

    #[test]
    fn minimap_shows_markers_and_viewport_box_and_clicks_jump() {
        let mut app = app();
        let mut ui = open(&mut app);
        let old: String = (1..=200).map(|n| format!("line {n}\n")).collect();
        let new = old
            .replacen("line 10\n", "line 10\nadded 10\n", 1)
            .replacen("line 150\n", "line 150\nadded 150\n", 1);
        let diff =
            "@@ -10,1 +10,2 @@\n line 10\n+added 10\n@@ -150,1 +151,2 @@\n line 150\n+added 150\n";
        ui.data.put_file(LIST, &new);
        ui.data.put_shown(LIST, "", &old);
        ui.data.put_diff(LIST, DiffMode::Worktree, diff);
        ui.click(&format!("change-row-worktree-{LIST}"));

        assert!(ui.drawn("git-file-editor-minimap"));
        assert!(ui.drawn("git-file-editor-minimap-viewport"));
        assert!(ui.drawn("git-file-editor-minimap-line-11"));
        assert!(ui.drawn("git-file-editor-minimap-line-152"));
        // Split mode also draws the old side's minimap and viewport box.
        assert!(ui.drawn("git-file-editor-old-minimap"));
        assert!(ui.drawn("git-file-editor-old-minimap-viewport"));

        let screen = ui.screen.clone();
        let markers = ui
            .cx
            .read(|cx| screen.read(cx).editor_minimap_markers().map(|m| m.to_vec()))
            .unwrap();
        assert_eq!(markers, vec![11, 152]);
        assert_eq!(
            ui.cx.read(|cx| screen.read(cx).editor_scroll_top(cx)),
            Some(0.)
        );

        // Clicking marker 152 jumps the editor down near line 152.
        ui.click("git-file-editor-minimap-line-152");
        let jumped = ui
            .cx
            .read(|cx| screen.read(cx).editor_scroll_top(cx))
            .unwrap();
        assert!(
            jumped > 1500.,
            "expected jump down near line 152, got {jumped}"
        );

        // Clicking the top edge of the minimap jumps back to the top.
        let mm = ui.cx.debug_bounds("git-file-editor-minimap").unwrap();
        ui.click_at(point(mm.center().x, mm.top() + px(2.)));
        let back = ui
            .cx
            .read(|cx| screen.read(cx).editor_scroll_top(cx))
            .unwrap();
        assert!(back < 1., "expected jump back to top, got {back}");
    }

    #[test]
    fn minimap_hides_viewport_box_when_file_fits() {
        let mut app = app();
        let mut ui = open(&mut app);
        ui.data.put_file(LIST, "alpha\nbeta\ngamma\n");
        ui.data.put_shown(LIST, "", "alpha\ngamma\n");
        ui.data.put_diff(
            LIST,
            DiffMode::Worktree,
            "@@ -1,2 +1,3 @@\n alpha\n+beta\n gamma\n",
        );
        ui.click(&format!("change-row-worktree-{LIST}"));

        assert!(ui.drawn("git-file-editor-minimap"));
        assert!(ui.drawn("git-file-editor-minimap-line-2"));
        assert!(!ui.drawn("git-file-editor-minimap-viewport"));
    }
}
