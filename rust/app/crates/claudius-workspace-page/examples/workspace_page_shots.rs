//! Screenshots of the Workspace settings page (U25) over the demo fixture,
//! light and dark, drawn offscreen by gpui's headless Metal renderer (no
//! window on screen, no Screen Recording grant): the top (Identity and
//! Defaults), the commit prefix and notifications, a dirty form with a
//! pattern error, "Saved.", an error, the search and "No settings match",
//! the move-sessions prompt, the directory picker, the delete confirm, an
//! image icon, and "No active workspace.".
//!
//! `cargo run -p claudius-workspace-page --example workspace_page_shots --
//! <out-dir>` (from rust/app) writes `<theme>-workspace-<scene>.png` at 2x.
//! macOS only.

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

    use claudius_gpui_theme::{ThemeName, icons::IconAssets};
    use claudius_workspace_page::fixture::{DEMO_ID, FixtureWorkspacePageData};
    use claudius_workspace_page::page::Field;
    use claudius_workspace_page::{RouteInfo, WorkspacePageData, WorkspaceScreen};
    use claudius_workspaces_ui::form::IconKind;
    use gpui::{
        AnyWindowHandle, AppContext as _, Bounds, Context, Entity, HeadlessAppContext,
        KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput, Window, WindowBounds, WindowOptions,
        px, size,
    };
    use gpui_apple::{AppleTextSystem, metal_renderer::MetalHeadlessRenderer};

    type Step = fn(&mut WorkspaceScreen, &mut Window, &mut Context<WorkspaceScreen>);

    struct Scene {
        name: &'static str,
        height: f32,
        /// No workspace on the route.
        empty: bool,
        steps: Vec<Step>,
        /// Re-sync from the store after the steps (a save's re-read).
        resync: bool,
        scroll: f32,
        /// Tab this many times before the shot: the keyboard focus ring
        /// (U22j) on that tab stop.
        tabs: usize,
    }

    fn scene(name: &'static str, height: f32, steps: Vec<Step>) -> Scene {
        Scene {
            name,
            height,
            empty: false,
            steps,
            resync: false,
            scroll: 0.,
            tabs: 0,
        }
    }

    fn png() -> Vec<u8> {
        let img = image::RgbaImage::from_fn(64, 64, |x, y| {
            let t = (x + y) as f32 / 126.;
            image::Rgba([
                (217. * (1. - t) + 46. * t) as u8,
                (119. * (1. - t) + 157. * t) as u8,
                (87. * (1. - t) + 143. * t) as u8,
                255,
            ])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn scenes() -> Vec<Scene> {
        vec![
            scene("top", 1100., vec![]),
            Scene {
                scroll: 900.,
                ..scene(
                    "commit-notify",
                    1000.,
                    vec![|v, w, cx| {
                        v.type_into(Field::Sample, "feat/4715-add-search-filter", w, cx)
                    }],
                )
            },
            Scene {
                scroll: 900.,
                ..scene(
                    "dirty",
                    1000.,
                    vec![
                        |v, w, cx| v.type_into(Field::Pattern, "{type}/{type}", w, cx),
                        |v, w, cx| v.type_into(Field::Sample, "main", w, cx),
                        |v, _, cx| v.toggle_kind("session_error", cx),
                    ],
                )
            },
            Scene {
                resync: true,
                ..scene(
                    "saved",
                    700.,
                    vec![
                        |v, w, cx| v.type_into(Field::Name, "Claudius (main)", w, cx),
                        |v, _, cx| v.save(cx),
                    ],
                )
            },
            scene(
                "error",
                700.,
                vec![
                    |v, w, cx| v.type_into(Field::Name, "   ", w, cx),
                    |v, _, cx| v.act(|p| p.save(None), cx),
                ],
            ),
            scene(
                "search",
                800.,
                vec![|v, w, cx| v.type_into(Field::Search, "commit", w, cx)],
            ),
            scene(
                "no-matches",
                500.,
                vec![|v, w, cx| v.type_into(Field::Search, "zebra", w, cx)],
            ),
            scene(
                "move-prompt",
                800.,
                vec![
                    |v, w, cx| v.type_into(Field::Root, "/Users/demo/projects/website", w, cx),
                    |v, _, cx| v.save(cx),
                ],
            ),
            scene("picker", 800., vec![|v, _, cx| v.open_picker(cx)]),
            scene("delete-confirm", 800., vec![|v, _, cx| v.delete(cx)]),
            scene(
                "image",
                800.,
                vec![|v, _, cx| {
                    v.act(
                        |p| {
                            p.icon.kind = IconKind::Image;
                            Vec::new()
                        },
                        cx,
                    );
                    v.pick_image(png(), "logo.png", cx)
                }],
            ),
            Scene {
                empty: true,
                ..scene("empty", 400., vec![])
            },
            // The focus ring (U22j): Browse… (the 5th tab stop), a color
            // swatch (the 10th, the ring around it), the "Not set" radio
            // (the 19th) and a checkbox (the 26th).
            Scene {
                tabs: 5,
                ..scene("u22j-focus-browse", 800., vec![])
            },
            Scene {
                tabs: 10,
                ..scene("u22j-focus-swatch", 800., vec![])
            },
            Scene {
                tabs: 19,
                ..scene("u22j-focus-radio", 1100., vec![])
            },
            Scene {
                tabs: 26,
                scroll: 700.,
                ..scene("u22j-focus-checkbox", 900., vec![])
            },
        ]
    }

    /// A key's press and release, as the keyboard sends them (so a focus it
    /// moves is a keyboard focus, and draws its ring).
    fn press(
        cx: &mut HeadlessAppContext,
        handle: AnyWindowHandle,
        key: &'static str,
    ) -> anyhow::Result<()> {
        let keystroke = Keystroke::parse(key)?;
        cx.update_window(handle, |_, window, cx| {
            window.dispatch_event(
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }),
                cx,
            );
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        })?;
        draw(cx, handle)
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
            claudius_overlays::bind(cx);
        });
        let fixture = FixtureWorkspacePageData::demo();
        let data: Arc<dyn WorkspacePageData> = Arc::new(fixture.clone());
        let mut screen: Option<Entity<WorkspaceScreen>> = None;
        let handle: AnyWindowHandle = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: Default::default(),
                        size: size(px(1100.), px(scene.height)),
                    })),
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                cx,
                |_, cx| {
                    let s = cx.new(|cx| WorkspaceScreen::new(data, cx));
                    screen = Some(s.clone());
                    s
                },
            )
            .map(|(handle, _)| handle)
        })?;
        let screen = screen.expect("the screen");
        let route = |f: &FixtureWorkspacePageData, empty: bool| RouteInfo {
            workspace: if empty { None } else { f.workspace(DEMO_ID) },
            ..Default::default()
        };
        let info = route(&fixture, scene.empty);
        cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(info), Some(DEMO_ID), theme, cx)));
        draw(&mut cx, handle)?;
        for step in &scene.steps {
            cx.update_window(handle, |_, window, cx| {
                screen.update(cx, |s, cx| step(s, window, cx))
            })?;
            draw(&mut cx, handle)?;
        }
        if scene.resync {
            let info = route(&fixture, scene.empty);
            cx.update(|cx| screen.update(cx, |s, cx| s.sync(Some(info), Some(DEMO_ID), theme, cx)));
            draw(&mut cx, handle)?;
        }
        if scene.scroll > 0. {
            cx.update(|cx| screen.update(cx, |s, _| s.scroll_to(scene.scroll)));
            draw(&mut cx, handle)?;
        }
        if scene.tabs > 0 {
            // The window starts with no focus, and Tab is bound where a
            // focus is: the first stop is `focus_next`, the rest are keys.
            cx.update_window(handle, |_, window, cx| window.focus_next(cx))?;
            draw(&mut cx, handle)?;
            for _ in 1..scene.tabs {
                press(&mut cx, handle, "tab")?;
            }
        }
        let image = cx.capture_screenshot(handle)?;
        let path = out.join(format!("{}-workspace-{}.png", theme.id(), scene.name));
        image.save(&path)?;
        Ok(path)
    }

    pub fn run() -> anyhow::Result<()> {
        let out = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("usage: workspace_page_shots <out-dir>"))?;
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
