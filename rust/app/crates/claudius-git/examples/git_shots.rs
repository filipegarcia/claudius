//! Screenshots of the Git page (U12a, U12b) over the demo fixture, light
//! and dark, drawn offscreen by gpui's headless Metal renderer (no window
//! on screen, no Screen Recording grant): the changes and the diff, the
//! commit box, the branches, and U12b's editor with an unsaved edit, the
//! split diff, the console with output, a row's context menu and the file
//! window; U12g's three resize handles at rest and mid-drag, and the busy
//! icons a quarter turn into their spin; U12i1's two Tabs from the Split
//! old side.
//!
//! `cargo run -p claudius-git --example git_shots -- <out-dir>` (from
//! rust/app) writes `<theme>-git-<scene>.png` at 2x. macOS only.

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    shots::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the screenshots draw with Metal: macOS only");
}

#[cfg(target_os = "macos")]
mod shots {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use claudius_git::changes::{DiffMode, DiffSelection};
    use claudius_git::data::GitData;
    use claudius_git::fixture::{FixtureGitData, VIEWER};
    use claudius_git::page::{GitPage, Scope};
    use claudius_git::types::{CommitPrefixConfig, ShellOut};
    use claudius_git::view::{GitScreen, Prefs};
    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use gpui::{
        AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
        PlatformInput, Window, WindowBounds, WindowOptions, point, px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    const PAGE: &str = "app/[workspaceId]/git/page.tsx";

    type PageStep = Box<dyn Fn(&mut GitPage) -> Vec<claudius_git::page::Out>>;
    type ScreenStep = Box<dyn Fn(&mut GitScreen, &mut Window, &mut Context<GitScreen>)>;
    type WindowStep = Box<dyn Fn(&mut Window, &mut App)>;

    /// One step of a scene: an action on the page (its requests run), or
    /// on the screen in its window (typing into the editor).
    enum Step {
        Page(PageStep),
        Screen(ScreenStep),
        /// On the window alone (a key, which the screen may answer).
        Window(WindowStep),
        /// The clock moves on (an animation's frame).
        Clock(Duration),
    }

    fn page(f: impl Fn(&mut GitPage) -> Vec<claudius_git::page::Out> + 'static) -> Step {
        Step::Page(Box::new(f))
    }

    struct Scene {
        name: &'static str,
        draft: Option<&'static str>,
        /// The pop-out window (`GitFileWindow`) for this change, instead of
        /// the page.
        window: Option<DiffSelection>,
        steps: Vec<Step>,
    }

    fn viewer() -> DiffSelection {
        DiffSelection::new(VIEWER, DiffMode::Worktree)
    }

    /// `n` presses of Tab from the page's arrival (U22k): the keyboard's
    /// focus, with its ring, on the page's `n`th control.
    fn tab(n: usize) -> Step {
        Step::Window(Box::new(move |window, cx| {
            for _ in 0..n {
                window.dispatch_keystroke(Keystroke::parse("tab").expect("a key"), cx);
            }
        }))
    }

    /// A left click at `(x, y)`: the press and the release.
    fn click_at(x: f32, y: f32) -> Step {
        Step::Window(Box::new(move |window, cx| {
            let at = point(px(x), px(y));
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                }),
                cx,
            );
        }))
    }

    /// The left button pressed at `(x, y)` and, still held, moved to
    /// `(to_x, y)` past GPUI's drag threshold: a drag in progress.
    fn hold_and_move(x: f32, y: f32, to_x: f32) -> Step {
        Step::Window(Box::new(move |window, cx| {
            let at = point(px(x), px(y));
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            for x in [x + 3., to_x] {
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(px(x), px(y)),
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::none(),
                    }),
                    cx,
                );
            }
        }))
    }

    /// The sizes a past drag stored (U12g): the commit box and the console
    /// taller than their defaults.
    fn dragged_sizes() -> Step {
        Step::Screen(Box::new(|s, _, _| {
            let prefs = Prefs {
                commit_box_height: Some(140.),
                console_height: 260.,
                ..s.prefs().clone()
            };
            s.set_prefs(prefs);
        }))
    }

    fn scenes() -> Vec<Scene> {
        vec![
            Scene {
                name: "changes-diff",
                draft: None,
                window: None,
                steps: vec![page(|p| {
                    p.toggle_check(PAGE, true);
                    p.toggle_check("lib/server/git.ts", true);
                    p.select_change(Some(DiffSelection::new(PAGE, DiffMode::Staged)))
                })],
            },
            Scene {
                name: "commit-draft",
                draft: Some(
                    "feat #4715 - add the sessions search filter\n\nFilter the list by title and branch.",
                ),
                window: None,
                steps: vec![page(|p| {
                    p.toggle_check("lib/server/git.ts", true);
                    p.toggle_check("lib/shared/commit-prefix.ts", true);
                    p.select_change(Some(DiffSelection::new(
                        "components/git/ChangesList.tsx",
                        DiffMode::Worktree,
                    )))
                })],
            },
            Scene {
                name: "branches",
                draft: None,
                window: None,
                steps: vec![
                    page(GitPage::toggle_branches),
                    page(|p| {
                        p.branches.toggle_menu("local:main");
                        Vec::new()
                    }),
                ],
            },
            // U12b: the editable file (Unified), with an unsaved edit.
            Scene {
                name: "editor-dirty",
                draft: None,
                window: None,
                steps: vec![
                    page(|p| {
                        let mut out = p.set_split_mode(false);
                        out.extend(p.select_change(Some(viewer())));
                        out
                    }),
                    Step::Screen(Box::new(|s, window, cx| {
                        let text = s.editor_text(cx).unwrap_or_default().replacen(
                            "\n\n",
                            "\n\n// Draft: keep the hunk headers sticky while scrolling.\n\n",
                            1,
                        );
                        s.type_in_editor(&text, window, cx);
                    })),
                ],
            },
            // U12b: the Split layout (the index read-only on the left).
            Scene {
                name: "split-diff",
                draft: None,
                window: None,
                steps: vec![page(|p| {
                    let mut out = p.set_split_mode(true);
                    out.extend(p.select_change(Some(viewer())));
                    out
                })],
            },
            // U12i1: a click in the Split old side, then two Tabs: the
            // first goes straight on to the editable side (no stop on the
            // old side's minimap between them), the second types two
            // spaces there (U12i). A headless window draws no caret.
            Scene {
                name: "split-tab",
                draft: None,
                window: None,
                steps: vec![
                    page(|p| {
                        let mut out = p.set_split_mode(true);
                        out.extend(p.select_change(Some(viewer())));
                        out
                    }),
                    click_at(550., 500.),
                    tab(2),
                ],
            },
            // U12b: the console open, a run that worked and one that failed.
            Scene {
                name: "console",
                draft: None,
                window: None,
                steps: vec![page(|p| {
                    p.console.open = true;
                    let mut out = p.set_split_mode(false);
                    out.extend(p.select_change(Some(viewer())));
                    out.extend(p.run_console_command("git status -sb", true));
                    out.extend(p.run_console_command("git push", true));
                    out
                })],
            },
            // U12b: a row's right-click menu at the pointer.
            Scene {
                name: "context-menu",
                draft: None,
                window: None,
                steps: vec![
                    page(|p| {
                        let mut out = p.set_split_mode(false);
                        out.extend(p.select_change(Some(viewer())));
                        out
                    }),
                    page(|p| {
                        p.open_menu(VIEWER, DiffMode::Worktree, 230., 300., 1280., 800.);
                        Vec::new()
                    }),
                ],
            },
            // U12b: `GitFileWindow`, the change in its own window.
            Scene {
                name: "file-window",
                draft: None,
                window: Some(viewer()),
                steps: Vec::new(),
            },
            // U22k: the keyboard's focus on a header button (Fetch, the
            // fourth stop), on a row's checkbox and on a row's action that
            // otherwise hides until the row is hovered (the 13th and 14th).
            Scene {
                name: "focus-fetch",
                draft: None,
                window: None,
                steps: vec![tab(4)],
            },
            Scene {
                name: "focus-row-check",
                draft: None,
                window: None,
                steps: vec![tab(13)],
            },
            Scene {
                name: "focus-row-action",
                draft: None,
                window: None,
                steps: vec![tab(14)],
            },
            // U12g: the panel's seam, the commit box's and the console's
            // strips at rest (the TS's 320 px panel).
            Scene {
                name: "resize-rest",
                draft: None,
                window: None,
                steps: vec![page(|p| {
                    p.console.open = true;
                    let mut out = p.set_split_mode(false);
                    out.extend(p.select_change(Some(viewer())));
                    out
                })],
            },
            // U12g: the commit box and the console at stored heights, and
            // the seam held mid-drag 120 px to the right (lit under the
            // pointer).
            Scene {
                name: "resize-drag",
                draft: None,
                window: None,
                steps: vec![
                    page(|p| {
                        p.console.open = true;
                        let mut out = p.set_split_mode(false);
                        out.extend(p.select_change(Some(viewer())));
                        out
                    }),
                    dragged_sizes(),
                    hold_and_move(321., 300., 441.),
                ],
            },
            // U12g: every busy icon of the page at once, a quarter turn
            // into its spin (the header's and the list's Refresh, Commit &
            // Push's Loader2, the console prompt's) and Generate's pulse.
            Scene {
                name: "busy",
                draft: None,
                window: None,
                steps: vec![
                    page(|p| {
                        p.console.open = true;
                        p.toggle_check("lib/server/git.ts", true);
                        p.status_loading = true;
                        p.commit_box.generating = true;
                        p.commit_box.cancelling = true;
                        p.console.prompt.running = true;
                        Vec::new()
                    }),
                    Step::Clock(Duration::from_millis(250)),
                ],
            },
            // U12g: the editor's Save and the old side's header spinning.
            Scene {
                name: "busy-editor",
                draft: None,
                window: None,
                steps: vec![
                    page(|p| {
                        let mut out = p.set_split_mode(true);
                        out.extend(p.select_change(Some(viewer())));
                        out
                    }),
                    page(|p| {
                        if let Some(e) = p.editor.as_mut() {
                            e.saving = true;
                            e.old_loading = true;
                        }
                        Vec::new()
                    }),
                    Step::Clock(Duration::from_millis(250)),
                ],
            },
            // U12g (U31): the file window's Refresh spinning.
            Scene {
                name: "file-window-busy",
                draft: None,
                window: Some(viewer()),
                steps: vec![
                    page(|p| {
                        p.status_loading = true;
                        Vec::new()
                    }),
                    Step::Clock(Duration::from_millis(250)),
                ],
            },
        ]
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) -> anyhow::Result<()> {
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update_window(handle, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })?;
        }
        cx.run_until_parked();
        Ok(())
    }

    fn shoot(theme: ThemeName, scene: &Scene, out: &Path) -> anyhow::Result<PathBuf> {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(AppleTextSystem::new()),
            Arc::new(IconAssets),
            || Ok(Some(Box::new(MetalHeadlessRenderer::new()?))),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(theme, cx);
            claudius_git::view::bind(cx);
        });
        let fixture = FixtureGitData::demo();
        fixture.set_draft(scene.draft);
        fixture.answer_shell(
            "git push",
            ShellOut {
                stderr: "To github.com:claudius-network/claudius.git\n ! [rejected]        feat/4715-add-search-filter -> feat/4715-add-search-filter (non-fast-forward)\nerror: failed to push some refs to 'github.com:claudius-network/claudius.git'\nhint: Updates were rejected because the tip of your current branch is behind".into(),
                exit_code: Some(1.into()),
                ..ShellOut::default()
            },
        );
        let data: Arc<dyn GitData> = Arc::new(fixture);
        let scope = Scope {
            id: "wks_3f2a9c81d0e4".into(),
            name: "claudius".into(),
            root_path: "/Users/demo/src/claudius".into(),
            commit_prefix: Some(CommitPrefixConfig {
                enabled: true,
                branch_pattern: "feat/{ticket}-{slug}".into(),
                template: "feat #{ticket} - ".into(),
            }),
        };
        let width = if scene.window.is_some() { 1100. } else { 1280. };
        let window = scene.window.clone();
        let (handle, screen): (AnyWindowHandle, Entity<GitScreen>) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(width), px(800.)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_window, cx| {
                    let scope = scope.clone();
                    cx.new(|cx| match window {
                        Some(sel) => {
                            GitScreen::file_window(data, scope, sel, theme, Prefs::default(), cx)
                        }
                        None => GitScreen::new(data, cx),
                    })
                },
            )
        })?;
        if scene.window.is_none() {
            cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(scope), theme, cx)));
        }
        draw(&mut cx, handle)?;
        for step in &scene.steps {
            match step {
                Step::Page(f) => cx.update(|cx| screen.update(cx, |s, cx| s.act(|p| f(p), cx))),
                Step::Screen(f) => cx.update_window(handle, |_, window, cx| {
                    screen.update(cx, |s, cx| f(s, window, cx))
                })?,
                Step::Window(f) => cx.update_window(handle, |_, window, cx| f(window, cx))?,
                Step::Clock(d) => cx.advance_clock(*d),
            }
            draw(&mut cx, handle)?;
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-git-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: git_shots <out-dir>"))?;
        std::fs::create_dir_all(&out)?;
        for theme in [ThemeName::Light, ThemeName::Dark] {
            for scene in scenes() {
                let path = shoot(theme, &scene, &out)?;
                println!("{}", path.display());
            }
        }
        Ok(())
    }
}
